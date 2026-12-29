//! Workbench file and Git operations. The webview can identify a stale selection, never choose a root.
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use serde::Serialize;

pub(crate) mod chronicle;
pub(crate) mod discovery;
mod editor;
pub(crate) mod everywhere;
mod git;
pub(crate) mod media;

#[tauri::command]
pub(crate) async fn workspace_compare<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    base: String,
    head: Option<String>,
) -> Result<String, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    compare_refs(&root, base, head).await
}

async fn compare_refs(root: &Path, base: String, head: Option<String>) -> Result<String, String> {
    let valid = |s: &str| {
        !s.is_empty()
            && s.len() <= 200
            && !s.starts_with('-')
            && !s.contains("..")
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c))
    };
    if !valid(&base) || head.as_deref().is_some_and(|s| !valid(s)) {
        return Err("Enter a branch name or a commit hash".into());
    }
    async fn commit(root: &Path, name: &str) -> Result<String, String> {
        let arg = format!("{name}^{{commit}}");
        let hash = git::capture(
            git::command(root).args(["rev-parse", "--verify", "--end-of-options", &arg]),
            100,
            false,
        )
        .await
        .map_err(|_| format!("Cannot resolve {name} to a commit"))?;
        let hash = hash.trim();
        if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Invalid commit".into());
        }
        Ok(hash.into())
    }
    let from = commit(root, &base).await?;
    let end = commit(root, head.as_deref().unwrap_or("HEAD")).await?;
    let separator = if head.is_none() { "..." } else { ".." };
    let range = format!("{from}{separator}{end}");
    git::snapshot(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            &range,
            "--",
        ],
        PREVIEW_BYTES,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn workspace_recipe<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
) -> Result<Option<serde_json::Value>, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    in_repository(repository, |root| {
        if !root.join("codypendent.toml").try_exists()? {
            return Ok(None);
        }
        let file = regular_file(root, "codypendent.toml")?;
        let mut text = String::new();
        file.take(65537).read_to_string(&mut text)?;
        ensure!(text.len() <= 65536, "Project configuration exceeds 64 KiB");
        let doc: toml::Table =
            toml::from_str(&text).map_err(|_| anyhow::anyhow!("Invalid codypendent.toml"))?;
        Ok(Some(serde_json::to_value(doc)?))
    })
    .await
}
pub(crate) mod merge;
pub(crate) mod roots;
pub(crate) mod search;
#[cfg(test)]
mod tests;
pub(crate) mod tree;

pub(crate) const PREVIEW_BYTES: u64 = 512 * 1024;
const DIRECTORY_LIMIT: usize = 4096;

#[derive(Serialize)]
pub(crate) struct Entry {
    name: String,
    directory: bool,
}

#[derive(Serialize)]
pub(crate) struct Listing {
    entries: Vec<Entry>,
    truncated: bool,
}

#[derive(Serialize)]
pub(crate) struct Preview {
    text: String,
    truncated: bool,
}

#[derive(Serialize)]
pub(crate) struct Change {
    path: String,
    staged: bool,
    status: char,
}

fn selected(repository: &str) -> Result<PathBuf> {
    let root = crate::repository::selected_repository()?.context("Choose a repository first")?;
    ensure!(root.path == repository, "The selected repository changed");
    Ok(PathBuf::from(root.path))
}

fn valid_part(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.eq_ignore_ascii_case(".git")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn validate(path: &str) -> Result<()> {
    ensure!(
        path.len() <= 4096 && path.split('/').all(valid_part),
        "Choose a relative path inside the repository"
    );
    Ok(())
}

#[cfg(unix)]
fn open(root: &Path, path: &str, directory: bool) -> Result<File> {
    use rustix::fs::{openat, Mode, OFlags, CWD};
    use std::os::unix::fs::MetadataExt;

    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let mut fd = openat(CWD, root, flags | OFlags::DIRECTORY, Mode::empty())?;
    if !path.is_empty() || !directory {
        validate(path)?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let mode = if directory || parts.peek().is_some() {
                flags | OFlags::DIRECTORY
            } else {
                flags
            };
            fd = openat(&fd, part, mode, Mode::empty())
                .map_err(std::io::Error::from)
                .context("Cannot open this path. It may be a link or have moved.")?;
        }
    }
    let file = File::from(fd);
    if !directory {
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.nlink() == 1,
            "Only regular files can be previewed"
        );
    }
    Ok(file)
}

#[cfg(unix)]
fn directory_entries(root: &Path, path: &str) -> Result<Vec<Entry>> {
    use rustix::fs::{Dir, FileType};
    let folder = open(root, path, true)?;
    let mut entries = vec![];
    for record in Dir::read_from(&folder)?.take(DIRECTORY_LIMIT + 4) {
        let record = record?;
        let Ok(name) = record.file_name().to_str() else {
            continue;
        };
        if valid_part(name)
            && matches!(
                record.file_type(),
                FileType::Directory | FileType::RegularFile
            )
        {
            entries.push(Entry {
                name: name.to_owned(),
                directory: record.file_type() == FileType::Directory,
            });
        }
    }
    Ok(entries)
}

