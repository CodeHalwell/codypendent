use super::tests::test_runtime;
use super::*;
use crate::hosted_critique::{HostedCritiqueInput, HostedCritiqueVerdict, CANDIDATE_TREE};
use crate::tools::ClosureSink;
use codypendent_daemon::{db::open_database, ledger, projections};
use codypendent_protocol::{ApprovalScope, ArtifactId, DataClassification};

const OBJECTIVE: &str = "Repair answer(). Preserve the supplied tests.\nRun the following test command after your final edit:\npython3 -m unittest discover -v";

#[derive(Clone, Copy)]
enum Scenario {
    Accept,
    AcceptMissingDraftTest,
    AcceptChangedTree,
    AcceptWithSteering,
    Revise,
    MissingDraftTest,
    FailingDraftTest,
    SkipFreshTest,
    ModifyAfterTest,
    Reject,
    Cancel,
}

struct Snapshot;

#[async_trait]
impl TurnCheckpointer for Snapshot {
    async fn checkpoint_turn(&self, _ordinal: u32) -> anyhow::Result<()> {
        Ok(())
    }
}

struct Critic {
    scenario: Scenario,
    input: Mutex<Vec<Value>>,
    handle: CancellationHandle,
    worktree: PathBuf,
    steering: mpsc::UnboundedSender<String>,
}

#[async_trait]
impl HostedPatchCritic for Critic {
    fn model_id(&self) -> ModelId {
        ModelId("hosted-critic".into())
    }

    async fn critique(&self, input: &HostedCritiqueInput) -> HostedCritiqueOutcome {
        self.input.lock().unwrap().push(json!(input));
        let verdict = match self.scenario {
            Scenario::Accept
            | Scenario::AcceptMissingDraftTest
            | Scenario::AcceptChangedTree
            | Scenario::AcceptWithSteering => {
                if matches!(self.scenario, Scenario::AcceptChangedTree) {
                    std::fs::write(
                        self.worktree.join("answer.py"),
                        "def answer():\n    return 2\n",
                    )
                    .unwrap();
                }
                if matches!(self.scenario, Scenario::AcceptWithSteering) {
                    self.steering
                        .send("Recheck the original contract before finishing.".into())
                        .unwrap();
                }
                HostedCritiqueVerdict::Accept {
                    reason: "Preserves the contract".into(),
                }
            }
            Scenario::Reject => HostedCritiqueVerdict::Reject {
                reason: "Unsafe candidate".into(),
            },
            Scenario::Cancel => {
                self.handle.cancel();
                std::future::pending().await
            }
            _ => HostedCritiqueVerdict::Revise {
                feedback: "Tighten the implementation".into(),
            },
        };
        HostedCritiqueOutcome {
            verdict: Ok(verdict),
            usage: Some(ModelUsage {
                prompt_tokens: Some(13),
                ..ModelUsage::default()
            }),
            reported_model: Some(ModelId("provider-critic".into())),
        }
    }
}

fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn commits(temp: &Path) -> (PathBuf, PathBuf) {
    let repo = temp.join("repository");
    std::fs::create_dir(&repo).unwrap();
    let tree = temp.join("worktree");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("answer.py"), "def answer():\n    return 0\n").unwrap();
    // A same-size revision can share the draft's bytecode timestamp.
    std::fs::write(
        repo.join("test_answer.py"),
        r#"import runpy
import unittest


class Contract(unittest.TestCase):
    def test_answer(self):
        answer = runpy.run_path("answer.py")["answer"]
        self.assertIn(answer(), (1, 2))
"#,
    )
    .unwrap();
    git(&repo, &["add", "--", "answer.py", "test_answer.py"]);
    git(
        &repo,
        &[
            "-c",
            "user.email=test@local",
            "-c",
            "user.name=Test",
            "commit",
            "-qm",
            "base",
        ],
    );
    git(
        &repo,
        &["worktree", "add", "-qd", tree.to_str().unwrap(), "HEAD"],
    );
    (repo.canonicalize().unwrap(), tree.canonicalize().unwrap())
}

fn edit(from: i32, to: i32) -> ModelStep {
    ModelStep::CallTool {
        tool: EditFile::NAME.into(),
        args: json!({"path":"answer.py","edits":[{"search":format!("return {from}"),"replace":format!("return {to}")}]}),
    }
}

fn test_step() -> ModelStep {
    ModelStep::CallTool {
        tool: Shell::NAME.into(),
        args: json!({"program":"python3","args":["-m","unittest","discover","-v"]}),
    }
}

fn finish() -> ModelStep {
    ModelStep::Finish {
        summary: "done".into(),
    }
}

