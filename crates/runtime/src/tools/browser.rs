//! One approved interaction with a local development app in a disposable browser.
//! The embedded driver talks to Chrome over private pipes. Only data crosses
//! stdin, so neither the process arguments nor the script contain model input.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use codypendent_protocol::SessionId;
use serde::{Deserialize, Serialize};

#[path = "browser_baseline.rs"]
mod baseline;
pub use baseline::attach_baseline;

#[path = "browser_live.rs"]
mod live;
pub use live::{live_frame, Control};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const NAME: &str = "browser.inspect";

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object", "additionalProperties": false, "required": ["url"],
        "properties": {
            "url": {"type": "string", "maxLength": 4096},
            "screenshot": {"type":"boolean", "description":"Save a final JPEG screenshot as a run artifact"},
            "viewport": {"type":"string", "enum":["desktop","tablet","phone"], "description":"Choose a fresh page at 1440x900, 820x1180 or 390x844. Omit when using a saved baseline."},
            "baseline": {"type":"string", "pattern":"^[0-9a-f]{32}$", "description":"One-use Point and Fix reference from this chat. Set screenshot true, use its exact URL and omit steps to retrieve the chosen image instead of opening a new page."},
            "steps": {"type":"array","maxItems":16, "items":{
                "type":"object","additionalProperties":false,"required":["action","selector"],
                "properties":{
                    "action":{"type":"string","enum":["click","fill","wait","text","dom"]},
                    "selector":{"type":"string","minLength":1,"maxLength":512},
                    "value":{"type":"string","maxLength":4096,"description":"Only for fill"}
                }
            }}
        }
    })
}

const MAX_OUTPUT: usize = 32 * 1024;
const DRIVER: &str = include_str!("browser.mjs");

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserInput {
    pub url: String,
    #[serde(default)]
    pub steps: Vec<BrowserStep>,
    #[serde(default)]
    pub screenshot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BrowserStep {
    Click { selector: String },
    Fill { selector: String, value: String },
    Wait { selector: String },
    Text { selector: String },
    Dom { selector: String },
}

impl BrowserInput {
    fn validate_capture(&self) -> Result<(), String> {
        if let Some(key) = &self.baseline {
            if !self.screenshot
                || !self.steps.is_empty()
                || self.viewport.is_some()
                || !baseline::valid(key)
            {
                return Err("Use a valid Point and Fix reference with screenshot true and no browser steps or viewport.".into());
            }
        }
        if !matches!(
            self.viewport.as_deref(),
            None | Some("desktop" | "tablet" | "phone")
        ) {
            return Err("Unknown screen size".into());
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.url.len() > 4096 || self.steps.len() > 16 {
            return Err("browser accepts a URL up to 4096 bytes and at most 16 steps".into());
        }
        let url = reqwest::Url::parse(&self.url).map_err(|_| "invalid browser URL")?;
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port() == Some(0)
        {
            return Err("browser requires a loopback HTTP(S) URL without credentials".into());
        }
        self.validate_capture()?;
        for step in &self.steps {
            let selector = match step {
                BrowserStep::Fill { value, .. } if value.len() > 4096 => {
                    return Err("browser fill values must be at most 4096 bytes".into());
                }
                BrowserStep::Click { selector }
                | BrowserStep::Fill { selector, .. }
                | BrowserStep::Wait { selector }
                | BrowserStep::Dom { selector }
                | BrowserStep::Text { selector } => selector,
            };
            if selector.trim().is_empty() || selector.len() > 512 {
                return Err("browser requires a nonempty CSS selector up to 512 bytes".into());
            }
        }
        Ok(())
    }
}

/// Run the approved steps in order and return the untrusted JSON observation.
pub async fn inspect(input: &BrowserInput) -> Result<String, String> {
    inspect_session(input, None).await.map(|r| r.observation)
}

pub struct Inspection {
    pub observation: String,
    pub screenshot: Option<Vec<u8>>,
}

pub async fn inspect_session(
    input: &BrowserInput,
    session: Option<SessionId>,
) -> Result<Inspection, String> {
    input.validate()?;
    if let Some(key) = &input.baseline {
        let session = session.ok_or("A baseline requires an attached chat.")?;
        let dir = codypendent_protocol::discovery::RuntimePaths::resolve()
            .map_err(|e| e.to_string())?
            .data_dir;
        let bytes = baseline::take(&dir, session, &input.url, key)?;
        return Ok(Inspection {
            observation: "The user-selected Point and Fix screenshot is attached. This is the saved baseline. No new page was opened.".into(),
            screenshot: Some(bytes),
        });
    }
    tokio::time::timeout(Duration::from_secs(98), run(input, session, None))
        .await
        .map_err(|_| "browser timed out")?
}

fn executables() -> Result<(PathBuf, PathBuf), String> {
    let node = codypendent_daemon::remote_ui_plugins::system_node_runtime()
        .map_err(|e| format!("browser Node runtime unavailable: {e}"))?;
    let chrome = std::env::var_os("CODYPENDENT_BROWSER_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            [
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "/Applications/Chromium.app/Contents/MacOS/Chromium",
                "/usr/bin/google-chrome",
                "/usr/bin/google-chrome-stable",
                "/usr/bin/chromium",
                "/usr/bin/chromium-browser",
                "/snap/bin/chromium",
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
        })
        .filter(|p| p.is_absolute() && p.is_file())
        .ok_or(
            "Chrome or Chromium not found. Set CODYPENDENT_BROWSER_PATH to its absolute path.",
        )?;
    Ok((node.executable().to_owned(), chrome))
}

// Child::id becomes None after wait. On cancellation or timeout, sweep the
// entire group while the leader is still ours, before dropping the profile.
struct BrowserProcess(tokio::process::Child);

impl Drop for BrowserProcess {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.id() {
            codypendent_sandbox::executor::kill_process_group(pid);
        }
    }
}

