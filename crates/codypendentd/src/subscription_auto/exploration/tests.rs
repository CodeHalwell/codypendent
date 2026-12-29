use super::*;
use crate::model_feedback::SubscriptionFeedback;
use codypendent_protocol::ModelId;

fn candidate(key: &str, score: i8) -> Candidate {
    Candidate {
        id: ModelId(key.into()),
        key: key.into(),
        route: CandidateId::new(key, "model"),
        feedback: SubscriptionFeedback {
            points: score,
            evidence: 1,
        },
    }
}

fn pick<'a>(data: &Path, pool: &'a [Candidate], run: Option<RunId>) -> Pick<'a> {
    select(
        data,
        &Task::new("workspace", "repair", "run"),
        "stronger",
        pool,
        run,
    )
    .unwrap()
}

#[test]
fn previews_and_replays_never_advance_exploration() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let pool = [candidate("first", 0), candidate("other", 0)];
    assert_eq!(pick(data, &pool, None).model.key, "first");
    assert!(!data.join("model-skills").exists());
    let a = RunId::new();
    let b = RunId::new();
    let c = RunId::new();
    for run in [a, a, b, b] {
        assert_eq!(pick(data, &pool, Some(run)).model.key, "first");
    }
    for run in [None, None, Some(c)] {
        let selected = pick(data, &pool, run);
        assert_eq!(selected.model.key, "other");
        assert_eq!(selected.trial, Some(3));
    }
    assert_eq!(pick(data, &pool, Some(c)).model.key, "other");
    assert_eq!(pick(data, &pool, None).model.key, "first");
}

#[test]
fn repeated_wins_rotate_less_used_nonnegative_models_only() {
    let root = tempfile::tempdir().unwrap();
    let pool = [
        candidate("negative", -1),
        candidate("leader", 4),
        candidate("a", 0),
        candidate("b", 0),
    ];
    for position in 1..=15 {
        let choice = pick(root.path(), &pool, Some(RunId::new()));
        let expected = match position {
            3 | 15 => ("a", Some(position)),
            9 => ("b", Some(position)),
            _ => ("leader", None),
        };
        assert_eq!((choice.model.key.as_str(), choice.trial), expected);
    }
}

#[test]
fn feedback_can_change_the_leader_before_a_trial() {
    let root = tempfile::tempdir().unwrap();
    let mut pool = [candidate("first", 0), candidate("other", 0)];
    for _ in 0..2 {
        assert_eq!(
            pick(root.path(), &pool, Some(RunId::new())).model.key,
            "first"
        );
    }
    pool[1].feedback.points = 2;
    let selection = pick(root.path(), &pool, Some(RunId::new()));
    assert_eq!(selection.model.key, "other");
    assert_eq!(selection.trial, None);
}

#[test]
fn pool_order_does_not_reset_history_but_tier_task_and_eligibility_do() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let mut pool = [candidate("winner", 2), candidate("a", 0), candidate("b", 0)];
    for _ in 0..2 {
        pick(data, &pool, Some(RunId::new()));
    }
    pool.reverse();
    assert_eq!(pick(data, &pool, None).trial, Some(3));
    assert_eq!(pick(data, &pool[1..], None).trial, None);
    assert_eq!(
        select(
            data,
            &Task::new("workspace", "lookup", "run"),
            "stronger",
            &pool,
            None
        )
        .unwrap()
        .trial,
        None
    );
    assert_eq!(
        select(
            data,
            &Task::new("workspace", "repair", "run"),
            "primary",
            &pool,
            None
        )
        .unwrap()
        .trial,
        None
    );
    pool[0].feedback.points = -2;
    assert_eq!(pick(data, &pool, None).model.key, "a");
}

#[test]
fn concurrent_selections_are_serialised_and_corrupt_history_does_not_override_feedback() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let pool = [candidate("first", 0), candidate("winner", 2)];
    let trials = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..6)
            .map(|_| scope.spawn(|| pick(data, &pool, Some(RunId::new())).trial))
            .collect();
        jobs.into_iter()
            .filter_map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(trials, [3]);
    let key = pool_key("repair", "stronger", &pool);
    let path = data.join("model-skills").join(key).join(FILE);
    std::fs::write(&path, "invalid").unwrap();
    assert_eq!(pick(data, &pool, Some(RunId::new())).model.key, "winner");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "invalid");
}

#[test]
fn persisted_feedback_changes_the_route_only_for_the_matching_task() {
    use crate::model_skills::{ModelSkillLibrary, SkillFamily, SkillSignal};

    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let routes = [
        CandidateId::new("claude-acp", "sonnet"),
        CandidateId::new("codex-acp", "gpt-6.1-sol"),
    ];
    let choose = |class: &str| {
        let task = Task::new(data.to_string_lossy(), class, "preview");
        let pool = routes.clone().map(|route| Candidate {
            id: ModelId(route.provider.clone()),
            key: route.provider.clone(),
            feedback: SubscriptionFeedback::load(data, &task.key, &route).unwrap(),
            route,
        });
        select(data, &task, "primary", &pool, None)
            .unwrap()
            .model
            .route
            .clone()
    };
    // This exact identity was written by existing versions of Codypendent.
    let library = ModelSkillLibrary::new(data, r#"["acp","codex-acp","gpt-6.1-sol","repair"]"#);
    let run = RunId::new();
    assert_eq!(choose("repair"), routes[0]);
    library
        .record(run, SkillFamily::Verification, SkillSignal::Clean)
        .unwrap();
    assert_eq!(choose("repair"), routes[1]);
    assert_eq!(choose("review"), routes[0]);
    library
        .record(run, SkillFamily::HumanFeedback, SkillSignal::NeedsHelp)
        .unwrap();
    assert_eq!(choose("repair"), routes[0]);
}
