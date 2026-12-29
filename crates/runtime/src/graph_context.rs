//! Discovery context comes only from the current approved tool result. In particular,
//! ranking itself never issues a filesystem request or contacts an embedding provider.
use crate::agent::RunContext;
use crate::tools::{FileExcerpt, FilePage, ProjectGraph, MAX_PAGE_BYTES};
use codypendent_knowledge::codegraph::discovery::{Hit, Index, Site};
use codypendent_knowledge::project_graph::ProjectRole;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Component, Path};

const MAX_HINT: usize = 1536;
const MAX_SOURCE: usize = 32 * 1024;

fn test(site: &Site) -> bool {
    site.kind == "test" || ProjectRole::Test.matches_path(&site.path)
}

fn location(site: &Site) -> Option<Value> {
    let path = Path::new(&site.path);
    if site.path.is_empty()
        || site.path.len() > 160
        || site.name.len() > 96
        || site.line == 0
        || site.name.chars().any(char::is_control)
        || site.path.chars().any(char::is_control)
        || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(json!({"path":site.path,"line":site.line,"symbol":site.name}))
}

fn add(items: &mut Vec<Value>, site: &Site, reason: &str, target: Option<&Site>) {
    if items.len() >= 3
        || items
            .iter()
            .any(|value| value["path"] == site.path && value["symbol"] == site.name)
    {
        return;
    }
    if let Some(mut value) = location(site) {
        value["evidence"] = json!(reason);
        if let Some(target) = target.filter(|s| location(s).is_some()) {
            value["target"] = json!(target.name);
        }
        items.push(value);
    }
}

/// Keep direct links ahead of transitive or purely lexical matches. Site line numbers
/// on incoming links point to calls, not necessarily the test declaration.
pub(crate) fn packet(hits: &[Hit], scope: &str) -> Option<Value> {
    let mut definitions = vec![];
    let mut callers = vec![];
    let mut tests = vec![];
    let links = hits
        .iter()
        .flat_map(|hit| hit.links.iter().map(move |link| (&hit.site, link)));
    for (target, link) in links.clone().filter(|(_, link)| link.via.is_none()) {
        match link.relation {
            "possible test" => add(&mut tests, &link.site, link.evidence, Some(target)),
            "called by" => add(&mut callers, &link.site, link.evidence, Some(target)),
            _ => {}
        }
    }
    for (target, link) in
        links.filter(|(_, link)| link.via.is_some() && link.relation == "possible test")
    {
        add(&mut tests, &link.site, link.evidence, Some(target));
    }
    for hit in hits.iter().filter(|hit| hit.site.kind != "file") {
        if test(&hit.site) {
            add(&mut tests, &hit.site, "ranked test match", None);
        } else {
            add(&mut definitions, &hit.site, "ranked definition", None);
        }
    }
    bounded_packet(scope, definitions, callers, tests)
}

pub(crate) fn discovery_packet(hits: &[Hit]) -> Option<Value> {
    let mut result = packet(
        hits,
        "Current graph page only. Check scan limits and snapshot.",
    )?;
    if let Some(test) = result["tests"].as_array().and_then(|rows| rows.first()) {
        let line = test["line"].as_u64()?;
        let range = [line.saturating_sub(4).max(1), line.saturating_add(6)];
        let args = json!({"path":test["path"], "range":range});
        if result.to_string().len() + args.to_string().len() + 32 <= MAX_HINT {
            result["suggested_test_read"] = args;
        }
    }
    Some(result)
}

fn bounded_packet(
    scope: &str,
    mut definitions: Vec<Value>,
    mut callers: Vec<Value>,
    mut tests: Vec<Value>,
) -> Option<Value> {
    while !definitions.is_empty() || !tests.is_empty() || !callers.is_empty() {
        let packet = json!({
            "scope":scope,
            "guidance":"Inspect these source lines first. Treat tests as candidates. Verify coverage and run status separately.",
            "definitions":definitions,"callers":callers,"tests":tests
        });
        if packet.to_string().len() <= MAX_HINT {
            return Some(packet);
        }
        if !callers.is_empty() {
            callers.pop();
        } else if definitions.len() > tests.len() {
            definitions.pop();
        } else {
            tests.pop();
        }
    }
    None
}

#[derive(Default)]
pub(crate) struct ReadSet(BTreeMap<String, String>);

