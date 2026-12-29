use super::*;
use std::{fs, os::unix::fs::symlink};

async fn query(root: &Path, scope: &PathScope, args: Value) -> Value {
    let request = ProjectGraph::parse(&args, root).unwrap();
    let output = ProjectGraph::execute(request, root, scope).await.unwrap();
    serde_json::from_str(&output).unwrap()
}

#[tokio::test]
async fn fresh_worktree_pages_honour_nested_ignore_and_read_policy() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().canonicalize().unwrap();
    for dir in ["src", "docs", "private", ".git", "build"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    for file in [
        "private/key",
        ".git/config",
        "build/cache",
        "extra.tmp",
        "src/local.tmp",
        "docs/guide.md",
        "src/ignored.txt",
        "src/main.rs",
    ] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::write(root.join(".gitignore"), "build/\n*.tmp\n").unwrap();
    fs::write(root.join("src/.gitignore"), "!local.tmp\nignored.txt\n").unwrap();
    fs::write(outside.join("other-secret.txt"), "").unwrap();
    symlink(&outside, root.join("sibling")).unwrap();
    let scope = PathScope::new(vec![outside, root.clone()], vec![root.join("private")]);
    let args = json!({"view":"files", "limit":100});
    let first = query(&root, &scope, args.clone()).await;
    assert_eq!(first["scan"]["complete"], true);
    let paths: Vec<_> = first["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            ".gitignore",
            "docs/guide.md",
            "src/.gitignore",
            "src/local.tmp",
            "src/main.rs"
        ]
    );
    fs::rename(root.join("src/main.rs"), root.join("src/changed.rs")).unwrap();
    let fresh = query(
        &root,
        &scope,
        json!({"view":"files","path":"src","limit":2}),
    )
    .await;
    assert_eq!(fresh["next_offset"], 2);
    assert!(fresh["entries"].to_string().contains("src/changed.rs"));
}

#[tokio::test]
async fn restricted_roots_and_live_relationships_use_only_authorised_source() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("other.py"), "def outside_scope(): pass").unwrap();
    let file = root.join("src/one.py");
    let scope = PathScope::new(vec![root.join("src")], vec![]);
    let args = json!({"view":"relationships","path":"src/one.py"});
    fs::write(&file, "def original(): pass\n").unwrap();
    let initial = query(&root, &scope, args.clone()).await;
    assert_eq!(initial["scan"]["visible_files_scanned"], 1);
    assert!(initial["entries"].to_string().contains("original"));
    fs::write(&file, "def replacement(): pass\n").unwrap();
    let current = query(&root, &scope, args).await;
    assert!(current["entries"].to_string().contains("replacement"));
    assert!(!current["entries"].to_string().contains("original"));
    let narrowed = PathScope::new(vec![file], vec![]);
    let single = query(&root, &narrowed, json!({"view":"files"})).await;
    assert_eq!(single["scan"]["visible_files_scanned"], 1);
}

#[test]
fn rejects_escaping_paths_and_invalid_inputs_before_the_walk() {
    for args in [
        json!({"path":"../sibling"}),
        json!({"path":"/tmp"}),
        json!({"view":"relationships"}),
        json!({"limit":0}),
        json!({"typo":"files"}),
    ] {
        assert!(
            ProjectGraph::parse(&args, Path::new("/work/checkout")).is_err(),
            "{args}"
        );
    }
}

