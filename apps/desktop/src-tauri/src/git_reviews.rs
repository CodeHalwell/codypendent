//! Opt-in read-only reviews. Webview inputs never select a host, command or API path.
use crate::language_servers::project_runtime;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{io::AsyncReadExt, time::timeout};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Origin,
    List {
        expected: String,
        page: u16,
    },
    Detail {
        expected: String,
        number: u32,
        sha: String,
    },
}

#[derive(Debug)]
struct Origin {
    host: &'static str,
    repo: String,
}

fn origin(url: &str) -> Result<Origin> {
    for host in ["github.com", "gitlab.com"] {
        for prefix in [
            format!("https://{host}/"),
            format!("git@{host}:"),
            format!("ssh://git@{host}/"),
        ] {
            if let Some(path) = url.trim().strip_prefix(&prefix) {
                let path = path.strip_suffix('/').unwrap_or(path);
                let repo = path.strip_suffix(".git").unwrap_or(path);
                let mut parts = repo.split('/');
                let count = parts.clone().count();
                ensure!(
                    repo.len() <= 512
                        && (2..=16).contains(&count)
                        && (host != "github.com" || count == 2)
                        && parts.all(valid_part),
                    "Unsupported repository path"
                );
                return Ok(Origin {
                    host,
                    repo: repo.into(),
                });
            }
        }
    }
    anyhow::bail!("Reviews require a github.com or gitlab.com origin without embedded credentials")
}

fn valid_part(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

async fn capture(mut command: Command, limit: usize) -> Result<String> {
    command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    timeout(Duration::from_secs(15), async {
        let mut child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .spawn()?;
        let mut buf = Vec::new();
        child
            .stdout
            .take()
            .context("No output")?
            .take(limit as u64 + 1)
            .read_to_end(&mut buf)
            .await?;
        ensure!(
            buf.len() <= limit,
            "Provider response exceeds the review limit"
        );
        ensure!(child.wait().await?.success(), "Command failed");
        Ok(String::from_utf8(buf)?)
    })
    .await
    .context("Command timed out")?
}

struct Client<'a> {
    origin: Origin,
    root: &'a Path,
    cwd: tempfile::TempDir,
}

impl Origin {
    fn github(&self) -> bool {
        self.host == "github.com"
    }
    fn key(&self) -> String {
        format!("{}/{}", self.host, self.repo)
    }
    fn cli(&self) -> &'static str {
        if self.github() {
            "gh"
        } else {
            "glab"
        }
    }
    fn route(&self) -> String {
        if self.github() {
            format!("repos/{}/pulls", self.repo)
        } else {
            format!("projects/{}/merge_requests", self.repo.replace('/', "%2F"))
        }
    }
}

