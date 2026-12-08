use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Result};
use codypendent_daemon::policy::{PathScope, ScopeVerdict};
use codypendent_knowledge::codegraph::python_test_fingerprints;

use crate::tools::secure_fs::open_read;

const MAX_TEST_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;
const MAX_ISSUES: usize = 16;

#[derive(Default)]
pub(crate) struct SuppliedTests {
    files: BTreeMap<PathBuf, SuppliedFile>,
    scope: Option<PathScope>,
}

enum SuppliedFile {
    Python(BTreeMap<String, Vec<[u8; 32]>>),
    Source(String),
}

impl SuppliedTests {
    pub(crate) fn capture(worktree: &Path, objective: &str, scope: &PathScope) -> Result<Self> {
        let mut snapshot = Self::default();
        if supplied_test_edits_requested(objective) {
            return Ok(snapshot);
        }
        let root = worktree.canonicalize()?;
        let denied = scope.deny.clone();
        let mut total_bytes = 0;
        for entry in ignore::WalkBuilder::new(&root)
            .git_global(false)
            .follow_links(false)
            .filter_entry(move |entry| {
                retain_source_directory(entry)
                    && !denied.iter().any(|path| entry.path().starts_with(path))
            })
            .build()
        {
            let entry = entry?;
            let relative = entry.path().strip_prefix(&root)?;
            if !entry.file_type().is_some_and(|kind| kind.is_file())
                || !is_test_source(relative)
                || scope.classify(entry.path()) != ScopeVerdict::Allowed
            {
                continue;
            }
            let source = read_scoped(&root, scope, relative)?;
            total_bytes += source.len();
            ensure!(
                total_bytes <= MAX_TOTAL_BYTES,
                "supplied test sources exceed verification size limit"
            );
            snapshot
                .files
                .insert(relative.to_owned(), baseline(relative, source));
        }
        snapshot.scope = Some(scope.clone());
        Ok(snapshot)
    }

    pub(crate) fn changes(&self, worktree: &Path) -> Vec<String> {
        let Some(scope) = self.scope.as_ref().filter(|_| !self.files.is_empty()) else {
            return Vec::new();
        };
        let Ok(root) = worktree.canonicalize() else {
            return vec!["could not recheck supplied tests in the worktree".into()];
        };
        let mut changes = Vec::new();
        for (relative, before) in &self.files {
            let display = path_display(relative);
            match read_scoped(&root, scope, relative) {
                Ok(after) => before.check(&display, &after, &mut changes),
                Err(_) => changes.push(format!(
                    "supplied test file {display} was removed or could not be read"
                )),
            }
            if changes.len() >= MAX_ISSUES {
                break;
            }
        }
        changes
    }
}

impl SuppliedFile {
    fn check(&self, display: &str, after: &str, changes: &mut Vec<String>) {
        match self {
            Self::Python(before) => {
                let Some(after) = python_test_fingerprints(after) else {
                    changes.push(format!("supplied test file {display} no longer parses"));
                    return;
                };
                for (test, fingerprint) in before {
                    if after.get(test) != Some(fingerprint) {
                        changes.push(format!(
                            "supplied test {display}::{} was removed or replaced",
                            bounded(test)
                        ));
                        if changes.len() >= MAX_ISSUES {
                            break;
                        }
                    }
                }
            }
            Self::Source(before) if !preserves_lines(before, after) => {
                changes.push(format!(
                    "supplied test source {display} was removed or replaced"
                ));
            }
            Self::Source(_) => {}
        }
    }
}

fn path_display(relative: &Path) -> String {
    bounded(&format!("{relative:?}"))
}

fn bounded(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(160)
        .collect()
}

fn baseline(relative: &Path, source: String) -> SuppliedFile {
    if relative.extension().is_some_and(|ext| ext == "py") {
        if let Some(tests) = python_test_fingerprints(&source).filter(|tests| !tests.is_empty()) {
            return SuppliedFile::Python(tests);
        }
    }
    SuppliedFile::Source(source)
}

fn supplied_test_edits_requested(objective: &str) -> bool {
    let objective = objective.to_ascii_lowercase();
    let owners = ["supplied", "existing", "original", "provided"];
    let mut permits_change = false;
    for clause in objective.split(['\n', '.', ';']) {
        let clause = clause.trim_start();
        let clause = clause.strip_prefix("please ").unwrap_or(clause);
        let Some((verb, target)) = clause.split_once(' ') else {
            continue;
        };
        if matches!(verb, "preserve" | "retain" | "keep")
            && owners
                .iter()
                .any(|owner| target.contains(&format!("{owner} tests")))
        {
            return false;
        }
        if matches!(
            verb,
            "update" | "replace" | "rewrite" | "revise" | "migrate" | "edit"
        ) {
            let target = target.strip_prefix("the ").unwrap_or(target);
            permits_change |= owners
                .iter()
                .any(|owner| target.starts_with(&format!("{owner} tests")));
        }
    }
    permits_change
}

fn retain_source_directory(entry: &ignore::DirEntry) -> bool {
    entry.depth() == 0
        || !entry.file_type().is_some_and(|kind| kind.is_dir())
        || !matches!(
            entry.file_name().to_str(),
            Some("node_modules" | "__pycache__" | ".git" | ".venv" | "target")
        )
}