#[tokio::test]
async fn empty_filter_suggests_a_valid_call_without_restarting_completed_pages() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    let empty = query(&root, &scope, json!({"view":"files"})).await;
    assert!(empty.get("suggested_call").is_none());
    fs::write(root.join("main.py"), "def entry(): pass\n").unwrap();
    let duplicate = root.file_name().unwrap().to_str().unwrap();
    let prefixed = query(
        &root,
        &scope,
        json!({"view":"relationships","path":format!("{duplicate}/main.py")}),
    )
    .await;
    assert_eq!(prefixed["total"], 0);
    assert_eq!(
        prefixed["suggested_call"],
        json!({"name":"graph.project","arguments":{"view":"relationships","path":"main.py","limit":10}})
    );
    let recovered = query(
        &root,
        &scope,
        prefixed["suggested_call"]["arguments"].clone(),
    )
    .await;
    assert!(recovered["entries"].to_string().contains("entry"));
    let filtered = query(
        &root,
        &scope,
        json!({"view":"files","query":"list all Python source code"}),
    )
    .await;
    assert_eq!(
        filtered["suggested_call"]["arguments"],
        json!({"view":"files","limit":10})
    );
    let all = query(
        &root,
        &scope,
        filtered["suggested_call"]["arguments"].clone(),
    )
    .await;
    assert_eq!(all["entries"][0]["path"], "main.py");
    let finished = query(
        &root,
        &scope,
        json!({"view":"files","query":"main","offset":10}),
    )
    .await;
    assert_eq!(finished["total"], 1);
    assert!(finished.get("suggested_call").is_none());
}

#[tokio::test]
async fn focused_file_leads_to_line_cited_imports_without_inventing_targets() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    fs::create_dir(root.join("tests")).unwrap();
    fs::write(root.join("maths.py"), "def double(x): return x * 2\n").unwrap();
    let test = "tests/test_double.py";
    let long_line = format!("import unseen  # {}tail", "β".repeat(200));
    fs::write(
        root.join(test),
        format!("# fixture\r\nfrom maths import double\r\n{long_line}\r\n"),
    )
    .unwrap();

    let listing = query(&root, &scope, json!({"path":test})).await;
    assert_eq!(listing["view"], "overview");
    assert_eq!(listing["entries"][0]["path"], test);
    let location = json!([{"at":"tests/test_double.py:2","import":"maths.double","implementation_file":"maths.py"}]);
    assert_eq!(listing["import_locations"], location);
    let args = listing["suggested_call"]["arguments"].clone();
    assert_eq!(args, json!({"view":"relationships","path":test}));
    let page = query(&root, &scope, args).await;
    assert_eq!(page["import_locations"], location);
    assert!(page.get("suggested_call").is_none());
    let rows = page["entries"].as_array().unwrap();
    let mut imports = rows.iter().filter(|row| row["relation"] == "imports");
    let resolved = imports.next().unwrap();
    assert_eq!(resolved["target_path"], "maths.py");
    assert_eq!(resolved["evidence"]["path"], test);
    assert_eq!(resolved["evidence"]["line"], 2);
    assert_eq!(
        resolved["evidence"]["source_line"],
        "from maths import double"
    );
    let unresolved = imports.next().unwrap();
    assert!(unresolved.get("target_path").is_none());
    let excerpt = unresolved["evidence"]["source_line"].as_str().unwrap();
    assert!(excerpt.starts_with("import unseen") && excerpt.ends_with('…'));
    assert!(excerpt.len() <= 323);
    assert!(rows
        .iter()
        .filter(|row| row["relation"] != "imports")
        .all(|row| row["evidence"].get("source_line").is_none()));
    let directory = query(&root, &scope, json!({"path":"tests"})).await;
    assert_eq!(directory["suggested_call"]["arguments"]["path"], test);
    assert_eq!(directory["import_locations"], location);
    let overview = query(&root, &scope, json!({})).await;
    assert_eq!(overview["import_locations"], location);
    let absolute = query(
        &root,
        &scope,
        json!({"view":"relationships","path":root.join(test)}),
    )
    .await;
    assert_eq!(absolute["import_locations"], location);
    let repeated = root.join(test);
    let prefixed = query(
        &root,
        &scope,
        json!({"view":"files","path":repeated.strip_prefix("/").unwrap()}),
    )
    .await;
    assert_eq!(prefixed["total"], 0);
    assert_eq!(prefixed["suggested_call"]["arguments"]["path"], test);
    let restricted = PathScope::new(vec![root.join("tests")], vec![]);
    let fenced = query(&root, &restricted, json!({"view":"files","path":test})).await;
    assert!(fenced.get("import_locations").is_none());
    fs::create_dir(root.join("maths")).unwrap();
    fs::write(root.join("maths/__init__.py"), "").unwrap();
    let ambiguous = query(&root, &scope, json!({"view":"files","query":"test_double"})).await;
    assert!(ambiguous.get("import_locations").is_none());
}

