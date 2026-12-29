use super::{in_repository, read, valid_part, PREVIEW_BYTES};
use anyhow::{ensure, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_MATCHES: usize = 2_000;
const MAX_FILES: usize = 256;
const PAYLOAD_BYTES: usize = 12 * 1024 * 1024;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Query {
    query: String,
    regex: bool,
    case_sensitive: bool,
    include: String,
    exclude: String,
    replacement: Option<String>,
}

#[derive(Serialize)]
struct Location {
    line: usize,
    start: usize,
    end: usize,
    replacement: Option<String>,
}

#[derive(Serialize)]
struct Matches {
    path: String,
    expected: String,
    text: Option<String>,
    hits: Vec<Location>,
}

#[derive(Default, Serialize)]
pub(crate) struct Results {
    files: Vec<Matches>,
    scanned: usize,
    skipped: usize,
    count: usize,
    limited: bool,
    #[serde(skip)]
    bytes: usize,
}

fn globs(filter: &str) -> Result<GlobSet> {
    ensure!(filter.len() <= 1024, "Too many path filters");
    let mut builder = GlobSetBuilder::new();
    for entry in filter.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let pattern = if entry.contains('/') {
            entry.to_owned()
        } else {
            format!("**/{entry}")
        };
        builder.add(GlobBuilder::new(&pattern).literal_separator(true).build()?);
    }
    Ok(builder.build()?)
}

impl Query {
    fn compile(&self) -> Result<Regex> {
        ensure!(
            !self.query.is_empty() && self.query.len() <= 2048,
            "Enter a query up to 2 KB."
        );
        ensure!(
            self.replacement.as_ref().is_none_or(|r| r.len() <= 4096),
            "Replacement exceeds 4 KB."
        );
        let pattern = if self.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        Ok(RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .crlf(true)
            .size_limit(1_000_000)
            .build()?)
    }

    fn expand(&self, captures: &regex::Captures<'_>) -> Result<Option<String>> {
        let Some(value) = &self.replacement else {
            return Ok(None);
        };
        if !self.regex {
            return Ok(Some(value.clone()));
        }
        let references = value.matches('$').count();
        ensure!(
            references * captures[0].len() <= 2 * PREVIEW_BYTES as usize,
            "Replacement expands too much. Narrow your query."
        );
        let mut out = String::new();
        captures.expand(value, &mut out);
        Ok(Some(out))
    }
}

fn find(
    query: &Query,
    regex: &Regex,
    path: String,
    expected: String,
    remaining: usize,
) -> Result<Option<Matches>> {
    let mut hits = Vec::new();
    let mut text = query.replacement.as_ref().map(|_| String::new());
    let (mut line, mut cursor, mut units) = (1, 0, 0);
    for captures in regex.captures_iter(&expected).take(remaining + 1) {
        let matched = captures.get(0).expect("capture zero");
        let prefix = &expected[cursor..matched.start()];
        let replacement = query.expand(&captures)?;
        line += prefix.matches('\n').count();
        let start = units + prefix.encode_utf16().count();
        units = start + matched.as_str().encode_utf16().count();
        if let (Some(output), Some(value)) = (&mut text, &replacement) {
            output.push_str(prefix);
            output.push_str(value);
            ensure!(
                output.len() <= PREVIEW_BYTES as usize,
                "Replacement exceeds the 512 KB limit in {path}"
            );
        }
        hits.push(Location {
            line,
            start,
            end: units,
            replacement,
        });
        cursor = matched.end();
        line += matched.as_str().matches('\n').count();
    }
    if let Some(output) = &mut text {
        output.push_str(&expected[cursor..]);
        ensure!(
            output.len() <= PREVIEW_BYTES as usize && !output.contains('\0'),
            "Invalid or oversized replacement in {path}"
        );
    }
    Ok((!hits.is_empty()).then_some(Matches {
        path,
        expected,
        text,
        hits,
    }))
}

impl Results {
    fn add(&mut self, mut row: Matches) {
        let size = row.expected.len() + row.text.as_ref().map_or(0, String::len);
        if self.bytes + size > PAYLOAD_BYTES || self.files.len() == MAX_FILES {
            self.limited = true;
            return;
        }
        if self.count + row.hits.len() > MAX_MATCHES {
            self.limited = true;
            row.text = None;
            row.hits.truncate(MAX_MATCHES - self.count);
        }
        if !row.hits.is_empty() {
            self.count += row.hits.len();
            self.bytes += size;
            self.files.push(row);
        }
    }
}

fn matches_filter(path: &str, include: &GlobSet, exclude: &GlobSet) -> bool {
    (include.is_empty() || include.is_match(path)) && !exclude.is_match(path)
}

pub(super) fn walk(root: &Path) -> ignore::Walk {
    walk_within(root, "")
}

pub(super) fn walk_within(root: &Path, within: &str) -> ignore::Walk {
    let target = root.join(within);
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .parents(false)
        .git_global(false)
        .require_git(false)
        .filter_entry(move |entry| {
            entry.depth() == 0
                || (entry.file_name().to_str().is_some_and(valid_part)
                    && (entry.path().starts_with(&target) || target.starts_with(entry.path())))
        })
        .sort_by_file_path(|a, b| a.cmp(b))
        .build()
}

#[derive(Default, Serialize)]
pub(crate) struct FileIndex {
    paths: Vec<String>,
    limited: bool,
    skipped: usize,
}

