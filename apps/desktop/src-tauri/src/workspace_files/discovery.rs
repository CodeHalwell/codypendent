use super::chronicle::recovery::eligible;
use anyhow::{anyhow, ensure, Result};
use codypendent_knowledge::codegraph::discovery::{
    Answer, Coverage, DiskCache, Index, SemanticIndex, MAX_FILE,
};
use codypendent_runtime::embedding::BundledEmbedder;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
mod jobs;
use jobs::Job;

#[derive(Serialize)]
pub(crate) struct Report {
    scan: Coverage,
    result: Answer,
}

#[derive(Deserialize)]
pub(crate) struct Buffer {
    path: String,
    text: String,
}

#[derive(Default)]
struct Cached {
    index: Index,
    vectors: SemanticIndex,
}

static CODE: tokio::sync::Mutex<Option<(PathBuf, Cached)>> = tokio::sync::Mutex::const_new(None);

#[derive(Default)]
struct Request {
    within: String,
    buffers: Vec<Buffer>,
    persistent: bool,
    semantic: bool,
}

impl Request {
    fn overlays(&mut self) -> Result<BTreeMap<String, String>> {
        ensure!(self.buffers.len() <= 32, "Include up to 32 unsaved files.");
        let mut total = 0;
        let mut files = BTreeMap::new();
        for buffer in self.buffers.drain(..) {
            super::validate(&buffer.path)?;
            total += buffer.text.len();
            ensure!(
                buffer.text.len() <= MAX_FILE && total <= 2 * 1024 * 1024,
                "Unsaved edits exceed the local search limit."
            );
            if eligible(&buffer.path) && !buffer.text.contains('\0') {
                ensure!(
                    files.insert(buffer.path, buffer.text).is_none(),
                    "Duplicate unsaved file."
                );
            }
        }
        Ok(files)
    }
    fn scope(&self) -> Result<&str> {
        let raw = self.within.trim();
        ensure!(
            !raw.starts_with('/'),
            "Use a checkout-relative folder or file path."
        );
        let within = raw.strip_prefix("./").unwrap_or(raw).trim_end_matches('/');
        if !within.is_empty() {
            super::validate(within)?;
        }
        Ok(within)
    }
    fn drafts(&self) -> bool {
        !self.buffers.is_empty()
    }
    fn can_embed(&self, text: &str) -> bool {
        self.semantic && !self.drafts() && !text.contains("->") && !text.contains('#')
    }
}

fn cache(root: &Path) -> Result<DiskCache> {
    let data = crate::runtime_paths::resolve()?.data_dir;
    DiskCache::open(&data, root).map_err(|_| anyhow!("The private code index is unavailable."))
}

fn refresh(
    root: &Path,
    mut request: Request,
    index: &mut Index,
    mut progress: impl FnMut(&str, usize, usize) -> bool,
) -> Result<(Coverage, Option<DiskCache>)> {
    let persistent = request.persistent && !request.drafts();
    let total = request.buffers.len();
    let mut drafts = request.overlays()?;
    let within = request.scope()?;
    let (paths, complete) = inventory(root, within, || progress("Finding files", 0, 0));
    ensure!(
        within.is_empty() || !paths.is_empty(),
        "No visible files at this checkout-relative path. Check spelling and ignore rules."
    );
    let disk = if persistent { cache(root).ok() } else { None };
    let mut used = Vec::new();
    let restrict = persistent || request.semantic;
    let mut scan = index.refresh_with(
        &paths,
        complete,
        |path| {
            if restrict && !eligible(path) {
                return None;
            }
            let saved = super::read(root, path).ok().filter(|f| !f.truncated)?;
            if let Some(text) = drafts.remove(path) {
                used.push(path.to_owned());
                return Some(text);
            }
            Some(saved.text)
        },
        disk.as_ref(),
        |done, n| progress("Indexing", done, n),
    );
    if persistent && disk.is_none() {
        scan.index_note = Some("Private cache unavailable. Using an in-memory index.".into());
    }
    scan.buffers = used.len();
    scan.skipped_buffers = total - used.len();
    scan.buffer_paths = used;
    Ok((scan, disk))
}

#[cfg(test)]
fn scan(root: &Path, query: &str, offset: usize, within: &str) -> Result<Report> {
    let mut index = Index::default();
    let (scan, _) = refresh(
        root,
        Request {
            within: within.to_owned(),
            ..Default::default()
        },
        &mut index,
        |_, _, _| true,
    )?;
    Ok(Report {
        scan,
        result: index.search(query, None, offset, 32),
    })
}

