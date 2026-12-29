//! A real child process dies before initialize, then serves a fresh handshake.
//! No provider account, model or network access is used.
#![cfg(unix)]
use codypendent_integrations::{
    acp_client::{AcpClient, AcpSessionOptions},
    acp_registry::AcpLaunchSpec,
};
use std::time::Duration;

const ADAPTER: &str = r#"
import json, pathlib, sys
state = pathlib.Path(sys.argv[1])
attempt = 1 + (int(state.read_text()) if state.exists() else 0)
state.write_text(str(attempt))
if attempt <= int(sys.argv[2]):
    print(sys.argv[3], file=sys.stderr, flush=True)
    sys.exit(1)
for line in sys.stdin:
    req = json.loads(line)
    method = req.get('method')
    if method == 'initialize':
        result = {'protocolVersion':1, 'agentCapabilities':{}, 'authMethods':[]}
    elif method == 'session/new':
        result = {'sessionId':'recovered'}
    elif method == 'session/close':
        result = {}
    else:
        sys.exit('unexpected request')
    print(json.dumps({'jsonrpc':'2.0','id':req['id'],'result':result}), flush=True)
"#;

#[tokio::test]
async fn transient_startup_retries_are_bounded_and_never_prompt() {
    let tls = "Post https://oauth2.googleapis.com/token: unexpected EOF";
    for (id, failures, message, expected_attempts, success) in [
        ("antigravity-acp", "1", tls, "2", true),
        ("antigravity-acp", "4", tls, "3", false),
        ("antigravity-acp", "1", "invalid_grant", "1", false),
        ("other-acp", "1", tls, "1", false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let count = temp.path().join("attempt");
        let spec = AcpLaunchSpec {
            registry_id: id.into(),
            name: id.into(),
            version: "1.0".into(),
            command: "python3".into(),
            args: vec![
                "-I".into(),
                "-c".into(),
                ADAPTER.into(),
                count.display().to_string(),
                failures.into(),
                message.into(),
            ],
            env: Default::default(),
        };
        let result = tokio::time::timeout(
            Duration::from_secs(25),
            AcpClient::spawn_with_google_recovery(
                &spec,
                id,
                temp.path(),
                temp.path().to_str().unwrap(),
                AcpSessionOptions::default(),
            ),
        )
        .await
        .unwrap();
        if let Err(ref error) = result {
            assert!(!success, "failed to recover: {error}");
        }
        assert_eq!(result.is_ok(), success);
        if let Ok(mut connection) = result {
            connection.client.shutdown().await.unwrap();
        }
        assert_eq!(std::fs::read_to_string(count).unwrap(), expected_attempts);
    }
}