#[tokio::test]
async fn suggests_one_visible_test_for_a_small_layout_and_respects_filters_and_pages() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    fs::create_dir(root.join("tests")).unwrap();
    let test = "tests/test_invoice.py";
    for path in [test, "invoice.py", "pyproject.toml"] {
        fs::write(root.join(path), "").unwrap();
    }
    for args in [
        json!({}),
        json!({"role":"test"}),
        json!({"query":"tests/"}),
        json!({"view":"files","role":"test"}),
    ] {
        let page = query(&root, &scope, args.clone()).await;
        assert_eq!(page["scan"]["source"], "read for import locations");
        assert_eq!(
            page["suggested_call"]["arguments"],
            json!({"view":"relationships","path":test}),
            "{args}"
        );
    }
    let paged = query(&root, &scope, json!({"limit":1})).await;
    assert!(paged.get("suggested_call").is_none());
    fs::write(root.join("tests/test_receipt.py"), "").unwrap();
    for args in [
        json!({}),
        json!({"role":"test"}),
        json!({"path":"tests","limit":1}),
    ] {
        let ambiguous = query(&root, &scope, args.clone()).await;
        assert!(ambiguous.get("suggested_call").is_none(), "{args}");
    }
}

#[tokio::test]
async fn discovery_reads_only_current_scoped_source_and_never_exposes_bodies() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    fs::create_dir(root.join("private")).unwrap();
    fs::write(root.join(".gitignore"), "skip.py\n").unwrap();
    let source = "def authenticate_user():\n    return 'private-body'\n";
    for file in ["visible.py", "private/user.py", "skip.py"] {
        fs::write(root.join(file), source).unwrap();
    }
    symlink(root.join("private/user.py"), root.join("link.py")).unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![root.join("private")]);
    let args = json!({"view":"discover","query":"login"});
    let results = query(&root, &scope, args.clone()).await;
    assert_eq!(results["total"], 1);
    assert_eq!(results["entries"][0]["site"]["path"], "visible.py");
    assert!(!results.to_string().contains("private-body"));
    fs::remove_file(root.join("visible.py")).unwrap();
    assert_eq!(query(&root, &scope, args).await["total"], 0);
    assert!(ProjectGraph::parse(&json!({"view":"discover"}), &root).is_err());
}

#[tokio::test]
async fn discovery_packet_preserves_evidence_and_stays_inside_requested_scope() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let source = "fn renew_session() {}\nfn connect(){ renew_session(); }\n#[test]\nfn test_retry(){ connect(); }\n";
    fs::write(root.join("src/lib.rs"), source).unwrap();
    fs::write(root.join("outside.rs"), source).unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    let args = json!({"view":"discover","path":"src","query":"renew_session","limit":1});
    let page = query(&root, &scope, args).await;
    let packet = &page["inspection"];
    assert_eq!(packet["definitions"][0]["path"], "src/lib.rs", "{page}");
    assert_eq!(packet["callers"][0]["line"], 2, "{page}");
    assert_eq!(packet["tests"][0]["line"], 4, "{page}");
    assert_eq!(
        packet["suggested_test_read"],
        json!({"path":"src/lib.rs","range":[1,10]})
    );
    assert!(!page.to_string().contains("outside.rs"));
    assert!(!page.to_string().contains("fn connect()"));
}

