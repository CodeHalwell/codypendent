//! `workspace.edit_file` — targeted, exact search/replace edits confined to
//! the run's granted write scope (the run's disposable worktree).
//!
//! This is the structured-argument alternative to `git.apply_patch`
//! (`crates/runtime/src/tools/git.rs`) for a **targeted** change to an
//! existing file: the model supplies one or more `{search, replace}` pairs
//! instead of reproducing an exact unified diff (context lines and `@@`
//! offsets a weak model is poor at getting byte-perfect). Robust for editing
//! large files without reproducing them whole.
//!
//! ## Containment (the security boundary)
//!
//! Mirrors [`WriteFile`](super::WriteFile) exactly: [`PathScope::resolve`]
//! canonicalizes `path` and classifies that *same* resolved path in one call
//! (no-TOCTOU seam), and [`EditFile::execute`] acts only on that resolved
//! [`PathBuf`]. Immediately before reading (and again the guard is checked
//! only once, since nothing else touches the path in between), a
//! `symlink_metadata` of the exact resolved path refuses a symlink or
//! directory found there (the leaf-swap guard).
//!
//! ## Match semantics — exact, unique, sequential, atomic
//!
//! See [`EditFile::execute`] for the full contract: each `search` must match
//! **exactly once** in the buffer as it stands *after* all earlier edits have
//! been applied; a failure to match uniquely fails the whole call and writes
//! nothing.

use std::borrow::Cow;
use std::path::PathBuf;

use codypendent_daemon::policy::PathScope;
use serde_json::Value;

use super::edit_match::{self, MatchFailure, MatchStage};
use super::{secure_fs, CapabilityKind, ToolError};

/// Largest file `edit_file` will hold in memory to search. Mirrors
/// `read_file.rs`'s `MAX_READ_BYTES` ceiling — far larger than any real
/// source file; a file beyond this is refused rather than silently
/// truncated (truncating could corrupt a match that spans the cut).
const MAX_EDIT_BYTES: u64 = 64 * 1024 * 1024;

/// A single search/replace pair within a `workspace.edit_file` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdit {
    /// The exact literal text to find. Must be non-empty.
    pub search: String,
    /// The text to substitute in place of the single matched occurrence.
    pub replace: String,
}

/// Typed input for [`EditFile::execute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditFileInput {
    /// The file to edit. Must already exist (new files use `workspace.write_file`).
    pub path: PathBuf,
    /// One or more edits, applied in order. Must be non-empty.
    pub edits: Vec<FileEdit>,
}

/// The result of a successful `workspace.edit_file` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditFileOutcome {
    /// The resolved path that was actually written — the same [`PathBuf`]
    /// [`PathScope::resolve`] classified, not a re-derived one.
    pub path: PathBuf,
    /// The number of edits applied (== `input.edits.len()` on success, since
    /// the call is all-or-nothing).
    pub edits_applied: usize,
    /// How many of the applied edits were matched by a fallback stage rather
    /// than byte-exactly. Disclosed in `observation()` — a fuzzy apply is
    /// never passed off as exact.
    pub fuzzy_matches: usize,
}

impl EditFileOutcome {
    /// The honest, model- and user-facing observation: what actually
    /// happened, never a fabricated success.
    #[must_use]
    pub fn observation(&self) -> String {
        let base = format!(
            "applied {} edit(s) to {}",
            self.edits_applied,
            self.path.display()
        );
        if self.fuzzy_matches == 0 {
            base
        } else {
            format!("{base} ({} via fuzzy match)", self.fuzzy_matches)
        }
    }
}

/// The `workspace.edit_file` tool.
pub struct EditFile;

impl EditFile {
    /// The stable tool name.
    pub const NAME: &'static str = "workspace.edit_file";