impl ReadSet {
    fn add(&mut self, checkout: &Path, file: &Path, source: &str) {
        let Ok(path) = file.strip_prefix(checkout) else {
            return;
        };
        let Some(name) = path.to_str() else { return };
        if name.len() <= 160
            && path.components().all(|c| matches!(c, Component::Normal(_)))
            && codypendent_knowledge::language_for(path).is_some()
            && source.len() + self.0.values().map(String::len).sum::<usize>() <= MAX_SOURCE
        {
            self.0.insert(name.to_owned(), source.to_owned());
        }
    }

    pub(crate) fn page(&mut self, checkout: &Path, page: &FilePage) {
        if page.offset == 0
            && page.eof
            && !page.lossy
            && page.total_bytes == page.content.len() as u64
        {
            self.add(checkout, &page.path, &page.content);
        }
    }

    pub(crate) fn excerpt(&mut self, checkout: &Path, excerpt: &FileExcerpt) {
        if excerpt.truncated
            || excerpt.lossy
            || !excerpt.total_lines_exact
            || excerpt.start_line != 1
            || excerpt.end_line != excerpt.total_lines
            || excerpt.content.len() > MAX_SOURCE
        {
            return;
        }
        let mut source = String::new();
        for (i, line) in excerpt.content.lines().enumerate() {
            let Some((n, body)) = line.split_once('\t') else {
                return;
            };
            if n.trim().parse::<usize>() != Ok(i + 1) {
                return;
            }
            source.push_str(body);
            source.push('\n');
        }
        self.add(checkout, &excerpt.path, &source);
    }

    fn search(mut self, query: &str) -> Option<Value> {
        let mut index = Index::default();
        let names = self.0.keys().cloned().collect::<Vec<_>>();
        // The returned files are never assumed to be the complete checkout.
        let scan = index.refresh(&names, false, |name| self.0.remove(name));
        if scan.syntax_errors > 0 || scan.skipped > 0 {
            return None;
        }
        let matches = index.search(query, None, 0, 8);
        packet(&matches.entries,"Only complete source files in this read. For broader impact use graph.project discover.")
    }

    /// Preserve the literal body, byte counts and continuation offsets. Only the
    /// runtime-generated JSON header may change; the model and stored artifact agree.
    pub(crate) async fn annotate(self, run: &RunContext, text: &mut String, header_start: usize) {
        if self.0.is_empty() || !advertised(run) || text.len() + MAX_HINT + 32 > MAX_PAGE_BYTES {
            return;
        }
        let query = run.objective.chars().take(384).collect::<String>();
        let Ok(Some(suggestion)) = tokio::task::spawn_blocking(move || self.search(&query)).await
        else {
            return;
        };
        let Some((header, _)) = text
            .get(header_start..)
            .and_then(|body| body.split_once('\n'))
        else {
            return;
        };
        let Ok(Value::Object(mut metadata)) = serde_json::from_str(header) else {
            return;
        };
        metadata.insert("inspection".into(), suggestion);
        let replacement = Value::Object(metadata).to_string();
        if text.len() - header.len() + replacement.len() <= MAX_PAGE_BYTES {
            text.replace_range(header_start..header_start + header.len(), &replacement);
        }
    }
}

fn advertised(run: &RunContext) -> bool {
    cfg!(unix)
        && !run.objective.trim().is_empty()
        && run
            .tools_advertised
            .as_ref()
            .is_none_or(|tools| tools.iter().any(|name| name == ProjectGraph::NAME))
}

/// Retain exact, bounded coordinates when folding a discovery result. Never
/// interpret source text as metadata or move repository data into system guidance.
pub(crate) fn folded_locations(output: &str) -> Option<String> {
    if output.len() > MAX_PAGE_BYTES {
        return None;
    }
    let page: Value = serde_json::from_str(output).ok()?;
    if page["view"] != "discover" {
        return None;
    }
    let mut locations = serde_json::Map::new();
    for key in ["definitions", "tests", "callers"] {
        let Some(site) = page["inspection"][key].as_array().and_then(|a| a.first()) else {
            continue;
        };
        let path = site["path"].as_str()?;
        let line = site["line"].as_u64()?;
        let at = json!({"path":path,"line":line});
        if at.to_string().len() <= 120 {
            locations.insert(key.into(), at);
        }
    }
    (!locations.is_empty()).then(|| Value::Object(locations).to_string())
}

#[cfg(test)]
mod tests;
