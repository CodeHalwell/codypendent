//! Private and shareable PTYs owned by the main Workbench document.
pub(crate) mod developer_tools;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::Path,
    sync::{mpsc, Arc, Mutex},
};

use codypendent_protocol::SessionId;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tauri::{
    ipc::{Channel, InvokeResponseBody},
    webview::{PageLoadEvent, PageLoadPayload},
    Manager, Runtime, Webview, Window, WindowEvent,
};

const CLOSED: &str = "The terminal session has closed.";
const UNAUTHORIZED: &str = "The workbench is available only in the main desktop window.";
const BUFFER_SLOTS: usize = 32;

#[derive(Clone, Copy, Default, Eq, Hash, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Program {
    #[default]
    Shell,
    Tui,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TuiTheme {
    Light,
    Dark,
}

impl Program {
    fn slot(self, id: SessionId) -> (Self, Option<SessionId>) {
        (self, (self == Self::Shell).then_some(id))
    }

    fn command(self, theme: Option<TuiTheme>) -> anyhow::Result<CommandBuilder> {
        if self == Self::Shell {
            return Ok(CommandBuilder::new_default_prog());
        }
        let cli = crate::launcher::tui_command()?;
        let mut command = CommandBuilder::new(cli.get_program());
        for (key, value) in cli.get_envs() {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            }
        }
        command.env_remove("NO_COLOR");
        if let Some(theme) = theme {
            command.arg("--theme");
            command.arg(match theme {
                TuiTheme::Light => "light",
                TuiTheme::Dark => "dark",
            });
        }
        Ok(command)
    }
}

#[derive(Default)]
pub(crate) struct TerminalState(Mutex<Workbench>);

#[derive(Default)]
struct Workbench {
    page: Option<String>,
    sessions: HashMap<(Program, Option<SessionId>), Session>,
    tasks: developer_tools::Tasks,
    language: crate::lsp::State,
    editor_dirty: bool,
}

struct Session {
    id: SessionId,
    repository: String,
    pty: Option<Running>,
}

struct Running {
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    credits: mpsc::SyncSender<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Reap even if the child exited before we received EOF on the PTY.
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl TerminalState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Workbench> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn reset(&self, page: Option<String>) {
        let mut workbench = self.lock();
        workbench.page = page;
        workbench.tasks.clear();
        workbench.language = Default::default();
        workbench.editor_dirty = false;
        let previous = std::mem::take(&mut workbench.sessions);
        drop(workbench);
        drop(previous);
    }

    fn reserve(
        &self,
        page_key: &str,
        program: Program,
        session: Session,
    ) -> Result<Option<Session>, String> {
        let mut workbench = self.lock();
        if workbench.page.as_deref() != Some(page_key) {
            return Err(UNAUTHORIZED.into());
        }
        if workbench.sessions.values().any(|old| old.id == session.id) {
            return Err("Terminal ID already in use.".into());
        }
        if program == Program::Shell && workbench.sessions.len() >= 25 {
            return Err("Close another terminal first (up to 24 shells across projects).".into());
        }
        Ok(workbench.sessions.insert(program.slot(session.id), session))
    }

    fn close_if(&self, matches: impl Fn(&Session) -> bool) {
        let closed: Vec<_> = self
            .lock()
            .sessions
            .extract_if(|_, session| matches(session))
            .collect();
        drop(closed);
    }

    pub(crate) fn with_language<T>(
        &self,
        key: &str,
        use_state: impl FnOnce(&mut crate::lsp::State) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut workbench = self.lock();
        if workbench.page.as_deref() != Some(key) {
            return Err(UNAUTHORIZED.into());
        }
        use_state(&mut workbench.language)
    }

    pub(crate) fn repository_changed(&self, path: &str) {
        let mut workbench = self.lock();
        workbench.language.repository_changed(path);
        workbench.tasks.retain(|_, job| job.repository == path);
        let id = workbench
            .sessions
            .get(&(Program::Tui, None))
            .filter(|session| session.repository != path)
            .map(|s| s.id);
        drop(workbench);
        if let Some(id) = id {
            self.close_if(|session| session.id == id);
        }
    }

