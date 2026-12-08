//! `workspace.read_file` — bounded reads confined to the granted read scope.

use std::io::{BufRead, Read, Seek};
use std::path::{Path, PathBuf};

use codypendent_daemon::policy::PathScope;
use codypendent_protocol::ProposedAction;

use super::{decode_byte_page, secure_fs, CapabilityKind, ToolError, MAX_PAGE_BYTES};

const DEFAULT_MAX_LINES: usize = 200;
const MAX_READ_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ReadFileInput {
    pub path: PathBuf,
    pub range: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct FileExcerpt {
    pub path: PathBuf,
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
    pub total_lines_exact: bool,
    pub truncated: bool,
    pub next_offset: Option<u64>,
    pub lossy: bool,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct FilePage {
    pub path: PathBuf,
    pub total_bytes: u64,
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub eof: bool,
    pub content: String,
    pub lossy: bool,
}

pub struct ReadFile;

impl ReadFile {
    pub const NAME: &'static str = "workspace.read_file";

    pub fn required_capabilities() -> &'static [CapabilityKind] {
        &[CapabilityKind::FileRead]
    }

    pub fn proposed_action(input: &ReadFileInput) -> ProposedAction {
        ProposedAction::ReadFiles {
            paths: vec![input.path.to_string_lossy().into_owned()],
        }
    }

    pub async fn execute(
        input: &ReadFileInput,
        scope: &PathScope,
    ) -> Result<FileExcerpt, ToolError> {
        validate_range(input.range)?;
        let file = open_file(&input.path, scope).await?;
        let input = input.clone();
        tokio::task::spawn_blocking(move || read_excerpt(file.file, &input))
            .await
            .map_err(|error| ToolError::Other(anyhow::anyhow!("read worker failed: {error}")))?
    }

    pub async fn page(
        path: &Path,
        scope: &PathScope,
        offset: u64,
        max_bytes: usize,
    ) -> Result<FilePage, ToolError> {
        let scoped = open_file(path, scope).await?;
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let mut file = scoped.file;
            let total = file.metadata()?.len();
            if offset > total {
                return Err(ToolError::Other(anyhow::anyhow!(
                    "byte offset {offset} exceeds file size {total}"
                )));
            }
            file.seek(std::io::SeekFrom::Start(offset))?;
            let limit = max_bytes.min(MAX_PAGE_BYTES);
            let mut bytes = Vec::new();
            file.take(limit as u64 + 3).read_to_end(&mut bytes)?;
            let page = decode_byte_page(&bytes, offset, total, limit)
                .map_err(|error| ToolError::Other(anyhow::anyhow!(error)))?;
            Ok(FilePage {
                path,
                total_bytes: total,
                offset: page.offset,
                next_offset: page.next_offset,
                eof: page.eof,
                content: page.content,
                lossy: page.lossy,
            })
        })
        .await
        .map_err(|error| ToolError::Other(anyhow::anyhow!("read worker failed: {error}")))?
    }
}

async fn open_file(path: &Path, scope: &PathScope) -> Result<secure_fs::ScopedFile, ToolError> {
    let requested = path.to_path_buf();
    let granted = scope.clone();
    let result = tokio::task::spawn_blocking(move || secure_fs::open_read(&requested, &granted))
        .await
        .map_err(|error| ToolError::Other(anyhow::anyhow!("read worker failed: {error}")))?;
    match result {
        Err(ToolError::Io(ref error)) if error.kind() == std::io::ErrorKind::NotFound => {
            let requested = path.to_path_buf();
            let granted = scope.clone();
            let suggestions =
                tokio::task::spawn_blocking(move || did_you_mean(&requested, &granted))
                    .await
                    .unwrap_or_default();
            Err(ToolError::FileNotFound {
                path: path.to_path_buf(),
                suggestions,
            })
        }
        result => result,
    }
}

