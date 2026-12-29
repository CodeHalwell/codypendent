use super::*;

fn build(files: &[(&str, &str)]) -> Index {
    let mut index = Index::default();
    refresh(&mut index, files);
    index
}
fn refresh(index: &mut Index, files: &[(&str, &str)]) -> Coverage {
    let paths = files
        .iter()
        .map(|(p, _)| (*p).to_owned())
        .collect::<Vec<_>>();
    index.refresh(&paths, true, |path| {
        files
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, s)| s.to_string())
    })
}
#[test]
fn links_syntax_with_test_callers_and_preserves_line_numbers() {
    let index=build(&[("src/lib.rs","fn renew_session() {}\nfn connect(){ renew_session(); }\n#[test]\nfn test_retry(){ connect(); }\n")]);
    let page = index.search("renew_session", None, 0, 5);
    let hit = &page.entries[0];
    assert_eq!(hit.site.line, 1);
    assert_eq!(
        hit.links.len(),
        2,
        "{}",
        serde_json::to_string(&hit.links).unwrap()
    );
    assert!(hit
        .links
        .iter()
        .any(|l| l.site.line == 2 && l.relation == "called by"));
    assert!(hit
        .links
        .iter()
        .any(|l| l.site.line == 4 && l.via.is_some()));
}

#[test]
fn handles_changed_ignored_and_removed_files() {
    let files = [("service.py", "def authenticate_user():\n    pass\n")];
    let mut index = build(&files);
    assert_eq!(refresh(&mut index, &files).reused, 1);
    let results = index.search("where do we login?", None, 0, 10);
    assert!(results.entries[0].site.name.ends_with("authenticate_user"));
    assert_eq!(
        refresh(
            &mut index,
            &[("service.py", "def unrelated():\n    pass\n")]
        )
        .reused,
        0
    );
    assert_eq!(index.search("login", None, 0, 10).total, 0);
    let scan = index.refresh(&["service.py".into()], true, |_| None);
    assert_eq!(scan.skipped, 1);
    assert_eq!(index.search("unrelated", None, 0, 10).total, 0);
    assert_eq!(refresh(&mut index, &[]).symbols, 0);
}

#[test]
fn never_infers_a_caller_only_from_a_shared_name() {
    let files = [
        ("a.ts", "export function bill() {}"),
        ("b.ts", "export function bill() {}"),
        ("c.ts", "function caller(){ bill(); }"),
    ];
    let index = build(&files);
    assert!(index
        .search("bill", None, 0, 9)
        .entries
        .iter()
        .all(|h| h.links.is_empty()));
}
#[test]
fn resolves_import_backed_candidates_and_handles_duplicate_targets() {
    let files = [
        ("a.ts", "export function bill() {}"),
        ("b.ts", "export function bill() {}"),
        (
            "c.ts",
            "import { bill } from './a';\nfunction caller(){ bill(); }",
        ),
    ];
    let index = build(&files);
    let results = index.search("bill", None, 0, 10);
    let a = results
        .entries
        .iter()
        .find(|h| h.site.path == "a.ts")
        .unwrap();
    let b = results
        .entries
        .iter()
        .find(|h| h.site.path == "b.ts")
        .unwrap();
    assert_eq!(a.links.len(), 1);
    assert!(b.links.is_empty());
}
struct Fake(bool);
#[async_trait::async_trait]
impl crate::SemanticEmbedder for Fake {
    fn model(&self) -> &str {
        "fixture"
    }
    async fn embed_batch(&self, items: &[String]) -> Result<Vec<Vec<f32>>, crate::EmbedError> {
        Ok(items
            .iter()
            .map(|s| {
                if self.0 {
                    vec![0., 0.]
                } else if s.contains("banana") {
                    vec![0., 1.]
                } else {
                    vec![1., 0.]
                }
            })
            .collect())
    }
}
#[tokio::test]
async fn reranks_and_declines_invalid_vectors() {
    let index = build(&[
        ("a.py", "def fruit_apple():\n    pass\n"),
        ("b.py", "def fruit_banana():\n    pass\n"),
    ]);
    let mut reply = index.search("fruit", None, 0, 20);
    assert!(reply.rerank("banana", &Fake(true)).await.is_err());
    assert_eq!(reply.entries[0].site.path, "a.py");
    reply.rerank("banana", &Fake(false)).await.unwrap();
    assert_eq!(reply.entries[0].site.path, "b.py");
    assert!(!serde_json::to_string(&reply).unwrap().contains("context"));
}

