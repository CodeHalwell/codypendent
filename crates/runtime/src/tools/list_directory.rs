//! Bounded, nonrecursive directory inspection through an authorized descriptor.

use std::path::PathBuf;

use codypendent_daemon::policy::PathScope;
use codypendent_protocol::ProposedAction;

use super::{secure_fs, CapabilityKind, ToolError};

pub const DEFAULT_DIRECTORY_LIMIT: usize = 100;
pub const MAX_DIRECTORY_ENTRIES: usize = 200;
const MAX_SCAN_ENTRIES: usize = 1024;

#[derive(Debug, Clone)]
pub struct ListDirectoryInput {
    pub path: PathBuf,
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryEntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

impl DirectoryEntryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: DirectoryEntryKind,
}

#[derive(Debug, Clone)]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
    pub scan_limit_reached: bool,
}

pub struct ListDirectory;

impl ListDirectory {
    pub const NAME: &'static str = "workspace.list_directory";

    pub fn required_capabilities() -> &'static [CapabilityKind] {
        &[CapabilityKind::FileRead]
    }

    pub fn proposed_action(input: &ListDirectoryInput) -> ProposedAction {
        ProposedAction::ReadFiles {
            paths: vec![input.path.to_string_lossy().into_owned()],
        }
    }

    pub async fn execute(
        input: &ListDirectoryInput,
        scope: &PathScope,
    ) -> Result<DirectoryListing, ToolError> {
        if input.limit == 0 {
            return Err(ToolError::Other(anyhow::anyhow!(
                "directory limit must be at least 1"
            )));
        }
        let input = input.clone();
        let scope = scope.clone();
        tokio::task::spawn_blocking(move || inspect(&input, &scope))
            .await
            .map_err(|error| {
                ToolError::Other(anyhow::anyhow!("directory worker failed: {error}"))
            })?
    }
}

#[cfg(unix)]
fn inspect(input: &ListDirectoryInput, scope: &PathScope) -> Result<DirectoryListing, ToolError> {
    let scoped = secure_fs::open_directory(&input.path, scope)?;
    let directory = rustix::fs::Dir::read_from(&scoped.file).map_err(std::io::Error::from)?;
    let mut entries = Vec::new();
    let mut scan_limit_reached = false;
    let mut unsupported_name = false;
    for (index, entry) in directory.take(MAX_SCAN_ENTRIES + 1).enumerate() {
        if index == MAX_SCAN_ENTRIES {
            scan_limit_reached = true;
            break;
        }
        let entry = entry.map_err(std::io::Error::from)?;
        let Ok(name) = entry.file_name().to_str() else {
            unsupported_name = true;
            continue;
        };
        if name == "." || name == ".." || !secure_fs::entry_allowed(&scoped.path.join(name), scope)
        {
            continue;
        }
        entries.push(DirectoryEntry {
            name: name.into(),
            kind: entry_kind(entry.file_type()),
        });
    }
    entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let limit = input.limit.min(MAX_DIRECTORY_ENTRIES);
    let truncated = scan_limit_reached || unsupported_name || entries.len() > limit;
    entries.truncate(limit);
    Ok(DirectoryListing {
        path: input.path.clone(),
        entries,
        truncated,
        scan_limit_reached,
    })
}

#[cfg(unix)]
fn entry_kind(kind: rustix::fs::FileType) -> DirectoryEntryKind {
    match kind {
        rustix::fs::FileType::RegularFile => DirectoryEntryKind::File,
        rustix::fs::FileType::Directory => DirectoryEntryKind::Directory,
        rustix::fs::FileType::Symlink => DirectoryEntryKind::Symlink,
        _ => DirectoryEntryKind::Other,
    }
}

