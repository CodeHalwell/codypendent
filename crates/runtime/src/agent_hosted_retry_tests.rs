use super::tests::test_runtime;
use super::*;
use codypendent_daemon::{db::open_database, ledger, projections};
use codypendent_protocol::ApprovalScope;

const SUPPLIED_TEST: &str = "import unittest\nfrom answer import answer\nclass Contract(unittest.TestCase):\n    def test_answer(self):\n        self.assertEqual(answer(), 2)\n";
const EXPLICIT_CHECK: &str = "Repair answer(). Preserve the supplied tests.\nRun the following test command after your final edit:\npython3 -B -m unittest discover -v";

#[derive(Clone, Copy)]
enum Trial {
    Failed { rerun: bool },
    Omitted,
    Replaced,
    ShellEdit,
}

struct WorktreeSnapshot {
    source: PathBuf,
    saved: Mutex<Vec<(u32, String)>>,
}

#[async_trait]
impl TurnCheckpointer for WorktreeSnapshot {
    async fn checkpoint_turn(&self, ordinal: u32) -> anyhow::Result<()> {
        let source = tokio::fs::read_to_string(&self.source).await?;
        self.saved.lock().unwrap().push((ordinal, source));
        Ok(())
    }
}

fn edit_answer(from: i32, to: i32) -> ModelStep {
    ModelStep::CallTool {
        tool: EditFile::NAME.into(),
        args: json!({"path":"answer.py","edits":[{
            "search":format!("return {from}"), "replace":format!("return {to}")
        }]}),
    }
}

fn edit_supplied_test(search: &str, replace: &str) -> ModelStep {
    ModelStep::CallTool {
        tool: EditFile::NAME.into(),
        args: json!({"path":"test_answer.py","edits":[{"search":search,"replace":replace}]}),
    }
}

fn run_unittest() -> ModelStep {
    ModelStep::CallTool {
        tool: Shell::NAME.into(),
        args: json!({"program":"python3","args":["-B","-m","unittest","discover","-v"]}),
    }
}

fn shell(script: &str) -> ModelStep {
    ModelStep::CallTool {
        tool: Shell::NAME.into(),
        args: json!({"program":"python3","args":["-B","-c",script]}),
    }
}

fn finish() -> ModelStep {
    ModelStep::Finish {
        summary: "done".into(),
    }
}

#[tokio::test]
async fn hosted_retry_repairs_the_primary_patch_and_has_one_terminal_event() {
    exercise_hosted_retry(Trial::Failed { rerun: true }).await;
}

#[tokio::test]
async fn hosted_retry_cannot_claim_repair_without_rerunning_the_failed_check() {
    exercise_hosted_retry(Trial::Failed { rerun: false }).await;
}

#[tokio::test]
async fn hosted_retry_runs_the_omitted_required_suite() {
    exercise_hosted_retry(Trial::Omitted).await;
}

#[tokio::test]
async fn hosted_retry_restores_replaced_supplied_tests_despite_a_green_suite() {
    exercise_hosted_retry(Trial::Replaced).await;
}

#[tokio::test]
async fn hosted_retry_invalidates_shell_writes_but_keeps_passes_after_reads() {
    exercise_hosted_retry(Trial::ShellEdit).await;
}

