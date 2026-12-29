//! One explicitly paired desktop session, reachable only via loopback or an operator's SSH forward.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    Request, Response, StatusCode,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::Manager;
use tokio::net::TcpListener;

#[tauri::command]
pub(crate) async fn window_capture<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    labels: bool,
    this_window: Option<bool>,
) -> Result<Value, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    if !cfg!(target_os = "macos") {
        return Err("Window capture is available on macOS.".into());
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    crate::terminal::authorize(&webview, &page_key)?;
    tokio::time::timeout(Duration::from_secs(25), async {
        let mut meta = capture_target(&webview, this_window.unwrap_or(true)).await?;
        if let Some(error) = meta["error"].as_str() {
            return Err(error.to_owned());
        }
        let pid = meta
            .as_object_mut()
            .and_then(|obj| obj.remove("pid"))
            .and_then(|id| id.as_u64())
            .ok_or("Missing foreground application")?;
        if labels {
            meta["controls"] = window_controls(pid, &meta["title"]).await;
        }
        crate::terminal::authorize(&webview, &page_key)?;
        if meta["image"].is_string() {
            return Ok(meta);
        }
        let id = meta["id"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or("Missing window ID")?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = dir.path().join("window.jpg");
        let capture = tokio::process::Command::new("/usr/sbin/screencapture")
            .args(["-x", "-o", "-t", "jpg", "-l", &id.to_string()])
            .arg(&path)
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !capture.status.success() {
            return Err("Capture failed. Check Screen Recording permission.".into());
        }
        let result = tokio::process::Command::new("/usr/bin/sips")
            .args(["-Z", "1600", "-s", "formatOptions", "70"])
            .arg(&path)
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !result.status.success() || path.metadata().map_err(|e| e.to_string())?.len() > 1_500_000
        {
            return Err("The window image is too large.".into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        meta["image"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
        Ok(meta)
    })
    .await
    .map_err(|_| "Window capture timed out".to_owned())?
}

#[cfg(target_os = "macos")]
async fn capture_target<R: tauri::Runtime>(
    view: &tauri::Webview<R>,
    this_window: bool,
) -> Result<Value, String> {
    use std::ffi::{c_char, c_void, CStr};
    type Reply = tokio::sync::oneshot::Sender<Result<Value, String>>;
    extern "C" {
        fn cody_window_target(
            host: *mut c_void,
            this_window: bool,
            context: *mut c_void,
            reply: extern "C" fn(*mut c_void, *const c_char),
        );
    }
    extern "C" fn finish(context: *mut c_void, data: *const c_char) {
        // The native block calls back exactly once. The JSON pointer is only
        // borrowed for this call. A timed-out receiver just drops the result.
        unsafe {
            let tx = Box::from_raw(context.cast::<Reply>());
            let result = serde_json::from_slice(CStr::from_ptr(data).to_bytes())
                .map_err(|_| "Invalid native window metadata".to_owned());
            let _ = tx.send(result);
        }
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    view.with_webview(move |host| unsafe {
        cody_window_target(
            host.inner(),
            this_window,
            Box::into_raw(Box::new(tx as Reply)).cast(),
            finish,
        );
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|_| "Capture window closed".to_owned())?
}

#[cfg(not(target_os = "macos"))]
async fn capture_target<R: tauri::Runtime>(
    _: &tauri::Webview<R>,
    _: bool,
) -> Result<Value, String> {
    Err("Window capture is available on macOS.".into())
}

async fn window_controls(pid: u64, title: &Value) -> Value {
    let command = tokio::process::Command::new("/usr/bin/osascript")
        .args([
            "-l",
            "JavaScript",
            "-e",
            include_str!("companion/window.js"),
            &pid.to_string(),
        ])
        .kill_on_drop(true)
        .output();
    let labels = tokio::time::timeout(Duration::from_secs(4), command)
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|out| out.status.success() && out.stdout.len() <= 128 * 1024)
        .and_then(|out| serde_json::from_slice::<Value>(&out.stdout).ok());
    matching_controls(title, labels.as_ref())
}

fn matching_controls(title: &Value, labels: Option<&Value>) -> Value {
    if let Some(data) = labels {
        if title.as_str().is_some_and(|t| !t.is_empty())
            && data["title"] == *title
            && data["controls"].is_array()
        {
            return data["controls"].clone();
        }
    }
    json!([[
        "Unavailable",
        "Could not verify accessibility labels for the captured window"
    ]])
}

#[cfg(test)]
#[test]
fn labels_fail_closed_without_losing_the_image() {
    let data = json!({"title":"test","controls":[["AXButton","Run"]]});
    assert_eq!(
        matching_controls(&json!("test"), Some(&data)),
        data["controls"]
    );
    for title in [json!("other"), json!(""), Value::Null] {
        assert_eq!(matching_controls(&title, Some(&data))[0][0], "Unavailable");
    }
    assert_eq!(matching_controls(&json!("test"), None)[0][0], "Unavailable");
}

#[tauri::command]
pub(crate) async fn scratch_checkout<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
) -> Result<String, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let root = crate::runtime_paths::resolve()
        .map_err(|e| e.to_string())?
        .data_dir
        .join("scratch");
    prepare_scratch(root).await
}
async fn prepare_scratch(root: std::path::PathBuf) -> Result<String, String> {
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let dir = tempfile::Builder::new()
        .prefix("chat-")
        .tempdir_in(&root)
        .map_err(|e| e.to_string())?;
    for args in [
        vec!["init", "-q", "--template=", "-b", "main"],
        vec![
            "-c",
            "user.name=Codypendent",
            "-c",
            "user.email=scratch@localhost",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--allow-empty",
            "--no-gpg-sign",
            "-qm",
            "Scratch workspace",
        ],
    ] {
        let mut command = tokio::process::Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                command.env_remove(key);
            }
        }
        let ok = command
            .current_dir(dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(args)
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| e.to_string())?
            .status
            .success();
        if !ok {
            return Err("Couldn't initialise scratch workspace".into());
        }
    }
    Ok(dir.keep().to_string_lossy().into_owned())
}
#[tauri::command]
pub(crate) async fn subscription_dashboard<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
) -> Result<Value, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let data = crate::runtime_paths::resolve()
        .map_err(|e| e.to_string())?
        .data_dir;
    tokio::task::spawn_blocking(move || {
        use codypendent_integrations::acp_registry::AcpRegistryStore;
        use codypendent_runtime::subscription_health::{read, PROVIDERS};
        let store = AcpRegistryStore::new(&data);
        Value::Array(
            PROVIDERS
                .iter()
                .map(|&agent| {
                    let health = read(&data, agent);
                    let ready = store.launch_spec(agent).is_ok()
                        || (agent == "copilot" && store.launch_spec("github-copilot-cli").is_ok());
                    let mut result = json!({"agent":agent,"ready":ready,"health":health.ok()});
                    if agent == "copilot" {
                        use sha2::{Digest, Sha256};
                        let hash = Sha256::digest(b"subscription-availability-v1:copilot")
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>();
                        let path = data.join("model-skills").join(hash).join("quota-at");
                        if let Ok(s) = std::fs::read_to_string(path) {
                            if let Ok(at) = s.parse::<i64>() {
                                if (0..900).contains(
                                    &(std::time::UNIX_EPOCH
                                        .elapsed()
                                        .unwrap_or_default()
                                        .as_secs() as i64)
                                        .saturating_sub(at),
                                ) {
                                    result["cooldown_until"] = json!(at + 900);
                                }
                            }
                        }
                    }
                    result
                })
                .collect(),
        )
    })
    .await
    .map_err(|e| e.to_string())
}

