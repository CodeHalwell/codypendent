use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::{AcpAgentConfig, Agent, Client, ConnectTo};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinError, JoinHandle};

use crate::acp_client::AcpClientError;
use crate::poison::lock_recovering;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const STDERR_BYTES: usize = 64 * 1024;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
pub(crate) type Driver = Arc<Mutex<Option<JoinHandle<Result<(), AcpClientError>>>>>;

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
/// bookkeeping, but teardown is total: [`crate::acp_client::AcpClient::shutdown`]
/// and every error path abort every driver and kill every process ever
/// registered in the scope. Never hand one scope to two live connections —
/// give each connection its own (the daemon executor spawns a fresh scope
/// per run, and CLI/desktop sessions default to one).
#[derive(Debug, Clone, Default)]
pub struct AcpProcessScope(Arc<Mutex<ScopeState>>, Arc<tokio::sync::Mutex<()>>);

impl AcpProcessScope {
    pub(crate) fn track_driver(&self, driver: JoinHandle<Result<(), AcpClientError>>) -> Driver {
        let driver = Arc::new(Mutex::new(Some(driver)));
        lock_recovering(&self.0).drivers.push(driver.clone());
        driver
    }

    pub(crate) fn spawn(
        &self,
        config: &AcpAgentConfig,
        home: Option<Arc<crate::acp_google_home::GoogleHome>>,
    ) -> io::Result<(ChildStdout, ChildStdin, Process)> {
        let mut command = tokio::process::Command::new(config.command());
        command
            .args(config.arguments())
            .envs(config.environment())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let mut child = command.spawn()?;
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
            abort_driver(driver);
        }
        for process in &processes {
            process.stop();
        }
        let mut failure = None;
        for driver in drivers {
            if let Some(Err(error)) = join_driver(&driver).await {
                if !error.is_cancelled() {
                    failure = Some(io::Error::other(error));
                }
            }
        }
        for process in processes {
            process.wait().await?;
        }
        failure.map_or(Ok(()), Err)
    }
}

pub(crate) fn abort_driver(driver: &Driver) {
    if let Some(driver) = lock_recovering(driver).as_ref() {
        driver.abort();
    }
}

pub(crate) async fn join_driver(
    driver: &Driver,
) -> Option<Result<Result<(), AcpClientError>, JoinError>> {
    futures::future::poll_fn(|cx| {
        let mut owned = lock_recovering(driver);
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

async fn stderr_tail(mut stderr: tokio::process::ChildStderr) -> String {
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
    String::from_utf8_lossy(&tail).into_owned()
}

#[cfg(unix)]
async fn stop_and_reap(
    mut child: Child,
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
    tokio::select! {
        _ = &mut stop => {}
        observed = &mut terminated => { observed.map_err(io::Error::other)??; }
    }
    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    let _ = child.start_kill();
    child.wait().await
}

#[cfg(not(unix))]
async fn stop_and_reap(
    mut child: Child,
    mut stop: oneshot::Receiver<()>,
) -> io::Result<ExitStatus> {
    tokio::select! {
        _ = &mut stop => { let _ = child.start_kill(); child.wait().await }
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
        let protocol = self.inner.connect_to(client);
        tokio::pin!(protocol);
        tokio::select! {
            result = &mut protocol => finish_protocol(result, &process.0).await,
            exited = process.0.wait() => {
                process_exit(exited)?;
                tokio::time::timeout(SHUTDOWN_GRACE, protocol).await
                    .map_err(|_| agent_client_protocol::util::internal_error("ACP protocol did not drain after process exit"))?
            }
        }
    }
}

async fn finish_protocol(
    result: agent_client_protocol::Result<()>,
    process: &Process,
) -> agent_client_protocol::Result<()> {
    if result.is_ok() {
        if let Ok(exited) = tokio::time::timeout(SHUTDOWN_GRACE, process.wait()).await {
            return process_exit(exited);
        }
    }
    process.stop();
    let exited = process.wait().await;
    match (result, process_exit(exited)) {
        (Err(error), Err(exit)) => Err(agent_client_protocol::util::internal_error(format!(
            "{error}; {exit}"
        ))),
        (result, _) => result,
    }
}

fn process_exit(result: io::Result<ProcessExit>) -> agent_client_protocol::Result<()> {
    let exited = result.map_err(agent_client_protocol::util::internal_error)?;
    if exited.status.success() {
        return Ok(());
    }
    Err(agent_client_protocol::util::internal_error(format!(
        "ACP process exited with {}: {}",
        exited.status, exited.stderr
    )))
}
