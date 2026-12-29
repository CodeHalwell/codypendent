use super::{Document, Kind};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::Url;

const LIMIT: usize = 100;

fn string(value: &Value, max: usize) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(max)
        .collect()
}

pub(super) fn server_error(error: &Value) -> String {
    let message = string(&error["message"], 512);
    if message.is_empty() {
        "Language server rejected the request.".into()
    } else {
        message
    }
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten().take(LIMIT)
}

pub(super) fn diagnostics(data: &Value) -> Vec<Value> {
    items(data)
        .filter_map(|d| {
            let pos = &d["range"]["start"];
            Some(json!({
                "line":as_u32(&pos["line"])?,
                "character":as_u32(&pos["character"])?,
                "message":string(&d["message"],2048),
                "severity":d["severity"].as_u64().unwrap_or(1).clamp(1,4)
            }))
        })
        .collect()
}

pub(super) fn configuration(options: &Value, params: &Value) -> Value {
    Value::Array(
        items(&params["items"])
            .map(|item| match item["section"].as_str() {
                None | Some("") => options.clone(),
                Some(section) => options.get(section).cloned().unwrap_or_default(),
            })
            .collect(),
    )
}

pub(super) fn position(text: &str, line: u32, character: u32) -> bool {
    let Some(row) = text.split('\n').nth(line as usize) else {
        return false;
    };
    let mut column = 0;
    for c in row.trim_end_matches('\r').chars() {
        if column >= character {
            break;
        }
        column += c.len_utf16() as u32;
    }
    character == column
}

pub(super) fn end(text: &str) -> Value {
    let line = text.bytes().filter(|&b| b == b'\n').count();
    let last = text.rsplit_once('\n').map_or(text, |(_, tail)| tail);
    json!({"line":line,"character":last.encode_utf16().count()})
}

pub(super) fn path(value: &Value) -> Option<PathBuf> {
    let url = Url::parse(value.as_str()?).ok()?;
    if url.scheme() != "file"
        || url.host().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.to_file_path().ok()
}

pub(super) fn same_file(uri: &Value, file: &Path) -> bool {
    path(uri).as_deref() == Some(file)
}

fn as_u32(value: &Value) -> Option<u32> {
    value.as_u64()?.try_into().ok()
}

fn location(data: &Value, doc: &Document, symbol: bool) -> Option<Value> {
    let (file, pos) = if symbol && data["location"].is_null() {
        (
            &doc.file,
            data.pointer("/selectionRange/start")
                .or_else(|| data.pointer("/range/start"))?,
        )
    } else {
        let target = if symbol { &data["location"] } else { data };
        let file = path(target.get("uri").or_else(|| target.get("targetUri"))?)?;
        let pos = target
            .pointer("/range/start")
            .or_else(|| target.pointer("/targetSelectionRange/start"))?;
        return relative_location(&file, pos, doc, data, symbol);
    };
    relative_location(file, pos, doc, data, symbol)
}

fn relative_location(
    file: &Path,
    pos: &Value,
    doc: &Document,
    data: &Value,
    symbol: bool,
) -> Option<Value> {
    let relative = file.strip_prefix(&doc.root).ok()?.to_str()?;
    let relative = if cfg!(windows) {
        relative.replace('\\', "/")
    } else {
        relative.to_owned()
    };
    if file != doc.file {
        crate::workspace_files::regular_file(&doc.root, &relative).ok()?;
    }
    let mut result = json!({"path":relative,"line":as_u32(&pos["line"])?,"character":as_u32(&pos["character"])?});
    if symbol {
        result["name"] = Value::String(string(&data["name"], 200));
    }
    Some(result)
}

fn locations(data: &Value, doc: &Document, symbols: bool) -> Value {
    let mut pending = vec![data];
    let mut output = Vec::new();
    let mut budget = 500;
    while let Some(v) = pending.pop() {
        if budget == 0 || output.len() >= LIMIT {
            break;
        }
        budget -= 1;
        if let Some(nodes) = v.as_array() {
            pending.extend(nodes.iter().take(LIMIT).rev());
            continue;
        }
        if let Some(hit) = location(v, doc, symbols) {
            output.push(hit)
        }
        if symbols && v["children"].is_array() {
            pending.push(&v["children"]);
        }
    }
    Value::Array(output)
}