impl Client<'_> {
    async fn get(&self, path: &str, diff: bool) -> Result<String> {
        let mut command = project_runtime(self.root, self.origin.cli())?;
        command
            .current_dir(self.cwd.path())
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GLAB_PROMPT_DISABLED", "1")
            .env("GLAB_CHECK_UPDATE", "false")
            .env("NO_COLOR", "1")
            .args(["api", "--hostname", self.origin.host, "--method", "GET"]);
        if diff {
            command.args(["-H", "Accept: application/vnd.github.diff"]);
        }
        command.arg(path);
        capture(command, 4_000_000).await.with_context(|| {
            format!(
                "{} could not read reviews. Check sign-in, repository access and connectivity.",
                self.origin.cli()
            )
        })
    }

    async fn json(&self, path: &str) -> Result<Value> {
        serde_json::from_str(&self.get(path, false).await?)
            .context("Unexpected review provider response")
    }

    async fn list(&self, page: u16) -> Result<Value> {
        ensure!(page > 0 && page < 10000, "Invalid page");
        let state = if self.origin.github() {
            "open"
        } else {
            "opened"
        };
        let path = format!(
            "{}?state={state}&per_page=30&page={page}",
            self.origin.route()
        );
        let data = self.json(&path).await?;
        let rows = array(&data)?
            .iter()
            .map(|row| summary(row, self.origin.github()))
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"rows":rows}))
    }

    async fn patch(&self, route: &str) -> Result<Value> {
        if self.origin.github() {
            let text = self.get(route, true).await?;
            ensure!(
                text.is_empty() || text.starts_with("diff --git "),
                "Invalid diff"
            );
            Ok(json!({"text":text,"limited":false}))
        } else {
            lab_patch(
                &self
                    .json(&format!("{route}/diffs?unidiff=true&per_page=100"))
                    .await?,
            )
        }
    }

    async fn discussions(&self, route: &str) -> Result<Value> {
        let github = self.origin.github();
        let suffix = if github { "comments" } else { "discussions" };
        comments(
            &self.json(&format!("{route}/{suffix}?per_page=100")).await?,
            github,
        )
    }

    async fn checks(&self, sha: &str) -> Result<Value> {
        let base = format!("repos/{}/commits/{sha}", self.origin.repo);
        let runs = format!("{base}/check-runs?per_page=100");
        let statuses = format!("{base}/status?per_page=100");
        let (runs, statuses) = tokio::join!(self.json(&runs), self.json(&statuses));
        checks(runs.ok(), statuses.ok())
    }

    async fn detail(&self, number: u32, sha: &str) -> Result<Value> {
        ensure!(number > 0 && valid_sha(sha), "Invalid review");
        let route = format!("{}/{number}", self.origin.route());
        let github = self.origin.github();
        let start = self.json(&route).await?;
        verify_head(&start, github, sha)?;
        let ci = async {
            if github {
                self.checks(sha).await.ok()
            } else {
                None
            }
        };
        let (patch, threads, ci) = tokio::join!(self.patch(&route), self.discussions(&route), ci);
        let end = self.json(&route).await?;
        verify_head(&end, github, sha)?;
        let base = if github {
            "/base/sha"
        } else {
            "/diff_refs/base_sha"
        };
        ensure!(
            start.pointer(base) == end.pointer(base),
            "Base changed. Reload reviews."
        );
        let ci = if github { ci } else { lab_pipeline(&end, sha) };
        Ok(json!({"patch":patch.ok(),"threads":threads.ok(),"ci":ci}))
    }
}

fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .context("Unexpected review data")
}
fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}
fn head(row: &Value, github: bool) -> Option<&str> {
    row.pointer(if github { "/head/sha" } else { "/sha" })?
        .as_str()
        .filter(|s| valid_sha(s))
}
fn verify_head(row: &Value, github: bool, sha: &str) -> Result<()> {
    ensure!(
        head(row, github) == Some(sha),
        "Review head changed. Reload reviews."
    );
    Ok(())
}
fn text(row: &Value, path: &str) -> Option<String> {
    let raw = row.pointer(path)?.as_str()?;
    let mut chars = raw.chars();
    let mut output: String = chars.by_ref().take(8192).collect();
    if chars.next().is_some() {
        output.push_str("… [truncated]");
    }
    Some(output)
}
fn author(row: &Value, github: bool) -> Option<String> {
    text(
        row,
        if github {
            "/user/login"
        } else {
            "/author/username"
        },
    )
}
fn summary(row: &Value, github: bool) -> Result<Value> {
    let number = row[if github { "number" } else { "iid" }]
        .as_u64()
        .context("Missing review number")?;
    let title = text(row, "/title").context("Missing review title")?;
    let source = text(
        row,
        if github {
            "/head/ref"
        } else {
            "/source_branch"
        },
    );
    let target = text(
        row,
        if github {
            "/base/ref"
        } else {
            "/target_branch"
        },
    );
    Ok(
        json!({"number":number,"sha":head(row,github),"title":title,"author":author(row,github),"draft":row["draft"].as_bool(),"source":source,"target":target}),
    )
}

