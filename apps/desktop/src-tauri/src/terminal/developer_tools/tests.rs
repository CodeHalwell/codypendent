use super::catalog::Runner;
use super::*;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tauri::ipc::InvokeResponseBody;

async fn execute(root: &Path, request: Request, actions: Vec<Action>) -> Vec<Value> {
    let mode = task::Mode::from(&request);
    let runner = match &request {
        Request::Test { runner, .. } => Some(*runner),
        _ => None,
    };
    let cmd = launch::prepare(root, request).unwrap();
    let (tx, rx) = mpsc::channel(12);
    let changes = Arc::new(Mutex::new(Vec::new()));
    let data = changes.clone();
    let controls = Mutex::new(actions.into_iter());
    let events = Channel::new(move |payload| {
        let InvokeResponseBody::Json(text) = payload else {
            panic!()
        };
        let event: Value = serde_json::from_str(&text).unwrap();
        if event["kind"] == "paused" {
            let action = controls.lock().unwrap().next().unwrap_or(Action::Continue);
            tx.try_send(action).unwrap();
        }
        data.lock().unwrap().push(event);
        Ok(())
    });
    let result = task::run(cmd, runner, mode, rx, events);
    tokio::time::timeout(std::time::Duration::from_secs(10), result)
        .await
        .unwrap()
        .unwrap();
    Arc::try_unwrap(changes).unwrap().into_inner().unwrap()
}

#[tokio::test]
#[ignore = "requires local node and python3"]
async fn breakpoints_stepping_stack_and_locals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (file, source, actions) in [
        (
            "example.py",
            "def work(i):\n    x=i+1\n    print(x)\nwork(3)\n",
            vec![Action::Continue, Action::Next],
        ),
        (
            "example.mjs",
            "function work(i) {\nconst x=i+1;\nconsole.log(x);\n}\nwork(3)\n",
            vec![Action::Next],
        ),
    ] {
        std::fs::write(root.join(file), source).unwrap();
        let request = Request::Debug {
            args: vec![],
            skip_entry: false,
            modules: vec![],
            conditions: HashMap::new(),
            watches: vec![],
            path: file.into(),
            lines: vec![2],
        };
        let result = execute(&root, request, actions).await;
        assert_eq!(result.last().unwrap()["ok"], true, "{result:?}");
        let frame = result
            .iter()
            .find(|e| e["frames"][0]["line"] == 3)
            .unwrap_or_else(|| panic!("{result:?}"));
        assert!(frame["frames"].as_array().unwrap().len() > 1);
        assert!(frame["frames"][0]["variables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "x" && v["value"] == "4"));
    }
}

#[tokio::test]
#[ignore = "requires local node and python3"]
async fn discovers_runs_single_tests_and_measures_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (path,src,name,runner) in [
        ("test_foo.py","import unittest\nclass Math(unittest.TestCase):\n    def test_sum(self): self.assertEqual(3+4,7)\n    def test_other(self): self.fail()\n","Math.test_sum",Runner::Unittest),
        ("example.test.js","const {test}=require('node:test');\ntest('a+b',()=>{});\ntest('other',()=>{throw Error('wrong test')});","a+b",Runner::Node),
    ] {
        std::fs::write(root.join(path),src).unwrap();
        let catalog=catalog::discover(&root).unwrap();
        assert!(catalog.files.iter().any(|file|file.cases.iter().any(|c|c.name==name)));
        let request=Request::Test{path:path.into(),name:name.into(),runner,coverage:true};
        let result=execute(&root,request,vec![]).await;
        assert_eq!(result.last().unwrap()["ok"],true,"{result:?}");
        assert!(result.iter().any(|line|line["text"].as_str().is_some_and(|t|t.contains("coverage"))));
    }
}

