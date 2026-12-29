use super::*;
use codypendent_protocol::{AgentMode, RunId, SessionId};

const CODE: &str = "fn renew_session() {}\nfn connect(){ renew_session(); }\n#[test]\nfn test_retry(){ connect(); }\n";

fn evidence() -> ReadSet {
    let mut files = ReadSet::default();
    files.add(Path::new("/repo"), Path::new("/repo/lib.rs"), CODE);
    files
}

#[test]
fn tests_callers_and_definitions_come_from_returned_code_only() {
    let data = evidence().search("renew_session").unwrap();
    assert_eq!(data["definitions"][0]["line"], 1, "{data}");
    assert_eq!(data["callers"][0]["line"], 2, "{data}");
    assert_eq!(data["tests"][0]["line"], 4, "{data}");
    assert!(data.to_string().len() <= MAX_HINT);
}

#[test]
fn excludes_partial_paginated_lossy_oversized_and_external_sources() {
    let mut files = ReadSet::default();
    let mut page = FilePage {
        path: "/repo/lib.rs".into(),
        offset: 1,
        total_bytes: CODE.len() as u64,
        content: CODE.to_owned(),
        next_offset: None,
        eof: true,
        lossy: false,
    };
    let root = Path::new("/repo");
    files.page(root, &page);
    page.offset = 0;
    page.eof = false;
    files.page(root, &page);
    page.eof = true;
    page.lossy = true;
    files.page(root, &page);
    files.add(root, Path::new("/repo/../private.rs"), CODE);
    files.add(root, Path::new("/another/lib.rs"), CODE);
    files.add(
        root,
        Path::new("/repo/huge.rs"),
        &" ".repeat(MAX_SOURCE + 1),
    );
    assert!(files.0.is_empty());
    page.lossy = false;
    files.page(root, &page);
    assert_eq!(files.0.get("lib.rs").unwrap(), CODE);
}

#[tokio::test]
async fn no_annotation_for_withheld_graph_or_full_page() {
    let mut run = RunContext::new(
        SessionId::new(),
        RunId::new(),
        "renew_session",
        AgentMode::Build,
        "/repo",
        "/repo",
    );
    let mut result = String::from("{}\nbody");
    run.tools_advertised = Some(vec![]);
    evidence().annotate(&run, &mut result, 0).await;
    assert_eq!(result, "{}\nbody");
    run.tools_advertised = Some(vec![ProjectGraph::NAME.into()]);
    let mut full = format!("{{}}\n{}", "a".repeat(MAX_PAGE_BYTES - 3));
    evidence().annotate(&run, &mut full, 0).await;
    assert_eq!(full.len(), MAX_PAGE_BYTES);
    assert!(full.starts_with("{}\n"));
}

#[test]
fn compaction_preserves_coordinates_without_context_or_source() {
    let inspection = evidence().search("renew_session").unwrap();
    let page = json!({"view":"discover","entries":[{"irrelevant":"private body"}],"inspection":inspection});
    let folded = folded_locations(&page.to_string()).unwrap();
    assert!(folded.contains("lib.rs"));
    assert!(!folded.contains("renew_session"));
    assert!(!folded.contains("private body"));
    assert!(folded_locations(CODE).is_none());
}
