use super::*;
use std::fs;

fn git_ok(root: &Path, args: &[&str]) {
    let result = git::command(root)
        .into_std()
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=qa@example.invalid",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(result.success(), "{args:?}");
}

fn journal(root: &Path) -> std::path::PathBuf {
    root.join(".git/checkpoints/last.json")
}

async fn run_review(
    root: &Path,
    patches: Vec<String>,
    choices: Vec<Resolution>,
    action: Action,
) -> Result<Review> {
    perform(root, patches, choices, action, None, &journal(root)).await
}

async fn setup() -> (tempfile::TempDir, Vec<String>) {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path();
    git_ok(root, &["init", "-q"]);
    fs::write(root.join("one"), "base\n").unwrap();
    fs::write(root.join("two"), "base\n").unwrap();
    fs::write(root.join("test_sample.py"), "import pathlib, unittest\nclass Case(unittest.TestCase):\n    def test_both(self):\n        self.assertEqual(pathlib.Path('one').read_text(), 'alpha\\n')\n        self.assertEqual(pathlib.Path('two').read_text(), 'beta\\n')\n").unwrap();
    git_ok(root, &["add", "one", "two", "test_sample.py"]);
    git_ok(root, &["commit", "-qm", "base"]);
    let mut patches = vec![];
    for (name, text) in [("one", "alpha\n"), ("two", "beta\n"), ("one", "gamma\n")] {
        fs::write(root.join(name), text).unwrap();
        patches.push(git::diff(root, name, false).await.unwrap());
        fs::write(root.join(name), "base\n").unwrap();
    }
    (checkout, patches)
}

#[tokio::test]
async fn conflicting_agents_only_edit_scratch_until_resolved() {
    let (checkout, patches) = setup().await;
    let root = checkout.path();
    let preview = run_review(root, patches.clone(), vec![], Action::Preview)
        .await
        .unwrap();
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].path, "one");
    for (side, value) in [
        (Side::Ours, "+alpha"),
        (Side::Theirs, "+gamma"),
        (
            Side::Manual {
                text: "manual\n".into(),
            },
            "+manual",
        ),
    ] {
        let choices = vec![Resolution {
            step: 2,
            path: "one".into(),
            side,
        }];
        let resolved = run_review(root, patches.clone(), choices, Action::Preview)
            .await
            .unwrap();
        assert!(resolved.conflicts.is_empty());
        assert!(resolved.patch.contains(value) && resolved.patch.contains("+beta"));
    }
    assert!(git::changes(root).await.unwrap().is_empty());
}

#[tokio::test]
async fn merge_validates_test_receipt_and_preserves_real_index() {
    let (checkout, mut patches) = setup().await;
    patches.pop();
    let root = checkout.path();
    let scratch = Scratch::new(root).await.unwrap();
    let reviewed = prepare(&scratch, &patches, &[], root, None).await.unwrap();
    assert!(apply(root, &scratch, &reviewed, true, &journal(root))
        .await
        .is_err());
    let tested = run_review(
        root,
        patches.clone(),
        vec![],
        Action::Test {
            expected: reviewed.version.clone(),
            suite: runner::Suite::Named(runner::Named::Python),
        },
    )
    .await
    .unwrap();
    let report = tested.report.unwrap();
    assert!(report.passed, "{}", report.output);
    assert!(apply(root, &scratch, &reviewed, false, &journal(root))
        .await
        .is_err());
    fs::write(root.join("local"), "preserve").unwrap();
    assert!(apply(root, &scratch, &reviewed, true, &journal(root))
        .await
        .is_err());
    fs::remove_file(root.join("local")).unwrap();
    assert_eq!(fs::read_to_string(root.join("one")).unwrap(), "base\n");
    let result = run_review(
        root,
        patches,
        vec![],
        Action::Apply {
            expected: reviewed.version,
            confirmed: true,
        },
    )
    .await
    .unwrap();
    assert!(result.applied);
    assert_eq!(fs::read_to_string(root.join("one")).unwrap(), "alpha\n");
    assert_eq!(fs::read_to_string(root.join("two")).unwrap(), "beta\n");
    assert!(git::diff(root, "one", true).await.unwrap().is_empty());
}

