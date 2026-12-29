use super::Candidate;
use crate::model_skills::storage;
use agent_framework_router::{
    Billing, Candidate as Route, CandidateId, Policy, Router, Task, TaskKey,
};
use codypendent_protocol::RunId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

const FILE: &str = "selections.json";
const WINDOW: usize = 64;

pub(super) struct Pick<'a> {
    pub model: &'a Candidate,
    pub trial: Option<u64>,
}

#[derive(Default, Deserialize, Serialize)]
struct History {
    count: u64,
    retired: Option<RunId>,
    recent: BTreeMap<RunId, String>,
}

impl History {
    fn usage(&self, candidate: &Candidate) -> usize {
        self.recent
            .values()
            .filter(|key| **key == candidate.key)
            .count()
    }

    fn pick<'a>(&self, leader: &'a Candidate, pool: &'a [Candidate]) -> Pick<'a> {
        let next = self.count.saturating_add(1);
        let usage = self.usage(leader);
        if next % 6 == 3 && usage >= 2 {
            if let Some(model) = pool
                .iter()
                .filter(|m| m.feedback.points >= 0 && self.usage(m) < usage)
                .min_by_key(|m| (self.usage(m), std::cmp::Reverse(m.feedback.points)))
            {
                return Pick {
                    model,
                    trial: Some(next),
                };
            }
        }
        Pick {
            model: leader,
            trial: None,
        }
    }

    fn record(&mut self, run: RunId, key: &str) {
        self.count = self.count.saturating_add(1);
        self.recent.insert(run, key.into());
        if self.recent.len() > WINDOW {
            self.retired = self.recent.pop_first().map(|(id, _)| id);
        }
    }
}

fn pool_key(task: &str, tier: &str, pool: &[Candidate]) -> String {
    let mut keys: Vec<_> = pool.iter().map(|m| &m.key).collect();
    keys.sort_unstable();
    let identity = serde_json::json!(["subscription-selections-v1", task, tier, keys]);
    hex::encode(Sha256::digest(identity.to_string()))
}

fn rotate<'a>(
    data: &Path,
    key: &str,
    pool: &'a [Candidate],
    leader: &'a Candidate,
    run: Option<RunId>,
) -> io::Result<Pick<'a>> {
    let dir = storage::directory(data, key, run.is_some())?;
    if run.is_some() {
        rustix::fs::flock(&dir, rustix::fs::FlockOperation::LockExclusive)?;
    }
    let mut history: History = storage::read(&dir, FILE)?
        .map(|text| serde_json::from_str(&text))
        .transpose()?
        .unwrap_or_default();
    if let Some(id) = run {
        if let Some(used) = history.recent.get(&id) {
            let model = pool.iter().find(|m| m.key == *used).unwrap_or(leader);
            return Ok(Pick { model, trial: None });
        }
        if history.retired.is_some_and(|old| id <= old) {
            return Ok(Pick {
                model: leader,
                trial: None,
            });
        }
    }
    let selected = history.pick(leader, pool);
    if let Some(id) = run {
        history.record(id, &selected.model.key);
        storage::replace(&dir, FILE, &serde_json::to_string(&history)?)?;
    }
    Ok(selected)
}

pub(super) fn select<'a>(
    data: &Path,
    task: &Task,
    tier: &str,
    pool: &'a [Candidate],
    run: Option<RunId>,
) -> Option<Pick<'a>> {
    // The framework ranks the launchable profiles. Our usage window owns
    // rotation and run replay, so leave the framework's random draw disabled.
    let routes = pool
        .iter()
        .map(|c| Route::new(&c.route.provider, &c.route.model, Billing::Subscription))
        .collect();
    let router = Router::new(routes, Policy::subscription_only());
    let find = |id: &CandidateId| pool.iter().find(|m| m.route == *id);
    let selection = router
        .route(task, &|_: &TaskKey, id: &CandidateId| {
            find(id)?.feedback.score()
        })
        .ok()?;
    let leader = find(&selection.chosen)?;
    if pool
        .iter()
        .filter(|m| m.feedback.points >= 0)
        .take(2)
        .count()
        >= 2
    {
        match rotate(
            data,
            &pool_key(&task.key.task_class, tier, pool),
            pool,
            leader,
            run,
        ) {
            Ok(pick) => return Some(pick),
            Err(e) if run.is_none() && e.kind() == io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(%error, "could not access subscription selection history"),
        }
    }
    Some(Pick {
        model: leader,
        trial: None,
    })
}

#[cfg(test)]
mod tests;
