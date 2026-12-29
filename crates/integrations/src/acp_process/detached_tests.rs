//! Exercise real process ancestry without starting Codex or touching user hooks.
use super::detached::Helpers;
use rustix::process::{test_kill_process, Pid};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

// A separate session keeps the helper alive when the adapter exits. Removing
// the temporary directory releases even an untracked helper on test panic.
// The independent watchdog is a last resort if the test runner itself dies.
const WORKER: &str = r#"
import os, pathlib, signal, subprocess, sys, time
directory = pathlib.Path(sys.argv[1])
role = sys.argv[2]
if role == 'member':
    # An orphaned member still needs escalation after the group leader exits.
    assert os.getpgrp() == os.getppid()
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
else:
    os.setsid()
    assert os.getpgrp() == os.getpid()
if role == 'orphan':
    subprocess.Popen([sys.executable, '-IS', __file__, str(directory), 'member'])
ready = directory / (role + '.ready')
temp = ready.with_suffix('.tmp')
temp.write_text(str(os.getpid()))
temp.rename(ready)
deadline = time.monotonic() + 40
while ready.exists() and time.monotonic() < deadline:
    if role == 'hook' and (directory / 'finish').exists():
        time.sleep(0.6)
        (directory / 'hook.done').touch()
        break
    time.sleep(0.02)
"#;

async fn ready(root: &Path, role: &str) -> Pid {
    let path = root.join(format!("{role}.ready"));
    timeout(Duration::from_secs(8), async {
        while !path.exists() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("helper entered a separate session");
    Pid::from_raw(std::fs::read_to_string(path).unwrap().parse().unwrap()).unwrap()
}

// Run the test binary as a stand-in for the isolated server. macOS can
// reject relocated copies of protected system executables.
#[test]
#[ignore = "subprocess entry point for the detached helper tests"]
fn codex_fixture() {
    let role = std::env::var("ACP_TEST_HELPER_ROLE").unwrap();
    let mut helper = std::process::Command::new("python3")
        .args(["-IS", "worker.py"])
        .arg(std::env::current_dir().unwrap())
        .arg(role)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    // The test requires that this process exit before its live helper.
    assert!(helper.try_wait().unwrap().is_none());
}

fn adapter(root: &Path, role: &str) -> Child {
    let codex = root.join("codex");
    std::fs::copy(std::env::current_exe().unwrap(), &codex).unwrap();
    std::fs::write(root.join("worker.py"), WORKER).unwrap();
    Command::new(codex)
        .env("ACP_TEST_HELPER_ROLE", role)
        .current_dir(root)
        .args([
            "--ignored",
            "--exact",
            "acp_process::detached_tests::codex_fixture",
        ])
        .process_group(0)
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn retire(mut agent: Child, root: &Path, role: &str) {
    let helper = ready(root, role).await;
    let mut workers = vec![helper];
    if role == "orphan" {
        workers.push(ready(root, "member").await);
    }
    let mut helpers = Helpers::new(agent.id().unwrap());
    helpers.sample();
    assert!(agent.try_wait().unwrap().is_none());
    // Closing the pipe lets the original parent exit. Only the sampled
    // identity can distinguish this worker from another session's worker.
    drop(agent.stdin.take());
    assert!(timeout(Duration::from_secs(5), agent.wait())
        .await
        .unwrap()
        .unwrap()
        .success());
    for &worker in &workers {
        test_kill_process(worker).expect("worker must outlive the adapter");
    }
    std::fs::write(root.join("finish"), []).unwrap();
    timeout(Duration::from_secs(20), helpers.finish())
        .await
        .expect("detached shutdown must be bounded")
        .unwrap();
    timeout(Duration::from_secs(3), async {
        while workers
            .iter()
            .any(|&worker| test_kill_process(worker) != Err(rustix::io::Errno::SRCH))
        {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("launchd reaped the detached helper");
}

#[tokio::test]
async fn owned_process_detached_orphan_stops_but_unrelated_worker_survives() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let agent = adapter(dir, "orphan");
    // Identical interpreter, script and working directory, different ancestry.
    let mut other = Command::new("python3")
        .current_dir(dir)
        .args(["-IS", "worker.py"])
        .arg(dir)
        .arg("other")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    ready(dir, "other").await;
    retire(agent, dir, "orphan").await;
    assert!(other.try_wait().unwrap().is_none());
    other.kill().await.unwrap();
}

#[tokio::test]
async fn owned_process_detached_hook_can_finish_after_adapter_exit() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    retire(adapter(dir, "hook"), dir, "hook").await;
    assert!(dir.join("hook.done").is_file(), "hook was interrupted");
}
