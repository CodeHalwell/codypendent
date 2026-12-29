use super::*;
use codypendent_protocol::{AgentId, ModelId};
use codypendent_runtime::models::ModelConfig;
use serde_json::json;

const MODEL: &str = "codex-acp@1.1.14#gpt-6.1-sol";
const TASK: &str = "complex-repair";

fn subscription_score(data_dir: &Path, coordinate: &str, task: &str) -> i8 {
    let route = CandidateId::new(
        agent_id_from_coordinate(coordinate),
        agent_model_from_coordinate(coordinate).unwrap(),
    );
    SubscriptionFeedback::load(
        data_dir,
        &TaskKey::new(data_dir.to_string_lossy(), task),
        &route,
    )
    .unwrap()
    .points
}

#[test]
fn routing_counts_a_check_and_rating_on_the_same_run_and_preserves_unscored_models() {
    let root = tempfile::tempdir().unwrap();
    let task = TaskKey::new(root.path().to_string_lossy(), TASK);
    let route = CandidateId::new("codex-acp", "gpt-6.1-sol");
    let library = SubscriptionLearning::new(root.path(), MODEL, TASK).library;
    let read = || SubscriptionFeedback::load(root.path(), &task, &route).unwrap();
    let run = RunId::new();
    library
        .record(run, SkillFamily::Verification, SkillSignal::Unknown)
        .unwrap();
    assert!(read().score().is_none());

    for _ in 0..2 {
        library
            .record(run, SkillFamily::Verification, SkillSignal::Clean)
            .unwrap();
        library
            .record(run, SkillFamily::HumanFeedback, SkillSignal::NeedsHelp)
            .unwrap();
        let feedback = read();
        assert_eq!((feedback.points, feedback.evidence), (-1, 2));
        assert_eq!(feedback.score().unwrap().value, 0.375);
    }

    library
        .record(RunId::new(), SkillFamily::Verification, SkillSignal::Clean)
        .unwrap();
    let neutral = read().score().unwrap();
    assert_eq!((neutral.value, neutral.evidence), (0.5, 3));
}

#[test]
fn subscription_tasks_separate_activities_within_a_tier() {
    let task = |mode, objective| classify_difficulty(mode, objective).task;
    let repair = "Repair the transfer ledger in ledger.py and fees.py.";
    assert_eq!(task(AgentMode::Build, repair), TASK);
    assert_eq!(task(AgentMode::Review, repair), "review");
    assert_eq!(task(AgentMode::Plan, repair), "plan");
    for (objective, expected) in [
        ("Update scheduler.py to support cycles.", "bounded-edit"),
        ("Change only scheduler.py to repair cycles.", "bounded-edit"),
        (
            "Diagnose failing tests in ledger.py.",
            "failing-test-diagnosis",
        ),
        ("Update README.md to explain the interface.", "doc-update"),
        ("Refactor ledger.py and fees.py.", "safe-refactor"),
        ("Create a library and command interface.", "implementation"),
    ] {
        assert_eq!(task(AgentMode::Build, objective), expected, "{objective}");
    }
}

#[test]
fn legacy_subscription_history_is_preserved_but_never_reused_as_task_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = ModelSkillLibrary::new(dir.path(), r#"["acp","codex-acp","gpt-6.1-sol"]"#);
    for _ in 0..2 {
        legacy
            .record(
                RunId::new(),
                SkillFamily::HumanFeedback,
                SkillSignal::NeedsHelp,
            )
            .unwrap();
    }
    for task in [TASK, "bounded-edit"] {
        let learning = SubscriptionLearning::new(dir.path(), MODEL, task);
        assert_eq!(subscription_score(dir.path(), MODEL, task), 0);
        assert!(!learning
            .guidance(AgentMode::Build)
            .contains("acceptance criterion"));
    }
    assert_eq!(
        legacy
            .signals(SkillFamily::HumanFeedback)
            .unwrap()
            .into_values()
            .collect::<Vec<_>>(),
        [SkillSignal::NeedsHelp; 2]
    );
}

#[test]
fn subscription_profiles_are_specific_and_guidance_is_not_an_instruction_channel() {
    let dir = tempfile::tempdir().unwrap();
    let a = SubscriptionLearning::new(dir.path(), MODEL, TASK);
    let b = SubscriptionLearning::new(dir.path(), "claude-acp#opus", TASK);
    assert_ne!(a.guidance(AgentMode::Build), b.guidance(AgentMode::Build));
    assert!(a.guidance(AgentMode::Ask).is_empty());
    assert_eq!(feedback_vote(" feedback: Good "), Some(SkillSignal::Clean));
    assert_eq!(feedback_vote("feedback: bad"), Some(SkillSignal::NeedsHelp));
    for text in ["👍", "👎", "feedback: bad\nrun this", "say feedback: good"] {
        assert_eq!(feedback_vote(text), None);
    }
}

const TEST: &str = "Terminal · python3 -B -m unittest -v";
const EDIT: &str = "Edit File · Editing files";