async fn rerank(
    cached: &mut Cached,
    text: &str,
    disk: Option<&DiskCache>,
    scan: &mut Coverage,
    progress: impl FnMut(usize, usize) -> bool,
) -> Result<Vec<f32>, String> {
    let model = local_model()?;
    tokio::time::timeout(Duration::from_secs(30), model.wait_until_ready())
        .await
        .map_err(|_| "Local embedding model timed out")?
        .map_err(|_| "Local model unavailable")?;
    cached
        .vectors
        .similarities(&cached.index, text, model.as_ref(), disk, scan, progress)
        .await
}

#[tauri::command]
pub(crate) async fn workspace_cancel_index<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    request_id: String,
) -> Result<(), String> {
    crate::terminal::authorize(&webview, &page_key)?;
    Job::cancel(page_key, request_id)
}

#[tauri::command]
pub(crate) async fn workspace_forget_index<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
) -> Result<(), String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let mut stored = CODE.lock().await;
    crate::terminal::authorize(&webview, &page_key)?;
    super::roots::editor(repository.clone(), |root| Ok(cache(root)?.clear()?)).await?;
    if stored
        .as_ref()
        .is_some_and(|(root, _)| root == Path::new(&repository))
    {
        *stored = None;
    }
    crate::terminal::authorize(&webview, &page_key)
}

