//! Conservative cross-file calls backed by explicit source imports.

use std::collections::{HashMap, HashSet};

use sqlx::{QueryBuilder, Row, Sqlite, SqliteConnection};

use super::*;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Binding {
    local: String,
    module: String,
    symbol: Option<String>,
}

#[derive(Default)]
pub(in crate::codegraph) struct Resolution {
    pub calls: HashMap<(usize, usize), CodeNodeId>,
    pub imports: HashMap<String, CodeNodeId>,
    pub relations: Vec<ResolvedRelation>,
}

pub(in crate::codegraph) struct ResolvedRelation {
    pub from: String,
    pub to: CodeNodeId,
    pub relation: CodeRelation,
    pub site: (usize, usize),
}

mod bindings;
mod dependents;
mod paths;
mod persistence;
mod resolver;
mod syntax;

use bindings::*;
pub(super) use dependents::affected_importers_page;
pub(super) use paths::{module_paths, rust_targets};
pub(super) use persistence::{add_relations, prune_references, reconcile_file};
pub(super) use resolver::resolve;
use syntax::*;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Imports(HashMap<String, Binding>);

impl Imports {
    pub(super) fn parse(root: Node, source: &str, language: Language) -> Self {
        Self(
            explicit_bindings(root, source, language)
                .into_iter()
                .map(|b| (b.local.clone(), b))
                .collect(),
        )
    }

    pub(super) fn candidates(&self, path: &str, written: &str) -> Vec<(String, String)> {
        let Some(language) = language_for(Path::new(path)) else {
            return vec![];
        };
        let separator = language.separator();
        if !valid_name(written, separator) || written.len() > 256 {
            return vec![];
        }
        if language == Language::Rust
            && ["crate::", "self::", "super::"]
                .iter()
                .any(|p| written.starts_with(p))
        {
            return rust_targets(path, written);
        }
        let mut local = written;
        loop {
            if let Some(binding) = self.0.get(local) {
                let tail = &written[local.len()..];
                return binding.targets(path, language, tail);
            }
            let Some((head, _)) = local.rsplit_once(separator) else {
                return vec![];
            };
            local = head;
        }
    }
}
impl Binding {
    fn targets(&self, path: &str, language: Language, tail: &str) -> Vec<(String, String)> {
        if language == Language::Rust {
            return rust_targets(path, &format!("{}{tail}", self.module));
        }
        let name = match (&self.symbol, tail.is_empty()) {
            (Some(symbol), _) => format!("{symbol}{tail}"),
            (None, false) => tail.trim_start_matches(language.separator()).to_owned(),
            (None, true) => return vec![],
        };
        module_paths(language, path, &self.module)
            .into_iter()
            .map(|p| (p, name.clone()))
            .collect()
    }
}