    fn with_pty<T>(&self, id: SessionId, f: impl FnOnce(&Running) -> T) -> Result<T, String> {
        self.lock()
            .sessions
            .values()
            .find(|session| session.id == id)
            .and_then(|session| session.pty.as_ref())
            .map(f)
            .ok_or_else(|| CLOSED.to_owned())
    }
}

pub(crate) fn is_workbench_url(url: &tauri::Url) -> bool {
    if !matches!(url.path(), "" | "/" | "/index.html") {
        return false;
    }
    match (url.scheme(), url.host_str(), url.port()) {
        ("tauri", Some("localhost"), None) | ("http" | "https", Some("tauri.localhost"), None) => {
            true
        }
        ("http", Some("127.0.0.1"), Some(1420)) => cfg!(debug_assertions),
        _ => false,
    }
}

pub(crate) fn page_load<R: Runtime>(view: &Webview<R>, payload: &PageLoadPayload<'_>) {
    #[cfg(target_os = "macos")]
    if payload.event() == PageLoadEvent::Started {
        crate::studio::browser::reset(view);
    } else if is_workbench_url(payload.url()) {
        // WKWebView does not always expose the system accessibility media query.
        unsafe extern "C" {
            fn cody_reduce_transparency() -> bool;
        }
        // SAFETY: The linked AppKit helper takes no pointers and returns a C bool.
        if unsafe { cody_reduce_transparency() } {
            let _ =
                view.eval("document.documentElement.setAttribute('data-reduce-transparency','')");
        }
    }
    if view.label() != "main" {
        return;
    }
    let state = view.state::<TerminalState>();
    if payload.event() == PageLoadEvent::Started {
        crate::agents::cancel_all(view.app_handle());
        state.reset(None);
    } else if is_workbench_url(payload.url()) {
        // eval targets the top frame. Never return a key from an IPC command
        // or put one in storage, URLs, or events visible to generated widgets.
        let key = format!("{}{}", SessionId::new(), SessionId::new());
        state.reset(Some(key.clone()));
        let url = payload.url();
        let scheme = url.scheme();
        let host = url.host_str().unwrap_or_default();
        let port = url
            .port()
            .map_or_else(String::new, |value| value.to_string());
        let _ = view.eval(format!(
            "if (window === window.top && location.protocol === '{scheme}:' && location.hostname === '{host}' && location.port === '{port}') {{
              Object.defineProperty(window, '__CODY_WORKBENCH_PAGE__', {{value: '{key}', configurable: true}});
              window.dispatchEvent(new Event('cody-workbench-ready'));
            }}"
        ));
    }
}

pub(crate) fn window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    let state = window.state::<TerminalState>();
    match event {
        WindowEvent::CloseRequested { api, .. } if state.lock().editor_dirty => {
            api.prevent_close();
            if let Some(view) = window.get_webview_window("main") {
                let _ = view.eval("window.dispatchEvent(new Event('cody-editor-blocked'))");
            }
        }
        WindowEvent::Destroyed => {
            crate::agents::cancel_all(window.app_handle());
            state.reset(None);
        }
        _ => {}
    }
}

#[tauri::command]
pub(crate) fn workspace_editor_dirty<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    dirty: bool,
) -> Result<(), String> {
    let state = webview.state::<TerminalState>();
    let mut workbench = state.lock();
    if webview.label() != "main" || workbench.page.as_deref() != Some(&page_key) {
        return Err(UNAUTHORIZED.into());
    }
    workbench.editor_dirty = dirty;
    Ok(())
}

pub(crate) fn authorize<R: Runtime>(view: &Webview<R>, page_key: &str) -> Result<(), String> {
    if view.label() != "main"
        || view.state::<TerminalState>().lock().page.as_deref() != Some(page_key)
    {
        return Err(UNAUTHORIZED.into());
    }
    Ok(())
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(2, 1000),
        rows: rows.clamp(1, 1000),
        ..PtySize::default()
    }
}

fn selected_root(
    expected: &str,
    selected: Option<crate::RepositorySelection>,
) -> anyhow::Result<String> {
    let path = selected
        .ok_or_else(|| anyhow::anyhow!("Select a repository to open a terminal."))?
        .path;
    anyhow::ensure!(
        path == expected && Path::new(&path).is_dir(),
        "The selected repository changed. Reopen the terminal."
    );
    Ok(path)
}

