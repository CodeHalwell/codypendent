use crate::tools::{salient::clamp_search_line, ToolError};
use codypendent_daemon::policy::PathScope;
use codypendent_knowledge::project_graph::{
    self, ProjectEntry, ProjectGraphPage, ProjectGraphQuery, ProjectGraphView, ProjectRole,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
#[path = "import_preview.rs"]
mod import_preview;
#[path = "intelligence.rs"]
mod intelligence;
#[path = "walk.rs"]
mod walk;
use walk::{read_text, Inventory, MAX_ENTRIES, MAX_SOURCE_BYTES};
const MAX_PAGE_BYTES: usize = 48 * 1024;

pub(super) fn query(
    root: &Path,
    scope: &PathScope,
    request: ProjectGraphQuery,
) -> Result<String, ToolError> {
    query_batch(root, scope, request, MAX_ENTRIES)
}

fn query_batch(
    root: &Path,
    scope: &PathScope,
    request: ProjectGraphQuery,
    scan_limit: usize,
) -> Result<String, ToolError> {
    let focus = request
        .path
        .as_deref()
        .filter(|s| *s != ".")
        .map(|p| root.join(p));
    let relationships = matches!(request.view, ProjectGraphView::Relationships);
    let filter = if relationships {
        None
    } else {
        focus.as_deref()
    };
    let cursor = request.scan_after.as_deref().map(|p| root.join(p));
    let mut inventory = Inventory::collect(root, scope, filter, cursor.as_deref(), scan_limit);
    if relationships
        && (inventory.coverage.scan_limit_reached || inventory.coverage.depth_limit_reached)
        && request
            .path
            .as_ref()
            .is_some_and(|p| inventory.paths.binary_search(p).is_err())
    {
        let focused = Inventory::collect(root, scope, focus.as_deref(), None, scan_limit);
        inventory.paths.extend(focused.paths);
        inventory.paths.sort_unstable();
        inventory.paths.dedup();
    }
    if request.view.uses_index() {
        return discover(root, scope, &inventory, &request);
    }
    let (source, source_status) = selected_source(root, scope, &request, &inventory.paths);
    let page = project_graph::query_with_coverage(
        &inventory.paths,
        &request,
        source.as_deref(),
        request.scan_after.is_none() && inventory.coverage.complete(),
    )
    .map_err(anyhow::Error::msg)?;
    let mut scan = json!({
        "workspace":"current worktree", "visible_files_scanned":inventory.paths.len(),
        "scan_after":request.scan_after,
        "next_scan_after": (request.view == ProjectGraphView::Files && inventory.coverage.scan_limit_reached).then(|| inventory.last_path.as_deref().and_then(|p| p.strip_prefix(root).ok())),
        "complete":page.inventory_complete,
        "batch_complete":inventory.coverage.complete(),
        "coverage":inventory.coverage, "file_selection":"scoped regular files, including untracked files; excludes Git metadata, symlinks and paths matched by readable nested .gitignore files",
        "source":source_status,
        "relationship_targets": if relationships && !inventory.coverage.complete() { Some("resolution limited to inventoried files") } else { None },

    });
    let suggested_call = suggested_call(&page, &request, root, &inventory.paths);
    let imports = import_preview::for_page(
        &page,
        suggested_call.as_ref(),
        &inventory,
        filter.is_some(),
        root,
        scope,
    );
    if !relationships && imports.is_some() {
        scan["source"] = json!("read for import locations");
    }
    render_page(
        page,
        scan,
        suggested_call,
        source.as_deref(),
        imports.unwrap_or_default(),
    )
}

fn discover(
    root: &Path,
    scope: &PathScope,
    inventory: &Inventory<'_>,
    request: &ProjectGraphQuery,
) -> Result<String, ToolError> {
    use codypendent_knowledge::codegraph::discovery::{Index, MAX_FILE};
    let mut index = Index::default();
    let scan = index.refresh(&inventory.paths, inventory.coverage.complete(), |path| {
        read_text(&root.join(path), scope, MAX_FILE as u64).ok()
    });
    if request.view != ProjectGraphView::Discover {
        // ProjectGraph::execute already runs this CPU work on a blocking worker.
        return tokio::runtime::Handle::current().block_on(intelligence::query(
            &index,
            request,
            &scan,
            &inventory.coverage,
        ));
    }
    use codypendent_knowledge::codegraph::discovery::framework::{check_revision, Revision};
    if let Some(pin) = &request.at {
        check_revision(Some(&Revision::new(pin)), &Revision::new(&scan.snapshot))
            .map_err(anyhow::Error::from)?;
    }
    let mut result = index.search(
        request.query.as_deref().unwrap_or(""),
        request.role,
        request.offset,
        request.limit,
    );
    loop {
        let text=json!({
            "view":"discover","scan":scan,"inventory":inventory.coverage,
            "entries":result.entries,"total":result.total,"next_offset":result.next_offset,
            "inspection":crate::graph_context::discovery_packet(&result.entries),
            "ranking":result.ranking,"note":result.note,
            "guidance":"Line numbers are one-based. Inspect source before editing. A file-only result searches its path and first 4 KiB. Restart paging if scan.snapshot changes. Links are syntax candidates, never runtime coverage. A limited or skipped scan cannot prove absence."
        }).to_string();
        if text.len() <= MAX_PAGE_BYTES {
            return Ok(text);
        }
        if result.entries.len() <= 1 {
            return Err(
                anyhow::anyhow!("Discovery hit exceeds output limit. Narrow the path.").into(),
            );
        }
        result.entries.pop();
        result.next_offset = Some(request.offset + result.entries.len());
    }
}

struct Suggestion {
    hint: &'static str,
    arguments: Value,
}

fn visible_file(entry: &ProjectEntry) -> Option<&str> {
    match entry {
        ProjectEntry::Path {
            path, kind: "file", ..
        } => Some(path),
        ProjectEntry::Path { example_file, .. } => example_file.as_deref(),
        ProjectEntry::Relation(_) => None,
    }
}

fn relationships_suggestion(page: &ProjectGraphPage, focused: bool) -> Option<Suggestion> {
    if !page.inventory_complete
        || page.offset != 0
        || page.next_offset.is_some()
        || page.view == ProjectGraphView::Relationships
    {
        return None;
    }
    let (path, hint) = if focused {
        let [entry] = page.entries.as_slice() else {
            return None;
        };
        if page.matching_files != 1 {
            return None;
        }
        (
            visible_file(entry)?,
            "One file matches. To inspect its imports or declarations, use the suggested call.",
        )
    } else {
        // Offer a starting point only when a tiny, completely visible layout has a single test.
        if page.view != ProjectGraphView::Overview
            || page.matching_files > 4
            || page.roles_by_path_convention.get(&ProjectRole::Test) != Some(&1)
        {
            return None;
        }
        let test = page
            .entries
            .iter()
            .filter_map(visible_file)
            .find(|path| ProjectRole::Test.matches_path(path))?;
        (
            test,
            "To see what the test imports, inspect its relationships.",
        )
    };
    project_graph::needs_source(path).then(|| Suggestion {
        hint,
        arguments: json!({"view":"relationships","path":path}),
    })
}

fn suggested_call(
    page: &ProjectGraphPage,
    request: &ProjectGraphQuery,
    root: &Path,
    paths: &[String],
) -> Option<Suggestion> {
    if request.scan_after.is_some() {
        return None;
    }
    let focus = request.path.as_deref().filter(|p| *p != ".");
    let filtered =
        request.role.is_some() || request.query.as_deref().is_some_and(|q| !q.is_empty());
    if page.total != 0 {
        return relationships_suggestion(page, focus.is_some() || filtered);
    }
    if focus.is_none() && !filtered {
        return None;
    }
    if let Some(suffix) =
        focus.and_then(|p| Path::new(p).strip_prefix(root.strip_prefix("/").ok()?).ok())
    {
        // Some models copy an absolute working directory and discard only its
        // first slash. Keep the failed lookup explicit and suggest the literal
        // suffix; the next call will check it against the same grants.
        let arguments = if suffix.as_os_str().is_empty() {
            json!({"view":"overview"})
        } else {
            json!({"view":request.view,"path":suffix})
        };
        return Some(Suggestion {
            hint: "The path includes the working directory. Try its checkout-relative suffix.",
            arguments,
        });
    }
    let file = focus.and_then(|p| known_file(root, p, paths));
    let arguments = match (request.view, file) {
        (ProjectGraphView::Relationships, Some(path)) => {
            json!({"view":"relationships","path":path,"limit":10})
        }
        _ => json!({"view":"files","limit":10}),
    };
    Some(Suggestion {
        hint: "The filters matched no entries. Paths start inside the checkout. The query is a literal substring. Use the suggested call to inspect visible evidence.",
        arguments,
    })
}

fn known_file<'a>(root: &Path, focus: &str, paths: &'a [String]) -> Option<&'a str> {
    let suffix = root
        .file_name()
        .and_then(|name| Path::new(focus).strip_prefix(name).ok())
        .and_then(Path::to_str);
    [Some(focus), suffix]
        .into_iter()
        .flatten()
        .find_map(|candidate| {
            paths
                .binary_search_by(|p| p.as_str().cmp(candidate))
                .ok()
                .map(|i| paths[i].as_str())
        })
}