#[test]
fn review_ipc_accepts_only_named_actions_and_suites() {
    let mut request = serde_json::json!({
        "action": "preview", "confirmed": false, "sources": [
            { "id": AgentId::new(), "artifact": ArtifactId::new() },
            { "id": AgentId::new(), "artifact": ArtifactId::new() }
        ], "resolutions": [
            { "step": 1, "path": "one", "choice": "manual", "text": "example" }
        ]
    });
    let preview = serde_json::from_value::<Request>(request.clone()).unwrap();
    assert!(matches!(preview.action, Action::Preview));
    request["action"] = "test".into();
    request["expected"] = "revision".into();
    request["suite"] = "python".into();
    let test = serde_json::from_value::<Request>(request.clone()).unwrap();
    assert!(matches!(
        test.action,
        Action::Test {
            suite: runner::Suite::Named(runner::Named::Python),
            ..
        }
    ));
    request["suite"] = "arbitrary".into();
    assert!(serde_json::from_value::<Request>(request).is_err());
}

#[tokio::test]
async fn zero_tests_do_not_count_as_a_pass() {
    let empty = tempfile::tempdir().unwrap();
    let result = runner::run(empty.path(), runner::Suite::Named(runner::Named::Python))
        .await
        .unwrap();
    assert!(!result.passed);
    assert!(result.output.contains("No passing tests were detected."));
}

#[tokio::test]
#[ignore = "requires a local Go installation"]
async fn real_go_suite_rejects_all_skipped_and_accepts_mixed_results() {
    let work = tempfile::tempdir().unwrap();
    fs::write(
        work.path().join("go.mod"),
        "module example.org/review\n\ngo 1.20\n",
    )
    .unwrap();
    let skip = r#"package review
import "testing"
func TestSkipped(t *testing.T) { t.Skip("missing fixture") }
"#;
    for (extra, expected) in [("", false), ("func TestPass(t *testing.T) {}\n", true)] {
        fs::write(work.path().join("review_test.go"), format!("{skip}{extra}")).unwrap();
        let report = runner::run(work.path(), runner::Suite::Named(runner::Named::Go))
            .await
            .unwrap();
        assert!(
            report.output.contains("--- SKIP: TestSkipped"),
            "{}",
            report.output
        );
        assert_eq!(report.passed, expected, "{}", report.output);
    }
}

#[test]
fn go_test_module_cache_uses_original_home_and_first_gopath() {
    let original = tempfile::tempdir().unwrap();
    let home = original.path();
    let first = home.join("first workspace");
    let paths = std::env::join_paths([first.clone(), home.join("second")]).unwrap();
    let resolve = |gopath: &std::ffi::OsStr| {
        runner::go_module_cache(Some(home), |key| match key {
            "GOENV" => Some("off".into()),
            "GOPATH" => Some(gopath.into()),
            _ => None,
        })
    };
    assert_eq!(resolve("".as_ref()), Some(home.join("go/pkg/mod")));
    assert_eq!(resolve(&paths), Some(first.join("pkg/mod")));
}

#[test]
fn go_test_module_cache_respects_saved_settings_and_explicit_overrides() {
    let original = tempfile::tempdir().unwrap();
    let home = original.path();
    let config = home.join("go.env");
    let saved = home.join("saved");
    let custom = home.join("custom");
    let resolve = |override_key: &str| {
        runner::go_module_cache(Some(home), |key| match key {
            "GOENV" => Some(config.clone().into_os_string()),
            _ if key == override_key => Some(custom.clone().into_os_string()),
            _ => None,
        })
    };
    fs::write(&config, format!("GOPATH={}\n", saved.display())).unwrap();
    assert_eq!(resolve(""), Some(saved.join("pkg/mod")));
    assert_eq!(resolve("GOPATH"), Some(custom.join("pkg/mod")));
    fs::write(&config, format!("GOMODCACHE={}\n", saved.display())).unwrap();
    assert_eq!(resolve("GOPATH"), Some(saved));
    assert_eq!(resolve("GOMODCACHE"), Some(custom));
}

