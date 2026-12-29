//! Read-only inspections, never user-supplied shell or CLI fragments.
mod catalog;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "engine", deny_unknown_fields)]
pub(crate) enum Inspection {
    Server {
        backend: catalog::Backend,
        action: catalog::Report,
        port: u16,
        database: String,
    },
    Docker {
        action: Docker,
        context: String,
        target: String,
    },
    Kubernetes {
        action: Kubernetes,
        context: String,
        namespace: String,
        target: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Docker {
    Contexts,
    Containers,
    Networks,
    Volumes,
    Stats,
    Details,
    Logs,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kubernetes {
    Contexts,
    Namespaces,
    Pods,
    Deployments,
    Services,
    Events,
    Usage,
    Details,
    Logs,
}

#[derive(Serialize)]
pub(crate) struct Output {
    command: Vec<String>,
    stdout: String,
    stderr: String,
}

fn name(value: &str, context: bool) -> Result<&str> {
    ensure!(
        value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            && value.len() <= 253
            && value.bytes().all(|b| b.is_ascii_alphanumeric()
                || b"._-".contains(&b)
                || context && b":@/".contains(&b)),
        "Enter a valid context, namespace or resource name"
    );
    Ok(value)
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

impl Docker {
    fn arguments(&self, context: &str, target: &str) -> Result<Vec<String>> {
        if matches!(self, Self::Contexts) {
            return Ok(args(&["docker", "context", "ls", "--format", "{{.Name}}"]));
        }
        let mut cmd = args(&["docker", "--context", name(context, true)?]);
        cmd.extend(match self {
            Self::Containers => args(&["ps", "--all", "--format", "{{.Names}}\t{{.Image}}\t{{.Status}}\t{{.Ports}}"]),
            Self::Networks => args(&["network", "ls", "--format", "{{.Name}}\t{{.Driver}}\t{{.Scope}}"]),
            Self::Volumes => args(&["volume", "ls", "--format", "{{.Name}}\t{{.Driver}}"]),
            Self::Stats => args(&["stats", "--no-stream", "--format", "{{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.NetIO}}"]),
            Self::Details => args(&["container", "inspect", "--format",
                "Name {{.Name}}\nImage {{.Config.Image}}\nState {{.State.Status}}\nStarted {{.State.StartedAt}}\nRestarts {{.RestartCount}}\nPorts {{json .NetworkSettings.Ports}}",
                name(target, false)?]),
            Self::Logs => args(&["logs", "--timestamps", "--tail", "150", name(target, false)?]),
            Self::Contexts => unreachable!(),
        });
        Ok(cmd)
    }
}

impl Kubernetes {
    fn arguments(&self, context: &str, namespace: &str, target: &str) -> Result<Vec<String>> {
        if matches!(self, Self::Contexts) {
            return Ok(args(&["kubectl", "config", "get-contexts", "-o", "name"]));
        }
        let mut cmd = args(&[
            "kubectl",
            "--context",
            name(context, true)?,
            "--request-timeout=12s",
        ]);
        if !matches!(self, Self::Namespaces) {
            cmd.extend(args(&["--namespace", name(namespace, false)?]));
        }
        cmd.extend(match self {
            Self::Namespaces => args(&["get", "namespaces", "-o", "jsonpath={range .items[*]}{.metadata.name}{\"\\n\"}{end}"]),
            Self::Pods => args(&["get", "pods", "-o", "jsonpath={range .items[*]}{.metadata.name}{\"\\t\"}{.status.phase}{\"\\t\"}{.spec.nodeName}{\"\\t\"}{.spec.containers[*].image}{\"\\n\"}{end}"]),
            Self::Deployments => args(&["get", "deployments"]),
            Self::Services => args(&["get", "services"]),
            Self::Events => args(&["get", "events", "--sort-by=.metadata.creationTimestamp"]),
            Self::Usage => args(&["top", "pods", "--containers"]),
            Self::Details => args(&["get", "pod", name(target, false)?, "-o", "wide"]),
            Self::Logs => args(&["logs", name(target, false)?, "--all-containers=true", "--prefix", "--tail=150", "--limit-bytes=65536"]),
            Self::Contexts => unreachable!(),
        });
        Ok(cmd)
    }
}

impl Inspection {
    fn command(&self) -> Result<Vec<String>> {
        match self {
            Self::Server {
                backend,
                action,
                port,
                database,
            } => backend.arguments(action, *port, database),
            Self::Docker {
                action,
                context,
                target,
            } => action.arguments(context, target),
            Self::Kubernetes {
                action,
                context,
                namespace,
                target,
            } => action.arguments(context, namespace, target),
        }
    }
}

async fn read(reader: impl AsyncRead + Unpin) -> Result<String> {
    const LIMIT: u64 = 512 * 1024;
    let mut bytes = Vec::new();
    reader.take(LIMIT + 1).read_to_end(&mut bytes).await?;
    ensure!(
        bytes.len() <= LIMIT as usize,
        "Output exceeded 512 KiB. Narrow your inspection."
    );
    Ok(String::from_utf8_lossy(&bytes)
        .chars()
        .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
        .collect())
}

fn prepare(root: &Path, command: &[String]) -> Result<tokio::process::Command> {
    let mut cli = crate::language_servers::project_runtime(root, &command[0])?;
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .context("Cannot locate your home folder")?;
    cli.current_dir(home)
        .args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cli.into())
}

async fn run(mut cli: tokio::process::Command) -> Result<(String, String)> {
    let mut child = cli.kill_on_drop(true).spawn()?;
    let stdout = child.stdout.take().context("No output pipe")?;
    let stderr = child.stderr.take().context("No error pipe")?;
    let (stdout, stderr, status) = tokio::try_join!(read(stdout), read(stderr), async {
        child.wait().await.context("Inspection interrupted")
    })?;
    ensure!(
        status.success(),
        "Inspection failed ({status}) {}",
        stderr.trim()
    );
    Ok((stdout, stderr))
}

#[tauri::command]
pub(crate) async fn inspect_resources<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    request: Inspection,
    confirmed: Option<Vec<String>>,
) -> Result<Output, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let command = request.command().map_err(|err| err.to_string())?;
    let Some(expected) = confirmed else {
        return Ok(Output {
            command,
            stdout: String::new(),
            stderr: String::new(),
        });
    };
    if expected != command {
        return Err("The inspection changed. Review it again.".into());
    }
    let argv = command.clone();
    let cli =
        crate::workspace_files::in_repository(repository, move |root| prepare(root, &argv)).await?;
    crate::terminal::authorize(&webview, &page_key)?;
    let (stdout, stderr) = tokio::time::timeout(Duration::from_secs(20), run(cli))
        .await
        .map_err(|_| "Inspection timed out after 20 seconds")?
        .map_err(|err| err.to_string())?;
    crate::terminal::authorize(&webview, &page_key)?;
    Ok(Output {
        command,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_routes_are_read_only_and_scope_targets() {
        let cmd = Kubernetes::Logs
            .arguments("user@team", "dev", "app-12")
            .unwrap();
        assert_eq!(
            &cmd[..8],
            [
                "kubectl",
                "--context",
                "user@team",
                "--request-timeout=12s",
                "--namespace",
                "dev",
                "logs",
                "app-12"
            ]
        );
        assert!(cmd.contains(&"--limit-bytes=65536".into()));
        for bad in ["-x", "", "node;rm", "foo/bar", "pod\nname", "one two"] {
            assert!(Kubernetes::Logs.arguments("cluster", "dev", bad).is_err());
            assert!(Kubernetes::Pods.arguments("cluster", bad, "").is_err());
            assert!(Docker::Details.arguments("default", bad).is_err());
        }
        assert!(Docker::Containers.arguments("--host", "").is_err());
        let details = Docker::Details.arguments("default", "app1").unwrap();
        assert!(!details.join(" ").contains(".Env"));
        assert!(serde_json::from_str::<Inspection>(r#"{"engine":"kubernetes","action":"delete","target":"app","namespace":"test","context":"test"}"#).is_err());
        assert!(serde_json::from_str::<Inspection>(r#"{"engine":"docker","action":"stats","target":"","context":"dev","args":["--host","x"]}"#).is_err());
    }

    #[tokio::test]
    async fn output_is_bounded_and_text_only() {
        assert_eq!(read(&b"hi\x1b\n"[..]).await.unwrap(), "hi\n");
        assert!(read(&vec![1; 512 * 1024 + 1][..]).await.is_err());
    }
}