#[cfg(not(unix))]
fn inspect(input: &ListDirectoryInput, scope: &PathScope) -> Result<DirectoryListing, ToolError> {
    secure_fs::open_directory(&input.path, scope)?;
    Err(ToolError::Other(anyhow::anyhow!(
        "secure directory inspection is unsupported on this platform"
    )))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lists_unicode_names_and_kinds_without_recursing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::write(root.join("z.txt"), "last").unwrap();
        std::fs::write(root.join("工作 file.txt"), "Unicode").unwrap();
        std::fs::create_dir(root.join("a-dir")).unwrap();
        std::fs::write(root.join("a-dir/nested.txt"), "not listed").unwrap();
        let result = ListDirectory::execute(
            &ListDirectoryInput {
                path: root.clone(),
                limit: 100,
            },
            &PathScope::new(vec![root], vec![]),
        )
        .await
        .unwrap();
        assert_eq!(
            result.entries,
            vec![
                DirectoryEntry {
                    name: "a-dir".into(),
                    kind: DirectoryEntryKind::Directory
                },
                DirectoryEntry {
                    name: "z.txt".into(),
                    kind: DirectoryEntryKind::File
                },
                DirectoryEntry {
                    name: "工作 file.txt".into(),
                    kind: DirectoryEntryKind::File
                },
            ]
        );
        assert!(!result.truncated && !result.scan_limit_reached);
    }

    #[tokio::test]
    async fn excludes_denied_names_and_outside_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let denied = root.join("private");
        std::fs::create_dir(&denied).unwrap();
        std::fs::write(root.join("allowed.txt"), "allowed").unwrap();
        std::fs::write(outside.path().join("secret.txt"), "outside").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("outside-link")).unwrap();
        std::os::unix::fs::symlink(&denied, root.join("denied-link")).unwrap();
        let scope = PathScope::new(vec![root.clone()], vec![denied.clone()]);
        let result = ListDirectory::execute(
            &ListDirectoryInput {
                path: root.clone(),
                limit: 100,
            },
            &scope,
        )
        .await
        .unwrap();
        assert_eq!(
            result
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["allowed.txt"]
        );
        assert!(ListDirectory::execute(
            &ListDirectoryInput {
                path: denied,
                limit: 100
            },
            &scope
        )
        .await
        .is_err());
        assert!(ListDirectory::execute(
            &ListDirectoryInput {
                path: root.join("outside-link"),
                limit: 100
            },
            &scope
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn distinguishes_entry_limit_from_an_incomplete_directory_scan() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let scope = PathScope::new(vec![root.clone()], vec![]);
        for number in 0..205 {
            std::fs::write(root.join(format!("entry-{number:04}")), "").unwrap();
        }
        let input = ListDirectoryInput {
            path: root.clone(),
            limit: 999,
        };
        let result = ListDirectory::execute(&input, &scope).await.unwrap();
        assert_eq!(result.entries.len(), MAX_DIRECTORY_ENTRIES);
        assert!(result.truncated && !result.scan_limit_reached);
        for number in 205..1100 {
            std::fs::write(root.join(format!("entry-{number:04}")), "").unwrap();
        }
        let result = ListDirectory::execute(&input, &scope).await.unwrap();
        assert_eq!(result.entries.len(), MAX_DIRECTORY_ENTRIES);
        assert!(result.truncated && result.scan_limit_reached);
        assert!(result
            .entries
            .windows(2)
            .all(|pair| pair[0].name < pair[1].name));
    }

    #[test]
    fn an_open_directory_remains_anchored_when_its_path_is_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let directory = root.join("sub");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("allowed.txt"), "allowed").unwrap();
        std::fs::write(outside.path().join("secret.txt"), "outside").unwrap();
        let opened =
            secure_fs::open_directory(&directory, &PathScope::new(vec![root.clone()], vec![]))
                .unwrap();
        std::fs::rename(&directory, root.join("moved")).unwrap();
        std::os::unix::fs::symlink(outside.path(), &directory).unwrap();
        let names = rustix::fs::Dir::read_from(&opened.file)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(names.iter().any(|name| name == "allowed.txt"));
        assert!(!names.iter().any(|name| name == "secret.txt"));
    }
}