#[tokio::test]
async fn go_test_requires_a_named_pass_even_if_output_claims_success() {
    let package = br#"{"Action":"output","Package":"example","Output":"ok  example\n"}
{"Action":"pass","Package":"example"}
"#;
    let (text, passed) = runner::go_output(&package[..]).await.unwrap();
    assert_eq!(text, "ok  example\n");
    assert!(!passed);

    // The suffix of a single oversized line must not become a new event.
    let oversized = "x".repeat(65536) + "{\"Action\":\"pass\",\"Test\":\"TestFake\"}\n";
    let (_, passed) = runner::go_output(oversized.as_bytes()).await.unwrap();
    assert!(!passed);

    let skipped = br#"{"Action":"run","Package":"example","Test":"TestSkipped"}
{"Action":"output","Package":"example","Test":"TestSkipped","Output":"--- PASS: TestFake (0.00s)\n"}
{"Action":"output","Package":"example","Test":"TestSkipped","Output":"{\"Action\":\"pass\",\"Test\":\"TestFake\"}\n"}
{"Action":"skip","Package":"example","Test":"TestSkipped"}
{"Action":"pass","Package":"example"}
"#;
    let (text, passed) = runner::go_output(&skipped[..]).await.unwrap();
    assert_eq!(
        text,
        "--- PASS: TestFake (0.00s)\n{\"Action\":\"pass\",\"Test\":\"TestFake\"}\n"
    );
    assert!(!passed);
}

#[tokio::test]
async fn go_test_remembers_an_early_pass_after_the_output_tail_and_a_skip() {
    let mut events = String::from(
        r#"{"Action":"run","Package":"example","Test":"TestFirst"}
{"Action":"output","Package":"example","Test":"TestFirst","Output":"--- PASS: TestFirst (0.00s)\n"}
{"Action":"pass","Package":"example","Test":"TestFirst"}
{"Action":"run","Package":"example","Test":"TestLast"}
"#,
    );
    let noisy = serde_json::json!({
        "Action": "output", "Package": "example", "Test": "TestLast",
        "Output": "x".repeat(1023) + "\n",
    });
    events.push_str(&format!("{noisy}\n").repeat(40));
    events.push_str(
        r#"{"Action":"output","Package":"example","Test":"TestLast","Output":"--- SKIP: TestLast (0.00s)\n"}
{"Action":"skip","Package":"example","Test":"TestLast"}
"#,
    );
    let (text, passed) = runner::go_output(events.as_bytes()).await.unwrap();
    assert!(passed);
    assert!(text.len() <= 32 * 1024);
    assert!(!text.contains("TestFirst"));
    assert!(text.ends_with("\n--- SKIP: TestLast (0.00s)\n"));
}

#[tokio::test]
async fn offline_cargo_uses_the_existing_cache_with_an_isolated_home() {
    // cfg-if is already cached by the desktop build. A fresh Cargo home
    // cannot resolve it offline, even when a toolchain is on PATH.
    let work = tempfile::tempdir().unwrap();
    fs::write(
        work.path().join("Cargo.toml"),
        r#"[package]
name = "offline-test"
version = "0.1.0"
edition = "2021"
[lib]
path = "lib.rs"
[dependencies]
cfg-if = "1"
"#,
    )
    .unwrap();
    fs::write(
        work.path().join("lib.rs"),
        r#"#[test]
fn isolated() {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let cargo = std::path::PathBuf::from(std::env::var_os("CARGO_HOME").unwrap());
    assert_ne!(cargo, home.join(".cargo"));
}"#,
    )
    .unwrap();
    let report = runner::run(work.path(), runner::Suite::Named(runner::Named::Rust))
        .await
        .unwrap();
    assert!(report.passed, "{}", report.output);
}

#[tokio::test]
async fn unittest_requires_a_pass_beyond_skips_and_expected_failures() {
    let skipped = "    @unittest.skip('fixture')\n    def test_skip(self): pass\n";
    let expected = "    @unittest.expectedFailure\n    def test_expected(self): self.fail()\n";
    let passed = "    def test_pass(self): pass\n";
    for (cases, should_pass) in [
        (vec![skipped], false),
        (vec![expected], false),
        (vec![skipped, expected], false),
        (vec![skipped, passed], true),
        (vec![skipped, expected, passed], true),
    ] {
        let work = tempfile::tempdir().unwrap();
        fs::write(
            work.path().join("test_sample.py"),
            format!(
                "import unittest\nclass Case(unittest.TestCase):\n{}",
                cases.concat()
            ),
        )
        .unwrap();
        let report = runner::run(work.path(), runner::Suite::Named(runner::Named::Python))
            .await
            .unwrap();
        assert!(report.output.contains("OK ("), "{}", report.output);
        assert_eq!(report.passed, should_pass, "{}", report.output);
    }
}