fn is_test_source(relative: &Path) -> bool {
    let Some(stem) = relative.file_stem().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(extension) = relative.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    let named_test = stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with(".test")
        || stem.ends_with(".spec")
        || matches!(stem, "test" | "tests" | "conftest");
    let in_test_tree = relative.parent().is_some_and(|parent| {
        parent.iter().any(|name| {
            matches!(
                name.to_str(),
                Some("test" | "tests" | "integration" | "spec" | "__tests__" | "e2e")
            )
        })
    });
    (named_test || in_test_tree)
        && matches!(
            extension,
            "py" | "rs" | "go" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx"
        )
}

fn read_scoped(root: &Path, scope: &PathScope, relative: &Path) -> Result<String> {
    let path = root.join(relative);
    let display = path_display(relative);
    ensure!(
        path == scope.resolve(&path).0,
        "supplied test {display} changed its path"
    );
    let file = open_read(&path, scope)
        .map_err(|_| anyhow::anyhow!("could not read supplied test {display}"))?;
    ensure!(
        file.path == path,
        "supplied test {display} changed its path"
    );
    let mut source = String::new();
    file.file
        .take((MAX_TEST_FILE_BYTES + 1) as u64)
        .read_to_string(&mut source)?;
    ensure!(
        source.len() <= MAX_TEST_FILE_BYTES,
        "supplied test {display} exceeds verification size limit"
    );
    Ok(source)
}

fn preserves_lines(before: &str, after: &str) -> bool {
    let mut remaining = after.lines().map(str::trim_end);
    before
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .all(|line| remaining.any(|entry| entry == line))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PYTHON: &str = "import unittest\n\nclass Example(unittest.TestCase):\n    def test_supplied(self):\n        self.assertEqual(value(), 4)\n";

    fn scope(root: &Path) -> Result<PathScope> {
        Ok(PathScope::new(vec![root.canonicalize()?], Vec::new()))
    }

    #[test]
    fn supplied_test_check_allows_additions_and_detects_replacements() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("tests/test_example.py");
        std::fs::create_dir(path.parent().unwrap())?;
        std::fs::write(&path, PYTHON)?;
        let guard = SuppliedTests::capture(
            root.path(),
            "Preserve the supplied tests",
            &scope(root.path())?,
        )?;
        std::fs::write(
            &path,
            format!("{PYTHON}\n    def test_new(self):\n        self.assertTrue(True)\n"),
        )?;
        assert!(guard.changes(root.path()).is_empty());
        std::fs::write(&path, PYTHON.replace(", 4)", ", 5)"))?;
        assert_eq!(guard.changes(root.path()), ["supplied test \"tests/test_example.py\"::Example.test_supplied was removed or replaced"]);
        std::fs::write(&path, PYTHON)?;
        assert!(guard.changes(root.path()).is_empty());
        Ok(())
    }

    #[test]
    fn supplied_tests_check_decorators_and_class_changes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("test_example.py");
        std::fs::write(&path, PYTHON)?;
        let guard = SuppliedTests::capture(root.path(), "Fix the bug", &scope(root.path())?)?;
        std::fs::write(
            &path,
            PYTHON.replace(
                "    def test_supplied",
                "    @unittest.skip('missing')\n    def test_supplied",
            ),
        )?;
        assert_eq!(guard.changes(root.path()).len(), 1);
        std::fs::write(&path, PYTHON.replace("unittest.TestCase", "object"))?;
        assert_eq!(guard.changes(root.path()).len(), 1);
        std::fs::write(
            &path,
            PYTHON.replace(
                "        self.assertEqual",
                "        # Existing assertion\n        self.assertEqual",
            ),
        )?;
        assert!(guard.changes(root.path()).is_empty());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn supplied_test_guard_retains_read_scope_across_rechecks() -> Result<()> {
        let root = tempfile::tempdir()?;
        let protected = root.path().join("test_example.py");
        let denied = root.path().join("test_private.py");
        std::fs::write(&protected, PYTHON)?;
        std::fs::write(&denied, PYTHON)?;
        let mut read_scope = scope(root.path())?;
        read_scope.deny.push(denied.canonicalize()?);
        let guard = SuppliedTests::capture(root.path(), "Fix the bug", &read_scope)?;
        std::fs::write(&denied, "removed")?;
        assert!(guard.changes(root.path()).is_empty());
        std::fs::remove_file(&protected)?;
        std::os::unix::fs::symlink(denied, &protected)?;
        assert_eq!(
            guard.changes(root.path()),
            ["supplied test file \"test_example.py\" was removed or could not be read"]
        );
        Ok(())
    }

    #[test]
    fn supplied_test_updates_require_explicit_permission() {
        assert!(supplied_test_edits_requested(
            "Update the existing tests for the new requirements."
        ));
        assert!(!supplied_test_edits_requested(
            "Do not replace the supplied tests."
        ));
        assert!(!supplied_test_edits_requested(
            "Preserve `from routebook import Book` and the supplied tests."
        ));
        assert!(!supplied_test_edits_requested(
            "Add regressions to the existing tests."
        ));
    }
}
