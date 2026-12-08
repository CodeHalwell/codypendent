use super::walk::{read_text, Inventory};
use super::Suggestion;
use codypendent_daemon::policy::PathScope;
use codypendent_knowledge::project_graph::{
    self, ProjectEntry, ProjectGraphPage, ProjectGraphQuery, ProjectGraphView,
};
use serde::Serialize;
use std::path::Path;

const MAX_LOCATIONS: usize = 4;
const MAX_PREVIEW_BYTES: u64 = 64 * 1024;
const MAX_PREVIEW_ENTRIES: usize = 512;

#[derive(Serialize)]
pub(super) struct ImportLocation {
    at: String,
    import: String,
    implementation_file: String,
}

fn resolved_locations(page: &ProjectGraphPage) -> Vec<ImportLocation> {
    page.entries
        .iter()
        .filter_map(|entry| {
            let ProjectEntry::Relation(edge) = entry else {
                return None;
            };
            if edge.relation != "imports" {
                return None;
            }
            Some(ImportLocation {
                at: format!("{}:{}", edge.evidence.path, edge.evidence.line?),
                import: edge.to.clone(),
                implementation_file: edge.target_path.clone()?,
            })
        })
        .take(MAX_LOCATIONS)
        .collect()
}

/// An inventory lookup and its follow-up can be answered in a single round trip
/// for a small, unambiguously selected source. Resolve against a complete
/// checkout inventory, even when the original listing covered only one subtree.
/// An unaffordable preview leaves the normal paged relationships call available.
pub(super) fn for_page(
    page: &ProjectGraphPage,
    suggestion: Option<&Suggestion>,
    inventory: &Inventory<'_>,
    scoped_listing: bool,
    root: &Path,
    scope: &PathScope,
) -> Option<Vec<ImportLocation>> {
    if page.view == ProjectGraphView::Relationships {
        return Some(resolved_locations(page));
    }
    let candidate = suggestion.and_then(|s| s.arguments["path"].as_str())?;
    if page.total == 0 || codypendent_knowledge::language_for(Path::new(candidate)).is_none() {
        return None;
    }
    let full_inventory;
    let visible = if scoped_listing {
        full_inventory = Inventory::collect(root, scope, None, None, MAX_PREVIEW_ENTRIES);
        &full_inventory
    } else {
        inventory
    };
    if !visible.coverage.complete()
        || visible.paths.len() > MAX_PREVIEW_ENTRIES
        || visible
            .paths
            .binary_search_by(|p| p.as_str().cmp(candidate))
            .is_err()
    {
        return None;
    }
    let source = read_text(&root.join(candidate), scope, MAX_PREVIEW_BYTES).ok()?;
    let lookup = ProjectGraphQuery {
        view: ProjectGraphView::Relationships,
        path: Some(candidate.to_owned()),
        query: Some("imports".into()),
        limit: 100,
        ..Default::default()
    };
    Some(
        project_graph::query(&visible.paths, &lookup, Some(&source))
            .map_or_else(|_| Vec::new(), |facts| resolved_locations(&facts)),
    )
}
