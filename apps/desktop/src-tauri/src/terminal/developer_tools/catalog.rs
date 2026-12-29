use crate::workspace_files::{regular_file, scan_directory, PREVIEW_BYTES};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Runner {
    Cargo,
    Node,
    Vitest,
    Unittest,
    Pytest,
}

#[derive(Serialize, Debug)]
pub(super) struct Case {
    pub(super) name: String,
    line: usize,
}

#[derive(Serialize, Debug)]
pub(super) struct File {
    path: String,
    runner: Runner,
    pub(super) cases: Vec<Case>,
}

#[derive(Serialize, Default)]
pub(crate) struct Catalog {
    pub(super) files: Vec<File>,
    debug: Vec<String>,
    truncated: bool,
    skipped: usize,
}

pub(super) fn source(root: &Path, path: &str) -> Result<String> {
    let mut text = String::new();
    regular_file(root, path)?
        .take(PREVIEW_BYTES + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() <= PREVIEW_BYTES as usize && !text.contains('\0'),
        "Choose a UTF-8 source file up to 512 KiB"
    );
    Ok(text)
}

pub(super) fn python(path: &str) -> bool {
    path.ends_with(".py")
}

pub(super) fn can_debug(path: &str) -> bool {
    python(path)
        || [".js", ".mjs", ".cjs", ".ts", ".cts", ".mts"]
            .iter()
            .any(|ext| path.ends_with(ext))
}

fn candidate(name: &str, path: &str) -> bool {
    if name.ends_with(".rs") {
        return true;
    }
    if python(name) {
        return name.starts_with("test") || name.ends_with("_test.py");
    }
    (can_debug(name) || name.ends_with(".tsx") || name.ends_with(".jsx"))
        && (name.contains(".test.")
            || name.contains(".spec.")
            || path.starts_with("test/")
            || path.contains("/__tests__/"))
}

fn skip(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "node_modules"
                | "vendor"
                | "dist"
                | "target"
                | "build"
                | "coverage"
                | "venv"
                | "__pycache__"
                | "site-packages"
                | "out"
                | "generated"
        )
}

fn js_case(line: &str) -> Option<String> {
    let input = line
        .trim_start()
        .strip_prefix("test(")
        .or_else(|| line.trim_start().strip_prefix("it("))?
        .trim_start();
    let quote = input.chars().next()?;
    if !matches!(quote, '\'' | '"' | '`') {
        return None;
    }
    let title = input[1..].split_once(quote)?.0;
    (!title.contains(['\\', '$']) && !title.is_empty()).then(|| title.to_string())
}

fn python_case(line: &str, class: &mut String) -> Option<String> {
    if let Some(title) = line.strip_prefix("class ") {
        *class = title.split(['(', ':']).next()?.trim().to_string();
    } else if line.starts_with("def ") || line.starts_with("async def ") {
        class.clear();
    }
    let name = line
        .trim_start()
        .trim_start_matches("async ")
        .strip_prefix("def ")?
        .split_once('(')?
        .0;
    if !name.starts_with("test") || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(if class.is_empty() {
        name.into()
    } else {
        format!("{class}.{name}")
    })
}

fn rust_case(line: &str, pending: &mut bool) -> Option<String> {
    let line = line.trim_start();
    if line.starts_with("#[test]") || line.starts_with("#[tokio::test") {
        *pending = true;
    }
    if !*pending || line.starts_with("//") {
        return None;
    }
    let Some((_, tail)) = line.split_once("fn ") else {
        *pending &= line.is_empty() || line.starts_with("#[");
        return None;
    };
    *pending = false;
    let name = tail.split_once('(')?.0.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')).then(|| name.into())
}

pub(super) fn cases(path: &str, text: &str) -> Vec<Case> {
    let mut class = String::new();
    let mut pending = false;
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let name = if path.ends_with(".rs") {
                rust_case(line, &mut pending)
            } else if python(path) {
                python_case(line, &mut class)
            } else {
                js_case(line)
            }?;
            (name.len() <= 300).then_some(Case {
                name,
                line: index + 1,
            })
        })
        .take(256)
        .collect()
}

fn infer(path: &str, text: &str) -> Runner {
    if path.ends_with(".rs") {
        return Runner::Cargo;
    }
    if python(path) {
        if text.contains("TestCase") {
            Runner::Unittest
        } else {
            Runner::Pytest
        }
    } else if text.contains("node:test") || path.ends_with(".mjs") || path.ends_with(".cjs") {
        Runner::Node
    } else {
        Runner::Vitest
    }
}

fn add(root: &Path, name: &str, path: String, catalog: &mut Catalog) {
    if can_debug(&path) && catalog.debug.len() < 1800 {
        catalog.debug.push(path.clone());
    }
    if !candidate(name, &path) {
        return;
    }
    let Ok(text) = source(root, &path) else {
        catalog.skipped += 1;
        return;
    };
    let cases = cases(&path, &text);
    if !cases.is_empty()
        || (!name.ends_with(".rs") && (name.contains("test") || name.contains("spec")))
    {
        catalog.truncated |= cases.len() == 256;
        catalog.files.push(File {
            runner: infer(&path, &text),
            path,
            cases,
        });
    }
}

fn directory(
    root: &Path,
    folder: &str,
    catalog: &mut Catalog,
    queue: &mut Vec<String>,
    budget: &mut usize,
) -> Result<()> {
    let mut entries = scan_directory(root, folder)?;
    entries.sort();
    catalog.truncated |= entries.len() >= 4096;
    for (name, dir) in entries {
        if *budget == 0 || catalog.files.len() >= 500 {
            catalog.truncated = true;
            break;
        }
        *budget -= 1;
        if skip(&name) {
            continue;
        }
        let path = if folder.is_empty() {
            name.clone()
        } else {
            format!("{folder}/{name}")
        };
        if dir {
            queue.push(path)
        } else {
            add(root, &name, path, catalog)
        }
    }
    Ok(())
}

pub(super) fn discover(root: &Path) -> Result<Catalog> {
    let mut catalog = Catalog::default();
    let mut queue = vec![String::new()];
    let mut budget = 32_000;
    while let Some(folder) = queue.pop() {
        if let Err(err) = directory(root, &folder, &mut catalog, &mut queue, &mut budget) {
            if folder.is_empty() {
                return Err(err);
            }
            catalog.skipped += 1;
        }
        if budget == 0 || catalog.files.len() >= 500 {
            catalog.truncated = true;
            break;
        }
    }
    catalog.files.sort_by(|a, b| a.path.cmp(&b.path));
    catalog.debug.sort();
    Ok(catalog)
}

#[test]
fn simple_cases_without_loading_project_code() {
    let python = cases(
        "test_app.py",
        "class Numbers(unittest.TestCase):\n    def test_add(self): pass\ndef test_top(): pass",
    );
    assert_eq!(python[0].name, "Numbers.test_add");
    assert_eq!(python[1].name, "test_top");
    assert_eq!(
        cases("example.test.js", "it('one', fn)\ntest('two', fn)").len(),
        2
    );
}
