use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::codegraph::language_for;

/// Roles inferred from the spelling and location of an inventory path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectRole {
    Manifest,
    Source,
    Test,
    Entrypoint,
    Documentation,
    Configuration,
    Build,
    Ci,
    Migration,
    Asset,
    Other,
}

pub(super) const MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "Gemfile",
    "composer.json",
    "mix.exs",
    "Package.swift",
    "pubspec.yaml",
    "deno.json",
    "deno.jsonc",
    "CMakeLists.txt",
    "meson.build",
];
const BUILD_FILES: &[&str] = &[
    "Makefile",
    "CMakeLists.txt",
    "build.rs",
    "Dockerfile",
    "build.gradle",
    "build.gradle.kts",
    "meson.build",
];
const SOURCE_EXTENSIONS: &[&str] = &[
    "go", "c", "h", "cc", "cpp", "hpp", "cs", "java", "kt", "swift", "rb", "php", "ex", "exs",
    "sh", "scala", "lua", "dart", "zig", "sql",
];
const ASSET_EXTENSIONS: &[&str] = &[
    "png", "jpeg", "jpg", "webp", "gif", "svg", "woff", "woff2", "ico",
];

pub(super) fn is_manifest(name: &str) -> bool {
    MANIFESTS.contains(&name)
}

fn test_path(name: &str, parts: &[&str]) -> bool {
    parts
        .iter()
        .any(|v| matches!(*v, "tests" | "test" | "__tests__" | "spec"))
        || matches!(name, "tests.rs" | "tests.py" | "test.rs" | "test.py")
        || name.starts_with("test_")
        || ["_test.", ".test.", ".spec."]
            .iter()
            .any(|s| name.contains(s))
}

fn entrypoint(name: &str, path: &Path) -> bool {
    if matches!(name, "__main__.py" | "main.go") || path.ends_with("src/main.rs") {
        return true;
    }
    if path.extension().and_then(|s| s.to_str()) != Some("rs") {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    parent.ends_with("src/bin")
        || (name == "main.rs" && parent.parent().is_some_and(|p| p.ends_with("src/bin")))
}

pub(super) fn roles(path: &str) -> Vec<ProjectRole> {
    use ProjectRole::*;
    let filepath = Path::new(path);
    let name = filepath.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let ext = filepath
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let ext = ext.as_str();
    let parts: Vec<_> = path.split('/').collect();
    let rules = [
        (Manifest, is_manifest(name)),
        (
            Source,
            language_for(filepath).is_some() || SOURCE_EXTENSIONS.contains(&ext),
        ),
        (Test, test_path(name, &parts)),
        (Entrypoint, entrypoint(name, filepath)),
        (
            Documentation,
            ["md", "mdx", "rst", "adoc"].contains(&ext)
                || name.eq_ignore_ascii_case("readme")
                || parts.contains(&"docs"),
        ),
        (
            Configuration,
            ["toml", "yaml", "yml", "ini", "cfg"].contains(&ext)
                || name.contains(".config.")
                || name == "tsconfig.json",
        ),
        (
            Build,
            BUILD_FILES.contains(&name) || name.starts_with("Dockerfile."),
        ),
        (
            Ci,
            path.starts_with(".github/workflows/")
                || path.starts_with(".circleci/")
                || [".gitlab-ci.yml", "Jenkinsfile", "azure-pipelines.yml"].contains(&name),
        ),
        (
            Migration,
            parts.contains(&"migrations") && ["sql", "py", "rb", "js", "ts"].contains(&ext),
        ),
        (
            Asset,
            parts.contains(&"assets") || ASSET_EXTENSIONS.contains(&ext),
        ),
    ];
    let mut roles: Vec<_> = rules
        .into_iter()
        .filter_map(|(role, matches)| matches.then_some(role))
        .collect();
    if roles.is_empty() {
        roles.push(Other);
    }
    roles
}