fn hover(data: &Value) -> String {
    let part = |value: &Value| string(value.get("value").unwrap_or(value), 8192);
    let content = &data["contents"];
    if !content.is_array() {
        return part(content);
    }
    items(content)
        .take(8)
        .map(part)
        .collect::<Vec<_>>()
        .join("\n\n")
        .chars()
        .take(8192)
        .collect()
}

fn edit_range(edit: &Value, line: u32) -> Option<(u32, u32)> {
    let range = edit.get("range").or_else(|| edit.get("replace"))?;
    let start = &range["start"];
    let end = &range["end"];
    if start["line"] != line || end["line"] != line {
        return None;
    }
    let (begin, finish) = (as_u32(&start["character"])?, as_u32(&end["character"])?);
    (begin <= finish).then_some((begin, finish))
}

fn completion(data: &Value, line: u32) -> Option<Value> {
    let label = string(&data["label"], 300);
    if label.is_empty() {
        return None;
    }
    let edit = &data["textEdit"];
    let mut text = string(edit.get("newText").unwrap_or(&data["insertText"]), 2048);
    if data["insertTextFormat"] == 2 || text.is_empty() {
        text = label.clone();
    }
    let mut item = json!({"label":label,"insertText":text,"detail":string(&data["detail"],300)});
    if let Some((a, b)) = edit_range(edit, line) {
        item["start"] = json!(a);
        item["end"] = json!(b);
    }
    Some(item)
}

fn prefix(text: &str, line: u32, character: u32) -> String {
    let row = text.split('\n').nth(line as usize).unwrap_or_default();
    let before: Vec<_> = row.encode_utf16().take(character as usize).collect();
    let before = String::from_utf16_lossy(&before);
    before
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

fn completions(data: &Value, doc: &Document, line: u32, character: u32) -> Value {
    let candidates = data
        .get("items")
        .unwrap_or(data)
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let word = prefix(&doc.text, line, character);
    let matches = |item: &&Value| {
        let label = item
            .get("filterText")
            .unwrap_or(&item["label"])
            .as_str()
            .unwrap_or_default();
        word.is_empty() || label.trim_start().to_lowercase().starts_with(&word)
    };
    let mut output: Vec<_> = candidates
        .iter()
        .filter(matches)
        .filter_map(|v| completion(v, line))
        .take(LIMIT)
        .collect();
    if output.is_empty() && !word.is_empty() {
        output.extend(
            candidates
                .iter()
                .filter_map(|v| completion(v, line))
                .take(LIMIT),
        );
    }
    Value::Array(output)
}

pub(super) fn project(
    kind: Kind,
    data: &Value,
    doc: &Document,
    line: u32,
    character: u32,
) -> Value {
    match kind {
        Kind::Rename
        | Kind::Format
        | Kind::Fixes
        | Kind::Refactor
        | Kind::FixAll
        | Kind::RangeFormat
        | Kind::OrganizeImports
        | Kind::AddImports
        | Kind::RemoveImports => {
            unreachable!("Edits require validation")
        }
        Kind::PrepareRename => {
            let range = data.get("range").unwrap_or(data);
            let point = |v: &Value| -> Option<(u32, u32)> {
                let l = u32::try_from(v["line"].as_u64()?).ok()?;
                let c = u32::try_from(v["character"].as_u64()?).ok()?;
                position(&doc.text, l, c).then_some((l, c))
            };
            Value::Bool(
                data["defaultBehavior"] == true
                    || point(&range["start"])
                        .zip(point(&range["end"]))
                        .is_some_and(|(a, b)| {
                            a <= (line, character) && a < b && (line, character) <= b
                        }),
            )
        }
        Kind::Hover => Value::String(hover(data)),
        Kind::Definition | Kind::References => locations(data, doc, false),
        Kind::Symbols => locations(data, doc, true),
        Kind::Completion => completions(data, doc, line, character),
    }
}