async fn exercise_hosted_retry(trial: Trial) {
    let (mut runtime, mut events, session) = test_runtime();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("worktree");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let source = root.join("answer.py");
    std::fs::write(&source, "def answer():\n    return 0\n").unwrap();
    let test_file = root.join("test_answer.py");
    std::fs::write(&test_file, SUPPLIED_TEST).unwrap();
    let policy = temp.path().join("policy.toml");
    std::fs::write(&policy, "[shell]\nallowed_programs = [\"python3\"]\n").unwrap();
    runtime.policy = PolicyEngine::load(None, Some(&policy)).unwrap();

    let pool = open_database(&temp.path().join("state.db")).await.unwrap();
    let run_id = RunId::new();
    let objective = match trial {
        Trial::Failed { .. } => "Repair answer() and run its unittest suite.",
        Trial::Omitted | Trial::Replaced | Trial::ShellEdit => EXPLICIT_CHECK,
    };
    ledger::create_session(&pool, session, "hosted retry test")
        .await
        .unwrap();
    projections::insert_run(
        &pool,
        run_id,
        session,
        objective,
        AgentMode::Build,
        "hosted-auto",
        "{}",
    )
    .await
    .unwrap();
    let approvals = runtime.approvals.clone();
    runtime.journal.request_approval = Box::new(move |request| {
        let pool = pool.clone();
        let approvals = approvals.clone();
        Box::pin(async move {
            let id = approvals
                .request(
                    &pool,
                    request.session_id,
                    request.run_id,
                    request.repository.as_deref(),
                    request.action,
                    request.risk,
                    request.capabilities,
                    None,
                )
                .await?;
            approvals
                .resolve(
                    &pool,
                    id,
                    ApprovalDecision::Approve,
                    ApprovalScope::Once,
                    "test".into(),
                )
                .await?;
            Ok(id)
        })
    });

    let checkpoint = Arc::new(WorktreeSnapshot {
        source: source.clone(),
        saved: Mutex::new(Vec::new()),
    });
    let run = RunContext::new(session, run_id, objective, AgentMode::Build, &root, &root)
        .with_checkpointer(checkpoint.clone());
    let initial = ModelId("hosted-fast".into());
    let stronger = ModelId("hosted-strong".into());
    let supplied = "self.assertEqual(answer(), 2)";
    let replacement = "self.assertEqual(answer(), 1 + 1)";
    let (mut primary_steps, mut retry_steps, reason, checkpoint_value) = match trial {
        Trial::Failed { rerun } => {
            let mut retry = vec![edit_answer(1, 2)];
            if rerun {
                retry.push(run_unittest());
            }
            (
                vec![edit_answer(0, 1), run_unittest()],
                retry,
                "exited 1",
                1,
            )
        }
        Trial::ShellEdit => (
            vec![
                edit_answer(0, 2),
                run_unittest(),
                shell(
                    r"from pathlib import Path; Path('answer.py').write_text('def answer():\n    return 4\n')",
                ),
            ],
            vec![
                edit_answer(4, 2),
                run_unittest(),
                shell("print(open('answer.py').read())"),
            ],
            "passed on a different workspace tree",
            4,
        ),
        Trial::Omitted => (
            vec![edit_answer(0, 2)],
            vec![run_unittest()],
            "has no passing result after the last edit",
            2,
        ),
        Trial::Replaced => (
            vec![
                edit_answer(0, 2),
                edit_supplied_test(supplied, replacement),
                run_unittest(),
            ],
            vec![edit_supplied_test(replacement, supplied), run_unittest()],
            "was removed or replaced",
            2,
        ),
    };
    primary_steps.push(finish());
    retry_steps.push(finish());
    let primary_driver = ScriptedDriver::new(primary_steps).with_model(initial.clone());
    let retry_driver = ScriptedDriver::new(retry_steps).with_model(stronger.clone());
    let result = runtime
        .execute_hosted_run(
            &primary_driver,
            run,
            CancellationToken::never(),
            Some(&retry_driver),
        )
        .await
        .unwrap();

    let events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    let terminal: Vec<_> = events
        .iter()
        .filter(|event| matches!(event.body, EventBody::RunCompleted { .. }))
        .collect();
    assert_eq!(terminal.len(), 1);
    assert!(matches!(&terminal[0].actor, Actor::Agent { model, .. } if *model == stronger));
    assert_eq!(
        result.disposition,
        match &terminal[0].body {
            EventBody::RunCompleted { disposition, .. } => disposition.clone(),
            other => panic!("unexpected terminal event: {other:?}"),
        }
    );
    if !matches!(trial, Trial::Failed { rerun: false }) {
        assert_eq!(result.verification, VerificationStatus::Verified);
        assert!(matches!(
            result.disposition,
            RunDisposition::Completed { .. }
        ));
    } else {
        assert!(
            matches!(result.disposition, RunDisposition::Failed { error: Some(error), .. } if error.code == "run.verification-failed")
        );
    }
    let notes: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::NoteAppended { text, .. } if text.starts_with(HOSTED_AUTO_RETRY_NOTE) => {
                Some(text)
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains(reason), "{}", notes[0]);
    if matches!(trial, Trial::Replaced) {
        assert!(!notes[0].contains("required check"), "{}", notes[0]);
    }
    let receipts: Vec<_> = events
        .iter()
        .filter_map(|event| match (&event.body, &event.actor) {
            (EventBody::ToolCompleted { tool, outcome, .. }, Actor::Agent { model, .. })
                if tool == Shell::NAME =>
            {
                Some((model, matches!(outcome, ToolOutcome::Succeeded)))
            }
            _ => None,
        })
        .collect();
    let expected = match trial {
        Trial::Failed { rerun: false } => vec![(&initial, false)],
        Trial::Failed { rerun: true } => vec![(&initial, false), (&stronger, true)],
        Trial::Omitted => vec![(&stronger, true)],
        Trial::Replaced => vec![(&initial, true), (&stronger, true)],
        Trial::ShellEdit => vec![
            (&initial, true),
            (&initial, true),
            (&stronger, true),
            (&stronger, true),
        ],
    };
    assert_eq!(receipts, expected);
    assert_eq!(
        std::fs::read_to_string(source).unwrap(),
        "def answer():\n    return 2\n"
    );
    assert_eq!(
        *checkpoint.saved.lock().unwrap(),
        vec![(2, format!("def answer():\n    return {checkpoint_value}\n"))]
    );
    assert_eq!(std::fs::read_to_string(test_file).unwrap(), SUPPLIED_TEST);
}