#[test]
fn traces_shortest_route_through_cycles_and_handles_ambiguity() {
    let index=build(&[
        ("src/service.rs","fn start() { init(); run(); }\nfn init() { run(); start(); }\nfn run() { finish(); }\nfn finish() {}\n"),
        ("src/tests.rs","fn finish() {}\n"),
    ]);
    let route = index.search("start -> src/service.rs#finish", None, 0, 1);
    let chain: Vec<_> = route.entries[0]
        .links
        .iter()
        .map(|l| l.site.name.as_str())
        .collect();
    assert_eq!(chain, ["run", "finish"]);
    assert_eq!(index.search("src/tests.rs#finish", None, 0, 8).total, 1);
    assert!(index
        .search("start -> finish", None, 0, 1)
        .note
        .unwrap()
        .contains("Ambiguous"));
    assert!(index
        .search("src/service.rs#finish -> start", None, 0, 1)
        .note
        .unwrap()
        .contains("No resolved"));
    assert!(ProjectRole::Test.matches_path("src/tests.rs"));
}

#[test]
fn import_aliases_respect_receivers_shadowing_and_scope() {
    let index = build(&[
        (
            "a.ts",
            "export function pay() {}\nexport function audit() {}",
        ),
        (
            "b.ts",
            "import { audit } from './a';\nfunction other(client: any){ client.pay(); }",
        ),
        (
            "c.ts",
            "import {pay as bill} from './a';\nfunction send() { bill(); }",
        ),
        (
            "d.ts",
            "import {pay} from './a';\nfunction shadow(pay:any) { pay(); }",
        ),
        (
            "e.ts",
            "import * as api from './a';\nfunction check(){ api.audit(); }",
        ),
        ("src/net.rs", "pub fn connect() {}"),
        (
            "src/lib.rs",
            "use crate::net::connect as dial;\nfn run() { dial(); }",
        ),
        (
            "app.py",
            "from account import login as sign_in\ndef session():\n    sign_in()\n",
        ),
        ("account.py", "def login():\n    pass\n"),
    ]);
    for query in [
        "other -> pay",
        "shadow -> pay",
        "deleted.ts#pay",
        "a.ts#pay_more",
    ] {
        assert_eq!(index.search(query, None, 0, 9).total, 0, "{query}");
    }
    for query in [
        "send -> pay",
        "check -> audit",
        "run -> connect",
        "session -> login",
    ] {
        assert_eq!(index.search(query, None, 0, 9).total, 1, "{query}");
    }
}

#[test]
fn file_only_hits_are_separate_and_page_revision_tracks_edits() {
    let mut index = Index::default();
    let files = [("service.sql", "SELECT 1"), ("api.py", "def fetch(): pass")];
    let first = refresh(&mut index, &files);
    assert_eq!(first.symbols, 1);
    assert_eq!(first.file_only, 1);
    let second = refresh(&mut index, &files);
    assert_eq!(first.snapshot, second.snapshot);
    let changed = refresh(
        &mut index,
        &[("service.sql", "SELECT 1"), ("api.py", "def read(): pass")],
    );
    assert_ne!(changed.snapshot, first.snapshot);
}

#[test]
fn multiword_symbols_outrank_generic_app_and_common_connector_words() {
    let index = build(&[
        ("src/app_icon.rs", "fn set_app_icon() { refresh(); }"),
        ("src/models.rs", "struct CredentialRefresh {}"),
        ("src/route.rs", "fn retry() { check(); }"),
    ]);
    let answer = index.search("how does the app refresh credentials", None, 0, 10);
    assert_eq!(answer.entries[0].site.name, "CredentialRefresh");
    assert_eq!(
        index.search("set_app_icon", None, 0, 1).entries[0]
            .site
            .name,
        "set_app_icon"
    );
    assert_eq!(
        index.search("app", None, 0, 1).entries[0].site.name,
        "set_app_icon"
    );
}