fn file_index(root: &Path) -> Result<FileIndex> {
    let mut index = FileIndex::default();
    let mut bytes = 0;
    let start = std::time::Instant::now();
    for (n, entry) in walk(root).enumerate() {
        if n >= 100_000 || bytes >= 4 * 1024 * 1024 || start.elapsed().as_secs() >= 5 {
            index.limited = true;
            break;
        }
        let Ok(entry) = entry else {
            index.skipped += 1;
            continue;
        };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let relative = entry.path().strip_prefix(root)?;
        if let Some(path) = relative.to_str().filter(|path| path.len() <= 4096) {
            bytes += path.len();
            index
                .paths
                .push(path.replace(std::path::MAIN_SEPARATOR, "/"));
        } else {
            index.skipped += 1;
        }
    }
    Ok(index)
}

#[tauri::command]
pub(crate) async fn workspace_file_index<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
) -> Result<FileIndex, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    super::roots::editor(repository, file_index).await
}

fn scan(root: &Path, query: Query) -> Result<Results> {
    let regex = query.compile()?;
    let include = globs(&query.include)?;
    let exclude = globs(&query.exclude)?;
    let mut found = Results::default();
    let start = std::time::Instant::now();
    for (n, entry) in walk(root).enumerate() {
        if n >= 100_000 || found.limited || start.elapsed().as_secs() >= 20 {
            found.limited = true;
            break;
        }
        let Ok(entry) = entry else {
            found.skipped += 1;
            continue;
        };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Some(path) = entry.path().strip_prefix(root)?.to_str() else {
            found.skipped += 1;
            continue;
        };
        let path = path.replace(std::path::MAIN_SEPARATOR, "/");
        if !matches_filter(&path, &include, &exclude) {
            continue;
        }
        if entry
            .metadata()
            .is_ok_and(|meta| meta.len() > PREVIEW_BYTES)
        {
            found.skipped += 1;
            continue;
        }
        inspect(&mut found, root, &query, &regex, path)?;
    }
    Ok(found)
}

fn inspect(
    results: &mut Results,
    root: &Path,
    query: &Query,
    regex: &Regex,
    path: String,
) -> Result<()> {
    let preview = match read(root, &path) {
        Ok(data) if !data.truncated => data,
        _ => {
            results.skipped += 1;
            return Ok(());
        }
    };
    results.scanned += 1;
    if let Some(row) = find(
        query,
        regex,
        path,
        preview.text,
        MAX_MATCHES - results.count,
    )? {
        results.add(row);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn workspace_search<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    query: Query,
) -> Result<Results, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    in_repository(repository, move |root| scan(root, query)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_files::editor::{self, Edit};
    use std::fs;

    #[test]
    fn quick_open_lists_only_relative_files_under_the_search_rules() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".gitignore"), "generated.ts\n").unwrap();
        for path in ["src/a b.rs", "src/generated.ts", ".git/config"] {
            fs::write(root.join(path), "hello").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("src"), root.join("alias")).unwrap();
        let index = file_index(root).unwrap();
        assert_eq!(index.paths, [".gitignore", "src/a b.rs"]);
        assert_eq!(index.skipped, 0);
        assert!(!index.limited);
    }

    #[test]
    fn previews_utf16_matches_and_validates_every_edit_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        for path in ["src/code.rs", "lib.rs", "test.rs", "ignore.rs", "other.txt"] {
            fs::write(root.join(path), "🐱 cat01\r\nCat02\n").unwrap();
        }
        fs::write(root.join(".gitignore"), "ignore.rs\n").unwrap();
        let results = scan(
            root,
            Query {
                query: "cat([0-9]+)".into(),
                regex: true,
                include: "*.rs".into(),
                exclude: "test.rs".into(),
                replacement: Some("kitten$1".into()),
                ..Query::default()
            },
        )
        .unwrap();
        assert_eq!(results.count, 4);
        let hits = &results.files[0].hits;
        assert_eq!((hits[0].start, hits[0].end, hits[1].line), (3, 8, 2));
        let edits: Vec<_> = results
            .files
            .into_iter()
            .map(|f| Edit {
                path: f.path,
                expected: f.expected,
                text: f.text.unwrap(),
            })
            .collect();
        assert_eq!(edits[0].text, "🐱 kitten01\r\nkitten02\n");
        let second = root.join(&edits[1].path);
        fs::write(&second, "user work").unwrap();
        assert!(editor::save_batch(root, &edits).is_err());
        assert_eq!(
            fs::read_to_string(root.join(&edits[0].path)).unwrap(),
            edits[0].expected
        );
        fs::write(&second, &edits[1].expected).unwrap();
        editor::save_batch(root, &edits).unwrap();
        assert_eq!(fs::read_to_string(second).unwrap(), edits[1].text);
    }

    #[test]
    fn incomplete_matches_never_produce_an_applyable_edit() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), "a".repeat(MAX_MATCHES + 1)).unwrap();
        let results = scan(
            dir.path(),
            Query {
                query: "a".into(),
                replacement: Some("b".into()),
                ..Query::default()
            },
        )
        .unwrap();
        assert!(results.limited && results.files[0].text.is_none());
        assert!(Query {
            query: "[".into(),
            regex: true,
            ..Query::default()
        }
        .compile()
        .is_err());
    }
}
