use crate::{
    language_servers::project_runtime,
    terminal::developer_tools::{reviewed_test, Request, Runner},
    workspace_files::scan_directory,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    process::Command,
};

#[derive(Deserialize, Copy, Clone)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Named {
    Node,
    Npm,
    Python,
    Pytest,
    Rust,
    Go,
}

#[derive(Deserialize, Clone)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum Suite {
    Named(Named),
    Folder { suite: Named, path: String },
    Target { test: Request },
}

#[derive(Serialize)]
pub(super) struct Report {
    pub(super) passed: bool,
    pub(super) output: String,
}

fn command(root: &Path, suite: Named) -> Result<Command> {
    let (exe, args): (_, &[&str]) = match suite {
        Named::Node => ("node", &["--test", "--test-reporter=tap"]),
        Named::Npm => ("npm", &["test"]),
        Named::Python => ("python3", &["-m", "unittest", "discover"]),
        Named::Pytest => ("python3", &["-m", "pytest", "-q"]),
        Named::Rust => ("cargo", &["test", "--offline"]),
        Named::Go => ("go", &["test", "-json", "./..."]),
    };
    let mut command = project_runtime(root, exe)?;
    command.args(args);
    Ok(Command::from(command))
}

fn configure(work: &Path, suite: Suite) -> Result<(Command, Named)> {
    match suite {
        Suite::Named(suite) => Ok((command(work, suite)?, suite)),
        Suite::Folder { suite, path } => {
            scan_directory(work, &path)?;
            let cwd = work.join(path).canonicalize()?;
            ensure!(
                cwd.starts_with(work.canonicalize()?),
                "Select a project directory."
            );
            let mut cmd = command(work, suite)?;
            cmd.current_dir(cwd);
            Ok((cmd, suite))
        }
        Suite::Target { test } => {
            let (runner, cmd) = reviewed_test(work, test)?;
            let suite = match runner {
                Runner::Node => Named::Node,
                Runner::Unittest => Named::Python,
                Runner::Pytest => Named::Pytest,
                Runner::Vitest => Named::Npm,
                Runner::Cargo => Named::Rust,
            };
            Ok((Command::from(cmd), suite))
        }
    }
}

// Resolve before isolating HOME. Only the module cache crosses into the
// review process, never GOPATH or other settings from `go env -w`.
pub(super) fn go_module_cache(
    home: Option<&Path>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let value = |key: &str| env(key).filter(|v| !v.is_empty());
    if let Some(cache) = value("GOMODCACHE") {
        return Some(cache.into());
    }
    let config = match value("GOENV") {
        Some(file) if file == "off" => None,
        Some(file) => Some(PathBuf::from(file)),
        None => {
            #[cfg(target_os = "macos")]
            let dir = home.map(|p| p.join("Library/Application Support"));
            #[cfg(windows)]
            let dir = value("APPDATA").map(PathBuf::from);
            #[cfg(not(any(target_os = "macos", windows)))]
            let dir = value("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| home.map(|p| p.join(".config")));
            dir.map(|p| p.join("go/env"))
        }
    };
    let settings = config
        .filter(|p| p.is_absolute() && p.metadata().is_ok_and(|m| m.is_file() && m.len() <= 65536))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let saved = |prefix: &str| {
        settings
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix(prefix))
            .filter(|s| !s.is_empty())
            .map(OsString::from)
    };
    if let Some(cache) = saved("GOMODCACHE=") {
        return Some(cache.into());
    }
    let root = match value("GOPATH").or_else(|| saved("GOPATH=")) {
        Some(paths) => std::env::split_paths(&paths)
            .next()
            .filter(|p| !p.as_os_str().is_empty())?,
        None => home?.join("go"),
    };
    Some(root.join("pkg/mod"))
}

fn append_tail(output: &mut Vec<u8>, bytes: &[u8]) {
    output.extend_from_slice(bytes);
    if output.len() > 32768 {
        output.drain(..output.len() - 32768);
    }
}

async fn tail(mut stream: impl AsyncRead + Unpin) -> Result<String> {
    let mut buffer = [0u8; 8192];
    let mut output = Vec::new();
    loop {
        let size = stream.read(&mut buffer).await?;
        if size == 0 {
            break;
        }
        append_tail(&mut output, &buffer[..size]);
    }
    Ok(String::from_utf8_lossy(&output).to_string())
}