fn lab_patch(data: &Value) -> Result<Value> {
    let rows = array(data)?;
    let mut limited = rows.len() >= 100;
    let mut patch = String::new();
    for file in rows {
        let before = file["old_path"].as_str().context("No old path")?;
        let after = file["new_path"].as_str().context("No new path")?;
        let diff = file["diff"].as_str().unwrap_or("");
        if diff.is_empty()
            || file["collapsed"] == true
            || file["too_large"] == true
            || before.contains(['\r', '\n'])
            || after.contains(['\r', '\n'])
        {
            limited = true;
            continue;
        }
        patch.push_str(&format!("diff --git a/{before} b/{after}\n"));
        if !diff.starts_with("--- ") {
            patch.push_str(&format!("--- a/{before}\n+++ b/{after}\n"));
        }
        patch.push_str(diff);
        if !diff.ends_with('\n') {
            patch.push('\n');
        }
    }
    Ok(json!({"text":patch,"limited":limited}))
}

fn comment(note: &Value, github: bool, thread: &str) -> Result<Value> {
    let path = text(
        note,
        if github {
            "/path"
        } else {
            "/position/new_path"
        },
    );
    let line = note
        .pointer(if github {
            "/line"
        } else {
            "/position/new_line"
        })
        .and_then(Value::as_u64);
    let body = text(note, "/body").context("Missing review comment")?;
    let resolved = note["resolved"].as_bool();
    Ok(
        json!({"thread":thread,"author":author(note,github),"path":path,"line":line,"body":body,"resolved":resolved}),
    )
}

fn lab_notes(row: &Value, notes: &mut Vec<Value>) -> Result<()> {
    let thread = text(row, "/id").context("Invalid discussion")?;
    for note in array(&row["notes"])? {
        if notes.len() >= 100 {
            break;
        }
        if note["system"] != true {
            notes.push(comment(note, false, &thread)?);
        }
    }
    Ok(())
}

fn comments(data: &Value, github: bool) -> Result<Value> {
    let rows = array(data)?;
    let mut notes = Vec::new();
    for row in rows {
        if github {
            let thread = row["in_reply_to_id"]
                .as_u64()
                .or_else(|| row["id"].as_u64())
                .context("Invalid comment")?;
            notes.push(comment(row, true, &thread.to_string())?);
        } else {
            lab_notes(row, &mut notes)?;
        }
        if notes.len() >= 100 {
            break;
        }
    }
    let limited = rows.len() >= 100 || notes.len() >= 100;
    notes.truncate(100);
    Ok(json!({"notes":notes,"limited":limited}))
}

fn lab_pipeline(data: &Value, sha: &str) -> Option<Value> {
    if data["head_pipeline"].is_null() {
        return data
            .get("head_pipeline")
            .map(|_| json!({"checks":[],"limited":false}));
    }
    if data["head_pipeline"]["sha"].as_str() != Some(sha) {
        return None;
    }
    let status = text(data, "/head_pipeline/status")?;
    Some(json!({"checks":[{"name":"Head pipeline","status":status}],"limited":false}))
}

fn checks(runs: Option<Value>, statuses: Option<Value>) -> Result<Value> {
    let mut result = Vec::new();
    let mut limited = false;
    let mut available = false;
    for (data, key) in [(runs, "check_runs"), (statuses, "statuses")] {
        let Some(data) = data else {
            limited = true;
            continue;
        };
        let rows = array(&data[key])?;
        available = true;
        limited |= data["total_count"]
            .as_u64()
            .is_some_and(|n| n > rows.len() as u64);
        for row in rows.iter().take(100) {
            let name = text(row, "/name")
                .or_else(|| text(row, "/context"))
                .context("No CI name")?;
            let status = text(row, "/conclusion")
                .or_else(|| text(row, "/status"))
                .or_else(|| text(row, "/state"))
                .context("No CI status")?;
            result.push(json!({"name":name,"status":status}));
        }
    }
    ensure!(available, "Checks unavailable");
    Ok(json!({"checks":result,"limited":limited}))
}