#[tokio::test]
async fn exact_symbol_precedes_a_stronger_vector_match() {
    let index = build(&[
        ("network.rs", "fn retry() {}"),
        ("banana.rs", "fn retry_later() {}"),
    ]);
    let mut reply = index.search("retry", None, 0, 8);
    let before = serde_json::to_value(&reply).unwrap();
    assert!(reply.rerank("banana", &Fake(true)).await.is_err());
    assert_eq!(serde_json::to_value(&reply).unwrap(), before);
    reply.rerank("banana", &Fake(false)).await.unwrap();
    let names: Vec<_> = reply.entries.iter().map(|h| h.site.name.as_str()).collect();
    assert_eq!(names, ["retry", "retry_later"]);
}

#[test]
fn parses_more_languages_and_traces_local_calls() {
    for (ext, source) in [
        (
            "go",
            "package main\nfunc deliver() {}\nfunc caller(){deliver()}\n",
        ),
        ("c", "void deliver(void) {}\nvoid caller(void){deliver();}"),
        ("cpp", "void deliver() {}\nvoid caller(){deliver();}"),
        (
            "java",
            "class Box{void deliver() {}\nvoid caller(){deliver();}}",
        ),
        (
            "cs",
            "class Box{void deliver() {}\nvoid caller(){deliver();}}",
        ),
        ("rb", "def deliver\nend\ndef caller\n deliver()\nend\n"),
        (
            "php",
            "<?php function deliver() {}\nfunction caller(){deliver();}",
        ),
    ] {
        let index = build(&[(&format!("box.{ext}"), source)]);
        assert_eq!(
            index.search("deliver", None, 0, 1).entries[0].site.name,
            "deliver",
            "{ext}"
        );
        assert_eq!(
            index.search("caller -> deliver", None, 0, 1).total,
            1,
            "{ext}"
        );
    }
}

