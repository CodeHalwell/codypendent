//! Query a bounded snapshot of source supplied by an authorised reader.
//! Cached parses are reusable only after reading identical bytes in the current scope.
use super::{import_resolution::Imports, language_for, project};
use crate::project_graph::{ProjectRelation, ProjectRole};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

mod extra;
mod intelligence;
pub use agent_framework_code as framework;
mod links;
mod refresh;
mod semantic;
mod storage;
pub use semantic::SemanticIndex;
pub use storage::DiskCache;

mod rank;
mod terms;
#[cfg(test)]
mod tests;

pub const MAX_FILE: usize = 512 * 1024;
#[derive(Default, Serialize)]
pub struct Coverage {
    pub candidates: usize,
    pub files: usize,
    pub symbols: usize,
    pub file_only: usize,
    pub snapshot: String,
    pub reused: usize,
    pub disk_reused: usize,
    pub vectors: usize,
    pub vector_reused: usize,
    pub index_note: Option<String>,
    pub buffers: usize,
    pub skipped_buffers: usize,
    pub buffer_paths: Vec<String>,
    pub skipped: usize,
    pub syntax_errors: usize,
    pub limited: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Site {
    pub path: String,
    pub line: usize,
    pub name: String,
    pub kind: String,
}
#[derive(Serialize, Clone)]
pub struct Relation {
    pub site: Site,
    pub relation: &'static str,
    pub evidence: &'static str,
    pub via: Option<String>,
}
#[derive(Serialize, Clone)]
pub struct Hit {
    pub site: Site,
    pub reasons: Vec<String>,
    pub links: Vec<Relation>,
    pub more_links: bool,
    #[serde(skip)]
    context: String,
}
#[derive(Serialize)]
pub struct Answer {
    pub entries: Vec<Hit>,
    pub total: usize,
    pub next_offset: Option<usize>,
    pub ranking: &'static str,
    pub note: Option<String>,
}
#[derive(Default, Clone)]
pub struct Index {
    cache: BTreeMap<String, ([u8; 32], Arc<File>)>,
    complete: bool,
    revision: Option<framework::Revision>,
    partial_evidence: bool,
}
#[derive(Serialize, Deserialize)]
struct Call {
    from: String,
    to: String,
    internal: bool,
    line: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct File {
    imports: Imports,
    declarations: Vec<Declaration>,
    calls: Vec<Call>,
    partial: bool,
    error_line: Option<usize>,
}
#[derive(Serialize, Deserialize)]
struct Declaration {
    site: Site,
    name: BTreeSet<String>,
    path: BTreeSet<String>,
    #[serde(skip)]
    context: BTreeSet<String>,
    #[serde(skip)]
    summary: String,
}

fn supported(path: &str) -> bool {
    let file = Path::new(path);
    if path.len() > 640 || path.chars().any(char::is_control) {
        return false;
    }
    language_for(file).is_some()
        || matches!(
            file.extension().and_then(|v| v.to_str()),
            Some(
                "go" | "java"
                    | "rb"
                    | "cs"
                    | "kt"
                    | "swift"
                    | "c"
                    | "cpp"
                    | "cc"
                    | "cxx"
                    | "hh"
                    | "hxx"
                    | "hpp"
                    | "h"
                    | "vue"
                    | "svelte"
                    | "php"
                    | "sql"
                    | "md"
            )
        )
}
fn leaf(name: &str) -> &str {
    name.rsplit(['.', ':', '/']).next().unwrap_or(name)
}
fn declaration(path: &str, name: &str, kind: &str, line: usize, context: &str) -> Declaration {
    Declaration {
        site: Site {
            path: path.into(),
            name: name.into(),
            kind: kind.into(),
            line,
        },
        name: terms::words(leaf(name)),
        path: terms::words(path),
        context: terms::words(context),
        summary: context.chars().take(240).collect(),
    }
}

fn comment_start(source: &str, start: usize) -> usize {
    let mut pos = start;
    for line in source[..start].rsplit_terminator('\n').take(4) {
        if !["//", "#", "*", "/*"]
            .iter()
            .any(|p| line.trim_start().starts_with(p))
        {
            break;
        }
        pos = pos.saturating_sub(line.len() + 1);
    }
    source.ceil_char_boundary(pos.max(start.saturating_sub(512)))
}

fn populate(items: &mut [Declaration], source: &str) -> Option<()> {
    let starts: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    for i in 0..items.len() {
        let start = *starts.get(items[i].site.line.checked_sub(1)?)?;
        let end = items
            .get(i + 1)
            .and_then(|item| starts.get(item.site.line.saturating_sub(1)))
            .copied()
            .unwrap_or(source.len());
        let span = if items[i].site.kind == "file" {
            4096
        } else {
            1200
        };
        let end = source.floor_char_boundary((start + span).min(end.max(start)));
        let context = &source[comment_start(source, start)..end];
        items[i].context = terms::words(context);
        items[i].summary = context.chars().take(240).collect();
    }
    Some(())
}

fn finish(path: &str, source: &str, mut items: Vec<Declaration>) -> Option<Vec<Declaration>> {
    items.sort_by_key(|item| item.site.line);
    if items.is_empty() {
        items.push(declaration(
            path,
            path.rsplit('/').next().unwrap_or(path),
            "file",
            1,
            "",
        ));
    }
    populate(&mut items, source)?;
    Some(items)
}

fn declarations(path: &str, source: &str, edges: &[ProjectRelation]) -> Option<Vec<Declaration>> {
    let items = edges
        .iter()
        .filter(|e| e.relation == "defines" && e.to.len() <= 256)
        .map(|edge| {
            declaration(
                path,
                &edge.to,
                &edge.target_kind,
                edge.evidence.line.unwrap_or(1),
                "",
            )
        })
        .collect();
    finish(path, source, items)
}
// Keep a source location for the first concrete syntax issue, without
// retaining the source or turning parser recovery into compiler diagnostics.
fn error_line(tree: &tree_sitter::Tree) -> Option<usize> {
    let mut node = tree.root_node();
    while node.has_error() {
        if node.is_error() || node.is_missing() {
            return Some(node.start_position().row + 1);
        }
        let mut cursor = node.walk();
        let child = node.children(&mut cursor).find(|child| child.has_error())?;
        node = child;
    }
    None
}

fn parse(path: &str, source: &str) -> Option<File> {
    if let Some(grammar) = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(extra::grammar)
    {
        return extra::parse(path, source, grammar);
    }
    let (edges, partial, imports, error_line) =
        if let Some(language) = language_for(Path::new(path)) {
            let (edges, tree) = project::syntax(path, source, language, None).ok()?;
            let partial = tree.root_node().has_error();
            let imports = if !partial {
                Imports::parse(tree.root_node(), source, language)
            } else {
                Imports::default()
            };
            (edges, partial, imports, error_line(&tree))
        } else {
            (vec![], false, Imports::default(), None)
        };
    let declarations = declarations(path, source, &edges)?;
    let calls = edges
        .into_iter()
        .filter(|e| e.relation == "calls")
        .map(|edge| Call {
            from: edge.from,
            to: edge.to,
            line: edge.evidence.line,
            internal: edge.target_path.is_some(),
        })
        .collect();
    Some(File {
        imports,
        declarations,
        calls,
        partial,
        error_line,
    })
}

impl Index {
    fn symbols(&self) -> impl Iterator<Item = &Declaration> {
        self.cache.values().flat_map(|(_, f)| f.declarations.iter())
    }
}