async fn read(root: &Path, request: Request) -> Result<Value> {
    let mut git = project_runtime(root, "git")?;
    let parent = root.parent().context("Choose a repository directory")?;
    git.env("GIT_CEILING_DIRECTORIES", parent)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "config",
            "--local",
            "--no-includes",
            "--get-all",
            "remote.origin.url",
        ]);
    let origin = origin(
        &capture(git, 2048)
            .await
            .context("Could not read the local Git origin")?,
    )?;
    let expected = match &request {
        Request::Origin => return Ok(json!({"key":origin.key(),"cli":origin.cli()})),
        Request::List { expected, .. } | Request::Detail { expected, .. } => expected,
    };
    ensure!(
        *expected == origin.key(),
        "Git origin changed. Reopen reviews."
    );
    let client = Client {
        root,
        origin,
        cwd: tempfile::tempdir()?,
    };
    match request {
        Request::List { page, .. } => client.list(page).await,
        Request::Detail { number, sha, .. } => client.detail(number, &sha).await,
        Request::Origin => unreachable!(),
    }
}

#[tauri::command]
pub(crate) async fn git_reviews<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    request: Request,
) -> Result<Value, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let root =
        crate::workspace_files::in_repository(repository, |root| Ok(root.to_owned())).await?;
    let result = read(&root, request)
        .await
        .map_err(|error| error.to_string());
    crate::terminal::authorize(&webview, &page_key)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    const SHA: &str = "ba76ce1133ca795f0e941ec2310c374aa8c63d5d";

    #[test]
    fn allow_only_explicit_provider_origins_and_typed_read_commands() {
        let gh = origin("git@github.com:org/repo.git").unwrap();
        assert_eq!(gh.route(), "repos/org/repo/pulls");
        assert_eq!(gh.key(), "github.com/org/repo");
        let lab = origin("ssh://git@gitlab.com/team/sub/repo.git").unwrap();
        assert_eq!(lab.route(), "projects/team%2Fsub%2Frepo/merge_requests");
        for url in [
            "https://github.com.evil/org/name",
            "https://token@github.com/a/b",
            "https://github.com/a/..",
            "https://gitlab.com/a/%2F",
            "https://github.com/a/b?bad",
            "git@github.com:a/b/c",
            "https://gitlab.com/team//repo",
        ] {
            assert!(origin(url).is_err());
        }
        assert!(serde_json::from_value::<Request>(
            json!({"action":"list","expected":gh.key(),"page":1,"method":"POST"})
        )
        .is_err());
    }
    #[test]
    fn github_comments_group_replies_and_checks_distinguish_partial_data() {
        let row = json!({"number":1,"title":"Fix","head":{"sha":SHA,"ref":"fix"},"base":{"ref":"main"},"url":"secret"});
        assert!(summary(&row, true).unwrap().get("url").is_none());
        assert!(verify_head(&row, true, "stale").is_err());
        let data=comments(&json!([{"id":7,"body":"one","path":"a","line":9},{"id":8,"in_reply_to_id":7,"body":"two"}]),true).unwrap();
        assert_eq!(data["notes"][1]["thread"], "7");
        let ci = checks(
            Some(
                json!({"check_runs":[{"name":"test","conclusion":"failure","status":"completed"}]}),
            ),
            None,
        )
        .unwrap();
        assert_eq!(ci["checks"][0]["status"], "failure");
        assert_eq!(ci["limited"], true);
        assert!(checks(None, None).is_err());
    }
    #[test]
    fn gitlab_diffs_discussions_and_pipeline_are_head_bound() {
        let patch=lab_patch(&json!([{"old_path":"f","new_path":"f","diff":"@@ -1 +1 @@\n-a\n+b\n"},{"old_path":"g","new_path":"g","too_large":true}])).unwrap();
        assert_eq!(patch["limited"], true);
        assert!(patch["text"].as_str().unwrap().contains("+++ b/f"));
        let notes=comments(&json!([{"id":"thread","notes":[{"system":true},{"body":"review","position":{"new_line":5,"new_path":"f"}}]}]),false).unwrap();
        assert_eq!(notes["notes"][0]["line"], 5);
        let pipeline = json!({"head_pipeline":{"status":"pending","sha":SHA}});
        assert!(lab_pipeline(&pipeline, "old").is_none());
        assert_eq!(
            lab_pipeline(&pipeline, SHA).unwrap()["checks"][0]["status"],
            "pending"
        );
    }
}
