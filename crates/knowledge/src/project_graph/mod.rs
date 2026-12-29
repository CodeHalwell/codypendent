//! Query source and structural evidence from a caller-authorised worktree inventory.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::codegraph::{language_for, project_facts};
mod manifests;
mod roles;
pub use roles::ProjectRole;
use roles::{roles, MANIFESTS};

impl ProjectRole {
    /// Apply the filename and directory conventions used by the project's file inventory.
    pub fn matches_path(self, path: &str) -> bool {
        roles(path).contains(&self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectGraphView {
    #[default]
    Overview,
    Files,
    Relationships,
    Discover,
    Symbols,
    References,
    Dependencies,
    Diagnostics,
    Search,
}

impl ProjectGraphView {
    pub fn uses_index(self) -> bool {
        !matches!(self, Self::Overview | Self::Files | Self::Relationships)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectGraphQuery {
    pub view: ProjectGraphView,
    pub path: Option<String>,
    pub role: Option<ProjectRole>,
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub scan_after: Option<String>,
    pub offset: usize,
    pub limit: usize,
}

impl Default for ProjectGraphQuery {
    fn default() -> Self {
        Self {
            view: ProjectGraphView::Overview,
            path: None,
            role: None,
            query: None,
            scan_after: None,
            at: None,
            offset: 0,
            limit: 20,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ProjectGraphPage {
    pub view: ProjectGraphView,
    pub path: String,
    pub inventory_files: usize,
    pub inventory_complete: bool,
    pub matching_files: usize,
    pub total: usize,
    pub offset: usize,
    pub next_offset: Option<usize>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub roles_by_path_convention: BTreeMap<ProjectRole, usize>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub grammar_files: BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub syntax: Option<&'static str>,
    pub entries: Vec<ProjectEntry>,
}

impl ProjectGraphPage {
    fn match_roles(&mut self, path: &str, required: Option<ProjectRole>) -> bool {
        if self.view != ProjectGraphView::Overview && required.is_none() {
            return true;
        }
        let tags = roles(path);
        if required.is_some_and(|role| !tags.contains(&role)) {
            return false;
        }
        if self.view == ProjectGraphView::Overview {
            for role in tags {
                *self.roles_by_path_convention.entry(role).or_default() += 1;
            }
            if let Some(language) = language_for(Path::new(path)) {
                *self.grammar_files.entry(language.as_str()).or_default() += 1;
            }
        }
        true
    }

    fn take_entries(&mut self, rows: impl ExactSizeIterator<Item = ProjectEntry>, limit: usize) {
        self.total = rows.len();
        let end = self.offset.saturating_add(limit);
        self.next_offset = (end < self.total).then_some(end);
        self.entries = rows.skip(self.offset).take(limit).collect();
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ProjectEntry {
    Path {
        path: String,
        kind: &'static str,
        files: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        example_file: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        roles: Vec<ProjectRole>,
    },
    Relation(ProjectRelation),
}

#[derive(Debug, Serialize)]
pub struct ProjectRelation {
    pub from: String,
    pub relation: String,
    pub to: String,
    pub target_kind: String,
    /// Navigable when an endpoint is an inventoried file or a same-file declaration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
    pub evidence: ProjectEvidence,
}

#[derive(Debug, Serialize)]
pub struct ProjectEvidence {
    pub kind: &'static str,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub key: Vec<String>,
}

impl ProjectRelation {
    fn structural(
        from: &str,
        relation: &str,
        to: &str,
        kind: &'static str,
        evidence: &'static str,
    ) -> Self {
        Self {
            from: from.into(),
            relation: relation.into(),
            to: to.into(),
            target_kind: kind.into(),
            target_path: Some(to.into()),
            evidence: ProjectEvidence {
                kind: evidence,
                path: to.into(),
                line: None,
                key: Vec::new(),
            },
        }
    }
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !path.contains('\0')
}

fn within(path: &str, focus: &str) -> bool {
    focus.is_empty()
        || path == focus
        || path
            .strip_prefix(focus)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn display_dir(path: &str) -> &str {
    if path.is_empty() {
        "."
    } else {
        path
    }
}

fn child(path: &str, dir: &str) -> (String, bool) {
    if path == dir {
        return (path.to_owned(), true);
    }
    let tail = if dir.is_empty() {
        path
    } else {
        &path[dir.len() + 1..]
    };
    match tail.split_once('/') {
        None => (path.to_owned(), true),
        Some((name, _)) => (
            path[..path.len() - tail.len() + name.len()].to_owned(),
            false,
        ),
    }
}

fn immediate_children<'a>(
    paths: impl Iterator<Item = &'a str>,
    dir: &str,
) -> BTreeMap<String, (Option<&'a str>, usize)> {
    let mut children = BTreeMap::new();
    for path in paths {
        let (child, file) = child(path, dir);
        children
            .entry(child)
            .or_insert(((!file).then_some(path), 0))
            .1 += 1;
    }
    children
}

fn path_entry(path: String, example_file: Option<&str>, files: usize) -> ProjectEntry {
    let file = example_file.is_none();
    let tags = if file { roles(&path) } else { Vec::new() };
    ProjectEntry::Path {
        path,
        kind: if file { "file" } else { "directory" },
        files,
        example_file: example_file.map(str::to_owned),
        roles: tags,
    }
}

fn text_matches(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}

fn nearest_manifests(path: &str, inventory: &BTreeSet<&str>) -> Vec<ProjectRelation> {
    let directories = std::iter::successors(Some(parent(path)), |&dir| {
        (!dir.is_empty()).then(|| parent(dir))
    });
    for dir in directories {
        let manifests: Vec<_> = MANIFESTS
            .iter()
            .map(|name| {
                if dir.is_empty() {
                    name.to_string()
                } else {
                    format!("{dir}/{name}")
                }
            })
            .filter(|candidate| inventory.contains(candidate.as_str()))
            .collect();
        if !manifests.is_empty() {
            return manifests
                .iter()
                .filter(|p| p.as_str() != path)
                .map(|p| {
                    ProjectRelation::structural(
                        path,
                        "nearest_manifest",
                        p,
                        "file",
                        "path_convention",
                    )
                })
                .collect();
        }
    }
    Vec::new()
}

fn file_relations(
    path: &str,
    paths: &BTreeSet<&str>,
    source: Option<&str>,
    page: &mut ProjectGraphPage,
) -> Result<Vec<ProjectRelation>, String> {
    let mut relations = vec![ProjectRelation::structural(
        display_dir(parent(path)),
        "contains",
        path,
        "file",
        "inventory",
    )];
    if page.inventory_complete {
        relations.extend(nearest_manifests(path, paths));
    }
    if manifests::supported(Path::new(path)) {
        page.syntax = Some(
            match source.map(|s| manifests::declarations(path, s, paths)) {
                Some(Some(declared)) => {
                    relations.extend(declared);
                    "manifest_parsed"
                }
                Some(None) => "manifest_parse_error",
                None => "source_unavailable",
            },
        );
        return Ok(relations);
    }
    match (language_for(Path::new(path)), source) {
        (None, _) => page.syntax = Some("unsupported_language"),
        (Some(_), None) => page.syntax = Some("source_unavailable"),
        (Some(language), Some(source)) => {
            let (edges, has_errors) = project_facts(
                path,
                source,
                language,
                page.inventory_complete.then_some(paths),
            )
            .map_err(|e| e.to_string())?;
            page.syntax = Some(if has_errors {
                "parsed_with_errors"
            } else {
                "parsed"
            });
            relations.extend(edges);
        }
    }
    Ok(relations)
}

/// Whether a focused relationships query can use a scoped read of this file.
pub fn needs_source(path: &str) -> bool {
    let path = Path::new(path);
    language_for(path).is_some() || manifests::supported(path)
}

fn selected_relations(
    page: &mut ProjectGraphPage,
    paths: &BTreeSet<&str>,
    focused: &BTreeSet<&str>,
    focus: &str,
    text: &str,
    source: Option<&str>,
) -> Result<Vec<ProjectEntry>, String> {
    let relations = if focused.contains(focus) {
        file_relations(focus, paths, source, page)?
    } else {
        immediate_children(focused.iter().copied(), focus)
            .into_iter()
            .map(|(name, (example, _))| {
                ProjectRelation::structural(
                    display_dir(focus),
                    "contains",
                    &name,
                    if example.is_some() {
                        "directory"
                    } else {
                        "file"
                    },
                    "inventory",
                )
            })
            .collect()
    };
    Ok(relations
        .into_iter()
        .filter(|r| {
            [&r.from, &r.relation, &r.to]
                .iter()
                .any(|s| text_matches(s, text))
                || r.target_path
                    .as_ref()
                    .is_some_and(|p| text_matches(p, text))
        })
        .map(ProjectEntry::Relation)
        .collect())
}

/// `paths` must contain only repo-relative files visible to the caller; `source`
/// carries the current bytes of the exact requested file. This layer performs no I/O.
pub fn query(
    paths: &[String],
    request: &ProjectGraphQuery,
    source: Option<&str>,
) -> Result<ProjectGraphPage, String> {
    query_with_coverage(paths, request, source, true)
}

/// A partial inventory cannot establish a unique import candidate or a nearest manifest.
pub fn query_with_coverage(
    paths: &[String],
    request: &ProjectGraphQuery,
    source: Option<&str>,
    inventory_complete: bool,
) -> Result<ProjectGraphPage, String> {
    let raw = request.path.as_deref().unwrap_or("");
    let focus = if raw == "." {
        ""
    } else {
        raw.strip_suffix('/').unwrap_or(raw)
    };
    if raw.starts_with('/') || (!focus.is_empty() && !valid_path(focus)) {
        return Err("path must be repository-relative without traversal".to_owned());
    }
    if !(1..=100).contains(&request.limit) {
        return Err("limit must be between 1 and 100".to_owned());
    }
    let inventory: BTreeSet<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|p| valid_path(p))
        .collect();
    let text = request.query.as_deref().unwrap_or("").to_lowercase();
    let mut page = ProjectGraphPage {
        view: request.view,
        path: display_dir(focus).to_owned(),
        inventory_files: inventory.len(),
        inventory_complete,
        matching_files: 0,
        total: 0,
        offset: request.offset,
        next_offset: None,
        roles_by_path_convention: BTreeMap::new(),
        grammar_files: BTreeMap::new(),
        syntax: None,
        entries: Vec::new(),
    };
    let mut focused = BTreeSet::new();
    for &path in inventory.iter().filter(|p| within(p, focus)) {
        if request.view != ProjectGraphView::Relationships && !text_matches(path, &text) {
            continue;
        }
        if page.match_roles(path, request.role) {
            focused.insert(path);
        }
    }
    page.matching_files = focused.len();
    match request.view {
        ProjectGraphView::Discover
        | ProjectGraphView::Symbols
        | ProjectGraphView::References
        | ProjectGraphView::Dependencies
        | ProjectGraphView::Diagnostics
        | ProjectGraphView::Search => return Err("Discovery needs a scoped source reader".into()),
        ProjectGraphView::Files => page.take_entries(
            focused
                .iter()
                .map(|path| path_entry((*path).to_owned(), None, 1)),
            request.limit,
        ),
        ProjectGraphView::Overview => page.take_entries(
            immediate_children(focused.iter().copied(), focus)
                .into_iter()
                .map(|(path, (example, n))| path_entry(path, example, n)),
            request.limit,
        ),
        ProjectGraphView::Relationships => {
            let rows = selected_relations(&mut page, &inventory, &focused, focus, &text, source)?;
            page.take_entries(rows.into_iter(), request.limit);
        }
    }
    Ok(page)
}

#[cfg(test)]
mod tests;
