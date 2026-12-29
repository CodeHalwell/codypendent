use super::*;
use std::{
    ffi::OsStr,
    time::{Duration, Instant},
};

#[test]
fn fixed_launch_options_only() {
    assert!(serde_json::from_str::<Program>(r#""tui""#).is_ok());
    assert!(serde_json::from_str::<Program>(r#""/bin/sh""#).is_err());
    assert!(serde_json::from_str::<TuiTheme>(r#""dark""#).is_ok());
    assert!(serde_json::from_str::<TuiTheme>(r#""--version""#).is_err());
    assert!(Program::default().command(None).unwrap().is_default_prog());
}

fn frames(mut reader: Box<dyn Read + Send>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = [0; 8192];
        while let Ok(n) = reader.read(&mut bytes) {
            if n == 0 || tx.send(bytes[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    rx
}

fn wait_for(rx: &mpsc::Receiver<Vec<u8>>, text: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut output = Vec::new();
    while let Ok(bytes) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        output.extend(bytes);
        if String::from_utf8_lossy(&output).contains(text) {
            return;
        }
    }
    panic!("Missing {text} after {} bytes", output.len());
}

#[tokio::test]
#[ignore = "requires CODYPENDENT_BINARY pointing to the matching built CLI"]
async fn real_tui_opens_checkout_setup_without_a_startup_key() {
    let cli = std::env::var_os(crate::launcher::PROGRAM_OVERRIDE_ENV).expect("CLI path");
    let mut command = Program::Tui.command(Some(TuiTheme::Light)).unwrap();
    assert_eq!(
        command.get_argv(),
        &[cli.clone(), "--theme".into(), "light".into()]
    );
    assert_eq!(
        command.get_env("AGENT_RUNTIME_PRODUCT"),
        Some(OsStr::new("codypendent"))
    );
    assert!(command.get_env("SON_OF_ANTON_SOCKET").is_none());
    assert!(command.get_env("NO_COLOR").is_none());

    let fixture = tempfile::tempdir_in("/tmp").unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let data = root.join("data");
    let repo = root.join("Checkout with spaces");
    std::fs::create_dir(&repo).unwrap();
    let socket = root.join("daemon.sock");
    let env = [
        ("HOME", root.as_os_str()),
        ("PATH", OsStr::new("/usr/bin:/bin")),
        ("CODYPENDENT_DATA_DIR", data.as_os_str()),
        ("CODYPENDENT_SOCKET", socket.as_os_str()),
    ];
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .env_clear()
        .envs(env)
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let mut daemon = tokio::process::Command::new(&cli)
        .arg("__daemon")
        .stderr(std::process::Stdio::null())
        .env_clear()
        .envs(env)
        .current_dir(&repo)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !crate::launcher::ping(&socket).await {
            assert!(daemon.try_wait().unwrap().is_none());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("private daemon ready");

    command.env_clear();
    for (key, value) in env {
        command.env(key, value);
    }
    let (credits, _) = mpsc::sync_channel(BUFFER_SLOTS);
    let path = repo.to_str().unwrap();
    let (pty, reader) = spawn_pty(path, size(120, 36), credits, command).unwrap();
    let rx = frames(reader);
    wait_for(&rx, "Connect a model");
    pty.master.resize(size(106, 32)).unwrap();
    wait_for(&rx, "Connect a model");
    pty.writer.lock().unwrap().write_all(b"\x1b").unwrap();
    wait_for(&rx, "Skip model setup?");
    let bytes = std::fs::read(data.join("tui-sessions.json")).unwrap();
    let store: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(store["sessions"][path]["session_id"].is_string());
    drop(pty);
    daemon.kill().await.unwrap();
}
