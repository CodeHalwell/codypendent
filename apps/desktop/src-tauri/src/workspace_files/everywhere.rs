use regex::Regex;
use serde::Serialize;
use std::{
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};

static DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?x)
^\s*(?:(?:export|public|private|protected|pub(?:\([^)]*\))?|default|async|declare|static|final|abstract|unsafe|open|sealed|internal|partial|data|extern|override|readonly)\s+)*
(?:(class|interface|enum|type|struct|union|trait|impl|record|object|module|namespace|protocol|def|fn|func|fun|function|const|let|var|val|sub)\s+(?:\([^)]*\)\s+)?\*?([[:alpha:]_$][\w$]*)|
(?:void|int|str|string|bool|boolean|double|float|long|[A-Z]\w*(?:<[^>]+>)?)\s+(\w+)\s*\()").unwrap()
});

#[derive(Serialize)]
struct Symbol {
    path: String,
    name: String,
    kind: String,
    line: usize,
    character: usize,
}
#[derive(Default, Serialize)]
pub(crate) struct Index {
    symbols: Vec<Symbol>,
    limited: bool,
    skipped: usize,
}
fn source(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|s| s.to_str()),
        Some(
            "ts" | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "mts"
                | "rs"
                | "go"
                | "py"
                | "pyi"
                | "rb"
                | "php"
                | "swift"
                | "kt"
                | "java"
                | "cs"
                | "c"
                | "h"
                | "cpp"
                | "hpp"
                | "scala"
                | "dart"
                | "lua"
                | "vue"
                | "svelte"
        )
    )
}
impl Index {
    fn collect(&mut self, path: &str, text: &str) {
        for (line, value) in text.lines().enumerate().filter(|(_, v)| v.len() <= 2048) {
            if self.symbols.len() >= 12000 {
                self.limited = true;
                break;
            }
            let Some(found) = DEFINITION.captures(value) else {
                continue;
            };
            let Some(name) = found.get(2).or_else(|| found.get(3)) else {
                continue;
            };
            let kind = found.get(1).map_or("method", |k| k.as_str());
            self.symbols.push(Symbol {
                path: path.into(),
                name: name.as_str().into(),
                kind: kind.into(),
                line,
                character: value[..name.start()].encode_utf16().count(),
            });
        }
    }
    fn build(root: &Path) -> Self {
        let mut index = Self::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut bytes = 0;
        for (count, entry) in super::search::walk(root).enumerate() {
            if index.limited
                || count >= 30000
                || bytes >= 16 * 1024 * 1024
                || Instant::now() > deadline
            {
                index.limited = true;
                break;
            }
            let Ok(entry) = entry else {
                index.skipped += 1;
                continue;
            };
            if !entry.file_type().is_some_and(|ty| ty.is_file()) || !source(entry.path()) {
                continue;
            }
            let Some(path) = entry.path().strip_prefix(root).ok().and_then(Path::to_str) else {
                continue;
            };
            let path = path.replace(std::path::MAIN_SEPARATOR, "/");
            let Ok(preview) = super::read(root, &path) else {
                index.skipped += 1;
                continue;
            };
            bytes += preview.text.len();
            if preview.truncated {
                index.skipped += 1;
                continue;
            }
            index.collect(&path, &preview.text);
        }
        index
    }
}
#[tauri::command]
pub(crate) async fn workspace_definitions<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
) -> Result<Index, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    super::roots::editor(repository, |root| Ok(Index::build(root))).await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_index_has_a_deadline_and_result_cap() {
        let root = tempfile::tempdir().unwrap();
        let lines = (0..15000)
            .map(|i| format!("fn f{i}(){{}}\n"))
            .collect::<String>();
        std::fs::write(root.path().join("large.rs"), lines).unwrap();
        let start = Instant::now();
        let index = Index::build(root.path());
        assert!(index.limited);
        assert_eq!(index.symbols.len(), 12000);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    #[test]
    fn finds_class_and_functions_but_skips_ignored_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::write(p.join(".gitignore"), "ignored.ts\n").unwrap();
        std::fs::write(p.join("ignored.ts"), "class Hidden {}").unwrap();
        std::fs::write(
            p.join("a.py"),
            "class Parser:\n    async def parse():\n        pass",
        )
        .unwrap();
        std::fs::write(p.join("b.rs"), "pub(crate) async fn run(){}").unwrap();
        let index = Index::build(p);
        assert_eq!(index.symbols.len(), 3);
        assert_eq!(index.symbols[1].name, "parse");
        assert_eq!(index.symbols[1].line, 1);
        assert_eq!(index.symbols[1].character, 14);
    }
}
