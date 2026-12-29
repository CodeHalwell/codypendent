use codypendent_protocol::SessionId;
use serde::Deserialize;
use std::{collections::HashMap, sync::Mutex};
use tauri::{Manager, Runtime, Webview, WebviewUrl, WebviewWindowBuilder};

#[derive(Default)]
pub(crate) struct Panels(Mutex<HashMap<String, String>>);

pub(crate) fn authorize_read<R: Runtime>(view: &Webview<R>, key: &str) -> Result<(), String> {
    if view.label() == "main" {
        return crate::terminal::authorize(view, key);
    }
    let state = view.state::<Panels>();
    let keys = state.0.lock().map_err(|_| "Window unavailable")?;
    if keys.get(view.label()).is_some_and(|saved| saved == key) {
        Ok(())
    } else {
        Err("Reopen this panel from the main window".into())
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Panel {
    Browser,
    Chat,
    Changes,
    Search,
}
impl Panel {
    fn name(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Chat => "Chat",
            Self::Changes => "Changes",
            Self::Search => "Search",
        }
    }
}

// Give only these two local top-level documents the rendezvous name. The
// companion never receives a workbench capability or a workspace read key.
fn pair_chat<R: Runtime>(chat: &tauri::WebviewWindow<R>, url: &tauri::Url) -> Result<(), String> {
    if !crate::terminal::is_workbench_url(url) || url.fragment() != Some("studio-chat") {
        return Err("Reopen Chat from the main window".into());
    }
    let main = chat
        .get_webview_window("main")
        .ok_or("Main window unavailable")?;
    let channel = format!("cody-chat-{}{}", SessionId::new(), SessionId::new());
    let host = url.host_str().unwrap_or_default();
    let scheme = url.scheme();
    let port = url.port().map(|p| p.to_string()).unwrap_or_default();
    for window in [&main, chat] {
        let script = format!(
            "if (window === window.top && location.protocol === '{scheme}:' &&
              location.hostname === '{host}' && location.port === '{port}' &&
              ['/', '/index.html', ''].includes(location.pathname)) {{
                window.__CODY_CHAT_CHANNEL__ = '{channel}';
                window.dispatchEvent(new Event('cody-chat-ready'));
            }}"
        );
        window.eval(script).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn detach_panel<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    panel: Panel,
    address: Option<String>,
) -> Result<(), String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let app = webview.app_handle();
    let label = format!("studio-{}", panel.name().to_lowercase());
    if let Some(window) = app.get_webview_window(&label) {
        if matches!(panel, Panel::Chat) {
            pair_chat(&window, &window.url().map_err(|e| e.to_string())?)?;
        }
        if matches!(panel, Panel::Browser)
            && crate::terminal::is_workbench_url(&window.url().map_err(|e| e.to_string())?)
        {
            if let Some(url) = address.filter(|s| s.len() <= 4096) {
                let value = serde_json::to_string(&url).map_err(|e| e.to_string())?;
                window.eval(format!("window.dispatchEvent(new CustomEvent('cody-browser-open', {{detail:{value}}}))"))
                    .map_err(|e| e.to_string())?;
            }
        }
        return window.set_focus().map_err(|e| e.to_string());
    }
    let address =
        serde_json::to_string(&address.filter(|s| s.len() <= 4096)).map_err(|e| e.to_string())?;
    let url = WebviewUrl::App(format!("index.html#{label}").into());
    let width = if matches!(panel, Panel::Chat) {
        600.
    } else {
        960.
    };
    let builder = WebviewWindowBuilder::new(app, &label, url);
    // The detached chat receives live state from the main window. Keep both
    // ends schedulable when they overlap, without changing browser panels.
    let builder = if matches!(panel, Panel::Chat) {
        builder.background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
    } else {
        builder
    };
    builder
        .title(format!("{} · Codypendent",panel.name()))
        .inner_size(width,740.).min_inner_size(440.,360.)
        .on_page_load(move |window, event| {
            if matches!(panel, Panel::Chat) {
                if event.event() == tauri::webview::PageLoadEvent::Finished {
                    let _ = pair_chat(&window, event.url());
                }
                return;
            }
            let state = window.state::<Panels>();
            let Ok(mut keys) = state.0.lock() else { return };
            keys.remove(window.label());
            if event.event() != tauri::webview::PageLoadEvent::Finished || !crate::terminal::is_workbench_url(event.url()) { return; }
            let key = format!("{}{}",SessionId::new(),SessionId::new());
            keys.insert(window.label().to_owned(),key.clone());
            drop(keys);
            let origin = event.url();
            let host = origin.host_str().unwrap_or_default();
            let scheme = origin.scheme();
            let port = origin.port().map(|p| p.to_string()).unwrap_or_default();
            let _ = window.eval(format!("if(window===window.top && location.protocol==='{scheme}:' && location.hostname==='{host}' && location.port==='{port}') {{
               window.__CODY_WORKBENCH_PAGE__='{key}'; window.__CODY_PANEL_ADDRESS__={address};
               window.dispatchEvent(new Event('cody-workbench-ready'));
            }}"));
        }).build().map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn window_event<R: Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    if !matches!(event, tauri::WindowEvent::Destroyed) {
        return;
    }
    if let Ok(mut keys) = window.state::<Panels>().0.lock() {
        keys.remove(window.label());
    }
    if window.label() == "studio-chat" {
        if let Some(main) = window.get_webview_window("main") {
            let _ = main.eval("delete window.__CODY_CHAT_CHANNEL__; window.dispatchEvent(new Event('cody-chat-ready'));");
        }
    }
    if window.label() == "main" {
        for (label, panel) in window.webview_windows() {
            if label.starts_with("studio-") {
                let _ = panel.destroy();
            }
        }
    }
}