fn steps(scenario: Scenario) -> Vec<ModelStep> {
    let mut steps = vec![edit(
        0,
        if matches!(scenario, Scenario::FailingDraftTest) {
            3
        } else {
            1
        },
    )];
    if !matches!(
        scenario,
        Scenario::MissingDraftTest | Scenario::AcceptMissingDraftTest
    ) {
        steps.push(test_step());
    }
    steps.push(finish());
    match scenario {
        Scenario::AcceptMissingDraftTest | Scenario::AcceptWithSteering => steps.push(test_step()),
        Scenario::Revise => steps.extend([edit(1, 2), test_step()]),
        Scenario::MissingDraftTest => steps.extend([edit(1, 2), test_step()]),
        Scenario::FailingDraftTest => steps.extend([edit(3, 2), test_step()]),
        Scenario::ModifyAfterTest => steps.extend([test_step(), ModelStep::CallTool {
            tool: Shell::NAME.into(),
            args: json!({"program":"python3","args":["-c","from pathlib import Path; Path('answer.py').write_text('def answer():\\n    return 2\\n')"]}),
        }]),
        _ => {}
    };
    steps.push(finish());
    steps
}

type Artifacts = Arc<Mutex<Vec<(ArtifactRef, Vec<u8>)>>>;

async fn run_critique(scenario: Scenario) -> (RunOutcome, Vec<SessionEvent>, Artifacts, Value) {
    let (mut runtime, mut receiver, session) = test_runtime();
    let temp = tempfile::tempdir().unwrap();
    let (repo, worktree) = commits(temp.path());
    let policy = temp.path().join("policy.toml");
    std::fs::write(
        &policy,
        "[shell]\nallowed_programs = [\"git\", \"python3\"]\n",
    )
    .unwrap();
    runtime.policy = PolicyEngine::load(None, Some(&policy)).unwrap();
    let run_id = RunId::new();
    enable_approvals(&mut runtime, &temp.path().join("state.db"), session, run_id).await;
    let artifacts: Artifacts = Arc::new(Mutex::new(Vec::new()));
    let output = artifacts.clone();
    runtime.sink = Box::new(ClosureSink(
        move |media_type: String, _: Provenance, bytes: Vec<u8>| {
            let output = output.clone();
            async move {
                let artifact = ArtifactRef {
                    id: ArtifactId::new(),
                    media_type,
                    byte_length: bytes.len() as u64,
                    sha256: digest_bytes(&bytes),
                    sensitivity: DataClassification::Internal,
                };
                output.lock().unwrap().push((artifact.clone(), bytes));
                Ok(artifact)
            }
        },
    ));

    let (steering, steering_receiver) = mpsc::unbounded_channel();
    let run = RunContext::new(
        session,
        run_id,
        OBJECTIVE,
        AgentMode::Build,
        &worktree,
        &worktree,
    )
    .with_checkpointer(Arc::new(Snapshot))
    .with_steering(steering_receiver);
    let (handle, cancel) = cancellation();
    let critic = Arc::new(Critic {
        scenario,
        input: Mutex::new(Vec::new()),
        handle,
        worktree: worktree.clone(),
        steering,
    });
    let observed_critic = critic.clone();
    let writer = ScriptedDriver::new(steps(scenario)).with_model(ModelId("hosted-writer".into()));
    let outcome = tokio::spawn(async move {
        runtime
            .execute_critique_run(&writer, run, cancel, critic.as_ref())
            .await
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join("answer.py")).unwrap(),
        "def answer():\n    return 0\n"
    );
    assert!(worktree.join("__pycache__").is_dir());
    let input = std::mem::take(&mut *observed_critic.input.lock().unwrap());
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["objective"], OBJECTIVE);
    let draft_return = if matches!(scenario, Scenario::FailingDraftTest) {
        "3"
    } else {
        "1"
    };
    assert!(input[0]["patch"]
        .as_str()
        .unwrap()
        .contains(&format!("+    return {draft_return}")));
    let evidence = input[0]["tests"].as_array().unwrap();
    if matches!(
        scenario,
        Scenario::MissingDraftTest | Scenario::AcceptMissingDraftTest
    ) {
        assert!(evidence.is_empty());
    } else {
        assert_eq!(evidence[0]["command"], "python3 -m unittest discover -v");
        assert_eq!(
            evidence[0]["exit_code"],
            i32::from(matches!(scenario, Scenario::FailingDraftTest))
        );
    }
    let events: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
    let terminal = events
        .iter()
        .filter(|event| matches!(event.body, EventBody::RunCompleted { .. }))
        .count();
    assert_eq!(terminal, 1);
    assert!(!events
        .iter()
        .any(|event| matches!(event.body, EventBody::PatchProposed { .. })));
    (
        outcome,
        events,
        artifacts,
        input.into_iter().next().unwrap(),
    )
}

