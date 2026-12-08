use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::tools::{
    DirectoryListing, FileExcerpt, FilePage, ListDirectoryInput, DEFAULT_DIRECTORY_LIMIT,
    DEFAULT_PAGE_BYTES, MAX_DIRECTORY_ENTRIES, MAX_PAGE_BYTES,
};

pub(crate) const READ_FILES: &str = "workspace.read_files";
pub(crate) const MIN_READ_FILES: usize = 2;
pub(crate) const MAX_READ_FILES: usize = 4;

#[derive(Debug, Clone)]
pub(crate) struct FilePageInput {
    pub path: PathBuf,
    pub offset: u64,
    pub max_bytes: usize,
}

pub(crate) fn batch_paths(args: &Value, worktree: &Path) -> Result<Vec<PathBuf>, String> {
    let paths = args
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.get("paths"))
        .and_then(Value::as_array)
        .filter(|paths| (MIN_READ_FILES..=MAX_READ_FILES).contains(&paths.len()))
        .ok_or("workspace.read_files requires a `paths` array of 2–4 distinct file paths")?;
    let mut seen = HashSet::with_capacity(paths.len());
    paths
        .iter()
        .map(|value| {
            let path = value
                .as_str()
                .filter(|path| !path.is_empty())
                .ok_or("workspace.read_files paths must be non-empty strings")?;
            let path = worktree.join(path);
            if !seen.insert(path.clone()) {
                return Err("workspace.read_files paths must be distinct".into());
            }
            Ok(path)
        })
        .collect()
}

pub(crate) fn batch_page_limit(paths: &[PathBuf], checkout: &Path) -> Result<usize, &'static str> {
    // Leave room for the summary, each JSON-escaped path, the page's two
    // cursors, its source label and the separator newline.
    let metadata_bytes = 64
        + paths
            .iter()
            .map(|path| {
                let path = model_path(path, checkout).to_string_lossy();
                json!(path).to_string().len() + 256
            })
            .sum::<usize>();
    MAX_PAGE_BYTES
        .checked_sub(metadata_bytes)
        .and_then(|bytes| bytes.checked_div(paths.len()))
        .map(|bytes| bytes.min(DEFAULT_PAGE_BYTES))
        .filter(|limit| *limit >= 4)
        .ok_or("file paths leave too little room in the 64 KiB response; use workspace.read_file")
}

pub(crate) fn file_page(args: &Value, path: &Path) -> Result<Option<FilePageInput>, String> {
    if args.get("offset").is_none() && args.get("max_bytes").is_none() {
        return Ok(None);
    }
    if args.get("range").is_some() {
        return Err("workspace.read_file cannot combine range with byte paging".into());
    }
    let offset = unsigned(args, "offset", 0)?;
    let max_bytes = unsigned(args, "max_bytes", DEFAULT_PAGE_BYTES as u64)?;
    if !(1..=MAX_PAGE_BYTES as u64).contains(&max_bytes) {
        return Err(format!("max_bytes must be between 1 and {MAX_PAGE_BYTES}"));
    }
    Ok(Some(FilePageInput {
        path: path.to_path_buf(),
        offset,
        max_bytes: max_bytes as usize,
    }))
}

pub(crate) fn file_range(args: &Value) -> Result<Option<(usize, usize)>, String> {
    let Some(value) = args.get("range") else {
        return Ok(None);
    };
    let values = value
        .as_array()
        .filter(|range| range.len() == 2)
        .ok_or("range must be an inclusive [start, end] pair")?;
    let start = line_number(&values[0])?;
    let end = line_number(&values[1])?;
    if end < start {
        return Err("range end precedes start".into());
    }
    Ok(Some((start, end)))
}

fn line_number(value: &Value) -> Result<usize, String> {
    value
        .as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .filter(|number| *number > 0)
        .ok_or_else(|| "range line numbers must be positive integers".into())
}

fn unsigned(args: &Value, key: &str, default: u64) -> Result<u64, String> {
    args.get(key).map_or(Ok(default), |value| {
        value
            .as_u64()
            .ok_or_else(|| format!("{key} must be a non-negative integer"))
    })
}

pub(crate) fn directory(args: &Value, worktree: &Path) -> Result<ListDirectoryInput, String> {
    let raw = args.get("path").map_or(Ok("."), |value| {
        value
            .as_str()
            .filter(|path| !path.is_empty())
            .ok_or("path must be a non-empty string")
    })?;
    let limit = unsigned(args, "limit", DEFAULT_DIRECTORY_LIMIT as u64)?;
    if !(1..=MAX_DIRECTORY_ENTRIES as u64).contains(&limit) {
        return Err(format!(
            "limit must be between 1 and {MAX_DIRECTORY_ENTRIES}"
        ));
    }
    let path = PathBuf::from(raw);
    Ok(ListDirectoryInput {
        path: if path.is_absolute() {
            path
        } else {
            worktree.join(path)
        },
        limit: limit as usize,
    })
}