struct Pair {
    page: String,
    token: String,
    last: Instant,
    expires: Instant,
    state: Value,
    command: Option<Value>,
    pending: Option<String>,
}
#[derive(Default)]
struct Channel(Mutex<Option<Pair>>);
fn random_key() -> Result<String, String> {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret).map_err(|_| "Randomness unavailable")?;
    Ok(URL_SAFE_NO_PAD.encode(secret))
}
type Reply = Response<Full<Bytes>>;
fn response(code: StatusCode, mime: &str, body: impl Into<Bytes>) -> Reply {
    Response::builder().status(code).header("Content-Type",mime)
        .header("Cache-Control","no-store").header("Referrer-Policy","no-referrer")
        .header("X-Content-Type-Options","nosniff")
        .header("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
        .body(Full::new(body.into())).unwrap()
}
fn fail() -> Reply {
    response(
        StatusCode::FORBIDDEN,
        "text/plain",
        "Access denied or pairing expired",
    )
}
async fn serve(req: Request<Incoming>, channel: Arc<Channel>, ticket: Arc<String>) -> Reply {
    let host = req
        .headers()
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !host.split_once(':').is_some_and(|(name, port)| {
        matches!(name, "127.0.0.1" | "localhost") && port.parse::<u16>().is_ok()
    }) {
        return fail();
    }
    if req.method() == "GET" {
        return match req.uri().path() {
            "/" => response(
                StatusCode::OK,
                "text/html; charset=utf-8",
                include_str!("companion/index.html"),
            ),
            "/app.js" => response(
                StatusCode::OK,
                "application/javascript",
                include_str!("companion/app.js"),
            ),
            "/app.css" => response(
                StatusCode::OK,
                "text/css",
                include_str!("companion/app.css"),
            ),
            _ => fail(),
        };
    }
    if req.method() != "POST"
        || req.uri().path() != "/sync"
        || req.headers().get("origin").and_then(|v| v.to_str().ok())
            != Some(format!("http://{host}").as_str())
        || req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            != Some(format!("Bearer {ticket}").as_str())
    {
        return fail();
    }
    let Ok(raw) = Limited::new(req.into_body(), 32768).collect().await else {
        return fail();
    };
    let Ok(body) = serde_json::from_slice::<Value>(&raw.to_bytes()) else {
        return fail();
    };
    let Ok(mut guard) = channel.0.lock() else {
        return fail();
    };
    let Some(pair) = guard.as_mut().filter(|p| {
        p.token == *ticket
            && p.last.elapsed() < Duration::from_secs(12)
            && Instant::now() < p.expires
    }) else {
        return fail();
    };
    if !body.is_null() {
        if pair.pending.is_some()
            || body["revision"] != pair.state["revision"]
            || body["revision"].as_str().is_none()
        {
            return response(
                StatusCode::CONFLICT,
                "text/plain",
                "Session changed or busy. Review the refreshed state.",
            );
        }
        pair.pending = Some(body["revision"].as_str().unwrap().into());
        pair.command = Some(body);
    }
    response(StatusCode::OK, "application/json", pair.state.to_string())
}
async fn listen(socket: TcpListener, channel: Arc<Channel>, ticket: Arc<String>) {
    let permits = Arc::new(tokio::sync::Semaphore::new(8));
    loop {
        if !channel.0.lock().ok().is_some_and(|pair| {
            pair.as_ref().is_some_and(|p| {
                p.token == *ticket
                    && p.last.elapsed() < Duration::from_secs(12)
                    && p.expires > Instant::now()
            })
        }) {
            if let Ok(mut slot) = channel.0.lock() {
                if slot.as_ref().is_some_and(|p| p.token == *ticket) {
                    *slot = None;
                }
            }
            break;
        }
        let Ok(Ok((stream, _))) =
            tokio::time::timeout(Duration::from_secs(1), socket.accept()).await
        else {
            continue;
        };
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            continue;
        };
        let shared = channel.clone();
        let token = ticket.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let service = hyper::service::service_fn(move |req| {
                let shared = shared.clone();
                let token = token.clone();
                async move { Ok::<_, std::convert::Infallible>(serve(req, shared, token).await) }
            });
            let conn = hyper::server::conn::http1::Builder::new()
                .keep_alive(false)
                .serve_connection(hyper_util::rt::TokioIo::new(stream), service);
            let _ = tokio::time::timeout(Duration::from_secs(5), conn).await;
        });
    }
}
#[tauri::command]
pub(crate) async fn companion_control<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    action: String,
    payload: Option<Value>,
) -> Result<Value, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    webview.manage(Arc::new(Channel::default()));
    let channel = webview.state::<Arc<Channel>>().inner().clone();
    if action == "start" {
        let socket = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| e.to_string())?;
        let port = socket.local_addr().map_err(|e| e.to_string())?.port();
        let token = random_key()?;
        *channel.0.lock().map_err(|_| "Unavailable")? = Some(Pair {
            page: page_key,
            token: token.clone(),
            last: Instant::now(),
            expires: Instant::now() + Duration::from_secs(3600),
            state: Value::Null,
            command: None,
            pending: None,
        });
        let link = format!("http://127.0.0.1:{port}/#{token}");
        tokio::spawn(listen(socket, channel, Arc::new(token)));
        return Ok(json!({"url":link,"port":port}));
    }
    let mut guard = channel.0.lock().map_err(|_| "Unavailable")?;
    let pair = guard
        .as_mut()
        .filter(|p| p.page == page_key)
        .ok_or("Pairing expired")?;
    if action == "stop" {
        *guard = None;
        return Ok(Value::Null);
    }
    if action != "sync" || pair.expires <= Instant::now() {
        return Err("Pairing expired".into());
    }
    let state = payload.ok_or("Missing snapshot")?;
    if pair.command.is_none() && pair.pending.as_deref() != state["revision"].as_str() {
        pair.pending = None;
    }
    pair.state = state;
    pair.last = Instant::now();
    Ok(pair.command.take().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn scratch_creates_distinct_usable_roots() {
        let temp = tempfile::tempdir().unwrap();
        let a = prepare_scratch(temp.path().into()).await.unwrap();
        let b = prepare_scratch(temp.path().into()).await.unwrap();
        assert_ne!(a, b);
        assert!(std::path::Path::new(&a)
            .join(".git/refs/heads/main")
            .is_file());
    }
    #[tokio::test]
    async fn pairing_rejects_bad_origin_unauthorized_and_replayed_command() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let token = random_key().unwrap();
        let state = Arc::new(Channel::default());
        *state.0.lock().unwrap() = Some(Pair {
            page: "page".into(),
            token: token.clone(),
            last: Instant::now(),
            expires: Instant::now() + Duration::from_secs(45),
            state: json!({"revision":"r","title":"private"}),
            command: None,
            pending: None,
        });
        let server = tokio::spawn(listen(listener, state.clone(), Arc::new(token.clone())));
        let post = async |host: &str, bearer: &str, body: &str| {
            let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req=format!("POST /sync HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{host}\r\nAuthorization: Bearer {bearer}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
            client.write_all(req.as_bytes()).await.unwrap();
            let mut out = String::new();
            client.read_to_string(&mut out).await.unwrap();
            out
        };
        let host = addr.to_string();
        assert!(post(&host, "wrong", "null").await.contains("403 Forbidden"));
        assert!(post("wrong", &token, "null")
            .await
            .contains("403 Forbidden"));
        assert!(post(&host, &token, "null").await.contains("private"));
        let cmd = r#"{"action":"pause","revision":"r"}"#;
        assert!(post(&host, &token, cmd).await.contains("200 OK"));
        assert!(post(&host, &token, cmd).await.contains("409 Conflict"));
        let sent = state.0.lock().unwrap().take().unwrap();
        assert_eq!(sent.command.unwrap()["action"], "pause");
        server.abort();
    }
}