/// Read-only local preview requested by the desktop operator. No agent control socket.
pub async fn capture_layout(url: String, viewport: &str) -> Result<Inspection, String> {
    if !matches!(viewport, "desktop" | "tablet" | "phone") {
        return Err("Unknown screen size".into());
    }
    let input = BrowserInput {
        url,
        screenshot: true,
        steps: vec![],
        baseline: None,
        viewport: None,
    };
    input.validate()?;
    tokio::time::timeout(Duration::from_secs(35), run(&input, None, Some(viewport)))
        .await
        .map_err(|_| "Preview timed out")?
}

async fn run(
    input: &BrowserInput,
    session: Option<SessionId>,
    viewport: Option<&str>,
) -> Result<Inspection, String> {
    let (node, chrome) = tokio::task::spawn_blocking(executables)
        .await
        .map_err(|e| e.to_string())??;
    let (profile, shared) = live::profile(session)?;
    let mut cmd = tokio::process::Command::new(node);
    cmd.args(["--input-type=module", "--eval", DRIVER])
        .arg(chrome)
        .arg(viewport.unwrap_or(if shared { "live" } else { "single" }))
        .current_dir(profile.path())
        .env_clear()
        .env("HOME", profile.path())
        .env("TMPDIR", profile.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0).env("PATH", "/usr/bin:/bin");
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root).env("TEMP", profile.path());
    }
    let mut process = BrowserProcess(cmd.spawn().map_err(|e| format!("starting browser: {e}"))?);
    let child = &mut process.0;
    let request = serde_json::to_vec(input).map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .ok_or("missing browser stdin")?
        .write_all(&request)
        .await
        .map_err(|e| e.to_string())?;
    let limit = if viewport.is_some() {
        192 * 1024
    } else {
        MAX_OUTPUT
    };
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .ok_or("missing browser stdout")?
        .take(limit as u64 + 1)
        .read_to_end(&mut output)
        .await
        .map_err(|e| e.to_string())?;
    if output.len() > limit {
        return Err("browser exceeded the output limit".into());
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    let result = String::from_utf8(output).map_err(|_| "invalid browser response")?;
    match (status.success(), result.is_empty()) {
        (_, true) => Err("browser exited without a result".into()),
        (false, _) => Err(result),
        (true, _) => {
            let screenshot = if input.screenshot {
                let path = profile.path().join("screen.jpg");
                let bytes = tokio::fs::read(path)
                    .await
                    .map_err(|e| format!("reading browser screenshot: {e}"))?;
                if bytes.len() > 1_500_000 || !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                    return Err("Invalid browser screenshot".into());
                }
                Some(bytes)
            } else {
                None
            };
            Ok(Inspection {
                observation: result,
                screenshot,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    #[ignore = "requires Chrome/Chromium, Node and a loopback listener"]
    async fn embedded_driver_reads_a_local_app() {
        use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                r#"<button onclick="this.textContent='Saved'">Save</button>"#,
                "text/html",
            ))
            .mount(&server)
            .await;
        let input = serde_json::from_value(json!({
            "url": server.uri(), "screenshot": true,
            "steps": [
                {"action": "click", "selector": "button"},
                {"action": "text", "selector": "button"}
            ]
        }))
        .unwrap();
        let output = inspect_session(&input, None).await.unwrap();
        assert!(output.screenshot.unwrap().len() > 1024);
        let result: serde_json::Value = serde_json::from_str(&output.observation).unwrap();
        assert_eq!(result["text"], json!(["Saved"]));
    }

    #[test]
    fn only_credential_free_loopback_http_apps_are_allowed() {
        for url in [
            "http://127.0.0.1:3000",
            "https://localhost/",
            "http://[::1]",
        ] {
            let input: BrowserInput = serde_json::from_value(json!({"url":url})).unwrap();
            assert!(input.steps.is_empty());
            input.validate().unwrap();
        }
        for url in [
            "file:///etc/hosts",
            "https://localhost.example",
            "http://127.0.0.1@external.invalid",
            "https://user:pass@localhost",
            "javascript:alert(1)",
            "http://[::]",
            "http://localhost:0",
        ] {
            let input: BrowserInput = serde_json::from_value(json!({"url":url})).unwrap();
            assert!(input.validate().is_err(), "{url}");
        }
    }

    #[test]
    fn explicit_viewports_only_for_fresh_pages() {
        for size in ["phone", "tablet", "desktop", "unknown"] {
            let mut input: BrowserInput = serde_json::from_value(json!({
                "url":"http://localhost/", "viewport":size, "screenshot":true
            }))
            .unwrap();
            assert_eq!(input.validate().is_ok(), size != "unknown");
            input.baseline = Some("a".repeat(32));
            assert!(input.validate().is_err());
        }
    }

    #[test]
    fn fixed_step_vocabulary_and_limits() {
        for step in [
            json!({"action":"evaluate", "script":"alert(1)"}),
            json!({"action":"click", "selector":"button", "script":"alert(1)"}),
        ] {
            assert!(serde_json::from_value::<BrowserStep>(step).is_err());
        }
        let url = "http://localhost";
        for steps in [
            vec![json!({"action":"wait","selector":" "})],
            vec![json!({"action":"text","selector":"a".repeat(513)})],
            vec![json!({"action":"fill","selector":"input","value":"b".repeat(4097)})],
            vec![json!({"action":"click","selector":"button"}); 17],
        ] {
            let input: BrowserInput =
                serde_json::from_value(json!({"url":url,"steps":steps})).unwrap();
            assert!(input.validate().is_err());
        }
    }
}
