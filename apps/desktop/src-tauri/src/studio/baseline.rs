use crate::bridge::{client_of, Bridge};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use codypendent_protocol::SessionId;
use codypendent_runtime::tools::browser;
use tauri::{Runtime, State, Webview};

#[tauri::command]
pub(crate) async fn attach_baseline<R: Runtime>(
    webview: Webview<R>,
    bridge: State<'_, Bridge>,
    page_key: String,
    session_id: SessionId,
    url: String,
    image: String,
) -> Result<String, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    if image.len() > 2_000_000 {
        return Err("Screenshot exceeds 1.5 MB.".into());
    }
    if client_of(&bridge).await?.attached_session_id().await != Some(session_id) {
        return Err("Reopen the active chat before attaching this screenshot.".into());
    }
    crate::terminal::authorize(&webview, &page_key)?;
    let bytes = STANDARD.decode(image).map_err(|_| "Invalid screenshot.")?;
    let dir = crate::runtime_paths::resolve()
        .map_err(|e| e.to_string())?
        .data_dir;
    browser::attach_baseline(&dir, session_id, &url, &bytes)
}