fn validate_range(range: Option<(usize, usize)>) -> Result<(), ToolError> {
    if let Some((start, end)) = range {
        let reason = if start == 0 {
            Some("line numbers are 1-based")
        } else if end < start {
            Some("end precedes start")
        } else {
            None
        };
        if let Some(reason) = reason {
            return Err(ToolError::InvalidRange {
                start,
                end,
                reason: reason.into(),
            });
        }
    }
    Ok(())
}

struct CapturedLine {
    number: usize,
    offset: u64,
    bytes: Vec<u8>,
}

struct Capture {
    start: usize,
    end: usize,
    lines: Vec<CapturedLine>,
    stored: usize,
    omitted: Option<u64>,
}

impl Capture {
    fn observe(&mut self, bytes: &[u8], number: usize, offset: u64) {
        if number < self.start {
            return;
        }
        if number > self.end || self.stored == MAX_PAGE_BYTES + 3 {
            self.omitted.get_or_insert(offset);
            return;
        }
        if self.lines.last().is_none_or(|line| line.number != number) {
            if self.lines.len() == DEFAULT_MAX_LINES {
                self.omitted.get_or_insert(offset);
                return;
            }
            self.lines.push(CapturedLine {
                number,
                offset,
                bytes: Vec::new(),
            });
        }
        let take = bytes.len().min(MAX_PAGE_BYTES + 3 - self.stored);
        self.lines
            .last_mut()
            .unwrap()
            .bytes
            .extend_from_slice(&bytes[..take]);
        self.stored += take;
        if take < bytes.len() {
            self.omitted.get_or_insert(offset + take as u64);
        }
    }
}

fn read_excerpt(file: std::fs::File, input: &ReadFileInput) -> Result<FileExcerpt, ToolError> {
    let total_bytes = file.metadata()?.len();
    let (start, end) = input.range.unwrap_or((1, DEFAULT_MAX_LINES));
    let mut capture = Capture {
        start,
        end,
        lines: Vec::new(),
        stored: 0,
        omitted: None,
    };
    let mut reader = std::io::BufReader::new(file);
    let (mut offset, mut line, mut ended_line, mut exact) = (0u64, 1usize, false, false);
    while offset < MAX_READ_BYTES {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            exact = true;
            break;
        }
        let used = buffer.len().min((MAX_READ_BYTES - offset) as usize);
        for segment in buffer[..used].split_inclusive(|byte| *byte == b'\n') {
            capture.observe(segment, line, offset);
            ended_line = segment.last() == Some(&b'\n');
            if ended_line {
                line += 1;
            }
            offset += segment.len() as u64;
        }
        reader.consume(used);
    }
    let total_lines = if offset == 0 {
        0
    } else {
        line - usize::from(ended_line)
    };
    render_excerpt(
        input,
        capture,
        total_lines,
        exact,
        offset,
        total_bytes.max(offset),
    )
}

fn render_excerpt(
    input: &ReadFileInput,
    capture: Capture,
    total_lines: usize,
    exact: bool,
    scanned: u64,
    total_bytes: u64,
) -> Result<FileExcerpt, ToolError> {
    let (mut content, mut start_line, mut end_line, mut lossy, mut next) =
        (String::new(), 0, 0, false, None);
    for line in &capture.lines {
        let prefix = format!("{:>6}\t", line.number);
        let remaining = MAX_PAGE_BYTES.saturating_sub(content.len() + prefix.len() + 1);
        if remaining < 4 {
            next = Some(line.offset);
            break;
        }
        let line_end = line.offset + line.bytes.len() as u64;
        let bytes = &line.bytes[..line.bytes.len().min(remaining + 3)];
        let page = decode_byte_page(bytes, line.offset, line_end, remaining)
            .map_err(|error| ToolError::Other(anyhow::anyhow!(error)))?;
        let consumed = page.next_offset.unwrap_or(line_end);
        let text = page.content.strip_suffix('\n').unwrap_or(&page.content);
        let text = text.strip_suffix('\r').unwrap_or(text);
        content.push_str(&prefix);
        content.push_str(text);
        content.push('\n');
        if start_line == 0 {
            start_line = line.number;
        }
        end_line = line.number;
        lossy |= page.lossy;
        if consumed < line.offset + line.bytes.len() as u64 {
            next = Some(consumed);
            break;
        }
    }
    let next_offset = next
        .or(capture.omitted)
        .or_else(|| (!exact).then_some(scanned))
        .filter(|next| !exact || *next < total_bytes);
    Ok(FileExcerpt {
        path: input.path.clone(),
        start_line,
        end_line,
        total_lines,
        total_lines_exact: exact,
        truncated: !exact || next_offset.is_some() || end_line < total_lines || start_line > 1,
        next_offset,
        lossy,
        content,
    })
}

