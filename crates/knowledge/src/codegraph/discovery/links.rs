pub(super) mod trace;
use super::{Call, Imports, Index, ProjectRole, Relation, Site};
use std::collections::{BTreeMap, BTreeSet};
type Key<'a> = (&'a str, &'a str);
type Link<'a> = (&'a Site, usize, &'static str);
#[derive(Default)]
pub(super) struct Links<'a> {
    incoming: BTreeMap<Key<'a>, Vec<Link<'a>>>,
    outgoing: BTreeMap<Key<'a>, Vec<Link<'a>>>,
}
fn key(site: &Site) -> Key<'_> {
    (&site.path, &site.name)
}
fn incoming_label(site: &Site, normal: &'static str) -> &'static str {
    if test(site) {
        "possible test"
    } else {
        normal
    }
}
pub(super) fn test(site: &Site) -> bool {
    site.kind == "test" || ProjectRole::Test.matches_path(&site.path)
}

#[derive(Default)]
struct Symbols<'a> {
    qualified: BTreeMap<Key<'a>, Option<&'a Site>>,
}
impl<'a> Symbols<'a> {
    fn index(index: &'a Index) -> Self {
        let mut by = Self::default();
        for symbol in index.symbols() {
            let site = &symbol.site;
            by.qualified
                .entry(key(site))
                .and_modify(|s| *s = None)
                .or_insert(Some(site));
        }
        by
    }
    fn target(
        &self,
        edge: &Call,
        path: &str,
        complete: bool,
        imports: &Imports,
    ) -> Option<(&'a Site, &'static str)> {
        if edge.internal {
            let site = self.qualified.get(&(path, edge.to.as_str()))?.as_ref()?;
            return Some((site, "same-file syntax"));
        }
        if !complete {
            return None;
        }
        let targets = imports.candidates(path, &edge.to);
        let mut matches = targets
            .iter()
            .filter_map(|(p, n)| {
                self.qualified
                    .get(&(p.as_str(), n.as_str()))
                    .copied()
                    .flatten()
            })
            .filter(|site| matches!(site.kind.as_str(), "function" | "method" | "test"));
        let first = matches.next()?;
        matches
            .next()
            .is_none()
            .then_some((first, "import or qualified path"))
    }
}
impl<'a> Links<'a> {
    pub(super) fn new(index: &'a Index) -> Self {
        let mut graph = Self::default();
        let symbols = Symbols::index(index);
        for (path, (_, file)) in &index.cache {
            if file.partial {
                continue;
            }
            for call in &file.calls {
                let Some(Some(caller)) =
                    symbols.qualified.get(&(path.as_str(), call.from.as_str()))
                else {
                    continue;
                };
                let Some((target, kind)) =
                    symbols.target(call, path, index.complete, &file.imports)
                else {
                    continue;
                };
                let line = call.line.unwrap_or(caller.line);
                graph
                    .incoming
                    .entry(key(target))
                    .or_default()
                    .push((caller, line, kind));
                graph
                    .outgoing
                    .entry(key(caller))
                    .or_default()
                    .push((target, target.line, kind));
            }
        }
        graph
    }

    /// Resolved call sites before the display layer deduplicates and trims them.
    pub(super) fn calls(&self) -> impl Iterator<Item = (&'a Site, usize, Key<'a>)> + '_ {
        self.incoming.iter().flat_map(|(&target, calls)| {
            calls
                .iter()
                .map(move |&(caller, line, _)| (caller, line, target))
        })
    }

    pub(super) fn around(&self, site: &Site) -> (Vec<Relation>, bool) {
        let mut seen = BTreeSet::new();
        let mut links = Vec::new();
        let mut count = 0;
        let mut add = |target: &Site, line, relation, evidence, via: Option<&str>| {
            if key(target) == key(site)
                || !seen.insert((target.path.clone(), target.name.clone(), relation))
            {
                return;
            }
            count += 1;
            if links.len() >= 32 {
                return;
            }
            links.push(Relation {
                site: Site {
                    line,
                    ..target.clone()
                },
                relation,
                evidence,
                via: via.map(str::to_owned),
            });
        };
        let incoming = self.incoming.get(&key(site)).into_iter().flatten();
        for &(from, line, proof) in incoming.clone() {
            add(from, line, incoming_label(from, "called by"), proof, None)
        }
        for &(to, line, proof) in self.outgoing.get(&key(site)).into_iter().flatten() {
            add(to, line, "calls", proof, None)
        }
        for &(via, _, _) in incoming.take(32) {
            for &(from, line, _) in self.incoming.get(&key(via)).into_iter().flatten().take(32) {
                add(
                    from,
                    line,
                    incoming_label(from, "upstream"),
                    "two syntax hops",
                    Some(&via.name),
                )
            }
        }
        links.sort_by_key(|link| match link.relation {
            "possible test" => 0,
            "called by" => 1,
            "calls" => 2,
            _ => 3,
        });
        links.truncate(8);
        let more = count > links.len();
        (links, more)
    }
}
