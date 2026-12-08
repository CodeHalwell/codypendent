use std::io::{self, Read};
use std::path::{Path, PathBuf};

use codypendent_daemon::policy::PathScope;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rustix::fs::{AtFlags, Dir, FileType};
use serde::Serialize;

use crate::tools::{secure_fs, ToolError};

pub(super) const MAX_ENTRIES: usize = 100_000;
pub(super) const MAX_DEPTH: usize = 96;
const MAX_IGNORE_BYTES: u64 = 128 * 1024;
pub(super) const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default, Serialize)]
pub(super) struct Coverage {
    pub(super) scan_limit_reached: bool,
    pub(super) depth_limit_reached: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    subtrees_to_query_by_path: Vec<PathBuf>,
    unreadable_entries: usize,
    non_utf8_names: usize,
    ignored_entries: usize,
    symlinks_skipped: usize,
}

impl Coverage {
    pub(super) fn complete(&self) -> bool {
        !self.scan_limit_reached
            && !self.depth_limit_reached
            && self.unreadable_entries == 0
            && self.non_utf8_names == 0
    }
}

pub(super) struct Inventory<'a> {
    root: &'a Path,
    scope: &'a PathScope,
    after: Option<&'a Path>,
    limit: usize,
    visited: usize,
    pub(super) last_path: Option<PathBuf>,
    pub(super) paths: Vec<String>,
    pub(super) coverage: Coverage,
}

impl<'a> Inventory<'a> {
    pub(super) fn collect(
        root: &'a Path,
        scope: &'a PathScope,
        focus: Option<&Path>,
        after: Option<&'a Path>,
        limit: usize,
    ) -> Self {
        let mut scan = Self {
            root,
            scope,
            after,
            limit,
            visited: 0,
            last_path: None,
            paths: Vec::new(),
            coverage: Coverage::default(),
        };
        for allowed in &scope.roots {
            if scan.coverage.scan_limit_reached {
                break;
            }
            if in_focus(allowed, focus)
                && scan.continues(allowed, true)
                && !allowed
                    .strip_prefix(root)
                    .unwrap_or(allowed)
                    .components()
                    .any(|c| c.as_os_str() == ".git")
            {
                if scan.scan_root(allowed, focus).is_err() {
                    scan.coverage.unreadable_entries += 1;
                }
            }
        }
        scan.paths.sort_unstable();
        scan
    }

    fn scan_root(&mut self, allowed: &Path, focus: Option<&Path>) -> Result<(), ToolError> {
        let mut rules = Vec::new();
        let Some(path) = self.focused_path(allowed, focus, &mut rules)? else {
            return Ok(());
        };
        match self.walk(&path, &mut rules, 0) {
            Err(ToolError::Io(e)) if e.kind() == io::ErrorKind::NotADirectory => {
                if self.continues(&path, false) && secure_fs::open_read(&path, self.scope).is_ok() {
                    self.record(&path);
                }
                Ok(())
            }
            other => other,
        }
    }

    fn focused_path(
        &self,
        allowed: &Path,
        focus: Option<&Path>,
        rules: &mut Vec<Gitignore>,
    ) -> Result<Option<PathBuf>, ToolError> {
        let mut path = allowed.to_owned();
        // Follow the requested prefix directly, even behind an exceptionally wide or deep directory.
        let parts = focus
            .and_then(|p| p.strip_prefix(allowed).ok())
            .unwrap_or(Path::new(""));
        for part in parts.components() {
            let parent = self.directory(&path)?;
            rules.extend(self.local_rules(&path, &parent)?);
            path.push(part);
            if part.as_os_str() == ".git" || !secure_fs::entry_allowed(&path, self.scope) {
                return Ok(None);
            }
            let Some(kind) = file_kind_at(&parent, part.as_os_str())? else {
                return Ok(None);
            };
            if !matches!(kind, FileType::RegularFile | FileType::Directory)
                || ignored(rules, &path, kind == FileType::Directory)
            {
                return Ok(None);
            }
        }
        Ok(Some(path))
    }

    fn directory(&self, path: &Path) -> Result<std::fs::File, ToolError> {
        let scoped = secure_fs::open_directory(path, self.scope)?;
        if scoped.path != path {
            return Err(anyhow::anyhow!("directory changed during project inspection").into());
        }
        Ok(scoped.file)
    }

    fn local_rules(
        &self,
        path: &Path,
        dir: &std::fs::File,
    ) -> Result<Option<Gitignore>, ToolError> {
        if file_kind_at(dir, ".gitignore".as_ref())? != Some(FileType::RegularFile)
            || !secure_fs::entry_allowed(&path.join(".gitignore"), self.scope)
        {
            return Ok(None);
        }
        ignore_rules(path, self.scope).map(Some)
    }

    fn continues(&self, path: &Path, directory: bool) -> bool {
        self.after
            .is_none_or(|cursor| path > cursor || (directory && cursor.starts_with(path)))
    }