    /// Capability classes this tool draws on.
    pub fn required_capabilities() -> &'static [CapabilityKind] {
        &[CapabilityKind::FileWrite]
    }

    /// Apply `input.edits` to `input.path` in order, confined to `scope`.
    pub async fn execute(
        input: &EditFileInput,
        scope: &PathScope,
    ) -> Result<EditFileOutcome, ToolError> {
        let path = input.path.clone();
        let edits = input.edits.clone();
        let scope = scope.clone();
        tokio::task::spawn_blocking(move || {
            use std::io::Read as _;

            let mut scoped = secure_fs::open_edit(&path, &scope)?;
            let metadata = scoped.file.metadata()?;
            if metadata.len() > MAX_EDIT_BYTES {
                return Err(ToolError::FileTooLarge {
                    path: scoped.path,
                    cap: MAX_EDIT_BYTES,
                });
            }
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            scoped.file.read_to_end(&mut bytes)?;
            let mut buffer = String::from_utf8(bytes).map_err(|e| {
                ToolError::Other(anyhow::anyhow!(
                    "{}: file is not valid UTF-8: {e}",
                    scoped.path.display()
                ))
            })?;

            // Compute the full result in memory; nothing is written until every
            // edit has matched uniquely (atomicity).
            let mut fuzzy_matches = 0usize;
            for (zero_based, edit) in edits.iter().enumerate() {
                let index = zero_based + 1;
                if edit.search.is_empty() {
                    return Err(ToolError::EmptySearch { index });
                }
                match find_edit_span(&buffer, &edit.search) {
                    Ok(m) => {
                        if m.stage != MatchStage::Exact {
                            fuzzy_matches += 1;
                        }
                        let replacement = replacement_at(&buffer, m.start, &edit.replace);
                        buffer.replace_range(m.start..m.start + m.len, &replacement);
                    }
                    Err(MatchFailure::NotFound) => {
                        return Err(ToolError::SearchNotFound {
                            path: scoped.path.clone(),
                            index,
                        });
                    }
                    Err(MatchFailure::Ambiguous { count }) => {
                        return Err(ToolError::SearchAmbiguous {
                            path: scoped.path.clone(),
                            index,
                            count,
                        });
                    }
                    Err(MatchFailure::Disproportionate) => {
                        return Err(ToolError::DisproportionateMatch {
                            path: scoped.path.clone(),
                            index,
                        });
                    }
                }
            }

            // Publish the result by writing a sibling temp file and renaming it
            // over the leaf, NOT by truncating the open file. `set_len(0)` +
            // `write_all` destroys the user's file for any failure in between —
            // ENOSPC, EIO, or the daemon being killed mid-write leaves a
            // truncated or empty file with no copy of the original anywhere.
            // Every edit above was computed in memory precisely so nothing is
            // written until the whole result is known; the publish step has to
            // be all-or-nothing too, or that atomicity ends at the syscall.
            secure_fs::replace_contents(&scoped, buffer.as_bytes())?;
            Ok(EditFileOutcome {
                edits_applied: edits.len(),
                path: scoped.path,
                fuzzy_matches,
            })
        })
        .await
        .map_err(|error| ToolError::Other(anyhow::anyhow!("edit worker failed: {error}")))?
    }
}

// Line-oriented reads expose LF to the model. Match that view, then map the
// accepted span back to original bytes so unrelated mixed endings survive.
fn find_edit_span(content: &str, search: &str) -> Result<edit_match::MatchResult, MatchFailure> {
    let search = normalized_lf(search);
    let normalized = normalized_lf(content);
    let mut matched = edit_match::find_unique_span(&normalized, &search)?;
    if matches!(normalized, Cow::Owned(_)) {
        matched.start = raw_offset(content, matched.start);
        matched.len = raw_offset(&content[matched.start..], matched.len);
    }
    Ok(matched)
}

fn raw_offset(content: &str, mut offset: usize) -> usize {
    for (cr, _) in content.match_indices("\r\n") {
        if cr >= offset {
            break;
        }
        offset += 1;
    }
    offset
}

fn normalized_lf(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

fn replacement_at<'a>(content: &str, start: usize, replacement: &'a str) -> Cow<'a, str> {
    if !replacement.contains('\n') {
        return Cow::Borrowed(replacement);
    }
    // Follow the edited line's own terminator, or the preceding terminator
    // when editing the final unterminated line.
    let newline = content[start..]
        .find('\n')
        .map(|i| start + i)
        .or_else(|| content[..start].rfind('\n'));
    let replacement = normalized_lf(replacement);
    if newline.is_some_and(|i| content[..i].ends_with('\r')) {
        Cow::Owned(replacement.replace('\n', "\r\n"))
    } else {
        replacement
    }
}

