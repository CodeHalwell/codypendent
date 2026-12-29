pub(crate) mod recovery;
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Serialize, serde::Deserialize, PartialEq)]
pub(crate) struct Revision {
    at: u64,
    text: String,
}
#[derive(Default)]
struct History {
    entries: VecDeque<(PathBuf, Revision)>,
    bytes: usize,
}
static HISTORY: Mutex<History> = Mutex::new(History {
    entries: VecDeque::new(),
    bytes: 0,
});
impl History {
    fn insert(&mut self, key: PathBuf, text: String) {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.bytes += text.len() + key.as_os_str().len();
        self.entries
            .push_front((key.clone(), Revision { at, text }));
        if let Some((i, _)) = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, r)| r.0 == key)
            .nth(24)
        {
            self.drop_at(i);
        }
        while self.entries.len() > 512 || self.bytes > 32 * 1024 * 1024 {
            self.drop_at(self.entries.len() - 1);
        }
    }
    fn drop_at(&mut self, i: usize) {
        if let Some((key, rev)) = self.entries.remove(i) {
            self.bytes -= rev.text.len() + key.as_os_str().len();
        }
    }
    fn list(&self, key: &Path) -> Vec<Revision> {
        self.entries
            .iter()
            .filter(|r| r.0 == key)
            .map(|r| r.1.clone())
            .collect()
    }
}
pub(super) fn record(root: &Path, path: &str, text: String) {
    if let Ok(mut history) = HISTORY.lock() {
        history.insert(root.join(path), text);
        if let Some((_, revision)) = history.entries.front() {
            if let Err(error) = recovery::Store::open(root).and_then(|db| db.record(path, revision))
            {
                eprintln!("Cannot persist editor history: {error}");
            }
        }
    }
}

#[tauri::command]
pub(crate) async fn workspace_recovery<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    request: recovery::Request,
) -> Result<recovery::State, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    super::roots::editor(repository, move |root| {
        recovery::Store::open(root)?.update(request)
    })
    .await
}

#[tauri::command]
pub(crate) async fn workspace_history<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
) -> Result<Vec<Revision>, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    super::roots::editor(repository, move |root| {
        super::regular_file(root, &path)?;
        let mut current = HISTORY
            .lock()
            .ok()
            .context("History unavailable")?
            .list(&root.join(&path));
        recovery::Store::open(root)?.earlier(&path, &mut current)?;
        Ok(current)
    })
    .await
}
#[derive(Serialize)]
pub(crate) struct Attribution {
    hash: String,
    author: String,
    summary: String,
    time: u64,
}
fn attribution(data: &str) -> Result<Attribution> {
    let hash = data.split_whitespace().next().context("No attribution")?;
    ensure!(
        matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid attribution"
    );
    let field = |name: &str| {
        data.lines()
            .find_map(|l| l.strip_prefix(name))
            .unwrap_or("")
    };
    if hash.bytes().all(|b| b == b'0') {
        return Ok(Attribution {
            hash: String::new(),
            author: "Uncommitted".into(),
            summary: String::new(),
            time: 0,
        });
    }
    Ok(Attribution {
        hash: hash[..8].into(),
        author: field("author ").into(),
        summary: field("summary ").into(),
        time: field("author-time ").parse().unwrap_or_default(),
    })
}
#[tauri::command]
pub(crate) async fn workspace_blame<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
    line: u32,
) -> Result<Attribution, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let (root, path) = super::roots::editor(repository, move |root| {
        ensure!(line > 0, "Choose a line");
        super::regular_file(root, &path)?;
        Ok((root.to_owned(), path))
    })
    .await?;
    super::git::snapshot(
        &root,
        &[
            "blame",
            "--line-porcelain",
            "-L",
            &format!("{line},{line}"),
            "--",
            &path,
        ],
        128 * 1024,
    )
    .await
    .and_then(|s| attribution(&s))
    .map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_are_bounded_and_isolated() {
        let mut db = History::default();
        for i in 0..30 {
            db.insert("a/test.rs".into(), i.to_string());
        }
        let list = db.list(Path::new("a/test.rs"));
        assert_eq!(list.len(), 24);
        assert_eq!(list[0].text, "29");
        assert!(db.list(Path::new("b/test.rs")).is_empty());
    }
    #[test]
    fn blame_handles_new_lines_and_real_commits() {
        let report = |hash: &str| {
            attribution(&format!(
                "{hash} 1 1 1\nauthor Alex\nauthor-time 82\nsummary Update\n"
            ))
            .unwrap()
        };
        assert_eq!(report(&"0".repeat(40)).author, "Uncommitted");
        assert_eq!(report(&"a".repeat(40)).summary, "Update");
        assert_eq!(report(&"c".repeat(64)).time, 82);
    }
}