#[test]
fn rejects_invalid_requests_before_any_project_code_runs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("test.py"), "raise Exception('do not run')\n").unwrap();
    let request = Request::Test {
        path: "test.py".into(),
        name: "test_not_found".into(),
        runner: Runner::Unittest,
        coverage: false,
    };
    assert!(launch::prepare(&root, request).is_err());
    for (path, line) in [
        ("test.py", 0),
        ("test.py", 2),
        ("../test.py", 1),
        ("/outside.py", 1),
    ] {
        let request = Request::Debug {
            args: vec![],
            skip_entry: false,
            modules: vec![],
            conditions: HashMap::new(),
            watches: vec![],
            path: path.into(),
            lines: vec![line],
        };
        assert!(launch::prepare(&root, request).is_err());
    }
}

#[tokio::test]
#[ignore = "requires a local Cargo and Node installation"]
async fn runs_exactly_one_rust_test() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='example'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "#[cfg(test)] mod math {\n #[test] fn works() {}\n #[test] fn works_too() {panic!()}\n}\n",
    )
    .unwrap();
    let catalog = catalog::discover(&root).unwrap();
    assert_eq!(catalog.files[0].cases.len(), 2);
    let request = Request::Test {
        path: "src/lib.rs".into(),
        name: "works".into(),
        runner: Runner::Cargo,
        coverage: false,
    };
    let result = execute(&root, request, vec![]).await;
    assert_eq!(result.last().unwrap()["ok"], true, "{result:?}");
}

#[tokio::test]
#[ignore = "requires local node and python3"]
async fn conditions_skip_false_and_watches_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (file, source) in [
        ("loop.py", "for i in range(4):\n    print(i)\n"),
        ("loop.cjs", "for(let i=0;i<4;i++){\nconsole.log(i);\n}\n"),
    ] {
        std::fs::write(root.join(file), source).unwrap();
        let request = Request::Debug {
            args: vec![],
            skip_entry: false,
            modules: vec![],
            conditions: HashMap::from([("2".into(), "i >= 2".into())]),
            watches: vec!["i + 1".into(), "i()".into()],
            path: file.into(),
            lines: vec![2],
        };
        let result = execute(&root, request, vec![]).await;
        let pauses: Vec<_> = result
            .iter()
            .filter(|e| e["frames"][0]["line"] == 2)
            .map(|event| &event["frames"][0]["watches"])
            .collect();
        assert_eq!(pauses.len(), 2);
        assert_eq!(pauses[0][0]["value"], "3");
        assert_eq!(pauses[1][0]["value"], "4");
        assert_eq!(pauses[1][1]["value"], "[unavailable]");
    }
}

#[tokio::test]
#[ignore = "requires local node"]
async fn task_args_are_literal_and_debug_markers_remain_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("nested")).unwrap();
    let request=Request::Task {
        path:"nested".into(), program:"node".into(),
        args:vec!["-e".into(),"console.log('@@CODY@@'+process.argv[1]+' '+require('node:path').basename(process.cwd()))".into(),"$HOME ; echo".into()]
    };
    let result = execute(&root, request, vec![]).await;
    assert_eq!(result[0]["text"], "@@CODY@@$HOME ; echo nested\n");
    assert_eq!(result.last().unwrap()["ok"], true);
}

#[tokio::test]
#[ignore = "requires local node"]
async fn ordinary_tasks_receive_eof_without_a_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let request = Request::Task {
        path: String::new(),
        program: "node".into(),
        args: vec![
            "-e".into(),
            "process.stdin.on('end',()=>console.log('eof')).resume()".into(),
        ],
    };
    let output = execute(&root, request, vec![]).await;
    assert_eq!(output[0]["text"], "eof\n");
    assert_eq!(output.last().unwrap()["ok"], true);
}

