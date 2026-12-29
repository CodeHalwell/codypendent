use super::*;
use serde_json::json;
use std::{fs, time::Duration};
use tokio::time::timeout;

fn fixture(root: &Path) -> Document {
    let root = root.canonicalize().unwrap();
    let file = root.join("main app.cpp");
    let text =
        "int calculate(int x) { return x + 1; }\nint main() { return calculate(9); }\n".to_string();
    fs::write(&file, &text).unwrap();
    Document {
        root,
        file,
        text,
        version: 1,
    }
}

#[test]
fn positions_and_changes_count_utf16_without_crlf() {
    let text = "🚀x\r\nfø";
    assert!(!results::position(text, 0, 1));
    assert!(results::position(text, 0, 2));
    assert!(results::position(text, 0, 3));
    assert!(!results::position(text, 0, 4));
    assert!(!results::position(text, 2, 0));
    assert_eq!(results::end(text), json!({"line":1,"character":2}));
    assert_eq!(results::end("x\n🎉"), json!({"line":1,"character":2}));
    assert_eq!(results::end("x\r\n"), json!({"line":1,"character":0}));
}

#[test]
fn rejects_non_text_versions_and_unsupported_actions() {
    assert!(check_text(0, "x").is_err());
    assert!(check_text(2, "n\0ul").is_err());
    assert!(check_text(1, &"a".repeat(512 * 1024 + 1)).is_err());
    assert!(serde_json::from_str::<Kind>(r#""workspace/executeCommand""#).is_err());
}

#[test]
fn filters_locations_and_server_actions() {
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let uri = tauri::Url::from_file_path(&doc.file).unwrap().to_string();
    let range = json!({"start":{"line":1,"character":10}});
    let data = json!([
       {"uri":"file:///etc/passwd","range":range},
       {"targetUri":uri,"targetSelectionRange":range},
       {"uri":"https://example.com/file","range":range},
       {"uri":"untitled:hello","range":range}
    ]);
    assert_eq!(
        results::project(Kind::Definition, &data, &doc, 1, 0),
        json!([{"path":"main app.cpp","line":1,"character":10}])
    );
    let suggestions = json!({"items":[{"label":"item","command":{"command":"untrusted"},
      "textEdit":{"range":{"start":{"line":1,"character":4},"end":{"line":1,"character":9}},"newText":"item()"}},
      {"label":"plain","insertTextFormat":2,"insertText":"$1"}]});
    let output = results::project(Kind::Completion, &suggestions, &doc, 1, 0);
    assert_eq!(
        output[0],
        json!({"label":"item","insertText":"item()","detail":"","start":4,"end":9})
    );
    assert_eq!(output[1]["insertText"], "plain");
}

#[cfg(unix)]
#[test]
fn rejects_links_and_parent_paths() {
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let alias = doc.root.join("alias.cpp");
    std::os::unix::fs::symlink(&doc.file, &alias).unwrap();
    assert!(document_path(&doc.root, "../file").is_err());
    assert!(document_path(&doc.root, "alias.cpp").is_err());
    let data = json!({"uri":tauri::Url::from_file_path(&alias).unwrap().to_string(),"range":{"start":{"line":0,"character":2}}});
    assert_eq!(
        results::project(Kind::References, &data, &doc, 1, 0),
        json!([])
    );
}

#[tokio::test]
async fn session_rejects_cross_document_calls_and_stale_close() {
    let (commands, _) = mpsc::channel(1);
    let task = tokio::spawn(std::future::pending());
    let id = SessionId::new();
    let mut state = State(Some(Session {
        id,
        commands,
        task,
        repository: "first".into(),
    }));
    state.close(SessionId::new());
    state.repository_changed("first");
    assert!(state.0.is_some());
    state.repository_changed("second");
    assert!(state.0.is_none());
}

async fn send(commands: &mpsc::Sender<Command>, version: i32, action: Action) -> Reply {
    let (reply, wait) = oneshot::channel();
    commands
        .send(Command {
            reply,
            action,
            version,
        })
        .await
        .unwrap();
    timeout(Duration::from_secs(15), wait)
        .await
        .unwrap()
        .unwrap()
}

async fn launch(
    doc: Document,
    server: language_servers::Launch,
) -> (
    mpsc::Sender<Command>,
    mpsc::UnboundedReceiver<Value>,
    tokio::task::JoinHandle<()>,
) {
    let (tx, events) = mpsc::unbounded_channel();
    let (ready, wait) = oneshot::channel();
    let (commands, receive) = mpsc::channel(8);
    let handler: Events = Box::new(move |v| {
        tx.send(v)?;
        Ok(())
    });
    let client = tokio::spawn(client::serve(doc, server, receive, ready, handler));
    let capabilities = wait.await.unwrap().unwrap();
    assert!(capabilities["capabilities"].is_array());
    (commands, events, client)
}

async fn wait_error(events: &mut mpsc::UnboundedReceiver<Value>, version: i32) {
    timeout(Duration::from_secs(15), async {
        while let Some(event) = events.recv().await {
            assert_ne!(event["type"], "error", "{event}");
            if event["version"] == version && event["items"][0]["severity"] == 1 {
                return;
            }
        }
        panic!("No diagnostics");
    })
    .await
    .expect("Expected diagnostic for unsaved buffer");
}

#[tokio::test]
#[ignore = "requires an installed clangd"]
async fn real_clangd_navigation_completion_and_unsaved_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let original = doc.text.clone();
    let file = doc.file.clone();
    let mut program = std::process::Command::new("clangd");
    program
        .env_clear()
        .env("HOME", &doc.root)
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
        .args([
            "--background-index=false",
            "--enable-config=false",
            "--clang-tidy=false",
            "-j=1",
        ]);
    let server = language_servers::Launch {
        command: program,
        language: "cpp".into(),
        initialization_options: json!({}),
    };
    let (commands, mut events, client) = launch(doc, server).await;
    let query = |kind| send(&commands, 1, Action::Request(kind, 1, 23));
    assert!(query(Kind::Hover)
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .contains("calculate"));
    assert_eq!(query(Kind::Definition).await.unwrap()[0]["line"], 0);
    assert!(
        query(Kind::References)
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            >= 2
    );
    assert_eq!(query(Kind::Symbols).await.unwrap()[0]["name"], "calculate");
    let invalid = original.replace("calculate(9)", "calcu");
    send(&commands, 2, Action::Change(invalid)).await.unwrap();
    assert!(query(Kind::Definition).await.is_err());
    wait_error(&mut events, 2).await;
    let choices = send(&commands, 2, Action::Request(Kind::Completion, 1, 25))
        .await
        .unwrap();
    assert!(choices.to_string().contains("calculate"), "{choices}");
    assert_eq!(fs::read_to_string(file).unwrap(), original);
    drop(commands);
    timeout(Duration::from_secs(2), client)
        .await
        .unwrap()
        .unwrap();
}

fn package(
    id: &str,
    root: &Path,
    filename: &str,
    text: &str,
) -> (Document, language_servers::Launch) {
    let root = root.canonicalize().unwrap();
    let file = root.join(filename);
    fs::write(&file, text).unwrap();
    let doc = Document {
        root,
        file,
        text: text.into(),
        version: 1,
    };
    let mut server = language_servers::resolve_default(&doc.root, &doc.file, id).unwrap();
    assert!(
        server
            .command
            .get_args()
            .any(|arg| arg.to_string_lossy().contains("node_modules")),
        "Expected bundled package"
    );
    server
        .command
        .env("HOME", &doc.root)
        .env("TMPDIR", &doc.root);
    (doc, server)
}

async fn check_bundled(id: &str, filename: &str, text: &str, row: u32) {
    let temp = tempfile::tempdir().unwrap();
    let (doc, server) = package(id, temp.path(), filename, text);
    let (commands, mut events, client) = launch(doc, server).await;
    let query = |kind| send(&commands, 1, Action::Request(kind, row, 11));
    assert!(query(Kind::Hover)
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .contains("calculate"));
    assert_eq!(query(Kind::Definition).await.unwrap()[0]["line"], 0);
    let references = query(Kind::References).await.unwrap();
    assert!(references.as_array().unwrap().len() >= 2, "{references}");
    assert_eq!(query(Kind::Symbols).await.unwrap()[0]["name"], "calculate");
    let invalid = text.replace("calculate(9)", "calcu");
    send(&commands, 2, Action::Change(invalid)).await.unwrap();
    wait_error(&mut events, 2).await;
    let choices = send(&commands, 2, Action::Request(Kind::Completion, row, 14))
        .await
        .unwrap();
    assert!(choices.to_string().contains("calculate"), "{choices}");
    drop(commands);
    timeout(Duration::from_secs(2), client)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
#[ignore = "requires bundled Pyright"]
async fn real_bundled_pyright() {
    check_bundled(
        "pyright",
        "sample.py",
        "def calculate(x: int) -> int:\n    return x+1\nresult = calculate(9)\n",
        2,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires bundled TypeScript"]
async fn real_bundled_typescript() {
    check_bundled(
        "typescript",
        "sample.ts",
        "function calculate(x:number) {return x+1;}\nlet v0 = calculate(9);\n",
        1,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires prepared bundled language servers"]
async fn remaining_packages_open_and_sync_a_document() {
    for (id, filename, text) in [
        ("css", "main.css", "body { color: red; }"),
        ("html", "page.html", "<p>Hello</p>"),
        ("json", "data.json", "{}"),
        ("yaml", "data.yaml", "hello: world"),
        ("bash", "run.sh", "echo test"),
        ("graphql", "types.graphql", "type Query { hello: String }"),
        ("docker", "Dockerfile", "FROM scratch"),
        ("tailwindcss", "main.html", "<p></p>"),
        ("eslint", "sample.js", "let x = 1;"),
    ] {
        eprintln!("Checking {id}");
        let temp = tempfile::tempdir().unwrap();
        let (doc, server) = package(id, temp.path(), filename, text);
        let (commands, mut events, client) = launch(doc, server).await;
        send(&commands, 2, Action::Change(format!("{text}\n")))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(220)).await;
        while let Ok(event) = events.try_recv() {
            assert_ne!(event["type"], "error", "{id}: {event}");
        }
        drop(commands);
        timeout(Duration::from_secs(2), client)
            .await
            .unwrap()
            .unwrap();
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "run alone with CODYPENDENT_LSP_TEST_APP pointing to the installed Mac app"]
async fn installed_macos_servers_return_document_symbols() {
    let app = std::env::var_os("CODYPENDENT_LSP_TEST_APP").expect("Set CODYPENDENT_LSP_TEST_APP");
    let contents = PathBuf::from(app).canonicalize().unwrap().join("Contents");
    language_servers::set_resource_dir(contents.join("Resources"));
    for (id, language, marker, config, filename, text) in [
        (
            "marksman",
            "markdown",
            ".marksman.toml",
            "\n",
            "README.md",
            "# calculate\n",
        ),
        (
            "gopls",
            "go",
            "go.mod",
            "module example.com/demo\n\ngo 1.23.0\n",
            "demo.go",
            "package demo\n\nfunc calculate() int { return 42 }\n",
        ),
        (
            "rust-analyzer",
            "rust",
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            "src/lib.rs",
            "pub fn calculate() -> u32 { 42 }\n",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let scratch = temp.path().canonicalize().unwrap();
        let root = scratch.join("demo");
        let file = root.join(filename);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(root.join(marker), config).unwrap();
        fs::write(&file, text).unwrap();
        let mut server = language_servers::resolve_default(&root, &file, id).unwrap();
        assert_eq!(
            server.command.get_program(),
            contents.join("MacOS").join(id)
        );
        assert_eq!(server.language, language);
        server
            .command
            .env("HOME", &scratch)
            .env("TMPDIR", &scratch)
            .env("GOPROXY", "off")
            .env("CARGO_NET_OFFLINE", "true");
        let doc = Document {
            root,
            file,
            text: text.into(),
            version: 1,
        };
        let (commands, _events, client) = launch(doc, server).await;
        let symbols = send(&commands, 1, Action::Request(Kind::Symbols, 0, 0))
            .await
            .unwrap();
        eprintln!("{id} returned {symbols}");
        assert_eq!(symbols[0]["name"], "calculate", "{id}");
        assert_eq!(symbols[0]["path"], filename, "{id}");
        drop(commands);
        timeout(Duration::from_secs(2), client)
            .await
            .unwrap()
            .unwrap();
    }
}

#[test]
fn prioritises_the_utf16_prefix_before_capping_results() {
    let temp = tempfile::tempdir().unwrap();
    let mut doc = fixture(temp.path());
    doc.text = "🚀.MeTh".into();
    let mut data = vec![json!({"label":"another"}); 150];
    data.push(json!({"label":"method"}));
    let output = results::project(Kind::Completion, &Value::Array(data), &doc, 0, 7);
    assert_eq!(output.as_array().unwrap().len(), 1);
    assert_eq!(output[0]["insertText"], "method");
}

#[test]
fn nested_symbols_and_cross_file_targets_keep_paths_and_positions() {
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let other = doc.root.join("helper é.cpp");
    fs::write(&other, "int left();").unwrap();
    let range = json!({"start":{"line":0,"character":4}});
    let data = json!([
        {"name":"main","range":range,"children":[{"name":"calculate","selectionRange":range}]},
        {"name":"left","location":{"uri":tauri::Url::from_file_path(&other).unwrap().to_string(),"range":range}}
    ]);
    let symbols = results::project(Kind::Symbols, &data, &doc, 0, 0);
    assert_eq!(
        symbols[1],
        json!({"name":"calculate","path":"main app.cpp","line":0,"character":4})
    );
    assert_eq!(
        symbols[2],
        json!({"name":"left","path":"helper é.cpp","line":0,"character":4})
    );
}

#[test]
fn refactor_edits_stay_in_the_workspace_and_never_execute_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = fixture(tmp.path());
    let uri = tauri::Url::from_file_path(&doc.file).unwrap().to_string();
    let text = json!({"range":{"start":{"line":0,"character":4},"end":{"line":0,"character":13}},"newText":"sum"});
    let data = json!({"changes":{&uri:[text]}});
    let projected = edits::project(Kind::Rename, &data, &doc).unwrap();
    assert_eq!(projected[0]["files"]["main app.cpp"][0]["newText"], "sum");
    let external = json!({"changes":{&uri:[text],"file:///private/tmp/external.ts":[text]}});
    assert!(edits::project(Kind::Rename, &external, &doc).is_err());
    let stale =
        json!({"documentChanges":[{"textDocument":{"uri":uri,"version":2},"edits":[text]}]});
    assert!(edits::project(Kind::Rename, &stale, &doc).is_err());
    let commands = json!([{"title":"bad","command":{"command":"bad"},"edit":data},{"title":"valid","edit":data}]);
    let safe = edits::project(Kind::Fixes, &commands, &doc).unwrap();
    assert_eq!(safe.as_array().unwrap().len(), 1);
    assert_eq!(safe[0]["title"], "valid");
    assert_eq!(fs::read_to_string(doc.file).unwrap(), doc.text);
}

#[tokio::test]
#[ignore = "requires bundled TypeScript"]
async fn real_typescript_refactor_preview_and_quick_fixes() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("tsconfig.json"), r#"{"include":["*.ts"]}"#).unwrap();
    fs::write(
        temp.path().join("consumer.ts"),
        "import { calculate } from './lib';\ncalculate(42);\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("helper.ts"),
        "export function again() {return 2;}\n",
    )
    .unwrap();
    let text = "export function calculate(x:number) {return x+1;}\nagain();\n";
    let (doc, server) = package("typescript", temp.path(), "lib.ts", text);
    let (commands, mut events, task) = launch(doc, server).await;
    wait_error(&mut events, 1).await;
    let rename = send(&commands, 1, Action::Rename("compute".into(), 0, 18))
        .await
        .unwrap();
    assert_eq!(
        rename[0]["files"]["lib.ts"][0]["newText"], "compute",
        "{rename}"
    );
    assert!(rename[0]["files"]["consumer.ts"].is_array(), "{rename}");
    let format = send(&commands, 1, Action::Request(Kind::Format, 0, 18))
        .await
        .unwrap();
    assert!(format[0]["files"]["lib.ts"].is_array(), "{format}");
    let fix = send(&commands, 1, Action::Request(Kind::Fixes, 1, 2))
        .await
        .unwrap();
    assert!(fix.to_string().contains("import"), "{fix}");
    assert_eq!(
        fs::read_to_string(temp.path().join("lib.ts")).unwrap(),
        text
    );
    task.abort();
}

#[test]
fn refactor_preserves_selection_and_filters_unsafe_actions() {
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let uri = tauri::Url::from_file_path(&doc.file).unwrap().to_string();
    let params = edits::code_actions(Kind::Refactor, &uri, 0, 4, Some((1, 9)), &[]);
    assert_eq!(params["range"]["end"], json!({"line":1,"character":9}));
    assert_eq!(params["context"]["only"], json!(["refactor"]));
    let edit = json!({"changes":{uri:[{"range":params["range"],"newText":"x"}]}});
    let data = json!([{"kind":"refactor.extract","title":"Extract","edit":edit},
        {"kind":"refactor","title":"Unsafe","edit":edit,"command":{"command":"run"}},
        {"kind":"source.fixAll.test","title":"Fix all","edit":edit}]);
    for (kind, title) in [(Kind::Refactor, "Extract"), (Kind::FixAll, "Fix all")] {
        let result = edits::project(kind, &data, &doc).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["title"], title);
    }
}

#[test]
fn project_edits_capture_other_files_and_reject_ambiguous_or_annotated_changes() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let file = doc.root.join("other.cpp");
    let text = "int a;\r\n";
    fs::write(&file, text).unwrap();
    let uri = tauri::Url::from_file_path(&file).unwrap().to_string();
    let change = json!({"range":{"start":{"line":0,"character":4},"end":{"line":0,"character":5}},"newText":"b"});
    let edits = json!({"changes":{&uri:[change]}});
    let projected = edits::project(Kind::Rename, &edits, &doc).unwrap();
    assert_eq!(
        projected[0]["snapshots"]["other.cpp"],
        hex::encode(Sha256::digest(text.as_bytes()))
    );
    for key in ["documentChanges", "changeAnnotations"] {
        let mut mixed = edits.clone();
        mixed[key] = json!([]);
        assert!(edits::project(Kind::Rename, &mixed, &doc).is_err());
    }
    let mut invalid = edits.clone();
    invalid["changes"][&uri][0]["annotationId"] = json!("confirm");
    assert!(edits::project(Kind::Rename, &invalid, &doc).is_err());
    fs::write(&file, "int c;\r\n").unwrap();
    let changed = edits::project(Kind::Rename, &edits, &doc).unwrap();
    assert_ne!(projected[0]["snapshots"], changed[0]["snapshots"]);
}

#[test]
fn project_import_actions_require_matching_plain_text_edits() {
    let temp = tempfile::tempdir().unwrap();
    let doc = fixture(temp.path());
    let uri = tauri::Url::from_file_path(&doc.file).unwrap().to_string();
    let edit = json!({"changes":{&uri:[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"newText":"#include <cmath>\n"}]}});
    for (kind, filter) in [
        (Kind::AddImports, "source.addMissingImports"),
        (Kind::OrganizeImports, "source.organizeImports"),
        (Kind::RemoveImports, "source.removeUnusedImports"),
    ] {
        let params = edits::code_actions(kind, &uri, 0, 0, None, &[]);
        assert_eq!(params["context"]["only"], json!([filter]));
        let choices = json!([
            {"title":"preview","kind":format!("{filter}.test"),"edit":edit},
            {"title":"wrong-kind","kind":"refactor.extract","edit":edit},
            {"title":"unsafe","kind":filter,"command":{"command":"run"},"edit":edit}
        ]);
        let projected = edits::project(kind, &choices, &doc).unwrap();
        assert_eq!(projected.as_array().unwrap().len(), 1);
        assert_eq!(projected[0]["title"], "preview");
    }
}