fn spawn_pty(
    root: &str,
    size: PtySize,
    credits: mpsc::SyncSender<()>,
    mut command: CommandBuilder,
) -> anyhow::Result<(Running, Box<dyn Read + Send>)> {
    command.cwd(root);
    command.env("PWD", root);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        command.env_remove(key);
    }
    let pair = native_pty_system().openpty(size)?;
    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let child = pair.slave.spawn_command(command)?;
    let pty = Running {
        child,
        master: pair.master,
        writer: Arc::new(Mutex::new(writer)),
        credits,
    };
    Ok((pty, reader))
}

// Each xterm write completion releases one credit. Limit unconsumed output
// even when a command floods stdout while the tab is in the background.
fn stream(mut reader: Box<dyn Read + Send>, credits: mpsc::Receiver<()>, output: Channel) {
    let mut bytes = [0; 8192];
    while credits.recv().is_ok() {
        match reader.read(&mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if output
                    .send(InvokeResponseBody::Raw(bytes[..n].to_vec()))
                    .is_err()
                {
                    break;
                }
            }
        }
    }
    // A zero-length frame indicates EOF. All previous bytes keep their order.
    let _ = output.send(InvokeResponseBody::Raw(Vec::new()));
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Remote {
    Ssh {
        target: String,
        port: Option<u16>,
    },
    Docker {
        target: String,
    },
    DevContainer {
        target: String,
        #[serde(default, rename = "readOnly")]
        read_only: bool,
        #[serde(default)]
        ports: Vec<u16>,
    },
}

fn valid_target(value: &str) -> bool {
    value.len() <= 255
        && value.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

impl Remote {
    fn arguments(self, root: &Path) -> anyhow::Result<(&'static str, Vec<String>)> {
        Ok(match self {
            Self::DevContainer {
                target,
                read_only,
                ports,
            } => {
                anyhow::ensure!(
                    target.starts_with(|c: char| c.is_ascii_alphanumeric())
                        && target.len() <= 255
                        && target
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-/:@".contains(&b)),
                    "Invalid image reference."
                );
                let source = root
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("Unsupported project path"))?;
                anyhow::ensure!(
                    root.is_absolute()
                        && !source.contains([',', '"'])
                        && !source.chars().any(char::is_control),
                    "Choose a project path without quotes or commas."
                );
                let mut args = vec![
                    "run".into(),
                    "--pull=never".into(),
                    "--rm".into(),
                    "-it".into(),
                    "--mount".into(),
                    format!(
                        "type=bind,src={source},dst=/workspace{}",
                        if read_only { ",readonly" } else { "" }
                    ),
                ];
                let mut seen = std::collections::HashSet::new();
                anyhow::ensure!(ports.len() <= 8, "Choose up to eight container ports.");
                for port in ports {
                    anyhow::ensure!(
                        port >= 1024 && seen.insert(port),
                        "Use distinct ports from 1024 to 65535."
                    );
                    args.extend(["--publish".into(), format!("127.0.0.1:{port}:{port}")]);
                }
                args.extend([
                    "-w".into(),
                    "/workspace".into(),
                    "--entrypoint".into(),
                    "sh".into(),
                    target,
                ]);
                ("docker", args)
            }
            Self::Ssh { target, port } => {
                anyhow::ensure!(
                    target.split('@').count() <= 2
                        && target.split('@').all(valid_target)
                        && port != Some(0),
                    "Enter a host alias or user@host and a valid port."
                );
                let mut args = vec!["-t".to_owned()];
                if let Some(n) = port {
                    args.extend(["-p".into(), n.to_string()]);
                }
                args.extend(["--".into(), target]);
                ("ssh", args)
            }
            Self::Docker { target } => {
                anyhow::ensure!(valid_target(&target), "Invalid container name or ID.");
                (
                    "docker",
                    vec!["exec".into(), "-it".into(), target, "sh".into()],
                )
            }
        })
    }

    fn command(self, root: &Path) -> anyhow::Result<CommandBuilder> {
        let (program, args) = self.arguments(root)?;
        let runtime = crate::language_servers::project_runtime(root, program)?;
        let mut command = CommandBuilder::new(runtime.get_program());
        command.env_clear();
        for (key, value) in runtime.get_envs() {
            if let Some(value) = value {
                command.env(key, value);
            }
        }
        if program == "ssh" {
            if let Some(socket) = std::env::var_os("SSH_AUTH_SOCK") {
                command.env("SSH_AUTH_SOCK", socket);
            }
        }
        for arg in args {
            command.arg(arg);
        }
        Ok(command)
    }
}