#[test]
fn validates_profiler_and_debugger_arguments_before_launch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("main.py"), "raise Exception('do not run')").unwrap();
    for object in [
        serde_json::json!({"kind":"profile","path":"../main.py"}),
        serde_json::json!({"kind":"profile","path":"main.py","args":["bad\nargument"]}),
        serde_json::json!({"kind":"profile","path":"main.py","args":vec!["x";65]}),
        serde_json::json!({"kind":"debug","path":"main.py","lines":[],"args":["\0"]}),
    ] {
        let request = serde_json::from_value::<Request>(object).unwrap();
        assert!(launch::prepare(&root, request).is_err());
    }
}

#[tokio::test]
#[ignore = "requires local node and python3"]
async fn measures_project_functions_and_passes_literal_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (file, source) in [
        ("example.py", "import sys\ndef work():\n    print(sys.argv[1])\nwork()\n"),
        ("example.mjs", "function work() { let n=0; for(let i=0; i<25000000; ++i) n+=Math.sqrt(i); console.log(process.argv[2],n); }\nwork();\n"),
    ] {
        std::fs::write(root.join(file), source).unwrap();
        let request = Request::Profile { path:file.into(), args: vec!["$HOME ; echo".into()] };
        let events = execute(&root, request, vec![]).await;
        assert_eq!(events.last().unwrap()["ok"],true,"{events:?}");
        assert!(events.iter().any(|event|event["text"].as_str().is_some_and(|s|s.contains("$HOME ; echo"))));
        let rows = events.iter().find_map(|event|event["profile"]["rows"].as_array()).unwrap();
        assert!(rows.iter().any(|row|row["name"]=="work" && row["path"]==file && row["total"].as_f64().unwrap()>0.0),"{rows:?}");
    }
}

#[test]
fn module_breakpoints_require_project_files_and_valid_locations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for file in ["main.py", "worker.py", "wrong.js"] {
        std::fs::write(root.join(file), "raise RuntimeError('never invoked')").unwrap();
    }
    for module in [
        serde_json::json!({"path":"../external.py","lines":[1]}),
        serde_json::json!({"path":"main.py","lines":[1]}),
        serde_json::json!({"path":"wrong.js","lines":[1]}),
        serde_json::json!({"path":"worker.py","lines":[2]}),
        serde_json::json!({"path":"worker.py","lines":[1,1]}),
        serde_json::json!({"path":"worker.py","lines":[1],"conditions":{"2":"x"}}),
    ] {
        let request = serde_json::from_value::<Request>(
            serde_json::json!({"kind":"debug","path":"main.py","lines":[],"modules":[module]}),
        )
        .unwrap();
        assert!(launch::prepare(&root, request).is_err());
    }
}

#[tokio::test]
#[ignore = "requires local node and python3"]
async fn conditional_breakpoints_pause_inside_imported_modules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (ext,main,lib) in [
        ("py","from worker import convert\nfor i in range(4):\n    print(convert(i))\n","def convert(i):\n    return i+1\n"),
        ("cjs","const convert = require('./worker.cjs');\nfor(let i=0; i<4; i++)console.log(convert(i));\n","module.exports=function convert(i){\nreturn i+1;\n};\n")
    ] {
        let entry=format!("main.{ext}");
        let helper=format!("worker.{ext}");
        std::fs::write(root.join(&entry),main).unwrap();
        std::fs::write(root.join(&helper),lib).unwrap();
        let request=serde_json::from_value::<Request>(serde_json::json!({
            "kind":"debug","path":entry,"lines":[],"skipEntry":true,"watches":["i + 1"],
            "modules":[{"path":helper,"lines":[2],"conditions":{"2":"i == 2"}}]
        })).unwrap();
        let events=execute(&root,request,vec![]).await;
        let pauses:Vec<_>=events.iter().filter(|event|event["kind"]=="paused").collect();
        assert_eq!(pauses.len(),1,"{events:?}");
        let frames=&pauses[0]["frames"];
        assert_eq!(frames[0]["path"],helper);
        assert_eq!(frames[0]["line"],2);
        assert_eq!(frames[0]["watches"][0]["value"],"3");
        assert_eq!(frames[1]["path"],entry);
    }
}