#[tokio::test]
async fn node_modules_compare_uses_the_selected_tests_package_and_private_dependencies() {
    let (checkout, patches) = setup().await;
    let root = checkout.path();
    let package = root.join("packages/app");
    let modules = package.join("node_modules");
    fs::create_dir_all(modules.join("vitest")).unwrap();
    fs::create_dir_all(package.join("test")).unwrap();
    fs::write(package.join("package.json"), "{}").unwrap();
    fs::write(package.join(".gitignore"), "node_modules/\n").unwrap();
    fs::write(
        package.join("test/file.test.js"),
        "test('adds', () => {});\n",
    )
    .unwrap();
    fs::write(modules.join("marker"), "pristine").unwrap();
    fs::write(
        modules.join("vitest/vitest.mjs"),
        r#"import fs from 'node:fs';
if (!process.argv.includes('./test/file.test.js')) throw Error('wrong test path');
if (fs.readFileSync('node_modules/marker', 'utf8') !== 'pristine') throw Error('shared files');
fs.writeFileSync('node_modules/marker', 'changed');
if (fs.readFileSync('../../one', 'utf8').trim() !== 'alpha') {
    console.log('not ok 1 - baseline');
    process.exit(1);
}
console.log('ok 1 - adds');
"#,
    )
    .unwrap();
    git_ok(
        root,
        &[
            "add",
            "packages/app/package.json",
            "packages/app/test/file.test.js",
            "packages/app/.gitignore",
        ],
    );
    git_ok(root, &["commit", "-qm", "nested test"]);
    let patches = patches[..1].to_vec();
    let preview = run_review(root, patches.clone(), vec![], Action::Preview)
        .await
        .unwrap();
    let suite = serde_json::from_value(serde_json::json!({
        "test":{"kind":"test","path":"packages/app/test/file.test.js","name":"adds","runner":"vitest","coverage":false}
    })).unwrap();
    let run = run_review(
        root,
        patches,
        vec![],
        Action::Compare {
            expected: preview.version,
            suite,
        },
    )
    .await
    .unwrap();
    let baseline = run.baseline.unwrap();
    assert!(
        !baseline.passed && baseline.output.contains("not ok 1 - baseline"),
        "{}",
        baseline.output
    );
    let candidate = run.report.unwrap();
    assert!(candidate.passed, "{}", candidate.output);
    assert_eq!(
        fs::read_to_string(modules.join("marker")).unwrap(),
        "pristine"
    );
    assert_eq!(fs::read_to_string(root.join("one")).unwrap(), "base\n");
}

#[tokio::test]
async fn single_agent_runs_only_the_targeted_test_and_undo_protects_later_edits() {
    let (checkout, patches) = setup().await;
    let root = checkout.path();
    let file = root.join("test_sample.py");
    fs::write(&file, "import pathlib, unittest\nclass Case(unittest.TestCase):\n    def test_one(self):\n        self.assertEqual(pathlib.Path('one').read_text(), 'alpha\\n')\n    def test_other(self):\n        self.fail()\n").unwrap();
    git_ok(root, &["add", "test_sample.py"]);
    git_ok(root, &["commit", "-qm", "target"]);
    let patch = &patches[..1];
    let preview = run_review(root, patch.to_vec(), vec![], Action::Preview)
        .await
        .unwrap();
    let suite: runner::Suite = serde_json::from_value(serde_json::json!({
        "test":{"kind":"test","path":"test_sample.py","name":"Case.test_one","runner":"unittest","coverage":false}
    })).unwrap();
    let run = run_review(
        root,
        patch.to_vec(),
        vec![],
        Action::Test {
            expected: preview.version.clone(),
            suite,
        },
    )
    .await
    .unwrap();
    let report = run.report.unwrap();
    assert!(report.passed, "{}", report.output);
    assert!(report.output.contains("Ran 1 test"));
    run_review(
        root,
        patch.to_vec(),
        vec![],
        Action::Apply {
            expected: preview.version.clone(),
            confirmed: true,
        },
    )
    .await
    .unwrap();
    let journal = journal(root);
    assert!(!fs::read_to_string(&journal).unwrap().contains("alpha"));
    let key = checkpoint::review(root, &journal, None)
        .await
        .unwrap()
        .version;
    let undo = Some((key.as_str(), true));
    assert!(checkpoint::review(root, &journal, Some(("stale", true)))
        .await
        .is_err());
    assert!(
        checkpoint::review(root, &journal, Some((&preview.version, false)))
            .await
            .is_err()
    );
    fs::write(root.join("one"), "alpha\nlater\n").unwrap();
    assert!(checkpoint::review(root, &journal, undo).await.is_err());
    assert_eq!(
        fs::read_to_string(root.join("one")).unwrap(),
        "alpha\nlater\n"
    );
    fs::write(root.join("one"), "alpha\n").unwrap();
    git_ok(root, &["add", "one"]);
    assert!(checkpoint::review(root, &journal, undo).await.is_err());
    git_ok(root, &["restore", "--staged", "one"]);
    fs::write(root.join("two"), "unrelated\n").unwrap();
    assert_eq!(
        checkpoint::review(root, &journal, None)
            .await
            .unwrap()
            .patch,
        preview.patch
    );
    assert!(
        checkpoint::review(root, &journal, undo)
            .await
            .unwrap()
            .applied
    );
    assert_eq!(fs::read_to_string(root.join("one")).unwrap(), "base\n");
    assert_eq!(fs::read_to_string(root.join("two")).unwrap(), "unrelated\n");
    assert!(journal.exists());
    assert!(checkpoint::review(root, &journal, None)
        .await
        .unwrap()
        .patch
        .is_empty());
    assert!(checkpoint::review(root, &journal, undo).await.is_err());
}