#[test]
fn cache_reopens_after_restart_and_tracks_fresh_content() {
    let temp = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    assert!(DiskCache::open(root.path(), root.path()).is_err());
    let disk = DiskCache::open(temp.path(), root.path()).unwrap();
    let mut index = Index::default();
    let scan = |i: &mut Index, source: &str| {
        i.refresh_with(
            &["unit.rs".to_owned()],
            true,
            |_| Some(source.into()),
            Some(&disk),
            |_, _| true,
        )
    };
    let source = "// secret_literal_example\nfn transfer(){}\n";
    let first = scan(&mut index, source);
    let mut index = Index::default();
    let next = scan(&mut index, source);
    assert_eq!(next.disk_reused, 1);
    assert_eq!(first.snapshot, next.snapshot);
    assert_eq!(index.search("literal", None, 0, 1).total, 1);
    let dir = std::fs::read_dir(temp.path().join("discovery-v1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let record = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!String::from_utf8_lossy(&std::fs::read(&record).unwrap())
        .contains("secret_literal_example"));
    std::fs::write(&record, b"corrupt").unwrap();
    assert_eq!(scan(&mut Index::default(), source).disk_reused, 0);
    assert_eq!(scan(&mut index, "fn different(){}").reused, 0);
    assert_eq!(index.search("transfer", None, 0, 1).total, 0);
    disk.clear().unwrap();
    assert!(!dir.exists());
}

#[test]
fn adding_and_removing_a_module_updates_callers_without_reparsing_them() {
    let entry = (
        "entry.ts",
        "import { pay } from './service';\nfunction checkout(){ pay(); }",
    );
    let mut index = build(&[entry]);
    let scan = refresh(
        &mut index,
        &[entry, ("service.ts", "export function pay(){}")],
    );
    assert_eq!(scan.reused, 1);
    assert_eq!(index.search("checkout -> pay", None, 0, 5).total, 1);
    assert_eq!(refresh(&mut index, &[entry]).reused, 1);
    assert_eq!(index.search("checkout -> pay", None, 0, 5).total, 0);
}

#[tokio::test]
async fn semantic_retrieves_beyond_first_page_and_reuses_saved_vectors() {
    let mut files = (0..40)
        .map(|i| (format!("fruit{i}.py"), format!("def fruit_{i}(): pass")))
        .collect::<Vec<_>>();
    files.push(("z.py".into(), "def banana(): pass".into()));
    let refs = files
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect::<Vec<_>>();
    let mut index = build(&refs);
    assert_eq!(index.search("fruit", None, 0, 32).total, 40);
    assert_eq!(index.search("plantain", None, 0, 32).total, 0);
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let disk = DiskCache::open(data.path(), root.path()).unwrap();
    let mut scan = Coverage::default();
    let mut store = SemanticIndex::default();
    let scores = store
        .similarities(
            &index,
            "banana",
            &Fake(false),
            Some(&disk),
            &mut scan,
            |_, _| true,
        )
        .await
        .unwrap();
    assert_eq!((scan.vectors, scan.vector_reused), (41, 0));
    let result = index.hybrid("fruit", None, 0, 2, &scores);
    assert_eq!(result.entries[0].site.name, "banana");
    assert_eq!(result.total, 41);
    assert_eq!(
        index.hybrid("fruit_2", None, 0, 1, &scores).entries[0]
            .site
            .name,
        "fruit_2"
    );
    assert_eq!(index.hybrid("plantain", None, 0, 32, &scores).total, 1);
    let mut store = SemanticIndex::default();
    let restart = store
        .similarities(
            &index,
            "banana",
            &Fake(false),
            Some(&disk),
            &mut scan,
            |_, _| true,
        )
        .await
        .unwrap();
    assert_eq!(scores, restart);
    assert_eq!(scan.vector_reused, 41);
    refresh(&mut index, &[("z.py", "def apple(): pass"), refs[0]]);
    store
        .similarities(
            &index,
            "banana",
            &Fake(false),
            Some(&disk),
            &mut scan,
            |_, _| true,
        )
        .await
        .unwrap();
    assert_eq!((scan.vectors, scan.vector_reused), (2, 1));
    assert!(store
        .similarities(&index, "banana", &Fake(true), None, &mut scan, |_, _| true)
        .await
        .is_err());
    assert!(store
        .similarities(&index, "banana", &Fake(false), None, &mut scan, |_, _| {
            false
        })
        .await
        .is_err());
}

#[tokio::test]
async fn vector_cache_separates_model_spaces_and_checkouts() {
    struct Revised;
    #[async_trait::async_trait]
    impl crate::SemanticEmbedder for Revised {
        fn model(&self) -> &str {
            "fixture"
        }
        fn space_id(&self) -> &str {
            "fixture-new-weights"
        }
        async fn embed_batch(&self, items: &[String]) -> Result<Vec<Vec<f32>>, crate::EmbedError> {
            Ok(vec![vec![0., 1.]; items.len()])
        }
    }
    let data = tempfile::tempdir().unwrap();
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let disk = DiskCache::open(data.path(), one.path()).unwrap();
    let other = DiskCache::open(data.path(), two.path()).unwrap();
    let index = build(&[("a.py", "def apple(): pass")]);
    let mut scan = Coverage::default();
    let mut store = SemanticIndex::default();
    store
        .similarities(
            &index,
            "banana",
            &Fake(false),
            Some(&disk),
            &mut scan,
            |_, _| true,
        )
        .await
        .unwrap();
    let changed = store
        .similarities(
            &index,
            "banana",
            &Revised,
            Some(&disk),
            &mut scan,
            |_, _| true,
        )
        .await
        .unwrap();
    assert_eq!(scan.vector_reused, 0);
    assert_eq!(changed, [1.]);
    other.clear().unwrap();
    SemanticIndex::default()
        .similarities(
            &index,
            "banana",
            &Revised,
            Some(&disk),
            &mut scan,
            |_, _| true,
        )
        .await
        .unwrap();
    assert_eq!(scan.vector_reused, 1);
}

#[test]
fn tsx_import_type_arguments_keep_runtime_calls_and_source_lines() {
    let files = [
        ("api.ts", "export function original() {}"),
        (
            "view.tsx",
            r#"import { original } from "./api";
async function screen() {
  const label = <span>café</span>;
  const before = label < typeof import("./other");
  return { ...await original<typeof import("./api")>(), label };
}"#,
        ),
    ];
    let mut index = Index::default();
    assert_eq!(refresh(&mut index, &files).syntax_errors, 0);
    let file = &index.cache["view.tsx"].1;
    assert_eq!(file.calls.len(), 1);
    assert_eq!(file.calls[0].to, "original");
    assert_eq!(file.calls[0].line, Some(5));
    let page = index.search("original", None, 0, 5);
    assert!(page.entries[0].links.iter().any(|edge| {
        edge.relation == "called by" && edge.site.path == "view.tsx" && edge.site.line == 5
    }));
}

#[test]
fn type_query_recovery_keeps_real_errors_partial() {
    for source in [
        r#"function task(){ load<typeof import(name)>(); }"#,
        r#"function task(){ load<typeof import("ok")>(); const value = ; }"#,
    ] {
        let mut index = Index::default();
        assert_eq!(
            refresh(&mut index, &[("task.tsx", source)]).syntax_errors,
            1
        );
    }
}

#[test]
fn pre_recovery_partial_parse_is_replaced_on_disk() {
    let temp = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let disk = DiskCache::open(temp.path(), root.path()).unwrap();
    let source = r#"function fetch() { load<typeof import("./m")>(); }"#;
    let path = "module.ts";
    let mut old = parse(path, source).unwrap();
    old.partial = true;
    let digest = Sha256::digest(source).into();
    disk.save(path, "parse", &digest, &serde_json::to_vec(&old).unwrap())
        .unwrap();
    let scan = || {
        Index::default().refresh_with(
            &[path.into()],
            true,
            |_| Some(source.into()),
            Some(&disk),
            |_, _| true,
        )
    };
    let first = scan();
    assert_eq!((first.disk_reused, first.syntax_errors), (0, 0));
    let second = scan();
    assert_eq!((second.disk_reused, second.syntax_errors), (1, 0));
}

#[tokio::test]
async fn framework_index_rejects_unknown_and_outdated_revisions_even_for_empty_results() {
    use agent_framework_code::{self as af, CodeIntelligence};
    let mut index = Index::default();
    assert!(matches!(
        index.revision().await,
        Err(af::CodeError::Host(_))
    ));
    let scan = refresh(&mut index, &[("a.py", "def original(): pass\n")]);
    let at = Some(af::Revision::new(scan.snapshot));
    let query = af::SymbolQuery {
        query: "missing".into(),
        at: at.clone(),
        ..Default::default()
    };
    let initial = CodeIntelligence::symbols(&index, &query).await.unwrap();
    assert!(initial.complete && initial.items.is_empty());
    index.refresh(&["a.py".into()], true, |_| None);
    assert!(matches!(
        CodeIntelligence::symbols(&index, &query).await,
        Err(af::CodeError::StaleRevision { .. })
    ));
    let partial = CodeIntelligence::symbols(&index, &af::SymbolQuery::default())
        .await
        .unwrap();
    assert!(partial.items.is_empty() && !partial.complete);
}

#[tokio::test]
async fn framework_edges_distinguish_identical_names_and_respect_reverse_depth() {
    use agent_framework_code::{self as af, CodeIntelligence};
    let index = build(&[
        ("a.ts", "export function bill() {}"),
        ("other.ts", "export function bill() {}"),
        (
            "b.ts",
            "import { bill } from './a';\nexport function pay(){ bill(); }",
        ),
        (
            "c.ts",
            "import { pay } from './b';\nfunction settle(){ pay(); }",
        ),
    ]);
    let symbols = CodeIntelligence::symbols(
        &index,
        &af::SymbolQuery {
            query: "bill".into(),
            kind: Some(af::SymbolKind::Function),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(symbols.items.len(), 2);
    for symbol in symbols.items {
        let calls = index
            .references(&af::ReferenceQuery {
                symbol: symbol.qualified_name,
                at: Some(symbols.revision.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(
            calls.items.len(),
            usize::from(symbol.location.path == "a.ts")
        );
    }
    let mut query = af::DependencyQuery {
        root: Some("a.ts".into()),
        reverse: true,
        depth: Some(1),
        at: Some(symbols.revision),
    };
    let direct = index.dependencies(&query).await.unwrap();
    assert_eq!(direct.items.len(), 1);
    assert_eq!(direct.items[0].from, "b.ts");
    assert_eq!(direct.items[0].location.as_ref().unwrap().start.line, 2);
    query.depth = None;
    let all = index.dependencies(&query).await.unwrap();
    assert_eq!(all.items.len(), 2);
    assert_eq!(all.items[1].from, "c.ts");
}
