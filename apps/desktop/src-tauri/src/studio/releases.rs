use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

const REPO: &str = "CodeHalwell/codypendent";
static LOCK: Mutex<()> = Mutex::new(());
static RUNNING: OnceLock<String> = OnceLock::new();
static LAUNCH_PATH: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn remember_running_build() {
    if let Ok(path) = location() {
        let _ = LAUNCH_PATH.set(path.clone());
        tauri::async_runtime::spawn_blocking(move || {
            if let Ok(digest) = fingerprint(&path) {
                let _ = RUNNING.set(digest);
            }
        });
    }
}

#[derive(Serialize)]
pub(crate) struct Status {
    version: &'static str,
    build: &'static str,
    running: String,
    installed: String,
    location: PathBuf,
    supported: bool,
    previous: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Release {
    tag_name: String,
    body: String,
    published_at: String,
    target_commitish: String,
}
#[derive(Deserialize, Serialize)]
struct Receipt {
    installed: String,
    prior: String,
    previous: PathBuf,
}

fn location() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "macos")]
    if let Some(root) = exe
        .ancestors()
        .nth(3)
        .filter(|p| p.ends_with("Codypendent.app"))
    {
        return Ok(root.to_owned());
    }
    #[cfg(target_os = "linux")]
    if let Some(image) = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(image);
    }
    Ok(exe)
}

fn supported(path: &Path) -> bool {
    (cfg!(all(target_os = "macos", target_arch = "aarch64"))
        && path.ends_with("Codypendent.app")
        && path.parent().is_some_and(|p| p.ends_with("Applications")))
        || (cfg!(all(target_os = "linux", target_arch = "x86_64"))
            && path.ends_with("codypendent-desktop.AppImage"))
}

fn fingerprint(path: &Path) -> Result<String> {
    let binary = if path.is_dir() {
        path.join("Contents/MacOS/codypendent-desktop")
    } else {
        path.to_owned()
    };
    let mut hash = Sha256::new();
    use std::io::Read;
    let mut file = std::fs::File::open(binary)?;
    let mut block = [0u8; 65536];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    Ok(hex::encode(hash.finalize()))
}

fn receipt_path() -> Result<PathBuf> {
    Ok(crate::runtime_paths::resolve()?
        .data_dir
        .join("desktop-rollback.json"))
}

fn receipt(dst: &Path, digest: &str) -> Result<Option<Receipt>> {
    let record = receipt_path()?;
    if !record.try_exists()? {
        return Ok(None);
    }
    let r: Receipt = serde_json::from_slice(&std::fs::read(record)?)?;
    if r.installed != digest {
        return Ok(None);
    }
    let folder = r.previous.parent().context("Missing previous folder")?;
    ensure!(
        folder.parent() == dst.parent()
            && r.previous.file_name() == dst.file_name()
            && folder
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with(".codypendent-version-"))
            && !folder.is_symlink()
            && !r.previous.is_symlink(),
        "Invalid previous build location"
    );
    Ok(Some(r))
}

fn status() -> Result<Status> {
    let location = match LAUNCH_PATH.get() {
        Some(path) => path.clone(),
        None => location()?,
    };
    let installed = fingerprint(&location)?;
    let running = RUNNING.get_or_init(|| installed.clone()).clone();
    let supported = supported(&location) && !location.is_symlink();
    let previous = if supported {
        receipt(&location, &installed)?
            .filter(|r| r.previous.exists())
            .map(|r| r.prior)
    } else {
        None
    };
    Ok(Status {
        version: env!("CARGO_PKG_VERSION"),
        build: codypendent_protocol::BUILD_ID,
        running,
        installed,
        location,
        supported,
        previous,
    })
}

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 100
        && !tag.starts_with('-')
        && tag
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._+".contains(&c))
}

fn environment(cmd: &mut Command) -> Result<&mut Command> {
    let mut paths = vec![
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    paths.extend(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute()),
    );
    Ok(cmd
        .env("PATH", std::env::join_paths(paths)?)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null()))
}

fn release() -> Result<Release> {
    let out = environment(&mut Command::new("gh"))?
        .current_dir(std::env::temp_dir())
        .args([
            "release",
            "view",
            "-R",
            REPO,
            "--json",
            "tagName,body,publishedAt,targetCommitish",
        ])
        .output()
        .context("GitHub CLI is required to check private releases")?;
    ensure!(out.status.success(), "Could not read the latest release. Check GitHub CLI sign-in, repository access and network.");
    let mut item: Release = serde_json::from_slice(&out.stdout)?;
    ensure!(valid_tag(&item.tag_name), "Invalid release tag");
    item.body = item.body.chars().take(24000).collect();
    Ok(item)
}

