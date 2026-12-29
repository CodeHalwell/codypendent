use super::super::leaf;
use super::{key, Key, Links};
use crate::codegraph::discovery::{Answer, Hit, Index, ProjectRole, Relation, Site};
use std::collections::{BTreeMap, VecDeque};

const DEPTH: usize = 8;
type Previous<'a> = BTreeMap<Key<'a>, (&'a Site, &'static str)>;

fn endpoint<'a>(index: &'a Index, text: &str) -> Result<&'a Site, String> {
    let (path, name) = text
        .trim()
        .rsplit_once('#')
        .map_or((None, text.trim()), |(p, n)| (Some(p), n));
    let mut candidates = index.symbols().map(|s| &s.site).filter(|site| {
        path.is_none_or(|p| p == site.path) && (name == site.name || name == leaf(&site.name))
    });
    let first = candidates
        .next()
        .ok_or_else(|| format!("No exact definition for {name} in this scan"))?;
    if candidates.next().is_some() {
        return Err(format!(
            "Ambiguous definition for {name}. Use path#qualified_name"
        ));
    }
    Ok(first)
}

fn reconstruct<'a>(start: &Site, mut end: &'a Site, previous: &Previous<'a>) -> Vec<Relation> {
    let mut chain = vec![];
    while key(start) != key(end) {
        let Some(&(parent, evidence)) = previous.get(&key(end)) else {
            return vec![];
        };
        chain.push(Relation {
            site: end.clone(),
            relation: "calls",
            evidence,
            via: Some(parent.name.clone()),
        });
        end = parent;
    }
    chain.reverse();
    chain
}

impl<'a> Links<'a> {
    fn route(&self, start: &'a Site, end: &'a Site) -> Result<Vec<Relation>, String> {
        let mut queue = VecDeque::from([(start, 0)]);
        let mut previous = Previous::new();
        while let Some((site, depth)) = queue.pop_front() {
            if key(site) == key(end) {
                return Ok(reconstruct(start, end, &previous));
            }
            if depth >= DEPTH {
                continue;
            }
            for &(target, _, evidence) in self.outgoing.get(&key(site)).into_iter().flatten() {
                if key(target) == key(start) || previous.contains_key(&key(target)) {
                    continue;
                }
                previous.insert(key(target), (site, evidence));
                queue.push_back((target, depth + 1));
            }
        }
        Err(format!(
            "No resolved call path within {DEPTH} steps in this scan"
        ))
    }
}

fn find(index: &Index, from: &str, to: &str, role: Option<ProjectRole>) -> Result<Hit, String> {
    let start = endpoint(index, from)?;
    let end = endpoint(index, to)?;
    if role.is_some_and(|r| !r.matches_path(&start.path)) {
        return Err("The starting symbol does not match the requested role".into());
    }
    let links = Links::new(index).route(start, end)?;
    Ok(Hit {
        site: start.clone(),
        reasons: vec![format!("{} call steps inferred from syntax", links.len())],
        links,
        more_links: false,
        context: String::new(),
    })
}

pub(in super::super) fn trace(
    index: &Index,
    from: &str,
    to: &str,
    role: Option<ProjectRole>,
    offset: usize,
    limit: usize,
) -> Answer {
    let result = find(index, from, to, role);
    let total = usize::from(result.is_ok());
    let note = result.as_ref().err().cloned();
    Answer {
        total,
        entries: result.into_iter().skip(offset).take(limit).collect(),
        next_offset: None,
        ranking: "shortest resolved call path",
        note,
    }
}