// A Go package passes even if every test skipped. Inspect each stdout
// event before truncating the user-facing log, ignoring package summaries.
pub(super) async fn go_output(stream: impl AsyncRead + Unpin) -> Result<(String, bool)> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Event {
        action: String,
        test: Option<String>,
        output: Option<String>,
    }

    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    let mut output = Vec::new();
    let mut passed = false;
    let mut oversized = false;
    loop {
        line.clear();
        let size = (&mut reader)
            .take(65536)
            .read_until(b'\n', &mut line)
            .await?;
        if size == 0 {
            break;
        }
        if !line.ends_with(b"\n") {
            // Bound memory and never interpret fragments as separate events.
            oversized = true;
            continue;
        }
        if std::mem::take(&mut oversized) {
            continue;
        }
        if let Ok(event) = serde_json::from_slice::<Event>(&line) {
            passed |= event.action == "pass" && event.test.is_some_and(|name| !name.is_empty());
            if let Some(text) = event.output {
                append_tail(&mut output, text.as_bytes());
            }
        }
    }
    Ok((String::from_utf8_lossy(&output).into_owned(), passed))
}

fn positive(line: &str, prefix: &str) -> bool {
    line.strip_prefix(prefix)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| n > 0)
}

fn passed_count(line: &str) -> bool {
    let mut previous = "";
    for word in line.split_whitespace() {
        if word.trim_end_matches(',') == "passed" && positive(previous, "") {
            return true;
        }
        previous = word;
    }
    false
}

fn node_pass(line: &str) -> bool {
    positive(line, "# pass ") || positive(line, "ℹ pass ")
}

fn had_tests(suite: Named, output: &str, go_passed: bool) -> bool {
    let lines = || output.lines().map(str::trim);
    match suite {
        Named::Python => {
            codypendent_runtime::build_checks::observed_suite("python3 -m unittest", output)
                == Some(true)
        }
        Named::Node => lines().any(node_pass),
        Named::Rust => lines().any(|s| positive(s, "test result: ok. ")),
        Named::Go => go_passed,
        Named::Pytest => lines().any(passed_count),
        Named::Npm => lines().any(|s| {
            node_pass(s)
                || passed_count(s)
                || (s.starts_with("ok ")
                    && !s.contains("# SKIP")
                    && !s.contains("# TODO")
                    && !s.ends_with('{'))
        }),
    }
}

pub(super) async fn run(work: &Path, suite: Suite) -> Result<Report> {
    let home = tempfile::tempdir()?;
    let (mut command, runner) = configure(work, suite)?;
    if matches!(runner, Named::Go) {
        command.env("GOENV", "off");
        if let Some(cache) =
            go_module_cache(std::env::home_dir().as_deref(), |k| std::env::var_os(k))
        {
            command.env("GOMODCACHE", std::path::absolute(cache)?);
        }
    }
    if matches!(runner, Named::Rust) {
        // Offline Cargo and its toolchain proxy must resolve their caches
        // against the original home, even for a single test launched via Node.
        for (key, default) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
            let location = std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map(std::path::absolute)
                .transpose()?
                .or_else(|| std::env::home_dir().map(|home| home.join(default)));
            if let Some(path) = location {
                command.env(key, path);
            }
        }
    }
    if matches!(runner, Named::Npm | Named::Node) {
        command
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false");
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .env("CI", "true")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GOPROXY", "off")
        .env("HOME", home.path())
        .env("TMPDIR", home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Could not launch the selected test runner.")?;
    let stdout = child.stdout.take().context("Missing test output.")?;
    let stderr = child.stderr.take().context("Missing test errors.")?;
    #[cfg(unix)]
    let pid = child
        .id()
        .and_then(|pid| rustix::process::Pid::from_raw(pid as i32));
    let read_stdout = async {
        if matches!(runner, Named::Go) {
            go_output(stdout).await
        } else {
            Ok((tail(stdout).await?, false))
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(120), async {
        tokio::join!(child.wait(), read_stdout, tail(stderr))
    })
    .await;
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let (status, out, err) = result.context("Tests stopped after 120 seconds.")?;
    let status = status?;
    let (out, go_passed) = out?;
    let output = format!("{out}\n{}\n{status}", err?);
    let passed = status.success() && had_tests(runner, &output, go_passed);
    let output =
        if !passed && (status.success() || output.lines().any(|s| s.starts_with("Ran 0 tests "))) {
            format!("No passing tests were detected. Choose a different test command.\n{output}")
        } else {
            output
        };
    Ok(Report { passed, output })
}
