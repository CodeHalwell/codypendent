use super::*;
use serde_json::{json, Value};

fn page(paths: &[&str], arguments: Value, source: Option<&str>) -> Value {
    let paths: Vec<_> = paths.iter().map(|path| (*path).to_owned()).collect();
    let request = serde_json::from_value(arguments).unwrap();
    serde_json::to_value(query(&paths, &request, source).unwrap()).unwrap()
}

#[test]
fn overview_and_pages_include_unparsed_files_once() {
    let paths = [
        "app/main.go",
        "app/assets/logo.png",
        "README.md",
        "app/main.go",
        "docs/guide.md",
        "docs-extra/more.md",
    ];
    let overview = page(&paths, json!({"limit": 2}), None);
    assert_eq!(overview["inventory_files"], 5);
    assert_eq!(overview["roles_by_path_convention"]["entrypoint"], 1);
    assert_eq!(overview["roles_by_path_convention"]["source"], 1);
    assert_eq!(overview["next_offset"], 2);
    assert_eq!(
        overview["entries"][1],
        json!({"path":"app","kind":"directory","files":2,"example_file":"app/assets/logo.png"})
    );
    let next = page(&paths, json!({"limit":2, "offset":2}), None);
    assert_eq!(next["entries"][0]["path"], "docs");
    assert!(next["next_offset"].is_null());
    let restricted = page(
        &paths,
        json!({"view":"files","role":"documentation","path":"docs/"}),
        None,
    );
    assert_eq!(restricted["matching_files"], 1);
    assert_eq!(restricted["entries"][0]["path"], "docs/guide.md");
    let filtered = page(&paths, json!({"view":"files","query":"LOGO"}), None);
    assert_eq!(filtered["entries"][0]["path"], "app/assets/logo.png");
    let sources = page(&paths, json!({"role":"source"}), None);
    assert_eq!(sources["entries"][0]["example_file"], "app/main.go");
    assert!(overview["entries"][0].get("example_file").is_none());
}

#[test]
fn directory_relations_and_focused_source_cannot_reveal_uninventoried_files() {
    let paths = ["pkg/tasks/cli.py", "pkg/pyproject.toml", "Cargo.toml"];
    let dirs = page(&paths, json!({"path":"pkg","view":"relationships"}), None);
    assert_eq!(dirs["entries"][1]["to"], "pkg/tasks");
    assert_eq!(dirs["entries"][1]["target_kind"], "directory");
    let absent = page(
        &paths,
        json!({"view":"relationships","path":"secret.py"}),
        Some("def hidden(): pass"),
    );
    assert_eq!(absent["entries"], json!([]));
    let focused = page(
        &paths,
        json!({"view":"relationships","path":"pkg/tasks/cli.py","query":"manifest"}),
        None,
    );
    assert_eq!(focused["entries"][0]["to"], "pkg/pyproject.toml");
    assert_eq!(focused["entries"].as_array().unwrap().len(), 1);
    assert_eq!(focused["syntax"], "source_unavailable");
    let bad: ProjectGraphQuery =
        serde_json::from_value(json!({"path":"pkg/../secret.py"})).unwrap();
    assert!(query(&[], &bad, None).is_err());
}

#[test]
fn python_relationships_use_real_lines_and_only_unique_path_candidates() {
    let source =
        "\nfrom helper import fix\n\nclass Worker:\n    def run(self):\n        return fix()\n";
    let paths = ["main.py", "helper.py"];
    let out = page(
        &paths,
        json!({"view":"relationships","path":"main.py"}),
        Some(source),
    );
    let rows = out["entries"].as_array().unwrap();
    let import = rows
        .iter()
        .find(|row| row["relation"] == "imports")
        .unwrap();
    assert_eq!(import["evidence"]["line"], 2);
    assert_eq!(import["evidence"]["kind"], "syntax_and_path_convention");
    assert_eq!(import["target_path"], "helper.py");
    assert!(rows.iter().any(|row| row["relation"] == "defines"
        && row["to"] == "Worker.run"
        && row["evidence"]["line"] == 5));
    let refs = page(
        &["main.py", "helper.py", "src/helper.py"],
        json!({"view":"relationships","path":"main.py","query":"imports"}),
        Some(source),
    );
    assert!(refs["entries"][0].get("target_path").is_none());
    assert_eq!(refs["entries"][0]["evidence"]["kind"], "syntax");
}

