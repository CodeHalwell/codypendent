//! A disposable projection. The ledger remains authoritative, including when
//! a paused run is re-driven behind a newer snapshot.
use super::*;
use codypendent_daemon::ledger;
use codypendent_protocol::SessionId;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::VecDeque;

const VERSION: u32 = 1;
const PAGE: u64 = 2048;

#[derive(Serialize, Deserialize)]
struct Run {
    id: RunId,
    summary: String,
    turns: Vec<TurnItem>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    verbatim: usize,
    through: u64,
    count: usize,
    original: String,
    context: Option<TurnItem>,
    runs: VecDeque<Run>,
}

impl Snapshot {
    fn empty(verbatim: usize) -> Self {
        Self {
            version: VERSION,
            verbatim,
            through: 0,
            count: 0,
            original: String::new(),
            context: None,
            runs: VecDeque::new(),
        }
    }

    /// Interleaved sessions can finish an older, paused run in the tail.
    /// Re-project from the ledger in this uncommon case. Never manufacture a
    /// second run from that run's late observation.
    fn extend(&mut self, tail: &[SessionEvent], current: RunId, through: u64) -> bool {
        let mut groups = std::collections::HashMap::<RunId, Vec<SessionEvent>>::new();
        let mut order = Vec::new();
        if let Some(text) = stored_context_manifest(tail, current) {
            self.context = Some(context_turn(text));
        }
        for event in tail {
            let Some(id) = event_run_id(&event.body) else {
                continue;
            };
            if id == current {
                continue;
            }
            if !groups.contains_key(&id) {
                if self.through > 0 && !matches!(event.body, EventBody::RunStarted { .. }) {
                    return false;
                }
                order.push(id);
            }
            groups.entry(id).or_default().push(event.clone());
        }
        for id in order {
            let events = groups.remove(&id).expect("one entry per ordered run");
            if run_order(&events).is_empty() {
                continue;
            }
            if self.count == 0 {
                if let Some(objective) = events.iter().find_map(|e| match &e.body {
                    EventBody::RunStarted { objective, .. } => Some(objective),
                    _ => None,
                }) {
                    self.original = objective
                        [..objective.floor_char_boundary(objective.len().min(1536))]
                        .into();
                }
            }
            self.count += 1;
            self.runs.push_back(Run {
                id,
                summary: compacted_turn(&events, id),
                turns: verbatim_turns(&events, id),
            });
            if let Some(idx) = self.runs.len().checked_sub(self.verbatim + 1) {
                self.runs[idx].turns = Vec::new();
            }
            if self.runs.len() > self.verbatim + COMPACTED_HISTORY_MAX_RUNS {
                self.runs.pop_front();
            }
        }
        self.through = through;
        true
    }

    fn turns(&self) -> Vec<TurnItem> {
        let older = self.count.saturating_sub(self.verbatim);
        let recent = self.runs.len().saturating_sub(self.verbatim);
        let mut turns = budget_history(
            older,
            &self.original,
            self.runs
                .iter()
                .take(recent)
                .rev()
                .map(|run| run.summary.clone()),
        );
        for run in self.runs.iter().skip(recent) {
            turns.extend(run.turns.iter().cloned());
        }
        if !turns.is_empty() {
            if let Some(context) = &self.context {
                turns.insert(0, context.clone());
            }
        }
        turns
    }
}

/// Coalesce visible deltas while paging. Retain neither reasoning nor other
/// events the projection does not consume. A cold replay therefore need not
/// materialize 100k raw rows just to seed a three-run conversation.
fn push_event(events: &mut Vec<SessionEvent>, event: SessionEvent) {
    match &event.body {
        EventBody::ModelStreamDelta {
            run_id,
            text,
            thought: false,
        } => {
            if let Some(SessionEvent {
                body:
                    EventBody::ModelStreamDelta {
                        run_id: last,
                        text: buf,
                        thought: false,
                    },
                ..
            }) = events.last_mut()
            {
                if run_id == last {
                    buf.push_str(text);
                    return;
                }
            }
        }
        EventBody::ModelStreamDelta { thought: true, .. } => return,
        EventBody::NoteAppended { text, .. } if text.starts_with(CONTEXT_NOTE_PREFIX) => {}
        body if event_run_id(body).is_none() => return,
        _ => {}
    }
    events.push(event);
}

pub(crate) async fn load_prior(
    pool: &SqlitePool,
    session: SessionId,
    current: RunId,
    verbatim: usize,
) -> anyhow::Result<Vec<TurnItem>> {
    Ok(project_prior(pool, session, current, verbatim).await?.0)
}