fn selected_source(
    root: &Path,
    scope: &PathScope,
    request: &ProjectGraphQuery,
    paths: &[String],
) -> (Option<String>, &'static str) {
    let Some(path) = request.path.as_ref().filter(|p| {
        request.view == ProjectGraphView::Relationships && project_graph::needs_source(p)
    }) else {
        return (None, "not requested");
    };
    if paths.binary_search(path).is_err() {
        return (None, "outside visible inventory");
    }
    match read_text(&root.join(path), scope, MAX_SOURCE_BYTES) {
        Ok(source) => (Some(source), "read"),
        Err(_) => (None, "unavailable (unreadable, non-UTF-8 or over 2 MiB)"),
    }
}

// Use only the already-authorised source and the import sites on this page.
// Multiple imported names can share a physical source line.
fn add_import_excerpts(entries: &mut [Value], source: &str) {
    let mut sites = BTreeMap::<u64, Vec<&mut Value>>::new();
    for entry in entries
        .iter_mut()
        .filter(|entry| entry["relation"] == "imports")
    {
        if let Some(line) = entry["evidence"]["line"].as_u64() {
            sites.entry(line).or_default().push(&mut entry["evidence"]);
        }
    }
    let mut lines = source.lines().enumerate();
    for (line, records) in sites {
        if let Some((_, text)) = lines.find(|(index, _)| *index as u64 + 1 == line) {
            let excerpt = clamp_search_line(text, 320);
            for evidence in records {
                evidence["source_line"] = json!(excerpt);
            }
        }
    }
}