#[tokio::test]
async fn selected_hunks_and_files_are_rebuilt_for_the_test_and_invalidated_by_new_source() {
    let (checkout, patches) = setup().await;
    let root = checkout.path();
    let old = (0..40).map(|n| format!("line {n}\n")).collect::<String>();
    fs::write(root.join("one"), &old).unwrap();
    git_ok(root, &["add", "one"]);
    git_ok(root, &["commit", "-qm", "long"]);
    fs::write(
        root.join("one"),
        old.replace("line 0", "first\nadded")
            .replace("line 33", "last"),
    )
    .unwrap();
    let diffs = vec![
        git::diff(root, "one", false).await.unwrap(),
        patches[1].clone(),
    ];
    fs::write(root.join("one"), &old).unwrap();
    let preview = run_review(root, diffs.clone(), vec![], Action::Preview)
        .await
        .unwrap();
    let selection = serde_json::json!({"base":preview.version, "skip":{"0":[0],"1":[]}});
    let scratch = Scratch::new(root).await.unwrap();
    let chosen = prepare(
        &scratch,
        &diffs,
        &[],
        root,
        Some(serde_json::from_value(selection.clone()).unwrap()),
    )
    .await
    .unwrap();
    assert_ne!(chosen.version, preview.version);
    assert!(chosen.patch.contains("+last"));
    assert!(!chosen.patch.contains("+first") && !chosen.patch.contains("beta"));
    let exported = scratch.export().await.unwrap();
    assert_eq!(
        fs::read_to_string(exported.path().join("one")).unwrap(),
        old.replace("line 33", "last")
    );
    assert_eq!(
        fs::read_to_string(exported.path().join("two")).unwrap(),
        "base\n"
    );
    let other = Scratch::new(root).await.unwrap();
    assert!(prepare(
        &other,
        &diffs[..1],
        &[],
        root,
        Some(serde_json::from_value(selection).unwrap())
    )
    .await
    .is_err());
}

#[tokio::test]
async fn target_cannot_escape_or_run_an_arbitrary_task() {
    let dir = tempfile::tempdir().unwrap();
    for item in [
        serde_json::json!({"test":{"kind":"task","path":"","program":"node","args":[]}}),
        serde_json::json!({"suite":"python","path":"../"}),
    ] {
        let suite = serde_json::from_value(item).unwrap();
        assert!(runner::run(dir.path(), suite).await.is_err());
    }
}

async fn history_rows(root: &Path) -> Vec<serde_json::Value> {
    let result = run_review(root, vec![], vec![], Action::History)
        .await
        .unwrap();
    result
        .history
        .iter()
        .map(|row| serde_json::to_value(row).unwrap())
        .collect()
}