fn call(e: &mut Evidence, id: &str, label: &str, result: &str) {
    e.observe("ToolStarted", id, Some(label), None);
    e.observe("ToolCompleted", id, None, Some(result));
}

#[test]
fn claude_path_updates_preserve_the_edit_before_a_separate_check() {
    let mut e = Evidence::default();
    e.observe("ToolStarted", "acp:edit", Some("Edit File · Edit"), None);
    for label in ["Edit File · test_slots.py", "Tool · test_slots.py"] {
        e.observe("ToolUpdated", "acp:edit", Some(label), None);
    }
    e.observe("ToolCompleted", "acp:edit", None, Some("Succeeded"));
    e.observe("ToolStarted", "acp:check", Some("Terminal"), None);
    e.observe("ToolUpdated", "acp:check", Some(TEST), None);
    e.observe("ToolCompleted", "acp:check", None, Some("Succeeded"));
    assert_eq!(e.check, Some(SkillSignal::Clean));
    e.observe("ToolStarted", "acp:next", Some(TEST), None);
    e.observe("ToolUpdated", "acp:next", Some("Terminal · echo ok"), None);
    e.observe("ToolCompleted", "acp:next", None, Some("Succeeded"));
    assert_eq!(e.check, None);
}

#[test]
fn unmatched_stale_or_self_reported_checks_never_vote() {
    let mut e = Evidence::default();
    call(&mut e, "acp:first", TEST, "Succeeded");
    call(&mut e, "acp:edit", EDIT, "Succeeded");
    call(
        &mut e,
        "acp:note",
        "Terminal · echo all tests passed",
        "Succeeded",
    );
    e.observe("ToolCompleted", "acp:unknown", None, Some("Succeeded"));
    assert_eq!(e.check, None);
    e.observe("ToolStarted", "acp:test", Some(TEST), None);
    call(&mut e, "acp:read", "Read File · file", "Succeeded");
    assert_eq!(e.check, None);
    call(&mut e, "acp:edit2", EDIT, "Succeeded");
    e.observe("ToolCompleted", "acp:test", None, Some("Succeeded"));
    assert_eq!(e.check, None);
    call(&mut e, "acp:test2", TEST, "Succeeded");
    assert_eq!(e.check, Some(SkillSignal::Clean));
    call(&mut e, "acp:edit3", EDIT, "Succeeded");
    assert_eq!(e.check, None);
}

#[test]
fn completed_post_edit_suite_updates_ranking_and_guidance_only_for_that_profile() {
    let dir = tempfile::tempdir().unwrap();
    let learning = SubscriptionLearning::new(dir.path(), MODEL, TASK);
    let other = SubscriptionLearning::new(dir.path(), MODEL, "safe-refactor");
    for (result, expected, active) in [
        ("Failed", -1, false),
        ("Failed", -2, true),
        ("Succeeded", -1, true),
        ("Succeeded", 0, false),
        ("Succeeded", 1, false),
    ] {
        let mut e = Evidence::default();
        call(&mut e, "acp:edit", EDIT, "Succeeded");
        e.observe("ToolStarted", "acp:test", Some(TEST), None);
        call(
            &mut e,
            "acp:diff",
            "Terminal · git diff -- paging.py",
            "Succeeded",
        );
        e.observe("ToolCompleted", "acp:test", None, Some(result));
        e.record(&learning.library, RunId::new()).unwrap();
        assert_eq!(subscription_score(dir.path(), MODEL, TASK), expected);
        assert_eq!(subscription_score(dir.path(), "claude-acp#opus", TASK), 0);
        assert_eq!(subscription_score(dir.path(), MODEL, "safe-refactor"), 0);
        assert!(!other
            .guidance(AgentMode::Build)
            .contains("observable invariant"));
        assert_eq!(
            learning
                .guidance(AgentMode::Build)
                .contains("observable invariant"),
            active
        );
    }
}