#[cfg(unix)]
fn did_you_mean(path: &std::path::Path, scope: &PathScope) -> Vec<String> {
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let parent_to_check = if parent.as_os_str().is_empty() {
        std::path::Path::new(".")
    } else {
        parent
    };
    let Some(leaf) = path
        .file_name()
        .and_then(|f| f.to_str())
        .filter(|leaf| leaf.len() <= 255)
    else {
        return Vec::new();
    };
    let leaf_lower = leaf.to_lowercase();
    let Ok(directory) = secure_fs::open_directory(parent_to_check, scope) else {
        return Vec::new();
    };
    let Ok(entries) = rustix::fs::Dir::read_from(&directory.file) else {
        return Vec::new();
    };

    let mut suggestions = Vec::new();
    for entry in entries.take(1024).flatten() {
        if let Ok(file_name) = entry.file_name().to_str() {
            if file_name == "." || file_name == ".." {
                continue;
            }
            let name_lower = file_name.to_lowercase();
            if name_lower != leaf_lower
                && secure_fs::entry_allowed(&directory.path.join(file_name), scope)
                && is_similar(&name_lower, &leaf_lower)
            {
                suggestions.push(file_name.to_string());
                suggestions.sort();
                suggestions.truncate(3);
            }
        }
    }
    suggestions
}

#[cfg(not(unix))]
fn did_you_mean(_path: &Path, _scope: &PathScope) -> Vec<String> {
    Vec::new()
}

fn is_similar(a: &str, b: &str) -> bool {
    if a.contains(b) || b.contains(a) {
        return true;
    }
    levenshtein_distance(a, b) <= 2
}

fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();
    let mut dp = vec![vec![0; n + 1]; m + 1];

    for (i, row) in dp.iter_mut().enumerate().take(m + 1) {
        row[0] = i;
    }
    if let Some(first_row) = dp.first_mut() {
        for (j, cell) in first_row.iter_mut().enumerate().take(n + 1) {
            *cell = j;
        }
    }

    for i in 1..=m {
        for j in 1..=n {
            if a_chars[i - 1] == b_chars[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            } else {
                dp[i][j] = 1 + dp[i - 1][j].min(dp[i][j - 1]).min(dp[i - 1][j - 1]);
            }
        }
    }
    dp[m][n]
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_daemon::policy::PathScope;

    #[tokio::test]
    async fn not_found_suggests_similar_sibling_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();

        let scope = PathScope::new(vec![root.clone()], vec![]);
        let err = ReadFile::execute(
            &ReadFileInput {
                path: root.join("src/mian.rs"),
                range: None,
            },
            &scope,
        )
        .await
        .unwrap_err();

        match err {
            ToolError::FileNotFound {
                ref path,
                ref suggestions,
            } => {
                assert_eq!(path, &root.join("src/mian.rs"));
                assert_eq!(suggestions, &vec!["main.rs".to_string()]);
                let msg = err.to_string();
                assert!(msg.contains("file not found:"));
                assert!(msg.contains("— did you mean: main.rs?"));
            }
            other => panic!("expected FileNotFound, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn not_found_out_of_scope_yields_no_suggestions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_root = outside.path().canonicalize().unwrap();
        std::fs::write(outside_root.join("main.rs"), "fn main() {}").unwrap();

        let scope = PathScope::new(vec![root], vec![]);
        let err = ReadFile::execute(
            &ReadFileInput {
                path: outside_root.join("mian.rs"),
                range: None,
            },
            &scope,
        )
        .await
        .unwrap_err();

        // Either path out of scope or file not found without suggestions
        match err {
            ToolError::PathOutOfScope(_) => {}
            ToolError::FileNotFound { suggestions, .. } => {
                assert!(suggestions.is_empty());
            }
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[tokio::test]
    async fn byte_paging_reaches_a_tail_beyond_the_legacy_scan_limit() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("large.txt");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut block = vec![b'x'; 1024];
        block[1023] = b'\n';
        for _ in 0..65536 {
            file.write_all(&block).unwrap();
        }
        file.write_all(b"TAIL\n").unwrap();
        file.flush().unwrap();
        let scope = PathScope::new(vec![root], vec![]);
        let excerpt = ReadFile::execute(
            &ReadFileInput {
                path: path.clone(),
                range: Some((65537, 65537)),
            },
            &scope,
        )
        .await
        .unwrap();
        assert!(excerpt.content.is_empty());
        assert!(!excerpt.total_lines_exact);
        assert_eq!(excerpt.next_offset, Some(MAX_READ_BYTES));
        let page = ReadFile::page(&path, &scope, excerpt.next_offset.unwrap(), 16 * 1024)
            .await
            .unwrap();
        assert_eq!(page.content, "TAIL\n");
        assert_eq!(page.total_bytes, MAX_READ_BYTES + 5);
        assert!(page.eof && !page.lossy);
        assert_eq!(page.next_offset, None);
    }

    #[tokio::test]
    async fn a_single_large_line_has_a_bounded_excerpt_and_a_resumable_cursor() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("bundle.txt");
        std::fs::write(&path, "x".repeat(2 * 1024 * 1024)).unwrap();
        let scope = PathScope::new(vec![root], vec![]);
        let excerpt = ReadFile::execute(
            &ReadFileInput {
                path: path.clone(),
                range: None,
            },
            &scope,
        )
        .await
        .unwrap();
        assert!(excerpt.content.len() <= MAX_PAGE_BYTES);
        assert_eq!(
            (excerpt.start_line, excerpt.end_line, excerpt.total_lines),
            (1, 1, 1)
        );
        assert!(excerpt.total_lines_exact && excerpt.truncated && !excerpt.lossy);
        let offset = excerpt.next_offset.unwrap();
        assert!(offset > 0 && offset < MAX_PAGE_BYTES as u64);
        let page = ReadFile::page(&path, &scope, offset, 100).await.unwrap();
        assert_eq!(page.content, "x".repeat(100));
        assert_eq!(page.next_offset, Some(offset + 100));
    }

    #[tokio::test]
    async fn unicode_pages_reassemble_exactly_without_splitting_characters() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("工作 file.txt");
        let source = "α🙂中\n".repeat(10);
        std::fs::write(&path, &source).unwrap();
        let scope = PathScope::new(vec![root], vec![]);
        let (mut offset, mut collected) = (0, String::new());
        loop {
            let page = ReadFile::page(&path, &scope, offset, 4).await.unwrap();
            assert!(!page.lossy && page.content.len() <= 4);
            collected.push_str(&page.content);
            let Some(next) = page.next_offset else {
                assert!(page.eof);
                break;
            };
            assert!(next > offset);
            offset = next;
        }
        assert_eq!(collected, source);
    }

    #[tokio::test]
    async fn invalid_utf8_is_marked_instead_of_silently_replacing_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("invalid.txt");
        std::fs::write(&path, [0xff, b'a']).unwrap();
        let scope = PathScope::new(vec![root], vec![]);
        let page = ReadFile::page(&path, &scope, 0, 4).await.unwrap();
        assert_eq!(page.content, "�a");
        assert!(page.eof && page.lossy);
        let excerpt = ReadFile::execute(&ReadFileInput { path, range: None }, &scope)
            .await
            .unwrap();
        assert!(excerpt.lossy && excerpt.total_lines_exact);
    }

    #[tokio::test]
    async fn a_large_explicit_range_stops_at_a_bounded_line_window() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("many.txt");
        let source = (1..=500)
            .map(|line| format!("line{line}\n"))
            .collect::<String>();
        std::fs::write(&path, source).unwrap();
        let scope = PathScope::new(vec![root], vec![]);
        let excerpt = ReadFile::execute(
            &ReadFileInput {
                path: path.clone(),
                range: Some((1, 500)),
            },
            &scope,
        )
        .await
        .unwrap();
        assert_eq!(
            (excerpt.start_line, excerpt.end_line, excerpt.total_lines),
            (1, 200, 500)
        );
        assert!(excerpt.truncated && excerpt.total_lines_exact);
        let page = ReadFile::page(&path, &scope, excerpt.next_offset.unwrap(), 100)
            .await
            .unwrap();
        assert!(page.content.starts_with("line201\n"));
    }

    #[tokio::test]
    async fn empty_files_end_cleanly_and_offsets_past_eof_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("empty.txt");
        std::fs::write(&path, "").unwrap();
        let scope = PathScope::new(vec![root], vec![]);
        let page = ReadFile::page(&path, &scope, 0, 100).await.unwrap();
        assert!(page.eof && page.content.is_empty());
        assert_eq!(page.next_offset, None);
        assert!(ReadFile::page(&path, &scope, 1, 100).await.is_err());
        let excerpt = ReadFile::execute(&ReadFileInput { path, range: None }, &scope)
            .await
            .unwrap();
        assert_eq!(
            (excerpt.start_line, excerpt.end_line, excerpt.total_lines),
            (0, 0, 0)
        );
        assert!(excerpt.total_lines_exact && !excerpt.truncated);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn paging_preserves_denials_and_refuses_fifo_or_outside_symlink_reads() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let denied = root.join("private.txt");
        std::fs::write(&denied, "private").unwrap();
        let secret = outside.path().join("secret.txt");
        std::fs::write(&secret, "secret").unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let fifo = root.join("fifo");
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        let scope = PathScope::new(vec![root], vec![denied.clone()]);
        assert!(matches!(
            ReadFile::page(&denied, &scope, 0, 100).await,
            Err(ToolError::PathDenied(_))
        ));
        assert!(matches!(
            ReadFile::page(&link, &scope, 0, 100).await,
            Err(ToolError::PathOutOfScope(_))
        ));
        let fifo_result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            ReadFile::page(&fifo, &scope, 0, 100),
        )
        .await
        .unwrap();
        assert!(matches!(fifo_result, Err(ToolError::NotRegularFile(_))));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn missing_file_suggestions_do_not_reveal_denied_or_outside_names() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let denied = root.join("main.rs");
        std::fs::write(&denied, "private").unwrap();
        std::fs::write(outside.path().join("lib.rs"), "outside").unwrap();
        std::os::unix::fs::symlink(outside.path().join("lib.rs"), root.join("mian.rs")).unwrap();
        let scope = PathScope::new(vec![root.clone()], vec![denied]);
        let error = ReadFile::execute(
            &ReadFileInput {
                path: root.join("man.rs"),
                range: None,
            },
            &scope,
        )
        .await
        .unwrap_err();
        let ToolError::FileNotFound { suggestions, .. } = error else {
            panic!("expected missing file");
        };
        assert!(suggestions.is_empty());
    }
}