#[cfg(target_os = "macos")]
fn authenticate(path: &Path, downloaded: bool) -> Result<()> {
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(path)
            .output()?
            .status
            .success(),
        "The app signature could not be verified"
    );
    if downloaded {
        ensure!(
            Command::new("/usr/sbin/spctl")
                .args(["--assess", "--type", "execute"])
                .arg(path)
                .output()?
                .status
                .success(),
            "Gatekeeper did not approve this release"
        );
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn authenticate(path: &Path, _: bool) -> Result<()> {
    ensure!(path.is_file() && !path.is_symlink(), "Invalid AppImage");
    Ok(())
}

fn stage(dst: &Path, tag: &str) -> Result<(tempfile::TempDir, PathBuf)> {
    ensure!(
        valid_tag(tag) && release()?.tag_name == tag,
        "The release changed. Check again."
    );
    let temp = tempfile::Builder::new()
        .prefix(".codypendent-version-")
        .tempdir_in(dst.parent().context("No app directory")?)?;
    let root = temp.path();
    let mut cmd = crate::launcher::tui_command()?;
    environment(&mut cmd)?
        .current_dir(root)
        .args(["install", "desktop", tag]);
    cmd.env("CODYPENDENT_APPLICATIONS_DIR", root);
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME").context("Missing home directory")?;
        if std::env::var_os("GH_CONFIG_DIR").is_none() {
            cmd.env("GH_CONFIG_DIR", PathBuf::from(home).join(".config/gh"));
        }
        cmd.env("HOME", root);
    }
    let out = cmd.output()?;
    ensure!(out.status.success(), "Desktop download or checksum verification failed. Check GitHub CLI access, disk space and release assets.");
    let app = root.join(dst.file_name().context("No app name")?);
    #[cfg(target_os = "linux")]
    std::fs::rename(root.join(".local/bin/codypendent-desktop.AppImage"), &app)?;
    authenticate(&app, true)?;
    Ok((temp, app))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn swap(a: &Path, b: &Path) -> Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)?;
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn swap(_: &Path, _: &Path) -> Result<()> {
    anyhow::bail!("Desktop updates are unsupported on this system")
}

fn activate(dst: &Path, prior: &str, next: &Path, digest: &str, save: &Path) -> Result<()> {
    ensure!(
        fingerprint(dst)? == prior && fingerprint(next)? == digest,
        "Build changed. Check again."
    );
    let mut receipt =
        tempfile::NamedTempFile::new_in(save.parent().context("No receipt directory")?)?;
    serde_json::to_writer(
        &mut receipt,
        &Receipt {
            prior: prior.into(),
            installed: digest.into(),
            previous: next.into(),
        },
    )?;
    receipt.as_file().sync_all()?;
    swap(dst, next)?;
    if let Err(error) = receipt.persist(save) {
        swap(dst, next).context("Could not restore the previous app after the receipt failed")?;
        return Err(error.into());
    }
    Ok(())
}

fn apply(tag: Option<String>, expected: String) -> Result<Status> {
    let _lock = LOCK
        .try_lock()
        .map_err(|_| anyhow::anyhow!("An update is already running"))?;
    let current = status()?;
    ensure!(
        current.supported && current.installed == expected && current.running == expected,
        "Open the installed application again before updating"
    );
    let dst = &current.location;
    let save = receipt_path()?;
    std::fs::create_dir_all(save.parent().context("No data directory")?)?;
    authenticate(dst, false)?;
    if let Some(tag) = tag {
        let (dir, next) = stage(dst, &tag)?;
        let digest = fingerprint(&next)?;
        ensure!(digest != expected, "This release is already installed");
        let _retained = dir.keep();
        activate(dst, &expected, &next, &digest, &save)?;
    } else {
        let previous = receipt(dst, &expected)?.context("No rollback available")?;
        authenticate(&previous.previous, false)?;
        activate(dst, &expected, &previous.previous, &previous.prior, &save)?;
    }
    status()
}

async fn worker<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub(crate) async fn update_status<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
) -> Result<Status, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    worker(status).await
}

#[tauri::command]
pub(crate) async fn check_updates<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
) -> Result<Release, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    worker(release).await
}

#[tauri::command]
pub(crate) async fn apply_update<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    tag: Option<String>,
    expected: String,
) -> Result<Status, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    worker(move || apply(tag, expected)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_options_and_paths() {
        assert!(valid_tag("v0.16.1-rc.1"));
        for tag in ["", "--help", "../test", "foo/bar", "v1\n"] {
            assert!(!valid_tag(tag));
        }
    }

    #[test]
    fn temporary_installs_roll_back_and_reject_stale_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (a, b, record) = (
            temp.path().join("a"),
            temp.path().join("b"),
            temp.path().join("receipt"),
        );
        std::fs::write(&a, b"first")?;
        std::fs::write(&b, b"second")?;
        let (one, two) = (fingerprint(&a)?, fingerprint(&b)?);
        assert!(activate(&a, &one, &b, "bad", &record).is_err());
        activate(&a, &one, &b, &two, &record)?;
        assert_eq!(std::fs::read(&a)?, b"second");
        activate(&a, &two, &b, &one, &record)?;
        assert_eq!(std::fs::read(&a)?, b"first");
        assert!(activate(&a, &one, &b, &two, temp.path()).is_err());
        assert_eq!(std::fs::read(&a)?, b"first");
        Ok(())
    }
}
