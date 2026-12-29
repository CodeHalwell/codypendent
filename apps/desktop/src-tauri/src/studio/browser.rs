use serde::{Deserialize, Serialize};
use tauri::{Runtime, Webview};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Open,
    Back,
    Forward,
    Reload,
    Sync,
    Close,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    viewport: f64,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Preview {
    owner: String,
    action: Action,
    url: Option<String>,
    bounds: Option<Bounds>,
}

#[tauri::command]
pub(crate) async fn browser_preview<R: Runtime>(
    view: Webview<R>,
    page_key: String,
    request: Preview,
) -> Result<serde_json::Value, String> {
    if !matches!(view.label(), "main" | "studio-browser") {
        return Err("Open the browser from the workspace.".into());
    }
    super::panels::authorize_read(&view, &page_key)?;
    #[cfg(target_os = "macos")]
    {
        let value = native::send(&view, request, page_key.clone()).await?;
        super::panels::authorize_read(&view, &page_key)?;
        Ok(value)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = request;
        Err("Native preview unavailable".into())
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn reset<R: Runtime>(view: &Webview<R>) {
    let _ = view.with_webview(|host| unsafe { native::cody_preview_reset(host.inner()) });
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use std::ffi::{c_char, c_void, CStr, CString};

    extern "C" {
        fn cody_preview(host: *mut c_void, data: *const c_char) -> *mut c_char;
        fn cody_preview_free(result: *mut c_char);
        pub(super) fn cody_preview_reset(host: *mut c_void);
    }

    fn invoke(host: *mut c_void, data: &CStr) -> Result<serde_json::Value, String> {
        // The host is borrowed only on the main thread. The reply belongs to this call.
        unsafe {
            let ptr = cody_preview(host, data.as_ptr());
            if ptr.is_null() {
                return Err("Could not start the browser.".into());
            }
            let parsed = serde_json::from_slice(CStr::from_ptr(ptr).to_bytes());
            cody_preview_free(ptr);
            parsed.map_err(|err| err.to_string())
        }
    }

    pub(super) async fn send<R: Runtime>(
        view: &Webview<R>,
        request: Preview,
        key: String,
    ) -> Result<serde_json::Value, String> {
        let data = serde_json::to_vec(&request).map_err(|err| err.to_string())?;
        let data = CString::new(data).map_err(|err| err.to_string())?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let source = view.clone();
        view.with_webview(move |host| {
            let result = super::super::panels::authorize_read(&source, &key)
                .and_then(|()| invoke(host.inner(), &data));
            let _ = tx.send(result);
        })
        .map_err(|err| err.to_string())?;
        rx.await.map_err(|_| "Browser window closed".to_owned())?
    }
}
