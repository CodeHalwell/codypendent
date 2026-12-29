use super::tests::test_runtime;
use super::*;

#[tokio::test]
async fn subscription_verification_observes_sources_without_commands_or_approvals() {
    let (runtime, mut events, session) = test_runtime();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let run = RunContext::new(
        session,
        RunId::new(),
        "Run cargo test.",
        AgentMode::Build,
        &root,
        &root,
    );
    std::fs::create_dir(root.join(".codypendent")).unwrap();
    std::fs::write(root.join(".codypendent/test-command"), "cargo test\n").unwrap();
    let file = root.join("lib.rs");
    std::fs::write(&file, "fn example() {}").unwrap();
    assert_eq!(
        runtime.subscription_test_command(&run).await.unwrap(),
        ["cargo", "test"]
    );
    let original = runtime.subscription_tree(&run).await.unwrap();
    std::fs::read(&file).unwrap();
    assert_eq!(original, runtime.subscription_tree(&run).await.unwrap());
    std::fs::write(&file, "fn changed() {}").unwrap();
    let changed = runtime.subscription_tree(&run).await.unwrap();
    assert_ne!(original, changed);
    std::fs::write(root.join("added.rs"), "").unwrap();
    assert_ne!(changed, runtime.subscription_tree(&run).await.unwrap());
    assert!(events.try_recv().is_err());
}