#[test]
fn follows_ts_imports_relative_to_a_root_file_and_rust_crate_modules() {
    let ts = page(
        &["main.ts", "logic.ts"],
        json!({"view":"relationships","path":"main.ts","query":"imports"}),
        Some("import { run } from './logic.js';\nrun();"),
    );
    assert_eq!(ts["entries"][0]["target_path"], "logic.ts");
    let rust = page(
        &["lib/src/main.rs", "lib/src/core.rs"],
        json!({"view":"relationships","path":"lib/src/main.rs","query":"imports"}),
        Some("use crate::core::run;\nfn main() {run();}"),
    );
    assert_eq!(rust["entries"][0]["target_path"], "lib/src/core.rs");
}

#[test]
fn manifest_dependencies_and_commands_record_the_exact_key() {
    let npm = page(
        &["package.json"],
        json!({"path":"package.json","view":"relationships"}),
        Some(
            r#"{"devDependencies":{"vitest":"1"},"scripts":{"test":"command with a private argument"}}"#,
        ),
    );
    let rows = npm["entries"].as_array().unwrap();
    assert_eq!(npm["syntax"], "manifest_parsed");
    assert!(rows.iter().any(|row| row["to"] == "vitest"
        && row["evidence"]["key"] == json!(["devDependencies", "vitest"])));
    assert!(!npm.to_string().contains("private argument"));
    let cargo = page(
        &["Cargo.toml"],
        json!({"path":"Cargo.toml","view":"relationships","query":"dependency"}),
        Some("[dev-dependencies]\nmy_test = { package = 'fixture', version = '1' }"),
    );
    assert_eq!(cargo["entries"][0]["to"], "fixture");
    assert_eq!(cargo["entries"][0]["relation"], "declares_dev_dependency");
    let python=page(&["pyproject.toml"],json!({"path":"pyproject.toml","view":"relationships","query":"depen"}),Some("[project]\ndependencies=['pytest>=8', 'https://example.org/unsafe']\n[project.optional-dependencies]\nlint=['mypy[extras]; python_version > \"3\"']"));
    assert_eq!(python["entries"].as_array().unwrap().len(), 2);
    assert_eq!(python["entries"][1]["to"], "mypy");
    assert_eq!(
        python["entries"][1]["evidence"]["key"],
        json!(["project", "optional-dependencies", "lint", "0"])
    );
}

#[test]
fn cargo_path_dependencies_link_only_to_inventory_manifests() {
    let paths = ["apps/service/Cargo.toml", "crates/data/Cargo.toml"];
    let cargo = page(&paths,json!({"path":"apps/service/Cargo.toml","view":"relationships","query":"declares_dependency"}),
        Some("[dependencies]\ndata = { path = '../../crates/data' }\nabsent = { path = '../other' }\noutside = { path = '../../../external' }"));
    let rows = cargo["entries"].as_array().unwrap();
    assert_eq!(
        rows.iter().find(|r| r["to"] == "data").unwrap()["target_path"],
        "crates/data/Cargo.toml"
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r.get("target_path").is_some())
            .count(),
        1
    );
}

#[test]
fn partial_inventory_keeps_syntax_but_does_not_claim_unique_imports_or_nearest_manifest() {
    let request = serde_json::from_value(json!({"view":"relationships","path":"main.py"})).unwrap();
    let paths = ["main.py", "helper.py", "pyproject.toml"].map(str::to_owned);
    let result = query_with_coverage(&paths, &request, Some("import helper\n"), false).unwrap();
    let out = serde_json::to_value(result).unwrap();
    let rows = out["entries"].as_array().unwrap();
    assert_eq!(out["inventory_complete"], false);
    assert!(!rows.iter().any(|r| r["relation"] == "nearest_manifest"));
    let imported = rows.iter().find(|r| r["relation"] == "imports").unwrap();
    assert_eq!(imported["to"], "helper");
    assert!(imported.get("target_path").is_none());
}

#[test]
fn inherited_cargo_alias_is_a_workspace_key_until_its_root_declaration_is_read() {
    let paths = ["Cargo.toml", "apps/server/Cargo.toml"];
    let query = |path: &str| json!({"path":path,"view":"relationships","query":"depen"});
    let member = page(
        &paths,
        query(paths[1]),
        Some("[dependencies]\ndb = {workspace=true}"),
    );
    assert_eq!(member["entries"][0]["to"], "db");
    assert_eq!(
        member["entries"][0]["target_kind"],
        "workspace_dependency_key"
    );
    let root = page(
        &paths,
        query(paths[0]),
        Some("[workspace.dependencies]\ndb = {package='rusqlite', version='1'}"),
    );
    assert_eq!(root["entries"][0]["to"], "rusqlite");
    assert_eq!(
        root["entries"][0]["evidence"]["key"],
        json!(["workspace", "dependencies", "db"])
    );
}
