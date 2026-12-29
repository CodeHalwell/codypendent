use std::collections::BTreeSet;

use super::*;
use crate::project_graph::{ProjectEvidence, ProjectRelation};

fn import_candidates(
    path: &str,
    language: Language,
    written: &str,
    site: Node<'_>,
    source: &str,
) -> Vec<String> {
    if language == Language::Rust {
        return import_resolution::rust_targets(path, written)
            .into_iter()
            .map(|(path, _)| path)
            .filter(|p| {
                !p.ends_with("/src/lib.rs")
                    && !p.ends_with("/src/main.rs")
                    && p != "src/lib.rs"
                    && p != "src/main.rs"
            })
            .collect();
    }
    let field = if language == Language::Python {
        "module_name"
    } else {
        "source"
    };
    let module = site
        .child_by_field_name(field)
        .and_then(|node| node.utf8_text(source.as_bytes()).ok())
        .map(|m| m.trim_matches(['\'', '"']))
        .filter(|m| !m.trim_matches('.').is_empty())
        .unwrap_or(written);
    import_resolution::module_paths(language, path, module)
}

fn import_file(
    edge: &BuiltEdge,
    tree: &tree_sitter::Tree,
    language: Language,
    target: &str,
    path: &str,
    source: &str,
    files: &BTreeSet<&str>,
) -> Option<String> {
    let site = tree
        .root_node()
        .named_descendant_for_byte_range(edge.site_start, edge.site_end)?;
    let matches: BTreeSet<_> = import_candidates(path, language, target, site, source)
        .into_iter()
        .filter(|candidate| files.contains(candidate.as_str()))
        .collect();
    (matches.len() == 1)
        .then(|| matches.into_iter().next())
        .flatten()
}

pub(crate) fn project_facts(
    path: &str,
    source: &str,
    language: Language,
    files: Option<&BTreeSet<&str>>,
) -> Result<(Vec<ProjectRelation>, bool), CodeGraphError> {
    let (rows, tree) = syntax(path, source, language, files)?;
    Ok((rows, tree.root_node().has_error()))
}

pub(super) fn syntax(
    path: &str,
    source: &str,
    language: Language,
    files: Option<&BTreeSet<&str>>,
) -> Result<(Vec<ProjectRelation>, tree_sitter::Tree), CodeGraphError> {
    let (graph, tree) = build_file_graph_with_tree(RepositoryId(Uuid::nil()), path, source)?;
    let newlines: Vec<_> = source.match_indices('\n').map(|(index, _)| index).collect();
    let mut rows = Vec::new();
    for edge in &graph.edges {
        if edge.relation == CodeRelation::Contains {
            continue;
        }
        let node = &graph.nodes[edge.to];
        let name = &node.key.qualified_name;
        let imported = edge.relation == CodeRelation::Imports;
        let target_path = if imported {
            files.and_then(|files| import_file(edge, &tree, language, name, path, source, files))
        } else {
            node.owned.then(|| path.to_owned())
        };
        let evidence = if imported && target_path.is_some() {
            "syntax_and_path_convention"
        } else {
            "syntax"
        };
        let target_kind = if node.owned {
            scalar(&node.key.kind)
        } else {
            "reference".to_owned()
        };
        let line = newlines.partition_point(|&index| index < edge.site_start) + 1;
        rows.push(ProjectRelation {
            from: graph.nodes[edge.from].key.qualified_name.clone(),
            relation: scalar(&edge.relation),
            to: name.clone(),
            target_kind,
            target_path,
            evidence: ProjectEvidence {
                kind: evidence,
                path: path.to_owned(),
                line: Some(line),
                key: Vec::new(),
            },
        });
    }
    rows.sort_by(|a, b| {
        (a.evidence.line, &a.relation, &a.from, &a.to).cmp(&(
            b.evidence.line,
            &b.relation,
            &b.from,
            &b.to,
        ))
    });
    Ok((rows, tree))
}
