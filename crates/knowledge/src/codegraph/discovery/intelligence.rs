//! Framework queries over the same scoped, content-addressed scan used by
//! graph.project. Nothing here can open a file or fetch a different snapshot.
use super::{leaf, links::Links, Index, Site};
use agent_framework_code::{
    check_revision, Answer, Capabilities, CodeError, CodeIntelligence, Dependency, DependencyQuery,
    Diagnostic, DiagnosticQuery, Reference, ReferenceKind, ReferenceQuery, Result, Revision,
    SemanticMatch, SemanticQuery, Severity, SourceLocation, Symbol, SymbolKind, SymbolQuery,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_ITEMS: usize = 100;

fn location(revision: &Revision, path: &str, line: usize) -> SourceLocation {
    // Discovery input is capped at 512 KiB per file.
    SourceLocation::lines(path, line as u32, line as u32, revision.clone())
}

fn kind(site: &Site) -> SymbolKind {
    match site.kind.as_str() {
        "function" | "method" | "test" => SymbolKind::Function,
        "class" | "type" | "trait_or_interface" => SymbolKind::Type,
        "module" | "namespace" | "package" => SymbolKind::Module,
        "constant" => SymbolKind::Constant,
        "global" => SymbolKind::Variable,
        "field" => SymbolKind::Field,
        other => SymbolKind::Other(other.into()),
    }
}

fn bounded<T>(
    revision: &Revision,
    limit: Option<usize>,
    partial: bool,
    rows: impl Iterator<Item = T>,
) -> Answer<T> {
    let limit = limit.unwrap_or(MAX_ITEMS).min(MAX_ITEMS);
    let mut items: Vec<_> = rows.take(limit + 1).collect();
    let complete = !partial && items.len() <= limit;
    items.truncate(limit);
    Answer {
        revision: revision.clone(),
        items,
        complete,
    }
}

impl Index {
    fn current(&self, at: Option<&Revision>) -> Result<&Revision> {
        let revision = self
            .revision
            .as_ref()
            .ok_or_else(|| CodeError::Host("No authorised source scan has completed".into()))?;
        check_revision(at, revision)?;
        Ok(revision)
    }

    fn named_sites(&self) -> impl Iterator<Item = (String, &Site)> {
        // The ordinal also distinguishes overloads and same-line definitions.
        // These keys are scoped to the returned revision, never parsed as paths.
        self.symbols().enumerate().filter_map(|(i, item)| {
            let site = &item.site;
            (site.kind != "file").then(|| (format!("{}#{}@{i}", site.path, site.name), site))
        })
    }
}

#[async_trait::async_trait]
impl CodeIntelligence for Index {
    fn capabilities(&self) -> Capabilities {
        Capabilities::all()
    }

    async fn revision(&self) -> Result<Revision> {
        self.current(None).cloned()
    }

    async fn symbols(&self, query: &SymbolQuery) -> Result<Answer<Symbol>> {
        let revision = self.current(query.at.as_ref())?;
        let needle = query.query.to_lowercase();
        let rows = self
            .named_sites()
            .filter(|(name, site)| {
                query
                    .path_prefix
                    .as_ref()
                    .is_none_or(|p| site.path.starts_with(p))
                    && query.kind.as_ref().is_none_or(|k| kind(site) == *k)
                    && name.to_lowercase().contains(&needle)
            })
            .map(|(qualified_name, site)| Symbol {
                name: leaf(&site.name).to_owned(),
                qualified_name,
                kind: kind(site),
                location: location(revision, &site.path, site.line),
                signature: None,
            });
        Ok(bounded(revision, query.limit, self.partial_evidence, rows))
    }

    async fn references(&self, query: &ReferenceQuery) -> Result<Answer<Reference>> {
        let revision = self.current(query.at.as_ref())?;
        let (_, site) = self
            .named_sites()
            .find(|(id, _)| *id == query.symbol)
            .ok_or_else(|| CodeError::NotFound(query.symbol.clone()))?;
        let graph = Links::new(self);
        let rows = graph
            .calls()
            .filter(|(_, _, target)| *target == (site.path.as_str(), site.name.as_str()))
            .map(|(caller, line, _)| Reference {
                symbol: query.symbol.clone(),
                kind: ReferenceKind::Call,
                location: location(revision, &caller.path, line),
            });
        // Syntax supplies calls only. An empty result cannot rule out other uses.
        Ok(bounded(revision, query.limit, true, rows))
    }

    async fn dependencies(&self, query: &DependencyQuery) -> Result<Answer<Dependency>> {
        let revision = self.current(query.at.as_ref())?;
        let mut pending = VecDeque::new();
        if let Some(root) = &query.root {
            if !self.cache.contains_key(root) {
                return Err(CodeError::NotFound(root.clone()));
            }
            pending.push_back((root.as_str(), 0));
        } else {
            pending.extend(self.cache.keys().map(|path| (path.as_str(), 0)));
        }
        // One representative call site per cross-file edge, always on the
        // calling side even during a reverse walk. No inferred package edges.
        let mut adjacent = BTreeMap::<&str, BTreeMap<&str, usize>>::new();
        for (caller, line, (target, _)) in Links::new(self).calls() {
            let from = caller.path.as_str();
            if from != target {
                let (node, next) = if query.reverse {
                    (target, from)
                } else {
                    (from, target)
                };
                adjacent
                    .entry(node)
                    .or_default()
                    .entry(next)
                    .or_insert(line);
            }
        }
        let mut seen = BTreeSet::new();
        let mut items = vec![];
        while let Some((node, depth)) = pending.pop_front() {
            if !seen.insert(node)
                || (query.root.is_some() && query.depth.is_some_and(|d| depth >= d))
            {
                continue;
            }
            for (&next, &line) in adjacent.get(node).into_iter().flatten() {
                let (from, to) = if query.reverse {
                    (next, node)
                } else {
                    (node, next)
                };
                items.push(Dependency {
                    from: from.into(),
                    to: to.into(),
                    location: Some(location(revision, from, line)),
                });
                if items.len() == MAX_ITEMS {
                    return Ok(Answer::partial(revision.clone(), items));
                }
                if query.root.is_some() {
                    pending.push_back((next, depth + 1));
                }
            }
        }
        Ok(Answer::partial(revision.clone(), items))
    }

    async fn diagnostics(&self, query: &DiagnosticQuery) -> Result<Answer<Diagnostic>> {
        let revision = self.current(query.at.as_ref())?;
        let rows = self
            .cache
            .iter()
            .filter(|(path, _)| {
                query
                    .path_prefix
                    .as_ref()
                    .is_none_or(|p| path.starts_with(p))
            })
            .filter_map(|(path, (_, file))| {
                Some(Diagnostic {
                    severity: Severity::Error,
                    message: "Syntax error or missing token".into(),
                    source: Some("tree-sitter".into()),
                    code: None,
                    location: location(revision, path, file.error_line?),
                })
            });
        // Only the first parse error per file. No compiler or LSP evidence here.
        Ok(bounded(revision, query.limit, true, rows))
    }

    async fn semantic_search(&self, query: &SemanticQuery) -> Result<Answer<SemanticMatch>> {
        let revision = self.current(query.at.as_ref())?;
        let page = self.search(&query.text, None, 0, query.limit.unwrap_or(MAX_ITEMS));
        let partial = self.partial_evidence || page.next_offset.is_some() || page.note.is_some();
        // Surface rank and declaration text only. The private context used by
        // discovery for concept matching can contain code and comments.
        let rows = page
            .entries
            .into_iter()
            .enumerate()
            .map(|(rank, hit)| SemanticMatch {
                location: location(revision, &hit.site.path, hit.site.line),
                snippet: hit.site.name,
                score: 1.0 / (1 + rank) as f32,
            });
        Ok(bounded(revision, query.limit, partial, rows))
    }
}