pub(super) async fn enable_approvals(
    runtime: &mut FrameworkAgentRuntime,
    path: &Path,
    session: SessionId,
    run_id: RunId,
) {
    let pool = open_database(path).await.unwrap();
    ledger::create_session(&pool, session, "hosted critique test")
        .await
        .unwrap();
    projections::insert_run(
        &pool,
        run_id,
        session,
        OBJECTIVE,
        AgentMode::Build,
        "hosted-critique",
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
}

fn chronicle(artifacts: &Artifacts) -> Value {
    let artifacts = artifacts.lock().unwrap();
    artifacts
        .iter()
        .rev()
        .filter(|(artifact, _)| artifact.media_type == "application/json")
        .filter_map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).ok())
        .find(|value| value.get("actions").is_some() && value.get("costs").is_some())
        .unwrap()
}

#[tokio::test]
async fn hosted_critique_binds_final_patch_to_the_right_verification_phase() {
    for scenario in [
        Scenario::Accept,
        Scenario::Revise,
        Scenario::AcceptMissingDraftTest,
        Scenario::AcceptWithSteering,
    ] {
        let (outcome, events, artifacts, draft) = run_critique(scenario).await;
        assert!(
            matches!(outcome.disposition, RunDisposition::Completed { .. }),
            "{:?}",
            outcome.disposition
        );
        assert_eq!(outcome.verification, VerificationStatus::Verified);
        assert_eq!(outcome.usage.unwrap().prompt_tokens, Some(13));
        let chronicle = chronicle(&artifacts);
        let verified = &chronicle["changes"][0];
        assert_eq!(verified["hosted_critique_stage"], "verified");
        let receipts = chronicle["verification"].as_array().unwrap();
        let reused = matches!(scenario, Scenario::Accept);
        let expected_phase = if reused {
            "reviewed-draft"
        } else {
            "after-revision"
        };
        assert_eq!(verified["verification_phase"], expected_phase);
        let steered = matches!(scenario, Scenario::AcceptWithSteering);
        assert_eq!(
            events
                .iter()
                .any(|event| matches!(event.body, EventBody::SteeringApplied { .. })),
            steered
        );
        assert_eq!(
            receipts.len(),
            if matches!(scenario, Scenario::Revise) || steered {
                2
            } else {
                1
            }
        );
        assert_eq!(receipts.last().unwrap()[CANDIDATE_TREE], verified["tree"]);
        if reused {
            assert_eq!(verified["tests"], draft["tests"]);
        }
        assert_eq!(
            verified["tests"][0]["command"],
            "python3 -m unittest discover -v"
        );
        let artifacts = artifacts.lock().unwrap();
        let (artifact, patch) = artifacts
            .iter()
            .find(|(artifact, _)| json!(artifact.id) == verified["artifact"])
            .unwrap();
        assert_eq!(artifact.sha256, verified["patch_sha256"].as_str().unwrap());
        let revised = matches!(scenario, Scenario::Revise);
        assert_eq!(
            String::from_utf8_lossy(patch).contains("+    return 2"),
            revised
        );
        assert_eq!(verified["patch_sha256"] != draft["patch_sha256"], revised);
    }
}

#[tokio::test]
async fn hosted_critique_withholds_the_candidate_on_stale_tests_rejection_or_cancellation() {
    for scenario in [
        Scenario::SkipFreshTest,
        Scenario::ModifyAfterTest,
        Scenario::AcceptChangedTree,
        Scenario::Reject,
        Scenario::Cancel,
    ] {
        let (outcome, _, artifacts, _) = run_critique(scenario).await;
        assert!(
            !matches!(outcome.disposition, RunDisposition::Completed { .. }),
            "{:?}",
            outcome.disposition
        );
        assert_eq!(
            matches!(outcome.disposition, RunDisposition::Cancelled { .. }),
            matches!(scenario, Scenario::Cancel)
        );
        assert!(chronicle(&artifacts)["changes"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}

#[tokio::test]
async fn hosted_critique_can_revise_a_draft_without_clean_tests() {
    for scenario in [Scenario::FailingDraftTest, Scenario::MissingDraftTest] {
        let (outcome, _, artifacts, _) = run_critique(scenario).await;
        assert!(
            matches!(outcome.disposition, RunDisposition::Completed { .. }),
            "{:?}",
            outcome.disposition
        );
        assert_eq!(outcome.verification, VerificationStatus::Verified);
        assert_eq!(
            chronicle(&artifacts)["changes"][0]["tests"][0]["exit_code"],
            0
        );
    }
}