#[tokio::test]
async fn framework_queries_share_the_scoped_revision_and_reject_stale_reads() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    fs::create_dir(root.join("denied")).unwrap();
    fs::write(root.join(".gitignore"), "ignored.ts\n").unwrap();
    for file in ["a.ts", "denied/a.ts", "ignored.ts"] {
        fs::write(
            root.join(file),
            "export function authenticate_user(){ return 'private-body'; }",
        )
        .unwrap();
    }
    symlink(root.join("denied/a.ts"), root.join("link.ts")).unwrap();
    fs::write(
        root.join("b.ts"),
        "import { authenticate_user } from './a';\nfunction start(){ authenticate_user(); }",
    )
    .unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![root.join("denied")]);
    let symbols = query(
        &root,
        &scope,
        json!({"view":"symbols","query":"authenticate"}),
    )
    .await;
    assert_eq!(symbols["items"].as_array().unwrap().len(), 1, "{symbols}");
    let symbol = &symbols["items"][0];
    let revision = &symbols["revision"];
    assert_eq!(symbol["location"]["path"], "a.ts");
    assert_eq!(&symbol["location"]["revision"], revision);
    assert_eq!(&symbols["scan"]["snapshot"], revision);
    let refs = json!({"view":"references","query":symbol["qualified_name"],"at":revision});
    let calls = query(&root, &scope, refs.clone()).await;
    assert_eq!(calls["items"][0]["location"]["path"], "b.ts", "{calls}");
    assert_eq!(calls["items"][0]["location"]["start"]["line"], 2);
    assert_eq!(calls["complete"], false);
    let deps = query(
        &root,
        &scope,
        json!({"view":"dependencies","query":"b.ts","at":revision}),
    )
    .await;
    assert_eq!(deps["items"][0]["from"], "b.ts", "{deps}");
    assert_eq!(deps["items"][0]["to"], "a.ts");
    let ranked = query(
        &root,
        &scope,
        json!({"view":"search","query":"login","at":revision}),
    )
    .await;
    assert!(!ranked.to_string().contains("private-body"));
    assert_eq!(ranked["items"][0]["location"]["path"], "a.ts");
    let discovery = json!({"view":"discover","query":"login","at":revision});
    let page = query(&root, &scope, discovery.clone()).await;
    assert_eq!(&page["scan"]["snapshot"], revision);
    fs::write(
        root.join("a.ts"),
        "export function authenticate_user(){ return true; }",
    )
    .unwrap();
    for args in [refs, discovery] {
        let error = read_project_graph(&root, &scope, args).await.unwrap_err();
        assert!(error.to_string().contains("revision"), "{error}");
    }
}

#[tokio::test]
async fn bounded_syntax_evidence_is_never_reported_as_an_all_clear() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path().canonicalize().unwrap();
    let scope = PathScope::new(vec![root.clone()], vec![]);
    fs::write(root.join("main.rs"), "fn first() {}\nfn second() {}\n").unwrap();
    let page = query(&root, &scope, json!({"view":"symbols","limit":1})).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["complete"], false);
    fs::write(root.join("broken.ts"), "const ok = 1;\nconst bad = ;\n").unwrap();
    let issues = query(&root, &scope, json!({"view":"diagnostics"})).await;
    let first = &issues["items"][0];
    assert_eq!(first["location"]["path"], "broken.ts", "{issues}");
    assert_eq!(first["location"]["start"]["line"], 2);
    assert_eq!(first["source"], "tree-sitter");
    assert_eq!(issues["complete"], false);
    assert_eq!(first["location"]["revision"], issues["revision"]);
    for args in [
        json!({"view":"files","at":"stale"}),
        json!({"view":"references"}),
        json!({"view":"symbols","offset":2}),
        json!({"view":"diagnostics","query":"ignored"}),
        json!({"view":"search","path":"../","query":"outside"}),
    ] {
        assert!(ProjectGraph::parse(&args, &root).is_err(), "{args}");
    }
}