fn render_page(
    page: ProjectGraphPage,
    scan: Value,
    suggested_call: Option<Suggestion>,
    source: Option<&str>,
    imports: Vec<import_preview::ImportLocation>,
) -> Result<String, ToolError> {
    let mut output = serde_json::to_value(&page).map_err(anyhow::Error::from)?;
    if !imports.is_empty() {
        output["import_locations"] = json!(imports);
    }
    if let (Some(source), Some(entries)) = (source, output["entries"].as_array_mut()) {
        add_import_excerpts(entries, source);
    }
    output["scan"] = scan;
    if let Some(suggestion) = suggested_call {
        output["hint"] = json!(suggestion.hint);
        output["suggested_call"] =
            json!({"name":super::ProjectGraph::NAME,"arguments":suggestion.arguments});
    }
    loop {
        let text = serde_json::to_string(&output).map_err(anyhow::Error::from)?;
        if text.len() <= MAX_PAGE_BYTES {
            return Ok(text);
        }
        // Keep primary page rows in preference to supplementary import locations.
        if output
            .as_object_mut()
            .unwrap()
            .remove("import_locations")
            .is_some()
        {
            continue;
        }
        let entries = output["entries"]
            .as_array_mut()
            .expect("serialized graph page entries");
        if entries.is_empty() {
            return Err(
                anyhow::anyhow!("project graph metadata exceeds the response byte budget").into(),
            );
        }
        entries.truncate(entries.len() / 2);
        let next = page.offset.saturating_add(entries.len().max(1));
        if entries.is_empty() {
            output["omitted_entry"] = json!("this entry exceeds the response byte limit");
        }
        output["next_offset"] = json!((next < page.total).then_some(next));
    }
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod tests;