async fn apply_pair(root: &Path, patches: &[String]) -> String {
    let review = run_review(root, patches.to_vec(), vec![], Action::Preview)
        .await
        .unwrap();
    let result = run_review(
        root,
        patches.to_vec(),
        vec![],
        Action::Compare {
            expected: review.version.clone(),
            suite: runner::Suite::Named(runner::Named::Python),
        },
    )
    .await
    .unwrap();
    assert!(!result.baseline.unwrap().passed);
    assert!(result.report.unwrap().passed);
    let applied = run_review(
        root,
        patches.to_vec(),
        vec![],
        Action::Apply {
            expected: review.version,
            confirmed: true,
        },
    )
    .await
    .unwrap();
    assert!(applied.applied);
    history_rows(root).await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn checkpoint_history_rechecks_selected_files_without_reverting_later_edits() {
    let (checkout, patches) = setup().await;
    let root = checkout.path();
    let id = apply_pair(root, &patches[..2]).await;
    let file = journal(root);
    let initial = history_rows(root).await;
    assert_eq!(
        initial[0]["files"],
        serde_json::json!({"one":"ready","two":"ready"})
    );
    let one = vec![String::from("one")];
    let two = vec![String::from("two")];
    let chosen = Some((id.as_str(), one.as_slice()));
    let preview = checkpoint::select(root, &file, chosen, None).await.unwrap();
    assert!(preview.patch.contains("alpha") && !preview.patch.contains("beta"));
    let confirm = Some((preview.version.as_str(), true));
    assert!(checkpoint::select(root, &file, Some((&id, &two)), confirm)
        .await
        .is_err());
    git_ok(root, &["add", "one"]);
    assert!(checkpoint::select(root, &file, chosen, confirm)
        .await
        .is_err());
    git_ok(root, &["restore", "--staged", "one"]);
    fs::write(root.join("one"), "user edit\n").unwrap();
    assert!(checkpoint::select(root, &file, chosen, confirm)
        .await
        .is_err());
    fs::write(root.join("one"), "alpha\n").unwrap();
    fs::write(root.join("two"), "later edit\n").unwrap();
    let row = &history_rows(root).await[0];
    assert_eq!(row["files"]["two"], "edited");
    let undone = checkpoint::select(root, &file, chosen, confirm)
        .await
        .unwrap();
    assert!(undone.applied);
    assert_eq!(fs::read_to_string(root.join("one")).unwrap(), "base\n");
    assert_eq!(
        fs::read_to_string(root.join("two")).unwrap(),
        "later edit\n"
    );
    assert!(checkpoint::select(root, &file, chosen, confirm)
        .await
        .is_err());
    assert_eq!(history_rows(root).await[0]["files"]["one"], "undone");
    let saved = fs::read_to_string(file).unwrap();
    for private in ["alpha", "beta", "later edit", "Ran 1 test"] {
        assert!(!saved.contains(private));
    }
}

#[tokio::test]
async fn checkpoint_ids_reject_replays_across_identical_applications() {
    let (checkout, patches) = setup().await;
    let root = checkout.path();
    let first = apply_pair(root, &patches[..2]).await;
    let file = journal(root);
    let preview = checkpoint::review(root, &file, None).await.unwrap();
    let confirm = Some((preview.version.as_str(), true));
    checkpoint::review(root, &file, confirm).await.unwrap();
    let second = apply_pair(root, &patches[..2]).await;
    assert_ne!(first, second);
    let rows = history_rows(root).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["status"], "applied");
    assert_eq!(rows[1]["status"], "undone");
    assert!(checkpoint::review(root, &file, confirm).await.is_err());
    assert_eq!(fs::read_to_string(root.join("two")).unwrap(), "beta\n");
    git_ok(root, &["commit", "--allow-empty", "-qm", "different head"]);
    assert_eq!(history_rows(root).await[0]["files"]["one"], "head_changed");
    assert!(checkpoint::review(root, &file, None).await.is_err());
}

#[test]
fn selective_rollback_requires_an_explicit_checkpoint_and_paths() {
    let mut data = serde_json::json!({"action":"rollback","id":"token","sources":[],"expected":"version","confirmed":true,"paths":["file"]});
    let request = serde_json::from_value::<Request>(data.clone()).unwrap();
    assert!(matches!(request.action, Action::Rollback { .. }));
    data.as_object_mut().unwrap().remove("paths");
    assert!(serde_json::from_value::<Request>(data).is_err());
}