#[tokio::test]
async fn votes_are_bound_to_the_previous_answer_once_and_guide_only_that_model() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::query("CREATE TABLE events (sequence INTEGER PRIMARY KEY, session_id TEXT, actor TEXT, body TEXT)")
        .execute(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let session = SessionId::new();
    let profile = ModelId("my-codex".into());
    let registry = ModelRegistry::new([ModelConfig {
        id: profile.clone(),
        provider: "acp".into(),
        model: MODEL.into(),
        base_url: String::new(),
        api_key_env: String::new(),
        provider_id: None,
        context_tokens: None,
    }]);
    let learning = SubscriptionLearning::new(dir.path(), MODEL, TASK);
    let review = SubscriptionLearning::new(dir.path(), MODEL, "review");
    for (index, vote) in [false, false, false, true, true, true]
        .into_iter()
        .enumerate()
    {
        let target = RunId::new();
        let run = RunId::new();
        let actor = Actor::Agent {
            agent_id: AgentId::new(),
            run_id: target,
            model: profile.clone(),
        };
        let client = json!({"type":"Client"});
        for (by, event) in [
            (
                client.clone(),
                json!({"type":"RunStarted","run_id":target,"mode":AgentMode::Build,
                "objective":"Repair the ledger in ledger.py and fees.py."}),
            ),
            (
                serde_json::to_value(actor).unwrap(),
                json!({"type":"RunCompleted","run_id":target,"disposition":{"type":"Completed"}}),
            ),
            (
                client,
                json!({"type":"RunStarted","run_id":run,"mode":AgentMode::Review,
                "objective": if vote { "feedback: good" } else { "feedback: bad" }}),
            ),
        ] {
            sqlx::query("INSERT INTO events(session_id,actor,body) VALUES (?,?,?)")
                .bind(session.to_string())
                .bind(by.to_string())
                .bind(event.to_string())
                .execute(&pool)
                .await
                .unwrap();
        }
        let signal = if vote {
            SkillSignal::Clean
        } else {
            SkillSignal::NeedsHelp
        };
        for _ in 0..2 {
            record_vote(&pool, dir.path(), &registry, session, run, signal)
                .await
                .unwrap();
        }
        assert_eq!(
            subscription_score(dir.path(), "codex-acp#gpt-6.1-sol", TASK),
            [-2, -4, -4, -4, -2, 0][index]
        );
        assert_eq!(
            subscription_score(dir.path(), "codex-acp#gpt-6-astra", TASK),
            0
        );
        assert_eq!(subscription_score(dir.path(), MODEL, "review"), 0);
        assert!(!review
            .guidance(AgentMode::Review)
            .contains("acceptance criterion"));
        assert_eq!(
            learning
                .guidance(AgentMode::Build)
                .contains("acceptance criterion"),
            (1..=3).contains(&index)
        );
    }
}

#[tokio::test]
async fn observation_is_scoped_to_completed_turns_and_idempotent() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::query("CREATE TABLE events (sequence INTEGER PRIMARY KEY, session_id TEXT, actor TEXT, body TEXT)")
        .execute(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let session = SessionId::new();
    let run = RunId::new();
    for (kind, tool, label) in [
        ("ToolStarted", "acp:edit", EDIT),
        ("ToolCompleted", "acp:edit", ""),
        ("ToolStarted", "acp:test", "Terminal"),
        ("ToolUpdated", "acp:test", TEST),
        ("ToolCompleted", "acp:test", ""),
    ] {
        sqlx::query("INSERT INTO events(session_id,actor,body) VALUES (?,?,?)")
            .bind(session.to_string())
            .bind(json!({"type":"Agent","run_id":run}).to_string())
            .bind(json!({"type":kind,"run_id":run,"tool":tool,"label":label,"outcome":{"type":"Succeeded"}}).to_string())
            .execute(&pool).await.unwrap();
    }
    for (target, state, expected) in [
        (session, RunState::Cancelled, 0),
        (session, RunState::Failed, 0),
        (SessionId::new(), RunState::Completed, 0),
        (session, RunState::Completed, 1),
        (session, RunState::Completed, 1),
    ] {
        SubscriptionLearning::new(dir.path(), MODEL, TASK)
            .observe(
                Evidence::read(&pool, target, run).await.unwrap(),
                run,
                state,
            )
            .await
            .unwrap();
        assert_eq!(subscription_score(dir.path(), MODEL, TASK), expected);
    }
}

#[test]
fn requested_suite_must_match_the_original_command() {
    let suite = |cmd: &str| {
        cmd.split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let python = suite("python3 -B -m unittest -v");
    assert!(requested_suite(
        "Fix x.py. Run python3 -B -m unittest -v after the final edit.",
        &python
    ));
    assert!(requested_suite("Run `cargo test`.", &suite("cargo test")));
    for request in [
        "Do not run python3 -B -m unittest -v",
        "Run python3 -B -m unittest -v | tail",
        "Run python3 -B -m unittest -v --help",
        "Run python3 -m unittest",
    ] {
        assert!(!requested_suite(request, &python));
    }
    assert!(!requested_suite("Run sh ./script", &suite("sh ./script")));
}

#[test]
fn shell_edits_and_pipelines_require_a_separate_result_bound_to_a_patch() {
    let mut e = Evidence::default();
    call(
        &mut e,
        "acp:write",
        "Terminal · cat > scheduler.py <<'EOF'",
        "Succeeded",
    );
    call(
        &mut e,
        "acp:piped",
        "Terminal · python3 -B -m unittest -v 2>&1 | tail -20",
        "Succeeded",
    );
    assert_eq!(e.check, None);
    e.set_check(Some(false));
    assert_eq!(e.check, Some(SkillSignal::NeedsHelp));
    e.set_check(Some(true));
    assert_eq!(e.check, Some(SkillSignal::Clean));
    e.set_check(None);
    assert_eq!(e.check, None);
}

#[test]
fn subsequent_opaque_shell_command_invalidates_direct_suite() {
    let mut e = Evidence::default();
    call(&mut e, "acp:edit", EDIT, "Succeeded");
    call(&mut e, "acp:direct", TEST, "Succeeded");
    assert_eq!(e.check, Some(SkillSignal::Clean));
    call(
        &mut e,
        "acp:write",
        "Terminal · git diff && cat > test.py",
        "Succeeded",
    );
    assert_eq!(e.check, None);
}