#[cfg(not(unix))]
fn checked_path(root: &Path, path: &str) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    if !path.is_empty() {
        validate(path)?;
        for part in path.split('/') {
            current.push(part);
            let meta = current.symlink_metadata()?;
            ensure!(!meta.is_symlink(), "Links cannot be previewed");
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    meta.file_attributes() & 0x400 == 0,
                    "Reparse points cannot be previewed"
                );
            }
        }
    }
    ensure!(
        current.canonicalize()?.starts_with(root),
        "File outside repository"
    );
    Ok(current)
}

#[cfg(not(unix))]
fn directory_entries(root: &Path, path: &str) -> Result<Vec<Entry>> {
    let mut entries = vec![];
    for record in std::fs::read_dir(checked_path(root, path)?)?.take(DIRECTORY_LIMIT + 4) {
        let record = record?;
        let Ok(name) = record.file_name().into_string() else {
            continue;
        };
        let kind = record.file_type()?;
        if valid_part(&name) && (kind.is_dir() || kind.is_file()) {
            entries.push(Entry {
                name,
                directory: kind.is_dir(),
            });
        }
    }
    Ok(entries)
}

pub(crate) fn scan_directory(root: &Path, path: &str) -> Result<Vec<(String, bool)>> {
    Ok(directory_entries(root, path)?
        .into_iter()
        .map(|entry| (entry.name, entry.directory))
        .collect())
}

fn list(root: &Path, path: &str) -> Result<Listing> {
    let mut entries = directory_entries(root, path)?;
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.cmp(&b.name))
    });
    let truncated = entries.len() > DIRECTORY_LIMIT;
    entries.truncate(DIRECTORY_LIMIT);
    Ok(Listing { entries, truncated })
}

pub(crate) fn regular_file(root: &Path, path: &str) -> Result<File> {
    #[cfg(unix)]
    let file = open(root, path, false)?;
    #[cfg(not(unix))]
    let file = File::open(checked_path(root, path)?)?;
    #[cfg(not(unix))]
    ensure!(file.metadata()?.is_file(), "Choose a regular file");
    Ok(file)
}

fn read(root: &Path, path: &str) -> Result<Preview> {
    let file = regular_file(root, path)?;
    let mut bytes = vec![];
    file.take(PREVIEW_BYTES + 1).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > PREVIEW_BYTES as usize;
    bytes.truncate(PREVIEW_BYTES as usize);
    ensure!(!bytes.contains(&0), "Binary files have no text preview");
    if let Err(error) = std::str::from_utf8(&bytes) {
        ensure!(
            truncated && error.error_len().is_none(),
            "This file is not UTF-8 text"
        );
        bytes.truncate(error.valid_up_to());
    }
    Ok(Preview {
        text: String::from_utf8(bytes)?,
        truncated,
    })
}

pub(crate) async fn in_repository<T: Send + 'static>(
    repository: String,
    work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || selected(&repository).and_then(|path| work(&path)))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn workspace_list_files<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
) -> Result<Listing, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    roots::editor(repository, move |root| list(root, &path)).await
}

#[tauri::command]
pub(crate) async fn workspace_read_file<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
) -> Result<Preview, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    roots::editor(repository, move |root| read(root, &path)).await
}

#[tauri::command]
pub(crate) async fn workspace_changes<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
) -> Result<Vec<Change>, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    git::changes(&root).await.map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn workspace_diff<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
    staged: bool,
) -> Result<String, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    git::diff(&root, &path, staged)
        .await
        .map_err(|error| error.to_string())
}

// Serialize writes from overlapping panes. Compare the reviewed content again
// under the lock so that saving an edit invalidates any stale pending revert.
static WRITES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tauri::command]
pub(crate) async fn workspace_save_file<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
    expected: String,
    text: String,
) -> Result<(), String> {
    let _guard = WRITES.lock().await;
    crate::terminal::authorize(&webview, &page_key)?;
    roots::editor(repository, move |root| {
        editor::save(root, &path, &expected, &text)?;
        chronicle::record(root, &path, expected);
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn workspace_save_batch<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    files: Vec<editor::Edit>,
) -> Result<(), String> {
    let _guard = WRITES.lock().await;
    crate::terminal::authorize(&webview, &page_key)?;
    in_repository(repository, move |root| {
        editor::save_batch(root, &files)?;
        for file in files {
            chronicle::record(root, &file.path, file.expected);
        }
        Ok(())
    })
    .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GitAction {
    Stage,
    Unstage,
    Revert,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GitRequest {
    path: String,
    action: GitAction,
    status: char,
    expected: String,
    confirmed: bool,
}

#[tauri::command]
pub(crate) async fn workspace_git_action<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    request: GitRequest,
) -> Result<(), String> {
    let _guard = WRITES.lock().await;
    crate::terminal::authorize(&webview, &page_key)?;
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    git::apply(&root, request)
        .await
        .map_err(|err| err.to_string())
}
