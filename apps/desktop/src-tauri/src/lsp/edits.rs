use super::{results, Document, Kind};
use crate::workspace_files::{regular_file, PREVIEW_BYTES};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read};

fn group(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::FixAll => Some("source.fixAll"),
        Kind::OrganizeImports => Some("source.organizeImports"),
        Kind::AddImports => Some("source.addMissingImports"),
        Kind::RemoveImports => Some("source.removeUnusedImports"),
        Kind::Refactor => Some("refactor"),
        _ => None,
    }
}

pub(super) fn is_edit(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Rename | Kind::Format | Kind::RangeFormat | Kind::Fixes
    ) || group(kind).is_some()
}

type Files = BTreeMap<String, Vec<Value>>;

fn relative(doc: &Document, uri: &Value) -> Result<String> {
    let file = results::path(uri).context("Expected a local file")?;
    let path = file
        .strip_prefix(&doc.root)?
        .to_str()
        .context("Invalid path")?;
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    };
    super::document_path(&doc.root, &path)?;
    Ok(path)
}

fn add(files: &mut Files, path: String, edits: &Value) -> Result<()> {
    ensure!(
        files.len() < 64 && !files.contains_key(&path),
        "Repeated or excessive file edits"
    );
    let list = edits.as_array().context("Expected text edits")?;
    ensure!(list.len() <= 4096, "Too many edits for one file");
    let mut validated = vec![];
    for edit in list {
        let new_text = edit["newText"].as_str().context("Missing text")?;
        ensure!(
            !new_text.contains('\0') && edit["annotationId"].is_null(),
            "Unsupported edit"
        );
        let range = &edit["range"];
        let mut clean = json!({"newText":new_text});
        for side in ["start", "end"] {
            let line = range[side]["line"].as_u64().context("Missing line")?;
            let character = range[side]["character"]
                .as_u64()
                .context("Missing column")?;
            ensure!(line <= 524288 && character <= 524288, "Invalid range");
            clean[side] = json!({"line":line,"character":character});
        }
        validated.push(clean);
    }
    if !validated.is_empty() {
        files.insert(path, validated);
    }
    Ok(())
}

fn workspace(doc: &Document, edit: &Value) -> Result<Files> {
    let mut files = Files::new();
    ensure!(
        edit["documentChanges"].is_null() || edit["changes"].is_null(),
        "Ambiguous workspace edit"
    );
    ensure!(
        edit["changeAnnotations"].is_null(),
        "Annotated edits require separate approval"
    );
    if let Some(changes) = edit["documentChanges"].as_array() {
        for change in changes {
            let field = &change["textDocument"];
            let uri = &field["uri"];
            let version = &field["version"];
            ensure!(
                change["kind"].is_null(),
                "File operations are not supported"
            );
            ensure!(
                version.is_null() || (results::same_file(uri, &doc.file) && version == doc.version),
                "File version mismatch"
            );
            add(&mut files, relative(doc, uri)?, &change["edits"])?;
        }
    } else if let Some(changes) = edit["changes"].as_object() {
        for (uri, edits) in changes {
            add(&mut files, relative(doc, &json!(uri))?, edits)?;
        }
    } else if !edit.is_null() {
        bail!("No reviewable text edits")
    }
    Ok(files)
}

fn choices(kind: Kind, doc: &Document, data: &Value) -> Vec<Value> {
    data.as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(|item| {
            let action = item["kind"].as_str().unwrap_or_default();
            let belongs = |group: &str| {
                action == group
                    || action
                        .strip_prefix(group)
                        .is_some_and(|tail| tail.starts_with('.'))
            };
            if matches!(kind, Kind::Fixes)
                && !action.is_empty()
                && ![
                    "quickfix",
                    "source.addMissingImports",
                    "source.organizeImports",
                ]
                .iter()
                .any(|name| belongs(name))
            {
                return None;
            }
            if group(kind).is_some_and(|name| !belongs(name)) {
                return None;
            }
            if !item["disabled"].is_null() || !item["command"].is_null() {
                return None;
            }
            let files = workspace(doc, &item["edit"]).ok()?;
            let title: String = item["title"]
                .as_str()?
                .chars()
                .filter(|c| !c.is_control())
                .take(220)
                .collect();
            (!files.is_empty() && !title.is_empty()).then(|| json!({"title":title,"files":files}))
        })
        .collect()
}