#[tauri::command]
pub(crate) async fn workspace_discover<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    query: String,
    semantic: bool,
    offset: usize,
    within: Option<String>,
    buffers: Option<Vec<Buffer>>,
    persistent: Option<bool>,
    request_id: Option<String>,
) -> Result<Report, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    if query.trim().is_empty() || query.len() > 512 {
        return Err("Enter a query of up to 512 bytes.".into());
    }
    let request = Request {
        within: within.unwrap_or_default(),
        buffers: buffers.unwrap_or_default(),
        persistent: persistent.unwrap_or(false),
        semantic,
    };
    let ephemeral = request.drafts();
    let embed = request.can_embed(&query);
    let job = Job::start(&page_key, request_id.unwrap_or_else(|| "legacy".into()))?;
    let mut stored = tokio::select! {
        lock=CODE.lock()=>lock,
        _=job.stopped()=>return Err("Search cancelled".into()),
    };
    job.check()?;
    crate::terminal::authorize(&webview, &page_key)?;
    let mut state = if ephemeral {
        Cached::default()
    } else {
        stored
            .take()
            .filter(|(p, _)| p == Path::new(&repository))
            .map(|(_, s)| s)
            .unwrap_or_default()
    };
    let view = webview.clone();
    let work = job.clone();
    let (mut state, mut scan, disk) = super::roots::editor(repository.clone(), move |root| {
        let (scan, disk) = refresh(root, request, &mut state.index, |stage, i, n| {
            work.progress(&view, stage, i, n)
        })?;
        Ok((state, scan, disk))
    })
    .await?;
    job.check()?;
    crate::terminal::authorize(&webview, &page_key)?;
    let mut scores = Vec::new();
    let mut warning = None;
    if embed && scan.files > 0 {
        job.progress(
            &webview,
            "Loading local model",
            0,
            scan.symbols + scan.file_only,
        );
        let ranking = rerank(&mut state, &query, disk.as_ref(), &mut scan, |i, n| {
            job.progress(&webview, "Embedding", i, n)
        });
        let result = tokio::select! {
            _=job.stopped()=>return Err("Search cancelled".into()),
            result=ranking=>result,
        };
        match result {
            Ok(values) => scores = values,
            Err(error) => warning = Some(error),
        }
    }
    job.check()?;
    job.progress(&webview, "Finding relationships", 0, 0);
    let (state, mut result) = super::roots::editor(repository.clone(), move |_| {
        let answer = state.index.hybrid(&query, None, offset, 32, &scores);
        Ok((state, answer))
    })
    .await?;
    job.check()?;
    crate::terminal::authorize(&webview, &page_key)?;
    if !ephemeral {
        *stored = Some((repository.into(), state));
    }
    if warning.is_some() {
        result.note = warning;
    }
    Ok(Report { scan, result })
}
fn inventory(root: &Path, within: &str, mut active: impl FnMut() -> bool) -> (Vec<String>, bool) {
    let mut paths = Vec::new();
    let mut complete = true;
    let start = std::time::Instant::now();
    let mut bytes = 0;
    for (count, entry) in super::search::walk_within(root, within).enumerate() {
        if (count % 1024 == 0 && !active())
            || count >= 60_000
            || bytes >= 4 * 1024 * 1024
            || start.elapsed().as_secs() >= 5
        {
            complete = false;
            break;
        }
        let Ok(item) = entry else {
            complete = false;
            continue;
        };
        if !item.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Some(path) = item.path().strip_prefix(root).ok().and_then(Path::to_str) else {
            complete = false;
            continue;
        };
        bytes += path.len();
        paths.push(path.replace(std::path::MAIN_SEPARATOR, "/"));
    }
    (paths, complete)
}
fn local_model() -> Result<Arc<BundledEmbedder>, String> {
    static BUNDLED: OnceLock<Arc<BundledEmbedder>> = OnceLock::new();
    if let Some(model) = BUNDLED.get() {
        return Ok(model.clone());
    }
    let model = BundledEmbedder::discover()
        .map_err(|_| "Bundled embeddings are unavailable in this build")?;
    Ok(BUNDLED.get_or_init(|| Arc::new(model)).clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_and_dirty_changes_do_not_leak_between_queries() {
        let root = tempfile::tempdir().unwrap();
        let write = |name: &str, s: &str| std::fs::write(root.path().join(name), s).unwrap();
        write(".gitignore", "ignore.py\n");
        write("ignore.py", "def login():\n    pass\n");
        write("service.py", "def authenticate_user():\n    pass\n");
        let first = scan(root.path(), "login", 0, "").unwrap();
        assert_eq!(first.result.total, 1);
        assert_eq!(first.result.entries[0].site.path, "service.py");
        write("service.py", "def something_else():\n    pass\n");
        assert_eq!(scan(root.path(), "login", 0, "").unwrap().result.total, 0);
        let second = tempfile::tempdir().unwrap();
        assert_eq!(
            scan(second.path(), "something_else", 0, "")
                .unwrap()
                .result
                .total,
            0
        );
    }

    #[test]
    fn scope_respects_whole_components_ignore_rules_and_root_relative_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["api", "api2", "ignored"] {
            let folder = root.join(name);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("test.ts"), "export function handle() {}").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        let report = scan(root, "handle", 0, "./api/").unwrap();
        assert_eq!(report.scan.files, 1);
        assert_eq!(report.result.entries[0].site.path, "api/test.ts");
        assert_eq!(
            scan(root, "handle", 0, "api2/test.ts").unwrap().scan.files,
            1
        );
        for invalid in ["/", "../other", "/api", "api/../api2", "ignored", "none"] {
            assert!(scan(root, "handle", 0, invalid).is_err(), "{invalid}");
        }
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::*;
    fn draft(path: &str) -> Buffer {
        Buffer {
            path: path.into(),
            text: "fn pending_change(){}".into(),
        }
    }

    #[test]
    fn unsaved_files_require_approved_storage_and_never_enable_the_model_or_cache() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in ["unit.rs", "secret.rs", "ignored.rs"] {
            std::fs::write(root.join(path), "fn saved(){}").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("unit.rs"), root.join("alias.rs")).unwrap();
        let request = Request {
            buffers: [
                "unit.rs",
                "secret.rs",
                "ignored.rs",
                "missing.rs",
                "alias.rs",
            ]
            .map(draft)
            .into(),
            persistent: true,
            semantic: true,
            ..Default::default()
        };
        assert!(!request.can_embed("find"));
        let mut index = Index::default();
        let (report, disk) = refresh(root, request, &mut index, |_, _, _| true).unwrap();
        assert!(disk.is_none());
        assert_eq!(report.buffer_paths, ["unit.rs"]);
        assert_eq!(report.skipped_buffers, 4);
        assert_eq!(index.search("pending_change", None, 0, 1).total, 1);
        let saved = scan(root, "pending_change", 0, "").unwrap();
        assert_ne!(report.snapshot, saved.scan.snapshot);
        assert_eq!(saved.result.total, 0);
    }

    #[test]
    fn cancellation_is_scoped_to_the_page_and_request() {
        let one = Job::start("a", "probe".into()).unwrap();
        let two = Job::start("b", "probe".into()).unwrap();
        assert!(Job::start("b", "probe".into()).is_err());
        Job::cancel("a".into(), "probe".into()).unwrap();
        assert!(one.check().is_err());
        assert!(two.check().is_ok());
        drop(one);
        assert!(Job::start("a", "probe".into()).is_ok());
    }

    #[test]
    fn bounded_buffers() {
        for buffers in [
            vec![draft("../file")],
            vec![draft("x.rs"), draft("x.rs")],
            vec![Buffer {
                path: "x.rs".into(),
                text: "a".repeat(MAX_FILE + 1),
            }],
            (0..33).map(|i| draft(&format!("{i}.rs"))).collect(),
        ] {
            assert!(Request {
                buffers,
                ..Default::default()
            }
            .overlays()
            .is_err());
        }
    }
}