#[tokio::test]
async fn ordinary_and_workflow_builds_bind_receipts_to_the_final_tree() {
    use VerificationStatus::*;
    let suite = |name: &str| ModelStep::CallTool {
        tool: Shell::NAME.into(),
        args: json!({"program":"python3","args":["-B","-m","unittest",name]}),
    };
    for (label, goal, mut steps, expected, workflow) in [
        (
            "missing",
            EXPLICIT_CHECK,
            vec![edit_answer(0, 2)],
            Unverified,
            false,
        ),
        (
            "changed after pass",
            EXPLICIT_CHECK,
            vec![
                edit_answer(0, 2),
                run_unittest(),
                shell("open('changed.py','w').write('x=1')"),
            ],
            Unverified,
            false,
        ),
        (
            "failed A then passed B",
            "Fix the answer",
            vec![edit_answer(0, 1), suite("test_answer"), suite("test_other")],
            Failed,
            false,
        ),
        (
            "failed then repaired A",
            EXPLICIT_CHECK,
            vec![
                edit_answer(0, 1),
                run_unittest(),
                edit_answer(1, 2),
                run_unittest(),
            ],
            Verified,
            false,
        ),
        (
            "weakened test",
            EXPLICIT_CHECK,
            vec![
                edit_answer(0, 1),
                edit_supplied_test(
                    "self.assertEqual(answer(), 2)",
                    "self.assertEqual(answer(), 1)",
                ),
                run_unittest(),
            ],
            Failed,
            false,
        ),
        (
            "workflow failed A then passed B",
            "Fix the answer",
            vec![edit_answer(0, 1), suite("test_answer"), suite("test_other")],
            Failed,
            true,
        ),
        (
            "workflow passed",
            EXPLICIT_CHECK,
            vec![edit_answer(0, 2), run_unittest()],
            Verified,
            true,
        ),
    ] {
        let (mut runtime, _events, session) = test_runtime();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("worktree");
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        std::fs::write(root.join("answer.py"), "def answer():\n    return 0\n").unwrap();
        std::fs::write(root.join("test_answer.py"), SUPPLIED_TEST).unwrap();
        std::fs::write(root.join("test_other.py"),"import unittest\nclass Other(unittest.TestCase):\n    def test_other(self): self.assertTrue(True)\n").unwrap();
        let policy = temp.path().join("policy.toml");
        std::fs::write(&policy, "[shell]\nallowed_programs = [\"python3\"]\n").unwrap();
        runtime.policy = PolicyEngine::load(None, Some(&policy)).unwrap();
        let run_id = RunId::new();
        super::hosted_critique_tests::enable_approvals(
            &mut runtime,
            &temp.path().join("state.db"),
            session,
            run_id,
        )
        .await;
        let mut run = RunContext::new(session, run_id, goal, AgentMode::Build, &root, &root);
        if workflow {
            run = run.with_workflow(WorkflowContext {
                workflow_run_id: "trial".into(),
                node_id: "implement".into(),
                agent_role: "implementer".into(),
            });
        }
        steps.push(finish());
        let result = runtime
            .execute_run(&ScriptedDriver::new(steps), run, CancellationToken::never())
            .await
            .unwrap();
        assert_eq!(
            result.verification, expected,
            "{label}: {:?}",
            result.disposition
        );
        assert_eq!(
            matches!(result.disposition, RunDisposition::Failed { .. }),
            expected == Failed,
            "{label}"
        );
    }
}