struct Launch {
    remote: Option<Remote>,
    program: Program,
    theme: Option<TuiTheme>,
    resume: Option<SessionId>,
}

impl Launch {
    fn prepare(
        self,
        root: &Path,
        id: SessionId,
    ) -> anyhow::Result<(CommandBuilder, Option<std::path::PathBuf>)> {
        let mut command = match self.remote {
            Some(remote) if self.program == Program::Shell => remote.command(root)?,
            Some(_) => anyhow::bail!("Remote shells cannot be used with the TUI"),
            None => self.program.command(self.theme)?,
        };
        let handoff = if self.program == Program::Tui {
            command.arg("--desktop-pty");
            command.arg(id.to_string());
            if let Some(resume) = self.resume {
                command.arg("--desktop-session");
                command.arg(resume.to_string());
            }
            Some(handoff_path(id)?)
        } else {
            None
        };
        Ok((command, handoff))
    }
}

fn handoff_path(id: SessionId) -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::runtime_paths::resolve()?
        .data_dir
        .join(format!("desktop-tui-{id}")))
}

#[tauri::command]
pub(crate) fn tui_session<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    repository: String,
) -> Result<SessionId, String> {
    authorize(&webview, &page_key)?;
    let state = webview.state::<TerminalState>();
    let locked = state.lock();
    locked
        .sessions
        .get(&(Program::Tui, None))
        .filter(|s| s.id == id && s.repository == repository && s.pty.is_some())
        .ok_or_else(|| CLOSED.to_string())?;
    let path = handoff_path(id).map_err(|error| error.to_string())?;
    let file =
        std::fs::File::open(path).map_err(|_| "The TUI has not attached to a conversation yet.")?;
    serde_json::from_reader(file.take(64))
        .map_err(|_| "The TUI conversation could not be read.".into())
}

