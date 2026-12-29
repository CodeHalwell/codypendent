use super::{links::Links, terms, Answer, Declaration, Hit, Index, ProjectRole};
use crate::SemanticEmbedder;
use std::collections::{BTreeMap, BTreeSet};

struct Query<'a> {
    text: &'a str,
    concepts: Vec<BTreeSet<String>>,
    words: BTreeSet<String>,
    related: BTreeSet<String>,
    weights: BTreeMap<String, f32>,
}

impl<'a> Query<'a> {
    fn new(index: &Index, text: &'a str) -> Self {
        let words = terms::query_terms(text);
        let related = terms::expand(&words);
        let mut counts = BTreeMap::new();
        let mut total = 0;
        for symbol in index.symbols() {
            total += 1;
            for term in symbol.name.union(&symbol.context) {
                if words.contains(term) || related.contains(term) {
                    *counts.entry(term.clone()).or_insert(0) += 1;
                }
            }
        }
        let weights = counts
            .into_iter()
            .map(|(word, n)| {
                (
                    word,
                    1.0 + ((total + 1) as f32 / (n + 1) as f32).ln().min(4.0),
                )
            })
            .collect();
        Self {
            text,
            concepts: terms::concepts(&words),
            words,
            related,
            weights,
        }
    }
    fn strength(&self, terms: &BTreeSet<String>, pool: &BTreeSet<String>) -> f32 {
        terms
            .intersection(pool)
            .map(|t| self.weights.get(t).copied().unwrap_or(1.0))
            .sum()
    }
    fn identifier_bonus(&self, item: &Declaration) -> f32 {
        let hits = self
            .concepts
            .iter()
            .filter(|g| !g.is_disjoint(&item.name))
            .count();
        let direct = self.words.intersection(&item.name).count();
        if direct == 0 {
            return 0.;
        }
        hits.saturating_sub(1) as f32 * 14. + direct.saturating_sub(1) as f32 * 5.
    }
    fn matches(&self, item: &Declaration) -> usize {
        self.concepts
            .iter()
            .filter(|group| {
                !group.is_disjoint(&item.name)
                    || !group.is_disjoint(&item.path)
                    || !group.is_disjoint(&item.context)
            })
            .count()
    }

    fn score(&self, item: &Declaration) -> (f32, Vec<String>) {
        let mut score = 0.;
        let mut reasons = Vec::new();
        let site = &item.site;
        let mut add = |value: f32, name: &str| {
            if value > 0. {
                score += value;
                reasons.push(name.to_string());
            }
        };
        if super::leaf(&site.name).eq_ignore_ascii_case(self.text)
            || site.name.eq_ignore_ascii_case(self.text)
        {
            add(1000., "exact symbol")
        }
        add(6. * self.strength(&self.words, &item.name), "identifier");
        add(self.identifier_bonus(item), "multiword identifier");
        add(2. * self.strength(&self.words, &item.path), "path");
        add(self.strength(&self.words, &item.context), "source terms");
        let related = 2.5 * self.strength(&self.related, &item.name)
            + self.strength(&self.related, &item.context) * 0.45;
        add(
            (related + self.strength(&self.related, &item.path)).min(16.),
            "related terms",
        );
        let matches = self.matches(item);
        if matches > 1 {
            add((matches - 1) as f32 * 19., "multiple concepts")
        }
        if super::links::test(site)
            && !self.words.contains("test")
            && !self.words.contains("tests")
            && score < 1000.
        {
            score *= 0.53
        }
        (score, reasons)
    }
}
type Candidate<'a> = (&'a Declaration, f32, Vec<String>, usize);

fn eligible(
    item: &Declaration,
    path: Option<&str>,
    keyword: &str,
    role: Option<ProjectRole>,
) -> bool {
    if role.is_some_and(|r| !r.matches_path(&item.site.path)) {
        return false;
    }
    path.is_none_or(|p| {
        p == item.site.path
            && (keyword == item.site.name || keyword == super::leaf(&item.site.name))
    })
}

fn fuse(ranked: &mut Vec<Candidate<'_>>, similarity: &[f32]) {
    let mut neighbours: Vec<_> = ranked
        .iter()
        .map(|(_, _, _, id)| (*id, similarity[*id]))
        .filter(|(_, s)| s.is_finite() && *s > 0.)
        .collect();
    neighbours.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let order: BTreeMap<_, _> = neighbours
        .iter()
        .take(128)
        .enumerate()
        .map(|(i, (id, _))| (*id, i))
        .collect();
    for (i, (_, score, reasons, id)) in ranked.iter_mut().enumerate() {
        let exact = reasons.iter().any(|s| s == "exact symbol");
        *score = if exact {
            1.
        } else if *score > 0. {
            1. / (16 + i) as f32
        } else {
            0.
        };
        if let Some(rank) = order.get(id) {
            *score += 1.1 / (16 + rank) as f32;
            reasons.push("local semantic match".into());
        }
    }
    ranked.retain(|(_, score, _, _)| *score > 0.);
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
}

