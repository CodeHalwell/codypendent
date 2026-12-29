use crate::{
    language_servers::project_runtime,
    terminal::developer_tools::{reviewed_test, Request, Runner},
    workspace_files::scan_directory,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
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
        Named::Go => ("go", &["test", "./..."]),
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

async fn tail(mut stream: impl AsyncRead + Unpin) -> Result<String> {
    let mut buffer = [0u8; 8192];
    let mut output = Vec::new();
    loop {
        let size = stream.read(&mut buffer).await?;
        if size == 0 {
            break;
        }
        output.extend_from_slice(&buffer[..size]);
        if output.len() > 32768 {
            output.drain(..output.len() - 32768);
        }
    }
    Ok(String::from_utf8_lossy(&output).to_string())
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

fn had_tests(suite: Named, output: &str) -> bool {
    let lines = || output.lines().map(str::trim);
    match suite {
        Named::Python => {
            codypendent_runtime::build_checks::observed_suite("python3 -m unittest", output)
                == Some(true)
        }
        Named::Node => lines().any(node_pass),
        Named::Rust => lines().any(|s| positive(s, "test result: ok. ")),
        Named::Go => lines().any(|s| s.starts_with("ok") && !s.contains("[no tests to run]")),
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
    let result = tokio::time::timeout(Duration::from_secs(120), async {
        tokio::join!(child.wait(), tail(stdout), tail(stderr))
    })
    .await;
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let (status, out, err) = result.context("Tests stopped after 120 seconds.")?;
    let status = status?;
    let output = format!("{}\n{}\n{}", out?, err?, status);
    let passed = status.success() && had_tests(runner, &output);
    let output =
        if !passed && (status.success() || output.lines().any(|s| s.starts_with("Ran 0 tests "))) {
            format!("No tests were detected. Choose a different test command.\n{output}")
        } else {
            output
        };
    Ok(Report { passed, output })
}