/// Parse `workspace.edit_file` arguments: `path` (required string) and
/// `edits` (required non-empty array of `{search, replace}` objects, both
/// required strings; `search` must be non-empty).
pub fn parse_edit_file(args: &Value) -> Result<EditFileInput, String> {
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or("workspace.edit_file requires a string `path`")?;
    let edits_value = args
        .get("edits")
        .and_then(Value::as_array)
        .ok_or(r#"workspace.edit_file requires an array `edits`, for example {"path":"file.py","edits":[{"search":"old text","replace":"new text"}]}"#)?;
    if edits_value.is_empty() {
        return Err("workspace.edit_file requires at least one edit".to_string());
    }

    let mut edits = Vec::with_capacity(edits_value.len());
    for (zero_based, entry) in edits_value.iter().enumerate() {
        let index = zero_based + 1;
        let search = entry
            .get("search")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("edit {index}: requires a string `search`"))?;
        if search.is_empty() {
            return Err(format!("edit {index}: search text must not be empty"));
        }
        let replace = entry
            .get("replace")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("edit {index}: requires a string `replace`"))?;
        edits.push(FileEdit {
            search: search.to_string(),
            replace: replace.to_string(),
        });
    }

    Ok(EditFileInput {
        path: PathBuf::from(path),
        edits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    /// A scope rooted at `root` with no deny entries.
    fn scope_for(root: &std::path::Path) -> PathScope {
        PathScope::new(vec![root.to_path_buf()], vec![])
    }

    #[tokio::test]
    async fn edits_keep_local_line_endings_and_original_unedited_bytes() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("mixed.txt");
        let scope = scope_for(&root);
        let source = "\u{feff}head\nα\r\nβ\r\nγ\nfoot";
        std::fs::write(&path, source).unwrap();
        let input = parse_edit_file(&serde_json::json!({
            "path": path,
            "edits": [
                {"search": "α\nβ", "replace": "一\n二\n三"},
                {"search": "二\r\n三", "replace": "三\r\n四"},
                {"search": "foot", "replace": "end\r\n!"}
            ]
        }))
        .unwrap();
        let result = EditFile::execute(&input, &scope).await.unwrap();
        assert_eq!(result.fuzzy_matches, 0);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}head\n一\r\n三\r\n四\r\nγ\nend\n!"
        );
    }

    #[tokio::test]
    async fn equivalent_lf_and_crlf_targets_refuse_the_whole_edit() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("mixed.txt");
        let source = "header\nstart\nend\nstart\r\nend\r\n";
        std::fs::write(&path, source).unwrap();
        let input = parse_edit_file(&serde_json::json!({
            "path": path,
            "edits": [
                {"search": "header", "replace": "title"},
                {"search": "start\nend", "replace": "replacement"}
            ]
        }))
        .unwrap();
        let err = EditFile::execute(&input, &scope_for(&root))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            ToolError::SearchAmbiguous {
                index: 2,
                count: 2,
                ..
            }
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }

    #[tokio::test]
    async fn unique_match_is_replaced() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(root.join("f.txt"), "hello world").unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: "world".to_string(),
                replace: "there".to_string(),
            }],
        };
        let outcome = EditFile::execute(&input, &scope).await.unwrap();

        assert_eq!(outcome.edits_applied, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "hello there"
        );
        assert_eq!(
            outcome.observation(),
            format!("applied 1 edit(s) to {}", outcome.path.display())
        );
    }

    /// The edited result is PUBLISHED by renaming a fully-written temp file over
    /// the target, never by truncating the target and writing into it.
    ///
    /// In-place truncation destroys the user's file the moment anything goes
    /// wrong between `set_len(0)` and the end of `write_all` — a full disk, an
    /// I/O error, a killed daemon — and there is no copy of the original
    /// anywhere. That failure cannot be injected here, but its signature can be
    /// observed directly: a hard link taken before the edit still holds the
    /// ORIGINAL bytes afterwards, which is only true if the original inode was
    /// never written into. Reverting to `set_len(0)` + `write_all` makes the
    /// link show the new contents and fails this test.
    ///
    /// A rename installs a new inode, so the file's permission bits are carried
    /// across explicitly — asserted here because losing them (an executable
    /// script silently becoming 0o600) would be its own data loss.
    #[tokio::test]
    async fn the_original_file_is_never_written_in_place() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        let target = root.join("script.sh");
        std::fs::write(&target, "echo hello world\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o750)).unwrap();

        // A second name for the SAME inode: whatever the edit writes in place
        // would be visible through it.
        let witness = root.join("same-inode.sh");
        std::fs::hard_link(&target, &witness).unwrap();

        let input = EditFileInput {
            path: target.clone(),
            edits: vec![FileEdit {
                search: "world".to_string(),
                replace: "there".to_string(),
            }],
        };
        EditFile::execute(&input, &scope).await.unwrap();

        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "echo hello there\n",
            "the edit landed"
        );
        assert_eq!(
            std::fs::read_to_string(&witness).unwrap(),
            "echo hello world\n",
            "the original bytes were never overwritten in place"
        );
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
            0o750,
            "the replacement carries the original's permission bits"
        );

        // No temporary is left behind on the success path.
        let strays: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().starts_with(".codypendent-edit-"))
            .collect();
        assert!(strays.is_empty(), "temporary files left behind: {strays:?}");
    }

    #[tokio::test]
    async fn search_not_found_leaves_file_unchanged() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(root.join("f.txt"), "hello world").unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: "nope".to_string(),
                replace: "x".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        match &err {
            ToolError::SearchNotFound { index, .. } => assert_eq!(*index, 1),
            other => panic!("expected SearchNotFound, got {other:?}"),
        }
        assert_eq!(
            err.to_string(),
            format!(
                "edit 1: search text not found in {}",
                root.join("f.txt").display()
            )
        );
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "hello world"
        );
    }

    #[tokio::test]
    async fn ambiguous_match_leaves_file_unchanged() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(root.join("f.txt"), "aa bb aa").unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: "aa".to_string(),
                replace: "cc".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        match &err {
            ToolError::SearchAmbiguous { index, count, .. } => {
                assert_eq!(*index, 1);
                assert_eq!(*count, 2);
            }
            other => panic!("expected SearchAmbiguous, got {other:?}"),
        }
        assert_eq!(
            err.to_string(),
            "edit 1: search text is ambiguous (at least 2 matches) — include more surrounding context so it is unique"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "aa bb aa"
        );
    }

    #[tokio::test]
    async fn empty_search_is_rejected() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(root.join("f.txt"), "hello world").unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: String::new(),
                replace: "x".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::EmptySearch { index: 1 }));
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "hello world"
        );
    }

    #[tokio::test]
    async fn multiple_edits_apply_sequentially_against_the_evolving_buffer() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(root.join("f.txt"), "hello world").unwrap();

        // Edit 2's search text ("there friend") does not exist in the
        // original file — it only exists after edit 1 has run. This proves
        // edits apply sequentially against the evolving buffer, not all
        // against the original.
        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![
                FileEdit {
                    search: "world".to_string(),
                    replace: "there friend".to_string(),
                },
                FileEdit {
                    search: "there friend".to_string(),
                    replace: "there, friend!".to_string(),
                },
            ],
        };
        let outcome = EditFile::execute(&input, &scope).await.unwrap();

        assert_eq!(outcome.edits_applied, 2);
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "hello there, friend!"
        );
    }

    #[tokio::test]
    async fn atomicity_a_later_failing_edit_leaves_the_file_byte_for_byte_unchanged() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        let original = "one two three";
        std::fs::write(root.join("f.txt"), original).unwrap();

        // Edit 1 would succeed in isolation (replacing "one" with "1"), but
        // edit 2 is ambiguous ("t" appears many times), so the whole call
        // must fail and edit 1 must NOT be persisted.
        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![
                FileEdit {
                    search: "one".to_string(),
                    replace: "1".to_string(),
                },
                FileEdit {
                    search: "t".to_string(),
                    replace: "T".to_string(),
                },
            ],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::SearchAmbiguous { index: 2, .. }));
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            original,
            "edit 1 must not have been partially persisted"
        );
    }

    #[tokio::test]
    async fn relative_escape_is_denied_and_nothing_is_written() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("inside")).unwrap();
        std::fs::write(root.join("outside.txt"), "secret").unwrap();
        let scope = PathScope::new(vec![root.join("inside")], vec![]);

        let input = EditFileInput {
            path: root.join("inside/../outside.txt"),
            edits: vec![FileEdit {
                search: "secret".to_string(),
                replace: "pwned".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::PathOutOfScope(_)));
        assert_eq!(
            std::fs::read_to_string(root.join("outside.txt")).unwrap(),
            "secret"
        );
    }

    #[tokio::test]
    async fn denied_subpath_is_refused_and_nothing_is_written() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("secret")).unwrap();
        std::fs::write(root.join("secret/file.txt"), "classified").unwrap();
        let scope = PathScope::new(vec![root.clone()], vec![root.join("secret")]);

        let input = EditFileInput {
            path: root.join("secret/file.txt"),
            edits: vec![FileEdit {
                search: "classified".to_string(),
                replace: "leaked".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::PathDenied(_)));
        assert_eq!(
            std::fs::read_to_string(root.join("secret/file.txt")).unwrap(),
            "classified"
        );
    }

    #[tokio::test]
    async fn leaf_symlink_is_refused_and_nothing_is_written() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);

        let leaf = root.join("planted_link.txt");
        symlink(root.join("does_not_exist.txt"), &leaf).unwrap();

        let input = EditFileInput {
            path: leaf.clone(),
            edits: vec![FileEdit {
                search: "x".to_string(),
                replace: "y".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::NotRegularFile(_)));
        assert!(std::fs::symlink_metadata(&leaf)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[tokio::test]
    async fn leaf_directory_is_refused_and_nothing_is_written() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::create_dir(root.join("a_directory")).unwrap();

        let input = EditFileInput {
            path: root.join("a_directory"),
            edits: vec![FileEdit {
                search: "x".to_string(),
                replace: "y".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::NotRegularFile(_)));
    }

    #[tokio::test]
    async fn missing_file_is_an_io_error() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);

        let input = EditFileInput {
            path: root.join("does_not_exist.txt"),
            edits: vec![FileEdit {
                search: "x".to_string(),
                replace: "y".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        assert!(matches!(err, ToolError::Io(_)));
    }

    #[tokio::test]
    async fn file_over_the_cap_is_refused_and_nothing_is_written() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);

        // Sparse file: seek past the cap and write one byte, so the file's
        // reported length exceeds MAX_EDIT_BYTES without actually writing
        // 64MiB of data to disk.
        let path = root.join("huge.bin");
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut file = std::fs::File::create(&path).unwrap();
            file.seek(SeekFrom::Start(MAX_EDIT_BYTES + 1)).unwrap();
            file.write_all(b"x").unwrap();
        }

        let input = EditFileInput {
            path: path.clone(),
            edits: vec![FileEdit {
                search: "x".to_string(),
                replace: "y".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();

        match &err {
            ToolError::FileTooLarge { cap, .. } => assert_eq!(*cap, MAX_EDIT_BYTES),
            other => panic!("expected FileTooLarge, got {other:?}"),
        }
    }

    #[test]
    fn parses_required_fields() {
        let args = serde_json::json!({
            "path": "src/lib.rs",
            "edits": [{"search": "foo", "replace": "bar"}]
        });
        let parsed = parse_edit_file(&args).unwrap();
        assert_eq!(parsed.path, PathBuf::from("src/lib.rs"));
        assert_eq!(parsed.edits.len(), 1);
        assert_eq!(parsed.edits[0].search, "foo");
        assert_eq!(parsed.edits[0].replace, "bar");
    }

    #[test]
    fn parses_multiple_edits() {
        let args = serde_json::json!({
            "path": "f.txt",
            "edits": [
                {"search": "a", "replace": "b"},
                {"search": "c", "replace": "d"}
            ]
        });
        let parsed = parse_edit_file(&args).unwrap();
        assert_eq!(parsed.edits.len(), 2);
    }

    #[test]
    fn missing_path_is_rejected() {
        let args = serde_json::json!({"edits": [{"search": "a", "replace": "b"}]});
        assert!(parse_edit_file(&args).is_err());
    }

    #[test]
    fn missing_edits_is_rejected() {
        let args = serde_json::json!({"path": "f.txt"});
        assert!(parse_edit_file(&args).is_err());
    }

    #[test]
    fn empty_edits_array_is_rejected() {
        let args = serde_json::json!({"path": "f.txt", "edits": []});
        assert!(parse_edit_file(&args).is_err());
    }

    #[test]
    fn empty_search_in_an_edit_is_rejected_at_parse_time() {
        let args = serde_json::json!({
            "path": "f.txt",
            "edits": [{"search": "", "replace": "b"}]
        });
        assert!(parse_edit_file(&args).is_err());
    }

    #[test]
    fn missing_replace_is_rejected() {
        let args = serde_json::json!({
            "path": "f.txt",
            "edits": [{"search": "a"}]
        });
        assert!(parse_edit_file(&args).is_err());
    }

    #[tokio::test]
    async fn fuzzy_line_trimmed_edit_applies_and_is_disclosed() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(
            root.join("f.txt"),
            "function test() {\n    let a = 1;\n    let b = 2;\n}\n",
        )
        .unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: "  let a = 1;\n  let b = 2;".to_string(),
                replace: "    let a = 10;\n    let b = 20;".to_string(),
            }],
        };
        let outcome = EditFile::execute(&input, &scope).await.unwrap();

        assert_eq!(outcome.edits_applied, 1);
        assert_eq!(outcome.fuzzy_matches, 1);
        assert!(outcome.observation().ends_with("(1 via fuzzy match)"));
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "function test() {\n    let a = 10;\n    let b = 20;\n}\n"
        );
    }

    #[tokio::test]
    async fn fuzzy_match_that_is_ambiguous_fails_and_writes_nothing() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        let original = "block\n    line 1\nblock\n    line 1\n";
        std::fs::write(root.join("f.txt"), original).unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: "line 1".to_string(),
                replace: "line 2".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();
        assert!(matches!(err, ToolError::SearchAmbiguous { count: 2, .. }));
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            original
        );
    }

    #[tokio::test]
    async fn disproportionate_match_is_refused_and_writes_nothing() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        let original = "line 1\nline 2\nline 3\nline 4\nline 5\n";
        std::fs::write(root.join("f.txt"), original).unwrap();

        // 1-line search with escaped newlines matching 5 lines -> cand_lines (5) >= max(1+3, 2) = 4
        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: r"line 1\nline 2\nline 3\nline 4\nline 5".to_string(),
                replace: "replaced".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();
        assert_eq!(err.code(), "tool.disproportionate-match");
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            original
        );
    }

    #[tokio::test]
    async fn exact_ambiguity_still_reports_exact_count() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        let original = "aa bb aa";
        std::fs::write(root.join("f.txt"), original).unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![FileEdit {
                search: "aa".to_string(),
                replace: "xx".to_string(),
            }],
        };
        let err = EditFile::execute(&input, &scope).await.unwrap_err();
        assert!(matches!(err, ToolError::SearchAmbiguous { count: 2, .. }));
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            original
        );
    }

    #[tokio::test]
    async fn cascade_respects_the_evolving_buffer() {
        let dir = tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let scope = scope_for(&root);
        std::fs::write(root.join("f.txt"), "hello world").unwrap();

        let input = EditFileInput {
            path: root.join("f.txt"),
            edits: vec![
                FileEdit {
                    search: "world".to_string(),
                    replace: "\ntarget\n    indented_code".to_string(),
                },
                FileEdit {
                    search: "  target\n  indented_code".to_string(),
                    replace: "final_code".to_string(),
                },
            ],
        };
        let outcome = EditFile::execute(&input, &scope).await.unwrap();
        assert_eq!(outcome.edits_applied, 2);
        assert_eq!(outcome.fuzzy_matches, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            "hello \nfinal_code"
        );
    }
}