// Bind unopened files to their exact contents when the server responds. A
// user may keep an action menu open while another process rewrites the file.
fn snapshot(doc: &Document, path: &str) -> Result<String> {
    let file = regular_file(&doc.root, path)?;
    let mut bytes = Vec::new();
    file.take(PREVIEW_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= PREVIEW_BYTES as usize && !bytes.contains(&0),
        "Unsupported file in edit: {path}"
    );
    std::str::from_utf8(&bytes).context("Language edits require UTF-8 files")?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

pub(super) fn project(kind: Kind, data: &Value, doc: &Document) -> Result<Value> {
    let mut actions = project_edits(kind, data, doc)?;
    let mut cache = BTreeMap::<String, String>::new();
    for action in actions.as_array_mut().context("Expected edit choices")? {
        let mut snapshots = BTreeMap::new();
        for path in action["files"]
            .as_object()
            .context("Expected files")?
            .keys()
        {
            if doc.root.join(path) == doc.file {
                continue;
            }
            if !cache.contains_key(path) {
                ensure!(cache.len() < 64, "Too many project files in these actions");
                cache.insert(path.clone(), snapshot(doc, path)?);
            }
            snapshots.insert(path.clone(), cache[path].clone());
        }
        if !snapshots.is_empty() {
            action["snapshots"] = json!(snapshots);
        }
    }
    Ok(actions)
}

fn project_edits(kind: Kind, data: &Value, doc: &Document) -> Result<Value> {
    if matches!(kind, Kind::Fixes) || group(kind).is_some() {
        return Ok(Value::Array(choices(kind, doc, data)));
    }
    let (title, files) = match kind {
        Kind::Rename => ("Rename symbol", workspace(doc, data)?),
        Kind::Format | Kind::RangeFormat if !data.is_null() => {
            let path = relative(doc, &json!(tauri::Url::from_file_path(&doc.file).ok()))?;
            let mut files = Files::new();
            add(&mut files, path, data)?;
            (
                if matches!(kind, Kind::RangeFormat) {
                    "Format selection"
                } else {
                    "Format document"
                },
                files,
            )
        }
        _ => return Ok(json!([])),
    };
    Ok(if files.is_empty() {
        json!([])
    } else {
        json!([{"title":title,"files":files}])
    })
}

pub(super) fn code_actions(
    kind: Kind,
    uri: &str,
    line: u32,
    character: u32,
    end: Option<(u32, u32)>,
    diagnostics: &[Value],
) -> Value {
    if let Some(only) = group(kind) {
        let (row, col) = end.unwrap_or((line, character));
        let all = !matches!(kind, Kind::Refactor);
        let relevant: Vec<_> = diagnostics
            .iter()
            .filter(|d| {
                all || d["range"]["start"]["line"]
                    .as_u64()
                    .is_some_and(|n| (line as u64..=row as u64).contains(&n))
            })
            .take(128)
            .collect();
        return json!({"textDocument":{"uri":uri},
            "range":{"start":{"line":line,"character":character},"end":{"line":row,"character":col}},
            "context":{"diagnostics":relevant,"only":[only],"triggerKind":1}});
    }
    let nearby: Vec<_> = diagnostics
        .iter()
        .filter(|d| d["range"]["start"]["line"] == line)
        .take(16)
        .collect();
    let point = json!({"line":line,"character":character});
    let range = nearby
        .iter()
        .find(|d| {
            let range = &d["range"];
            range["start"]["character"]
                .as_u64()
                .is_some_and(|c| c <= character as u64)
                && range["end"]["character"]
                    .as_u64()
                    .is_some_and(|c| c >= character as u64)
        })
        .map_or_else(
            || json!({"start":point,"end":point}),
            |d| d["range"].clone(),
        );
    json!({"textDocument":{"uri":uri},"range":range,
       "context":{"diagnostics":nearby,"only":["quickfix","source.addMissingImports","source.organizeImports"],"triggerKind":1}})
}