impl Index {
    pub fn search(
        &self,
        text: &str,
        role: Option<ProjectRole>,
        offset: usize,
        limit: usize,
    ) -> Answer {
        self.hybrid(text, role, offset, limit, &[])
    }

    pub fn hybrid(
        &self,
        text: &str,
        role: Option<ProjectRole>,
        offset: usize,
        limit: usize,
        similarity: &[f32],
    ) -> Answer {
        if let Some((from, to)) = text.split_once("->") {
            return super::links::trace::trace(self, from, to, role, offset, limit);
        }
        let (path, keyword) = text
            .trim()
            .rsplit_once('#')
            .filter(|(path, name)| !path.is_empty() && !name.is_empty())
            .map_or((None, text.trim()), |(path, keyword)| (Some(path), keyword));
        let query = Query::new(self, keyword);
        let mut ranked = Vec::new();
        let semantic =
            path.is_none() && !similarity.is_empty() && similarity.len() == self.symbols().count();
        for (id, symbol) in self.symbols().enumerate() {
            if !eligible(symbol, path, keyword, role) {
                continue;
            }
            let (score, reasons) = query.score(symbol);
            if score > 0. || semantic {
                ranked.push((symbol, score, reasons, id))
            }
        }
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        if semantic {
            fuse(&mut ranked, similarity);
        }
        let total = ranked.len();
        let graph = Links::new(self);
        let mut entries = Vec::new();
        for (item, _, reasons, _) in ranked.into_iter().skip(offset).take(limit.min(100)) {
            let (links, more_links) = graph.around(&item.site);
            let terms = item
                .name
                .union(&item.context)
                .take(42)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            let neighbours = links
                .iter()
                .take(5)
                .map(|r| r.site.name.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let context = format!(
                "{} {} {} {} {}",
                item.site.path, item.site.name, item.summary, terms, neighbours
            );
            entries.push(Hit {
                site: item.site.clone(),
                reasons,
                links,
                more_links,
                context,
            });
        }
        let seen = offset.saturating_add(entries.len());
        Answer {
            entries,
            total,
            next_offset: (seen < total).then_some(seen),
            ranking: if semantic {
                "local semantic search, symbols and syntax links"
            } else {
                "symbols, terms and syntax links"
            },
            note: (total == 0 && path.is_some())
                .then(|| "No exact definition at this path in this scan".into()),
        }
    }
}
pub(super) fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(i, j)| i * j).sum::<f32>();
    let similarity = dot(a, b) / (dot(a, a) * dot(b, b)).sqrt();
    similarity.is_finite().then_some(similarity)
}
impl Answer {
    pub async fn rerank(&mut self, text: &str, model: &dyn SemanticEmbedder) -> Result<(), String> {
        if self.entries.is_empty() {
            return Ok(());
        }
        let documents: Vec<_> = self.entries.iter().map(|hit| hit.context.clone()).collect();
        let query = model
            .embed_query(text)
            .await
            .map_err(|_| "Local embedding model unavailable or warming up")?;
        let vectors = model
            .embed_batch(&documents)
            .await
            .map_err(|_| "Local embedding request failed")?;
        if vectors.len() != documents.len() {
            return Err("Incomplete embedding batch".into());
        }
        let mut scores = vectors
            .iter()
            .map(|v| cosine(&query, v).ok_or("Invalid embedding dimensions or values"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut semantic: Vec<_> = (0..scores.len()).collect();
        semantic.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
        for (rank, i) in semantic.into_iter().enumerate() {
            scores[i] = 1. / (8 + i) as f32 + 1.2 / (8 + rank) as f32;
        }
        let mut hits: Vec<_> = self.entries.drain(..).zip(scores).collect();
        hits.sort_by(|(a, x), (b, y)| exact(b).cmp(&exact(a)).then_with(|| y.total_cmp(x)));
        self.entries = hits.into_iter().map(|(h, _)| h).collect();
        self.ranking = "local semantic reranking with symbols and syntax links";
        Ok(())
    }
}
fn exact(hit: &Hit) -> bool {
    hit.reasons.iter().any(|s| s == "exact symbol")
}
