use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;

pub(crate) mod baseline;
pub(crate) mod browser;
pub(crate) mod panels;
pub(crate) mod releases;

#[tauri::command]
pub(crate) async fn capture_preview<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    url: String,
    viewport: String,
) -> Result<Value, String> {
    panels::authorize_read(&webview, &page_key)?;
    let shot = codypendent_runtime::tools::browser::capture_layout(url, &viewport).await?;
    panels::authorize_read(&webview, &page_key)?;
    let mut frame: Value = serde_json::from_str(&shot.observation).map_err(|e| e.to_string())?;
    let image = shot.screenshot.ok_or("No preview image")?;
    frame["image"] = STANDARD.encode(image).into();
    Ok(frame)
}
