use std::io;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::{Agent, Client, ConnectTo};
use agent_framework_sandbox::{BoxedRead, BoxedWrite, LaunchSpec};
#[cfg(unix)]
use agent_framework_sandbox::{
    ExecutionBoundary, LocalProcessBoundary, OwnedProcess, ShutdownPolicy,
};
use tokio::io::AsyncReadExt;
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinError, JoinHandle};

use crate::acp_client::AcpClientError;
use crate::poison::lock_recovering;

#[cfg(target_os = "macos")]
mod detached;
#[cfg(all(test, target_os = "macos"))]
mod detached_tests;

// Allow for the framework's bounded force and reap windows. Only a
// surviving detached hook incurs the additional grace on macOS.
const SHUTDOWN_TIMEOUT: Duration =
    Duration::from_secs(if cfg!(target_os = "macos") { 20 } else { 11 });
pub(crate) const STDERR_BYTES: usize = 64 * 1024;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
// Allow the two-second close RPC, then leave room for stdin EOF, group
// teardown and the bounded stderr drain within the outer shutdown budget.
const DRIVER_GRACE: Duration = Duration::from_millis(2600);
// Some adapters give their own stdio server two seconds to quit on EOF.
// The SDK can drop the transport future as soon as the session callback
// returns, so the child supervisor owns this grace period.
const EXIT_GRACE: Duration = Duration::from_millis(2250);

#[derive(Clone, Debug)]
pub(crate) struct Driver {
    task: Arc<Mutex<Option<JoinHandle<Result<(), AcpClientError>>>>>,
    close: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl Driver {
    // Separate from the bounded prompt queue so even a busy turn can close.
    pub(crate) fn request_close(&self) -> bool {
        lock_recovering(&self.close)
            .take()
            .is_some_and(|tx| tx.send(()).is_ok())
    }
}

#[derive(Debug, Clone)]
struct ProcessExit {
    status: ExitStatus,
    stderr: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Process {
    stop: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    exited: watch::Receiver<Option<Result<ProcessExit, String>>>,
}

impl Process {
    fn stop(&self) {
        if let Some(stop) = lock_recovering(&self.stop).take() {
            let _ = stop.send(());
        }
    }

    async fn wait(&self) -> io::Result<ProcessExit> {
        let mut exited = self.exited.clone();
        loop {
            if let Some(result) = exited.borrow_and_update().clone() {
                return result.map_err(io::Error::other);
            }
            exited.changed().await.map_err(io::Error::other)?;
        }
    }

    pub(crate) async fn failure_diagnostic(&self) -> io::Result<Option<String>> {
        let exited = self.wait().await?;
        if exited.status.success() || (exited.stderr.is_empty() && exited.status.code().is_none()) {
            return Ok(None);
        }
        Ok(Some(format!(
            "ACP process exited with {}: {}",
            exited.status, exited.stderr
        )))
    }
}

struct StopOnDrop(Process);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

#[derive(Debug, Default)]
struct ScopeState {
    processes: Vec<Process>,
    drivers: Vec<Driver>,
}

/// The process/driver scope ONE ACP connection owns. Cloneable for
/// bookkeeping. Shutdown lets the adapter retire its own session and helpers
/// before forcing down any remaining driver and owned process group.
/// Never hand one scope to two live connections —
/// give each connection its own (the daemon executor spawns a fresh scope
/// per run, and CLI/desktop sessions default to one).
#[derive(Debug, Clone, Default)]
pub struct AcpProcessScope(Arc<Mutex<ScopeState>>, Arc<tokio::sync::Mutex<()>>);

impl AcpProcessScope {
    pub(crate) fn track_driver(
        &self,
        driver: JoinHandle<Result<(), AcpClientError>>,
        close: oneshot::Sender<()>,
    ) -> Driver {
        let driver = Driver {
            task: Arc::new(Mutex::new(Some(driver))),
            close: Arc::new(Mutex::new(Some(close))),
        };
        lock_recovering(&self.0).drivers.push(driver.clone());
        driver
    }

    pub(crate) async fn spawn(
        &self,
        spec: LaunchSpec,
        home: Option<Arc<crate::acp_google_home::GoogleHome>>,
    ) -> io::Result<(BoxedRead, BoxedWrite, Process)> {
        #[cfg(unix)]
        let (child, stdout, stdin, stderr) = {
            let mut child = LocalProcessBoundary::new().spawn(spec).await?;
            let stdout = child
                .take_stdout()
                .ok_or_else(|| io::Error::other("ACP stdout missing"))?;
            let stdin = child
                .take_stdin()
                .ok_or_else(|| io::Error::other("ACP stdin missing"))?;
            let stderr = child
                .take_stderr()
                .ok_or_else(|| io::Error::other("ACP stderr missing"))?;
            (child, stdout, stdin, stderr)
        };
        #[cfg(not(unix))]
        let (child, stdout, stdin, stderr) = spawn_hidden(spec)?;
        let (stop, stopping) = oneshot::channel();
        let (finished, exited) = watch::channel(None);
        let process = Process {
            stop: Arc::new(Mutex::new(Some(stop))),
            exited,
        };
        lock_recovering(&self.0).processes.push(process.clone());
        tokio::spawn(async move {
            let _home = home;
            let mut stderr = tokio::spawn(stderr_tail(stderr));
            let result = stop_and_reap(child, stopping).await;
            let tail = match tokio::time::timeout(Duration::from_millis(500), &mut stderr).await {
                Ok(Ok(tail)) => tail,
                _ => {
                    stderr.abort();
                    String::new()
                }
            };
            let result = result
                .map(|status| ProcessExit {
                    status,
                    stderr: tail,
                })
                .map_err(|error| error.to_string());
            let _ = finished.send(Some(result));
        });
        Ok((stdout, stdin, process))
    }

