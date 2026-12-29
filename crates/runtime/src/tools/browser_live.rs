//! A per-invocation local channel, distinct from Chrome's private debugging
//! pipe. The desktop can request a frame or send bounded human input. It
//! cannot execute DevTools commands or connect to an arbitrary path.
use codypendent_protocol::SessionId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tempfile::TempDir;

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    Watch,
    Take,
    Resume,
    Stop,
    Click { x: u16, y: u16 },
    Scroll { x: u16, y: u16, delta: i16 },
    Key { key: String },
}

#[cfg(unix)]
fn location(session: SessionId) -> Result<(std::path::PathBuf, String), String> {
    use sha2::{Digest, Sha256};
    let run = codypendent_protocol::discovery::RuntimePaths::resolve()
        .map_err(|e| e.to_string())?
        .run_dir;
    let root = run.canonicalize().unwrap_or(run);
    // The socket must fit macOS's 104-byte sockaddr_un even with a long
    // user-defined runtime directory. Keep the runtime identity in the key.
    let key = Sha256::new()
        .chain_update(root.as_os_str().as_encoded_bytes())
        .chain_update(session.to_string().as_bytes())
        .finalize();
    let short = if root.is_dir() && root.as_os_str().len() <= 69 {
        root
    } else {
        std::path::PathBuf::from("/tmp")
    };
    Ok((short, format!("br-{}-", &hex::encode(key)[..16])))
}

pub(super) fn profile(session: Option<SessionId>) -> Result<(TempDir, bool), String> {
    #[cfg(unix)]
    if let Some(id) = session {
        use std::os::unix::fs::PermissionsExt;
        let (root, prefix) = location(id)?;
        return tempfile::Builder::new()
            .prefix(&prefix)
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(root)
            .map(|dir| (dir, true))
            .map_err(|e| e.to_string());
    }
    #[cfg(not(unix))]
    let _ = session;
    tempfile::tempdir()
        .map(|dir| (dir, false))
        .map_err(|e| e.to_string())
}

#[cfg(unix)]
fn lookup(session: SessionId, id: Option<&str>) -> Result<Option<std::path::PathBuf>, String> {
    use std::os::unix::fs::MetadataExt;
    let (root, prefix) = location(session)?;
    let entries = std::fs::read_dir(root).map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(&prefix) || id.is_some_and(|expected| name != expected) {
            continue;
        }
        let Ok(meta) = entry.path().symlink_metadata() else {
            continue;
        };
        if meta.is_dir()
            && meta.mode() & 0o077 == 0
            && meta.uid() == rustix::process::getuid().as_raw()
        {
            let socket = entry.path().join("view");
            if socket.exists() {
                found.push((meta.modified().ok(), socket));
            }
        }
    }
    Ok(found.into_iter().max().map(|(_, socket)| socket))
}

/// The shell checks the top-level page capability and attached session before
/// calling this. Commands from a previous inspection must never hit a new one.
#[cfg(unix)]
pub async fn live_frame(
    session: SessionId,
    id: Option<String>,
    command: Control,
) -> Result<Option<Value>, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    if id.is_none() && !matches!(command, Control::Watch) {
        return Err("Missing browser inspection ID".into());
    }
    let request = serde_json::to_vec(&command).map_err(|e| e.to_string())?;
    if request.len() > 256 {
        return Err("Browser control too large".into());
    }
    let Some(socket) = lookup(session, id.as_deref())? else {
        return Ok(None);
    };
    tokio::time::timeout(std::time::Duration::from_secs(3), async move {
        let Ok(mut stream) = tokio::net::UnixStream::connect(socket).await else {
            return Ok(None);
        };
        stream
            .write_all(&request)
            .await
            .map_err(|e| e.to_string())?;
        stream.shutdown().await.map_err(|e| e.to_string())?;
        let mut response = Vec::new();
        stream
            .take(2 * 1024 * 1024)
            .read_to_end(&mut response)
            .await
            .map_err(|e| e.to_string())?;
        if response.is_empty() {
            return Ok(None);
        }
        let frame: Value = serde_json::from_slice(&response).map_err(|e| e.to_string())?;
        if let Some(error) = frame["error"].as_str() {
            return Err(error.to_owned());
        }
        Ok(Some(frame))
    })
    .await
    .map_err(|_| "Browser did not respond")?
}

#[cfg(not(unix))]
pub async fn live_frame(
    _: SessionId,
    _: Option<String>,
    _: Control,
) -> Result<Option<Value>, String> {
    Ok(None)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn browser_controls_are_scoped_to_session_and_invocation() {
        let session = SessionId::new();
        let (dir, shared) = profile(Some(session)).unwrap();
        assert!(shared);
        let socket = dir.path().join("view");
        let _server = tokio::net::UnixListener::bind(&socket).unwrap();
        assert_eq!(lookup(session, None).unwrap(), Some(socket));
        assert!(lookup(SessionId::new(), None).unwrap().is_none());
        assert!(lookup(session, Some("../other")).unwrap().is_none());
        assert!(live_frame(session, None, Control::Take).await.is_err());
        assert!(serde_json::from_str::<Control>(r#"{"action":"evaluate","code":"1"}"#).is_err());
        drop(dir);
        assert!(lookup(session, None).unwrap().is_none());
    }
}