fn start<R: Runtime>(
    view: &Webview<R>,
    id: SessionId,
    repository: &str,
    size: PtySize,
    output: Channel,
    launch: Launch,
) -> anyhow::Result<()> {
    let root = selected_root(repository, crate::repository::selected_repository()?)?;
    let program = launch.program;
    let (command, handoff) = launch.prepare(Path::new(&root), id)?;
    let (tx, rx) = mpsc::sync_channel(BUFFER_SLOTS);
    for _ in 0..BUFFER_SLOTS {
        tx.send(())?;
    }
    let state = view.state::<TerminalState>();
    {
        let mut workbench = state.lock();
        let session = workbench
            .sessions
            .get_mut(&program.slot(id))
            .filter(|s| s.id == id)
            .ok_or_else(|| anyhow::anyhow!(CLOSED))?;
        let (pty, reader) = spawn_pty(&root, size, tx, command)?;
        session.pty = Some(pty);
        let handle = view.app_handle().clone();
        std::thread::Builder::new()
            .name("terminal-output".into())
            .spawn(move || {
                stream(reader, rx, output);
                handle.state::<TerminalState>().close_if(|s| s.id == id);
                if let Some(path) = handoff {
                    let _ = std::fs::remove_file(path);
                }
            })?;
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn terminal_open<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    repository: String,
    cols: u16,
    rows: u16,
    output: Channel,
    program: Option<Program>,
    remote: Option<Remote>,
    theme: Option<TuiTheme>,
    resume: Option<SessionId>,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    let state = webview.state::<TerminalState>();
    let program = program.unwrap_or_default();
    let previous = state.reserve(
        &page_key,
        program,
        Session {
            id,
            repository: repository.clone(),
            pty: None,
        },
    )?;
    let view = webview.clone();
    let result = tokio::task::spawn_blocking(move || {
        drop(previous);
        start(
            &view,
            id,
            &repository,
            size(cols, rows),
            output,
            Launch {
                remote,
                program,
                theme,
                resume,
            },
        )
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result.map_err(|error| error.to_string()));
    if result.is_err() {
        state.close_if(|s| s.id == id);
    }
    result
}

#[tauri::command]
pub(crate) async fn terminal_write<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    data: Vec<u8>,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    if data.len() > 16384 {
        return Err("Terminal input too large.".into());
    }
    let writer = webview
        .state::<TerminalState>()
        .with_pty(id, |pty| pty.writer.clone())?;
    tokio::task::spawn_blocking(move || {
        writer
            .lock()
            .map_err(|_| CLOSED.to_owned())?
            .write_all(&data)
            .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub(crate) fn terminal_resize<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    webview
        .state::<TerminalState>()
        .with_pty(id, |pty| pty.master.resize(size(cols, rows)))?
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub(crate) fn terminal_ack<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    webview.state::<TerminalState>().with_pty(id, |pty| {
        let _ = pty.credits.try_send(());
    })
}

#[tauri::command]
pub(crate) fn terminal_close<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    webview.state::<TerminalState>().close_if(|s| s.id == id);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reviewed_devcontainer_settings_only_publish_to_loopback() {
        let root = std::env::temp_dir();
        let options = |ports: Vec<u16>| Remote::DevContainer {
            target: "node:22".into(),
            read_only: true,
            ports,
        };
        let (program, args) = options(vec![3000, 8080]).arguments(&root).unwrap();
        assert_eq!(program, "docker");
        assert!(args[5].ends_with("dst=/workspace,readonly"));
        assert_eq!(
            &args[6..10],
            [
                "--publish",
                "127.0.0.1:3000:3000",
                "--publish",
                "127.0.0.1:8080:8080"
            ]
        );
        assert!(options(vec![22]).arguments(&root).is_err());
        assert!(options(vec![7777, 7777]).arguments(&root).is_err());
        assert!(options((3000..3009).collect()).arguments(&root).is_err());
        let raw = serde_json::json!({"kind":"devcontainer","target":"node:22","readOnly":true,"runArgs":["--privileged"]});
        assert!(serde_json::from_value::<Remote>(raw).is_err());
    }

    #[test]
    fn remote_arguments_are_literal_and_reject_options() {
        let root = std::env::temp_dir().join("demo app");
        for remote in [
            Remote::Ssh {
                target: "-Fconfig".into(),
                port: None,
            },
            Remote::Ssh {
                target: "user@-host".into(),
                port: None,
            },
            Remote::Docker {
                target: "--privileged".into(),
            },
            Remote::DevContainer {
                read_only: false,
                ports: vec![],
                target: "--mount".into(),
            },
        ] {
            assert!(remote.arguments(&root).is_err());
        }
        let (_, args) = Remote::DevContainer {
            read_only: false,
            ports: vec![],
            target: "node:22".into(),
        }
        .arguments(&root)
        .unwrap();
        assert_eq!(args[1], "--pull=never");
        assert_eq!(
            args[5],
            format!("type=bind,src={},dst=/workspace", root.display())
        );
        let (_, args) = Remote::Ssh {
            target: "user@build".into(),
            port: Some(2202),
        }
        .arguments(&root)
        .unwrap();
        assert_eq!(args, ["-t", "-p", "2202", "--", "user@build"]);
    }

    use super::*;

    #[test]
    fn only_the_bundled_page_and_debug_server_are_trusted() {
        let trusted = |url: &str| is_workbench_url(&tauri::Url::parse(url).unwrap());
        assert!(trusted("tauri://localhost/"));
        assert!(trusted("https://tauri.localhost/index.html"));
        assert_eq!(trusted("http://127.0.0.1:1420/"), cfg!(debug_assertions));
        for url in [
            "cody-sandbox://localhost/",
            "https://tauri.localhost.evil/",
            "tauri://localhost/plugin.html",
            "http://127.0.0.1:1421/",
        ] {
            assert!(!trusted(url));
        }
    }

    #[test]
    fn shell_and_tui_have_independent_lifetimes_and_page_ownership() {
        let state = TerminalState::default();
        let session = |id| Session {
            id,
            repository: "/repo".to_owned(),
            pty: None,
        };
        state.reset(Some("page".to_owned()));
        let shell = SessionId::new();
        let tui = SessionId::new();
        let next = SessionId::new();
        assert!(state
            .reserve("old", Program::Shell, session(shell))
            .is_err());
        state
            .reserve("page", Program::Shell, session(shell))
            .unwrap();
        assert!(state.reserve("page", Program::Tui, session(shell)).is_err());
        state.reserve("page", Program::Tui, session(tui)).unwrap();
        state.repository_changed("/repo");
        assert_eq!(state.lock().sessions.len(), 2);
        let replaced = state
            .reserve("page", Program::Tui, session(next))
            .unwrap()
            .unwrap();
        assert_eq!(replaced.id, tui);
        state.close_if(|s| s.id == tui);
        assert_eq!(state.lock().sessions.len(), 2);
        state.close_if(|s| s.id == shell);
        assert_eq!(state.lock().sessions[&(Program::Tui, None)].id, next);
        state.repository_changed("/other");
        assert!(state.lock().sessions.is_empty());
        state
            .reserve("page", Program::Shell, session(shell))
            .unwrap();
        state.reserve("page", Program::Tui, session(tui)).unwrap();
        state.lock().editor_dirty = true;
        state.reset(None);
        assert!(!state.lock().editor_dirty);
        assert!(state.lock().sessions.is_empty());
        assert!(state.lock().page.is_none());
    }

    #[test]
    fn multiple_shells_survive_checkout_changes_but_never_outlive_the_page() {
        let state = TerminalState::default();
        state.reset(Some("page".into()));
        for _ in 0..3 {
            assert!(state
                .reserve(
                    "page",
                    Program::Shell,
                    Session {
                        id: SessionId::new(),
                        repository: "/repo".into(),
                        pty: None
                    }
                )
                .unwrap()
                .is_none());
        }
        state.repository_changed("/other");
        assert_eq!(state.lock().sessions.len(), 3);
        state.reset(None);
        assert!(state.lock().sessions.is_empty());
    }

    #[test]
    fn selected_checkout_must_match_the_visible_repository() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().display().to_string();
        let selected = crate::RepositorySelection {
            path: path.clone(),
            name: "repo".into(),
            picked: None,
        };
        assert!(selected_root(&path, None).is_err());
        assert!(selected_root("/", Some(selected.clone())).is_err());
        assert_eq!(selected_root(&path, Some(selected)).unwrap(), path);
    }

    #[cfg(unix)]
    #[test]
    fn pty_round_trips_binary_io_and_resizes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().display().to_string();
        let mut command = CommandBuilder::new("/bin/sh");
        command.arg("-i");
        command.env_clear();
        command.env("HOME", &path);
        command.env("PS1", "READY>");
        command.env("PATH", "/bin:/usr/bin");
        let (credits, _) = mpsc::sync_channel(BUFFER_SLOTS);
        let (pty, reader) = spawn_pty(&path, size(80, 24), credits, command).unwrap();
        pty.master.resize(size(101, 31)).unwrap();
        assert_eq!(pty.master.get_size().unwrap(), size(101, 31));
        let (tx, rx) = mpsc::channel();
        let (ready, prompt) = mpsc::channel();
        let read = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            // Interactive shells can flush pending input while initializing the TTY.
            let mut reader = BufReader::new(reader);
            let mut bytes = Vec::new();
            reader.read_until(b'>', &mut bytes).unwrap();
            ready.send(()).unwrap();
            reader.read_to_end(&mut bytes).unwrap();
            let _ = tx.send(bytes);
        });
        prompt
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("shell prompt");
        pty.writer
            .lock()
            .unwrap()
            .write_all(b"pwd; stty size; printf '\\101\\102\\103\\n'; exit\n")
            .unwrap();
        let bytes = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("PTY closed");
        let output = String::from_utf8_lossy(&bytes);
        assert!(output.contains(&path), "{output}");
        assert!(output.contains("31 101"), "{output}");
        assert!(output.contains("ABC"), "{output}");
        read.join().unwrap();
    }
}

#[cfg(all(unix, test))]
mod tui_test;