pub(crate) async fn project_prior(
    pool: &SqlitePool,
    session: SessionId,
    current: RunId,
    verbatim: usize,
) -> anyhow::Result<(Vec<TurnItem>, usize)> {
    let started = std::time::Instant::now();
    let through = match ledger::run_started_sequence(pool, session, current).await? {
        Some(sequence) => sequence.saturating_sub(1),
        None => ledger::next_sequence(pool, session)
            .await?
            .saturating_sub(1),
    };
    let cached=sqlx::query_as::<_,(i64,String)>("SELECT through_seq,snapshot FROM continuation_snapshots WHERE session_id=? AND through_seq<=?")
        .bind(session.to_string()).bind(through as i64).fetch_optional(pool).await;
    let mut snapshot = cached
        .unwrap_or_default()
        .and_then(|(seq, text)| {
            serde_json::from_str::<Snapshot>(&text).ok().filter(|s| {
                s.version == VERSION
                    && s.verbatim == verbatim
                    && s.through == seq as u64
                    && s.runs.len() == s.count.min(verbatim + COMPACTED_HISTORY_MAX_RUNS)
            })
        })
        .unwrap_or_else(|| Snapshot::empty(verbatim));
    let mut read = 0usize;
    loop {
        let mut cursor = snapshot.through;
        let mut tail = Vec::new();
        while cursor < through {
            let end = (cursor + PAGE).min(through);
            let page = ledger::load_events_between(pool, session, cursor, end).await?;
            read += page.len();
            for event in page {
                push_event(&mut tail, event);
            }
            cursor = end;
        }
        if snapshot.extend(&tail, current, through) {
            break;
        }
        snapshot = Snapshot::empty(verbatim);
    }
    if read > 0 {
        let text = serde_json::to_string(&snapshot)?;
        let result=sqlx::query("INSERT INTO continuation_snapshots(session_id,through_seq,snapshot) VALUES(?,?,?)
            ON CONFLICT(session_id) DO UPDATE SET through_seq=excluded.through_seq,snapshot=excluded.snapshot
            WHERE continuation_snapshots.through_seq<=excluded.through_seq")
            .bind(session.to_string()).bind(through as i64).bind(text).execute(pool).await;
        if let Err(error) = result {
            tracing::warn!(%error,"could not cache conversation history");
        }
    }
    tracing::debug!(%session, through,read,elapsed_ms=started.elapsed().as_millis(),"prepared continuation seed");
    Ok((snapshot.turns(), read))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_protocol::{Actor, AgentMode};
    fn event(sequence: u64, body: EventBody) -> SessionEvent {
        SessionEvent {
            sequence,
            occurred_at: chrono::Utc::now(),
            body,
            actor: Actor::System,
            causation_id: None,
            correlation_id: None,
        }
    }

    #[tokio::test]
    async fn continuation_cache_replays_only_the_gap_and_obeys_historical_cutoffs() {
        let temp = tempfile::tempdir().unwrap();
        let pool = codypendent_daemon::db::open_database(&temp.path().join("test.db"))
            .await
            .unwrap();
        let session = SessionId::new();
        ledger::create_session(&pool, session, "tail")
            .await
            .unwrap();
        let [a, b, c] = [RunId::new(), RunId::new(), RunId::new()];
        let start = |n, id, text: &str| {
            event(
                n,
                EventBody::RunStarted {
                    run_id: id,
                    objective: text.into(),
                    mode: AgentMode::Build,
                },
            )
        };
        let events = vec![
            start(1, a, "UI"),
            event(
                2,
                EventBody::ModelStreamDelta {
                    run_id: a,
                    text: "done".into(),
                    thought: false,
                },
            ),
            start(3, b, "Database. Preserve schema."),
            start(4, c, "Continue"),
        ];
        for value in &events {
            ledger::append_event(&pool, session, value).await.unwrap();
        }
        for (current, expected_read) in [(b, 2), (c, 1), (c, 0), (b, 2), (c, 0)] {
            let (prior, read) = project_prior(&pool, session, current, 3).await.unwrap();
            assert_eq!(read, expected_read);
            assert_eq!(prior, continuation_prior(events.clone(), current, 3));
        }
        sqlx::query("UPDATE continuation_snapshots SET snapshot='bad cache' WHERE session_id=?")
            .bind(session.to_string())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            project_prior(&pool, session, c, 3).await.unwrap(),
            (continuation_prior(events, c, 3), 3)
        );
    }

    #[test]
    fn hundred_thousand_deltas_match_full_replay_across_a_pivot() {
        let mut snapshot = Snapshot::empty(3);
        let mut events = Vec::new();
        let mut tail = Vec::new();
        let first = RunId::new();
        let current = RunId::new();
        events.push(event(
            1,
            EventBody::RunStarted {
                run_id: first,
                objective: "Fix UI".into(),
                mode: AgentMode::Build,
            },
        ));
        for n in 2..=100000 {
            events.push(event(
                n,
                EventBody::ModelStreamDelta {
                    run_id: first,
                    text: "x".into(),
                    thought: false,
                },
            ));
        }
        for value in &events {
            push_event(&mut tail, value.clone());
        }
        assert_eq!(tail.len(), 2);
        assert!(snapshot.extend(&tail, current, 100000));
        assert_eq!(
            snapshot.turns(),
            continuation_prior(events.clone(), current, 3)
        );
        for index in 1..=23 {
            let next = event(
                100000 + index,
                EventBody::RunStarted {
                    run_id: RunId::new(),
                    objective: format!("Database change {index}. Preserve the schema."),
                    mode: AgentMode::Build,
                },
            );
            assert!(snapshot.extend(std::slice::from_ref(&next), current, next.sequence));
            events.push(next);
        }
        let turns = snapshot.turns();
        assert!(
            matches!(turns.last(),Some(TurnItem::Objective(text)) if text.contains("Preserve the schema."))
        );
        assert_eq!(turns, continuation_prior(events, current, 3));
        assert_eq!(snapshot.runs.len(), 19);
    }
}
