use super::{catalog::Runner, Action};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    process::{Command, Stdio},
    time::Duration,
};
use tauri::ipc::Channel;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin},
    sync::mpsc,
};

const OUTPUT_LIMIT: u64 = 2 * 1024 * 1024;
struct Process(Child);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Ordinary,
    Debug,
    Profile,
}

impl From<&super::Request> for Mode {
    fn from(value: &super::Request) -> Self {
        match value {
            super::Request::Debug { .. } => Self::Debug,
            super::Request::Profile { .. } => Self::Profile,
            _ => Self::Ordinary,
        }
    }
}

#[derive(Deserialize, serde::Serialize)]
struct Hotspot {
    path: String,
    name: String,
    line: usize,
    count: usize,
    own: f64,
    total: f64,
}

#[derive(Deserialize, serde::Serialize)]
struct Profile {
    truncated: bool,
    rows: Vec<Hotspot>,
}

fn profile_event(message: &str) -> Result<Value> {
    let profile: Profile = serde_json::from_str(message).context("Invalid CPU profile")?;
    ensure!(profile.rows.len() <= 120, "Too many profiling results");
    for row in &profile.rows {
        let path = std::path::Path::new(&row.path);
        ensure!(
            row.line > 0
                && !row.path.is_empty()
                && !row.path.chars().any(char::is_control)
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                && row.own >= 0.0
                && row.total >= 0.0,
            "Invalid profiling location"
        );
    }
    Ok(json!({"kind":"profile","profile":profile}))
}

impl Drop for Process {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self
            .0
            .id()
            .and_then(|pid| rustix::process::Pid::from_raw(pid as i32))
        {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

#[derive(Deserialize, serde::Serialize)]
struct Paused {
    frames: Vec<Frame>,
}
#[derive(Deserialize, serde::Serialize)]
struct Frame {
    path: String,
    line: usize,
    name: String,
    variables: Vec<Variable>,
    #[serde(default)]
    watches: Vec<Variable>,
}
#[derive(Deserialize, serde::Serialize)]
struct Variable {
    name: String,
    value: String,
}

async fn control(stdin: Option<&mut ChildStdin>, action: Option<Action>) -> Result<()> {
    let command = match action {
        Some(Action::Continue) => "continue\n",
        Some(Action::Into) => "into\n",
        Some(Action::Next) => "next\n",
        Some(Action::Out) => "out\n",
        _ => bail!("Stopped"),
    };
    stdin
        .context("This run has no debugger control pipe")?
        .write_all(command.as_bytes())
        .await?;
    Ok(())
}

fn passed(line: &str, runner: Option<Runner>) -> bool {
    match runner {
        Some(Runner::Node) => line
            .strip_prefix("# pass ")
            .and_then(|count| count.trim().parse::<usize>().ok())
            .is_some_and(|n| n > 0),
        Some(Runner::Vitest) => {
            line.trim_start().starts_with("ok ")
                && !line.contains("# SKIP")
                && !line.contains("# TODO")
                && !line.trim_end().ends_with('{')
        }
        _ => true,
    }
}

async fn stream(
    reader: impl AsyncRead + Unpin,
    mode: Mode,
    runner: Option<Runner>,
    events: &Channel<Value>,
) -> Result<bool> {
    let mut input = BufReader::new(reader.take(OUTPUT_LIMIT));
    let mut buffer = Vec::new();
    let mut lines = 0;
    let mut confirmed = !matches!(runner, Some(Runner::Node | Runner::Vitest));
    while input.read_until(b'\n', &mut buffer).await? > 0 {
        lines += 1;
        ensure!(lines <= 12_000, "Stopped after 12,000 lines of output");
        let line = String::from_utf8_lossy(&buffer);
        confirmed |= passed(&line, runner);
        if let Some(msg) = line
            .strip_prefix("@@CODY_PROFILE@@")
            .filter(|_| mode == Mode::Profile)
        {
            events.send(profile_event(msg)?)?;
        } else if let Some(msg) = line
            .strip_prefix("@@CODY@@")
            .filter(|_| mode == Mode::Debug)
        {
            let stopped: Paused = serde_json::from_str(msg).context("Invalid debugger frame")?;
            ensure!(
                !stopped.frames.is_empty() && stopped.frames.len() <= 16,
                "Invalid call stack"
            );
            events.send(json!({"kind":"paused","frames":stopped.frames}))?;
        } else {
            events.send(json!({"kind":"output","text":line}))?;
        }
        buffer.clear();
    }
    ensure!(input.get_ref().limit() > 0, "Stopped after 2 MiB of output");
    Ok(confirmed)
}

pub(super) async fn run(
    command: Command,
    runner: Option<Runner>,
    mode: Mode,
    mut rx: mpsc::Receiver<Action>,
    events: Channel<Value>,
) -> Result<()> {
    ensure!(!rx.is_closed(), "Stopped");
    let debug = mode == Mode::Debug;
    let mut command = tokio::process::Command::from(command);
    let mut child = Process(
        command
            .kill_on_drop(true)
            .stdin(if debug { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    let stdout = child.0.stdout.take().context("Missing output pipe")?;
    let stderr = child.0.stderr.take().context("Missing diagnostics pipe")?;
    let mut stdin = child.0.stdin.take();
    let output = async {
        let (confirmed, _) = tokio::try_join!(
            stream(stdout, mode, runner, &events),
            stream(stderr, Mode::Ordinary, None, &events)
        )?;
        let status = child.0.wait().await?;
        ensure!(
            !status.success() || confirmed,
            "The runner reported no passing tests. Check the selected name and skipped cases."
        );
        Ok::<_, anyhow::Error>(status)
    };
    tokio::pin!(output);
    let timeout = tokio::time::sleep(Duration::from_secs(if debug { 1800 } else { 300 }));
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            result=&mut output=>{
                let status=result?;
                events.send(json!({"kind":"exit","ok":status.success(),"code":status.code()}))?;
                return Ok(());
            },
            action=rx.recv()=>control(stdin.as_mut(),action).await?,
            _=&mut timeout=>bail!("The run reached its time limit"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::profile_event;
    use serde_json::json;

    #[test]
    fn profile_locations_are_relative_to_the_checkout() {
        let mut data = json!({"rows":[{"path":"src/work.py","name":"work","line":1,"count":3,"own":0.03,"total":1.0}],"truncated":false});
        assert!(profile_event(&data.to_string()).is_ok());
        for path in ["../outside.py", "/absolute.py", "", "src/../outside.py"] {
            data["rows"][0]["path"] = json!(path);
            assert!(profile_event(&data.to_string()).is_err());
        }
    }
}
