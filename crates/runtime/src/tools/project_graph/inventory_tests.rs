use super::walk::MAX_DEPTH;
use super::*;
use crate::tools::ProjectGraph;
use serde_json::Value;
use std::fs;

#[test]
fn partial_scan_does_not_suggest_a_sole_test() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    for file in ["a_test.py", "b_test.py"] {
        fs::write(root.join(file), "").unwrap();
    }
    let request = ProjectGraph::parse(&json!({"role":"test"}), &root).unwrap();
    let result: Value =
        serde_json::from_str(&query_batch(&root, &scope, request, 1).unwrap()).unwrap();
    assert_eq!(result["matching_files"], 1);
    assert_eq!(result["inventory_complete"], false);
    assert!(result.get("suggested_call").is_none());
}

#[test]
fn deterministic_scan_cursor_resumes_wide_and_nested_directories() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    fs::create_dir(root.join("a")).unwrap();
    for file in [
        "omega", "a/last", "beta", "alpha", "a/first", "zeta", "a/center",
    ] {
        fs::write(root.join(file), "").unwrap();
    }
    let scope = PathScope::new(vec![root.clone()], vec![]);
    let mut args = json!({"view":"files","limit":100});
    let mut rows = Vec::new();
    loop {
        let request = ProjectGraph::parse(&args, &root).unwrap();
        let text = query_batch(&root, &scope, request, 2).unwrap();
        let result: Value = serde_json::from_str(&text).unwrap();
        if args.get("scan_after").is_some() {
            assert_eq!(result["inventory_complete"], false);
            assert_eq!(result["scan"]["complete"], false);
        }
        assert_eq!(
            result["scan"]["batch_complete"],
            result["scan"]["next_scan_after"].is_null()
        );
        rows.extend(
            result["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["path"].as_str().unwrap().to_owned()),
        );
        let Some(after) = result["scan"]["next_scan_after"].as_str() else {
            break;
        };
        assert_ne!(args.get("scan_after").and_then(Value::as_str), Some(after));
        args["scan_after"] = json!(after);
        assert!(rows.len() <= 7);
    }
    assert_eq!(
        rows,
        ["a/center", "a/first", "a/last", "alpha", "beta", "omega", "zeta"]
    );
}

#[test]
fn focusing_a_deep_subtree_restores_its_file_and_parser_evidence() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let depth = "d/".repeat(MAX_DEPTH + 1);
    fs::create_dir_all(root.join(&depth)).unwrap();
    let file = format!("{depth}feature.py");
    fs::write(root.join(&file), "def deep_feature(): pass\n").unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    let request = ProjectGraph::parse(&json!({"view":"relationships","path":file}), &root).unwrap();
    let result: Value =
        serde_json::from_str(&query_batch(&root, &scope, request, MAX_ENTRIES).unwrap()).unwrap();
    assert_eq!(result["scan"]["coverage"]["depth_limit_reached"], true);
    assert!(result["entries"].to_string().contains("deep_feature"));
    let narrow = result["scan"]["coverage"]["subtrees_to_query_by_path"][0]
        .as_str()
        .unwrap();
    let request = ProjectGraph::parse(&json!({"view":"files","path":narrow}), &root).unwrap();
    let result: Value =
        serde_json::from_str(&query_batch(&root, &scope, request, MAX_ENTRIES).unwrap()).unwrap();
    assert_eq!(result["entries"][0]["path"], file);
    assert_eq!(result["scan"]["complete"], true);
}

#[test]
fn focused_syntax_survives_partial_inventory_and_obeys_ancestor_ignores() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("z/src")).unwrap();
    for file in ["a", "b", "c", "d"] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::write(root.join(".gitignore"), "*/src/ignored.py\n").unwrap();
    fs::write(root.join("z/src/task.py"), "def visible(): pass\n").unwrap();
    fs::write(
        root.join("z/src/ignored.py"),
        "def ignored_function(): pass\n",
    )
    .unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    let request = ProjectGraph::parse(
        &json!({"view":"relationships","path":"./z//src/task.py"}),
        &root,
    )
    .unwrap();
    let result: Value =
        serde_json::from_str(&query_batch(&root, &scope, request, 2).unwrap()).unwrap();
    assert_eq!(result["scan"]["complete"], false);
    assert_eq!(result["scan"]["source"], "read");
    assert!(result["entries"].to_string().contains("visible"));
    let request = ProjectGraph::parse(
        &json!({"view":"relationships","path":"z/src/ignored.py"}),
        &root,
    )
    .unwrap();
    assert!(!format!("{:?}", query_batch(&root, &scope, request, 2)).contains("ignored_function"));
}