    fn walk(
        &mut self,
        path: &Path,
        ignores: &mut Vec<Gitignore>,
        depth: usize,
    ) -> Result<(), ToolError> {
        if depth > MAX_DEPTH {
            self.coverage.depth_limit_reached = true;
            if self.coverage.subtrees_to_query_by_path.len() < 8 {
                if let Ok(relative) = path.strip_prefix(self.root) {
                    self.coverage
                        .subtrees_to_query_by_path
                        .push(relative.to_owned());
                }
            }
            return Ok(());
        }
        let dir = self.directory(path)?;
        let previous = ignores.len();
        if let Some(rule) = self.local_rules(path, &dir)? {
            ignores.push(rule);
        }
        let result = self.walk_entries(path, &dir, ignores, depth);
        ignores.truncate(previous);
        result
    }

    fn walk_entries(
        &mut self,
        path: &Path,
        dir: &std::fs::File,
        ignores: &mut Vec<Gitignore>,
        depth: usize,
    ) -> Result<(), ToolError> {
        let entries = self.entries(path, dir, ignores)?;
        for (child, kind) in entries {
            if self.after.is_none_or(|cursor| child.as_path() > cursor) {
                if self.visited >= self.limit {
                    self.coverage.scan_limit_reached = true;
                    break;
                }
                self.visited += 1;
                self.last_path = Some(child.clone());
            }
            if kind == FileType::Directory {
                if self.walk(&child, ignores, depth + 1).is_err() {
                    self.coverage.unreadable_entries += 1;
                }
                if self.coverage.scan_limit_reached {
                    break;
                }
            } else {
                self.record(&child);
            }
        }
        Ok(())
    }

    fn entries(
        &mut self,
        path: &Path,
        handle: &std::fs::File,
        ignores: &[Gitignore],
    ) -> Result<std::collections::BTreeMap<PathBuf, FileType>, ToolError> {
        let mut entries = std::collections::BTreeMap::new();
        // Keep the lexically earliest candidates regardless of readdir order. One extra
        // detects overflow and one reserves the branch containing the previous cursor.
        let keep = (self.limit - self.visited) + 2;
        for entry in Dir::read_from(handle).map_err(io::Error::from)? {
            let entry = entry.map_err(io::Error::from)?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b".." | b".git") {
                continue;
            }
            let Ok(text) = name.to_str() else {
                self.coverage.non_utf8_names += 1;
                continue;
            };
            let child = path.join(text);
            let kind = match entry.file_type() {
                FileType::Unknown => rustix::fs::statat(handle, name, AtFlags::SYMLINK_NOFOLLOW)
                    .map(|s| FileType::from_raw_mode(s.st_mode))
                    .map_err(io::Error::from)?,
                known => known,
            };
            if !self.include_entry(&child, kind, ignores) {
                continue;
            }
            entries.insert(child, kind);
            if entries.len() > keep {
                entries.pop_last();
            }
        }
        Ok(entries)
    }

    fn include_entry(&mut self, child: &Path, kind: FileType, ignores: &[Gitignore]) -> bool {
        let directory = kind == FileType::Directory;
        if !self.continues(child, directory) {
            return false;
        }
        if kind == FileType::Symlink {
            self.coverage.symlinks_skipped += 1;
            return false;
        }
        if !matches!(kind, FileType::RegularFile | FileType::Directory)
            || !secure_fs::entry_allowed(child, self.scope)
        {
            return false;
        }
        if ignored(ignores, child, directory) {
            self.coverage.ignored_entries += 1;
            return false;
        }
        true
    }

    fn record(&mut self, file: &Path) {
        if let Ok(relative) = file.strip_prefix(self.root) {
            if let Some(name) = relative.to_str() {
                self.paths.push(name.to_owned());
            }
        }
    }
}

fn file_kind_at(
    dir: &std::fs::File,
    name: &std::ffi::OsStr,
) -> Result<Option<FileType>, ToolError> {
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Ok(Some(FileType::from_raw_mode(st.st_mode))),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(error) => Err(io::Error::from(error).into()),
    }
}

fn in_focus(path: &Path, focus: Option<&Path>) -> bool {
    focus.is_none_or(|f| path.starts_with(f) || f.starts_with(path))
}

fn ignored(rules: &[Gitignore], path: &Path, directory: bool) -> bool {
    rules
        .iter()
        .rev()
        .map(|rule| rule.matched(path, directory))
        .find(|m| !m.is_none())
        .is_some_and(|m| m.is_ignore())
}

pub(super) fn read_text(path: &Path, scope: &PathScope, limit: u64) -> Result<String, ToolError> {
    let opened = secure_fs::open_read(path, scope)?;
    if opened.path != path {
        return Err(anyhow::anyhow!("file changed during project inspection").into());
    }
    let mut buf = Vec::new();
    opened.file.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(anyhow::anyhow!("file exceeds the inspection byte limit").into());
    }
    String::from_utf8(buf).map_err(|_| anyhow::anyhow!("file is not UTF-8").into())
}

fn ignore_rules(directory: &Path, scope: &PathScope) -> Result<Gitignore, ToolError> {
    let path = directory.join(".gitignore");
    let text = read_text(&path, scope, MAX_IGNORE_BYTES)?;
    let mut rules = GitignoreBuilder::new(directory);
    for line in text.lines() {
        rules.add_line(None, line).map_err(anyhow::Error::from)?;
    }
    Ok(rules.build().map_err(anyhow::Error::from)?)
}