    pub async fn shutdown(&self) -> io::Result<()> {
        tokio::time::timeout(SHUTDOWN_TIMEOUT, async {
            let _serial = self.1.lock().await;
            self.shutdown_owned().await
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ACP shutdown timed out"))?
    }

    async fn shutdown_owned(&self) -> io::Result<()> {
        let (drivers, processes) = {
            let state = lock_recovering(&self.0);
            (state.drivers.clone(), state.processes.clone())
        };
        for driver in &drivers {
            driver.request_close();
        }
        let deadline = tokio::time::Instant::now() + DRIVER_GRACE;
        let mut failure = None;
        for driver in drivers {
            let joined = match tokio::time::timeout_at(deadline, join_driver(&driver)).await {
                Ok(result) => result,
                Err(_) => {
                    abort_driver(&driver);
                    join_driver(&driver).await
                }
            };
            if let Some(Err(error)) = joined {
                if !error.is_cancelled() {
                    failure = Some(io::Error::other(error));
                }
            }
        }
        for process in &processes {
            process.stop();
        }
        for process in processes {
            process.wait().await?;
        }
        failure.map_or(Ok(()), Err)
    }
}

pub(crate) fn abort_driver(driver: &Driver) {
    if let Some(driver) = lock_recovering(&driver.task).as_ref() {
        driver.abort();
    }
}

pub(crate) async fn join_driver(
    driver: &Driver,
) -> Option<Result<Result<(), AcpClientError>, JoinError>> {
    futures::future::poll_fn(|cx| {
        let mut owned = lock_recovering(&driver.task);
        let Some(driver) = owned.as_mut() else {
            return std::task::Poll::Ready(None);
        };
        match std::future::Future::poll(std::pin::Pin::new(driver), cx) {
            std::task::Poll::Ready(result) => {
                owned.take();
                std::task::Poll::Ready(Some(result))
            }
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    })
    .await
}

async fn stderr_tail(mut stderr: BoxedRead) -> String {
    let mut tail = Vec::new();
    let mut buffer = [0; 4096];
    while let Ok(read) = stderr.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        tail.extend_from_slice(&buffer[..read]);
        if tail.len() > STDERR_BYTES {
            tail.drain(..tail.len() - STDERR_BYTES);
        }
    }
    // Replacing invalid bytes can expand the decoded tail beyond the byte limit.
    let decoded = String::from_utf8_lossy(&tail);
    let start = decoded.ceil_char_boundary(decoded.len().saturating_sub(STDERR_BYTES));
    decoded[start..].to_owned()
}

#[cfg(unix)]
async fn stop_and_reap(
    mut child: OwnedProcess,
    mut stop: oneshot::Receiver<()>,
) -> io::Result<ExitStatus> {
    let raw = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .ok_or_else(|| io::Error::other("ACP child identity missing"))?;
    let pid = rustix::process::Pid::from_raw(raw)
        .ok_or_else(|| io::Error::other("ACP child identity invalid"))?;
    let mut terminated = tokio::task::spawn_blocking(move || {
        let options =
            rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT;
        loop {
            match rustix::process::waitid(rustix::process::WaitId::Pid(pid), options) {
                Ok(Some(_)) => return Ok(()),
                Ok(None) | Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(io::Error::from_raw_os_error(error.raw_os_error())),
            }
        }
    });
    let wait = async {
        tokio::select! {
            _ = &mut stop => {
                if let Ok(observed) = tokio::time::timeout(EXIT_GRACE, &mut terminated).await {
                    observed.map_err(io::Error::other)??;
                }
            }
            observed = &mut terminated => { observed.map_err(io::Error::other)??; }
        }
        Ok::<_, io::Error>(())
    };
    #[cfg(target_os = "macos")]
    let helpers = {
        let mut helpers = detached::Helpers::new(raw as u32);
        tokio::pin!(wait);
        loop {
            helpers.sample();
            tokio::select! {
                result = &mut wait => { result?; break helpers; }
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    };
    #[cfg(not(target_os = "macos"))]
    wait.await?;
    // WNOWAIT above leaves the leader unreaped so the framework can still
    // prove group ownership. We already allowed the exit grace while
    // sampling detached hooks, including after the adapter received EOF.
    let report = child
        .shutdown(&ShutdownPolicy {
            exit_grace: Duration::ZERO,
            term_grace: Duration::from_millis(150),
        })
        .await;
    // On macOS the framework owns the group only. The libproc pass is
    // still required for Codex hooks that left it.
    #[cfg(target_os = "macos")]
    helpers.finish().await?;
    shutdown_status(report)
}

#[cfg(unix)]
fn shutdown_status(report: agent_framework_sandbox::ShutdownReport) -> io::Result<ExitStatus> {
    if !report.survivors.is_empty() {
        return Err(io::Error::other(format!(
            "{} ACP processes survived shutdown",
            report.survivors.len()
        )));
    }
    #[cfg(target_os = "linux")]
    if !report.verified {
        return Err(io::Error::other(
            "cannot verify ACP process cleanup through /proc",
        ));
    }
    report
        .exit_status
        .ok_or_else(|| io::Error::other("ACP process was not reaped"))
}

// The framework's Windows launcher has no CREATE_NO_WINDOW setting.
// Preserve the hidden console and apply the same launch spec on Windows.
#[cfg(not(unix))]
fn spawn_hidden(
    spec: LaunchSpec,
) -> io::Result<(tokio::process::Child, BoxedRead, BoxedWrite, BoxedRead)> {
    use std::process::Stdio;
    let mut command = tokio::process::Command::new(spec.program);
    for key in spec.env_remove {
        command.env_remove(key);
    }
    if let Some(cwd) = spec.cwd {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .args(spec.args)
        .envs(spec.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("ACP stdout missing"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("ACP stdin missing"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("ACP stderr missing"))?;
    Ok((child, Box::pin(stdout), Box::pin(stdin), Box::pin(stderr)))
}

#[cfg(not(unix))]
async fn stop_and_reap(
    mut child: tokio::process::Child,
    mut stop: oneshot::Receiver<()>,
) -> io::Result<ExitStatus> {
    tokio::select! {
        _ = &mut stop => {
            if let Ok(status) = tokio::time::timeout(EXIT_GRACE, child.wait()).await {
                return status;
            }
            let _ = child.start_kill();
            child.wait().await
        }
        status = child.wait() => status,
    }
}

pub(crate) fn owned_transport<T: ConnectTo<Client>>(
    inner: T,
    process: Process,
) -> impl ConnectTo<Client> {
    OwnedTransport {
        inner,
        stop: StopOnDrop(process),
    }
}

struct OwnedTransport<T> {
    inner: T,
    stop: StopOnDrop,
}

impl<T: ConnectTo<Client>> ConnectTo<Client> for OwnedTransport<T> {
    async fn connect_to(self, client: impl ConnectTo<Agent>) -> agent_client_protocol::Result<()> {
        let process = self.stop;
        // Drop the writer before waiting for the adapter to react to EOF.
        let result = {
            let protocol = self.inner.connect_to(client);
            tokio::pin!(protocol);
            tokio::select! {
                result = &mut protocol => result,
                exited = process.0.wait() => {
                    process_exit(exited)?;
                    return tokio::time::timeout(SHUTDOWN_GRACE, protocol).await
                        .map_err(|_| agent_client_protocol::Error::internal_error().data("ACP protocol did not drain after process exit"))?;
                }
            }
        };
        finish_protocol(result, &process.0).await
    }
}

async fn finish_protocol(
    result: agent_client_protocol::Result<()>,
    process: &Process,
) -> agent_client_protocol::Result<()> {
    process.stop();
    let exited = process.wait().await;
    match (result, process_exit(exited)) {
        (Err(error), Err(exit)) => {
            Err(agent_client_protocol::Error::internal_error().data(format!("{error}; {exit}")))
        }
        (Ok(()), exit) => exit,
        (result, _) => result,
    }
}

fn process_exit(result: io::Result<ProcessExit>) -> agent_client_protocol::Result<()> {
    let exited = result.map_err(agent_client_protocol::Error::into_internal_error)?;
    if exited.status.success() {
        return Ok(());
    }
    Err(agent_client_protocol::Error::internal_error().data(format!(
        "ACP process exited with {}: {}",
        exited.status, exited.stderr
    )))
}

#[cfg(all(test, unix))]
mod tests {
    use super::shutdown_status;
    use agent_framework_sandbox::{ProcessIdentity, ShutdownReport};
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    #[test]
    fn missing_status_or_surviving_worker_fails_shutdown() {
        let mut report = ShutdownReport {
            verified: true,
            ..ShutdownReport::default()
        };
        assert!(shutdown_status(report.clone()).is_err());
        report.exit_status = Some(ExitStatus::from_raw(0));
        assert!(shutdown_status(report.clone()).unwrap().success());
        report.survivors.push(ProcessIdentity {
            pid: 123,
            start_time: Some(456),
            name: None,
        });
        assert!(shutdown_status(report).is_err());
    }
}