/// Tool output should contain paths the model can pass straight back. Keep
/// independently granted files outside the checkout explicitly absolute.
pub(crate) fn model_path<'a>(path: &'a Path, checkout: &Path) -> &'a Path {
    match path.strip_prefix(checkout) {
        Ok(relative) if relative.as_os_str().is_empty() => Path::new("."),
        Ok(relative) => relative,
        Err(_) => path,
    }
}

pub(crate) fn excerpt_header(excerpt: &FileExcerpt, checkout: &Path) -> String {
    let total = if excerpt.total_lines_exact {
        excerpt.total_lines.to_string()
    } else {
        format!("at least {} observed", excerpt.total_lines)
    };
    let metadata = json!({"next_offset":excerpt.next_offset,"truncated":excerpt.truncated,"lossy":excerpt.lossy});
    format!(
        "{:?} (lines {}-{} of {total})\n{metadata}\n",
        model_path(&excerpt.path, checkout),
        excerpt.start_line,
        excerpt.end_line
    )
}

fn file_page_metadata(page: &FilePage, checkout: &Path) -> Value {
    json!({"path":model_path(&page.path, checkout),"total_bytes":page.total_bytes,"offset":page.offset,
        "next_offset":page.next_offset,"eof":page.eof,"lossy":page.lossy})
}

pub(crate) fn render_file_page(page: FilePage, checkout: &Path) -> String {
    let metadata = file_page_metadata(&page, checkout);
    format!("{metadata}\n{}", page.content)
}

pub(crate) fn render_batch_page(page: FilePage, checkout: &Path, source: String) -> String {
    let mut metadata = file_page_metadata(&page, checkout);
    metadata["content_bytes"] = json!(page.content.len());
    metadata["source"] = json!(source);
    format!("{metadata}\n{}\n", page.content)
}

pub(crate) fn render_directory(listing: DirectoryListing, checkout: &Path) -> String {
    let mut text = String::new();
    let mut returned = 0;
    for entry in &listing.entries {
        let child = listing.path.join(&entry.name);
        let path = serde_json::to_string(&model_path(&child, checkout).to_string_lossy())
            .expect("strings serialize");
        let line = format!("{}\t{path}\n", entry.kind.label());
        if text.len() + line.len() > MAX_PAGE_BYTES {
            break;
        }
        text.push_str(&line);
        returned += 1;
    }
    let metadata = json!({"path":model_path(&listing.path, checkout),"returned_entries":returned,
        "truncated":listing.truncated || returned < listing.entries.len(),
        "scan_limit_reached":listing.scan_limit_reached});
    format!("{metadata}\n{text}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{DirectoryEntry, DirectoryEntryKind};

    #[test]
    fn malformed_ranges_and_page_arguments_never_fall_back_to_a_default_read() {
        for args in [
            json!({"range":null}),
            json!({"range":[1]}),
            json!({"range":[0,2]}),
            json!({"range":[3,2]}),
            json!({"range":[1,2.5]}),
        ] {
            assert!(file_range(&args).is_err());
        }
        assert_eq!(file_range(&json!({"range":[3,7]})).unwrap(), Some((3, 7)));
        for args in [
            json!({"offset":-1}),
            json!({"max_bytes":0}),
            json!({"max_bytes":65537}),
            json!({"range":[1,2],"offset":0}),
        ] {
            assert!(file_page(&args, Path::new("a.rs")).is_err());
        }
    }

    #[test]
    fn directory_output_quotes_names_and_bounds_escape_expansion() {
        let listing = DirectoryListing {
            path: PathBuf::from("."),
            entries: (0..200)
                .map(|_| DirectoryEntry {
                    name: "\u{1}".repeat(255),
                    kind: DirectoryEntryKind::File,
                })
                .collect(),
            truncated: false,
            scan_limit_reached: false,
        };
        let output = render_directory(listing, Path::new("."));
        let (header, body) = output.split_once('\n').unwrap();
        let metadata: Value = serde_json::from_str(header).unwrap();
        assert_eq!(metadata["truncated"], true);
        assert!(!body.contains('\u{1}'));
        assert!(body.len() <= MAX_PAGE_BYTES);
        assert!(metadata["returned_entries"].as_u64().unwrap() < 200);
    }

    #[test]
    fn directory_results_return_reusable_paths_from_the_checkout() {
        let root = Path::new("/work/project");
        let listing = DirectoryListing {
            path: root.join("test cases"),
            entries: vec![DirectoryEntry {
                name: "sample.py".into(),
                kind: DirectoryEntryKind::File,
            }],
            truncated: false,
            scan_limit_reached: false,
        };
        let output = render_directory(listing, root);
        assert!(output.contains("file\t\"test cases/sample.py\""));
        assert!(!output.contains("/work"));
        assert_eq!(model_path(root, root), Path::new("."));
        let external = Path::new("/work/project-backup/src.py");
        assert_eq!(model_path(external, root), external);
    }

    #[test]
    fn directory_requests_keep_relative_paths_and_reject_invalid_limits() {
        let input = directory(&json!({}), Path::new("/workspace")).unwrap();
        assert_eq!(input.path, Path::new("/workspace/."));
        for args in [
            json!({"limit":0}),
            json!({"limit":201}),
            json!({"path":null}),
        ] {
            assert!(directory(&args, Path::new("/workspace")).is_err());
        }
    }
}
