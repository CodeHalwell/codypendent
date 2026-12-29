//! Transient ACP command evidence, separate from display labels and the ledger.

use super::{acp_tool_identity, SessionUpdate, ToolCallStatus, ToolKind, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_COMMAND: usize = 32 * 1024;
const MAX_OUTPUT: usize = 64 * 1024;
// Only split Codex updates need to retain transcripts between notifications.
// Bound the total ID, command and output bytes retained by a single prompt.
const MAX_PENDING_BYTES: usize = 1024 * 1024;

pub(super) struct Metadata {
    pub tool: String,
    pub command: Option<String>,
    pub output: Option<String>,
}

pub(super) fn metadata(
    update: &SessionUpdate,
    claude: bool,
    codex: Option<&mut CodexCommands>,
) -> Option<Metadata> {
    let (id, input, output, status, meta) = match update {
        SessionUpdate::ToolCall(call) => (
            &call.tool_call_id,
            call.raw_input.as_ref(),
            call.raw_output.as_ref(),
            Some(call.status),
            call.meta.as_ref(),
        ),
        SessionUpdate::ToolCallUpdate(update) => (
            &update.tool_call_id,
            update.fields.raw_input.as_ref(),
            update.fields.raw_output.as_ref(),
            update.fields.status,
            update.meta.as_ref(),
        ),
        _ => return None,
    };
    let id = id.0.as_ref();
    let mut command = input.and_then(command);
    let complete = meta.is_none_or(|meta| {
        complete_flags(meta)
            && meta.get("terminal_exit").is_none_or(|exit| {
                clean_exit(exit)
                    && exit
                        .get("terminal_id")
                        .is_none_or(|terminal| terminal == id)
            })
    });
    let output = if !complete {
        if let Some(codex) = codex {
            codex.active.remove(id);
        }
        None
    } else if let Some(codex) = codex {
        codex
            .result(id, update, command.as_deref(), output, status)
            .map(|(bound, text)| {
                // Reassert the exact argv before dispatching the result. An
                // intervening display label cannot stand in for raw input.
                command = Some(bound);
                text
            })
    } else if claude
        && matches!(
            status,
            Some(ToolCallStatus::Completed | ToolCallStatus::Failed)
        )
    {
        output.and_then(claude_output)
    } else {
        None
    };
    (command.is_some() || output.is_some()).then(|| Metadata {
        tool: acp_tool_identity(id),
        command,
        output,
    })
}

/// Only the prompt's registered Codex adapter gets this state. Its process
/// output can precede the final status in a separate update. Never bind it
/// to a display title or a replayed, already-complete call.
pub(super) struct CodexCommands {
    root: PathBuf,
    active: BTreeMap<String, (String, Option<String>)>,
}

impl CodexCommands {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            active: BTreeMap::new(),
        }
    }

    fn result(
        &mut self,
        id: &str,
        update: &SessionUpdate,
        command: Option<&str>,
        raw: Option<&Value>,
        status: Option<ToolCallStatus>,
    ) -> Option<(String, String)> {
        if !id.starts_with("exec-") || id.len() > 512 {
            return None;
        }
        let (input, bound, mut output) = match update {
            SessionUpdate::ToolCall(call) => {
                if self.active.remove(id).is_some()
                    || self.active.len() >= 256
                    || call.kind != ToolKind::Execute
                    || !matches!(
                        call.status,
                        ToolCallStatus::Pending | ToolCallStatus::InProgress
                    )
                    || raw.is_some()
                {
                    return None;
                }
                let command = command?;
                if command.is_empty() || command.contains(['\n', '\r', '\0']) {
                    return None;
                }
                (call.raw_input.as_ref(), command.to_owned(), None)
            }
            SessionUpdate::ToolCallUpdate(update) => {
                let (bound, output) = self.active.remove(id)?;
                if update
                    .fields
                    .kind
                    .is_some_and(|kind| kind != ToolKind::Execute)
                {
                    return None;
                }
                (update.fields.raw_input.as_ref(), bound, output)
            }
            _ => return None,
        };
        if input.is_some_and(|input| {
            command != Some(bound.as_str()) || !same_worktree(input, &self.root)
        }) {
            return None;
        }
        if let Some(raw) = raw {
            let text = raw.get("formatted_output").and_then(Value::as_str);
            // Do not trim a long transcript to its passing tail. An earlier
            // failure would disappear. Ambiguous or partial results stay unknown.
            let text = text.filter(|text| {
                clean_exit(raw)
                    && complete_text(text)
                    && output.as_deref().is_none_or(|prior| prior == *text)
            })?;
            output.get_or_insert_with(|| text.to_owned());
        }
        match status {
            Some(ToolCallStatus::Completed) => Some((bound, output?)),
            Some(ToolCallStatus::Failed) => None,
            _ => {
                let retained = self
                    .active
                    .iter()
                    .map(|(id, (command, text))| {
                        id.len() + command.len() + text.as_ref().map_or(0, String::len)
                    })
                    .sum::<usize>();
                if retained + id.len() + bound.len() + output.as_ref().map_or(0, String::len)
                    <= MAX_PENDING_BYTES
                {
                    self.active.insert(id.to_owned(), (bound, output));
                }
                None
            }
        }
    }
}

// Compare only the declared root and the standard macOS aliases, without
// resolving arbitrary paths supplied by an external process.
fn comparable_root(path: &Path) -> &Path {
    #[cfg(target_os = "macos")]
    if path.starts_with("/private/tmp") || path.starts_with("/private/var") {
        return path.strip_prefix("/private").unwrap_or(path);
    } else if path.starts_with("/tmp") || path.starts_with("/var") {
        return path.strip_prefix("/").unwrap_or(path);
    }
    path
}

fn same_worktree(input: &Value, root: &Path) -> bool {
    ["cwd", "workdir", "working_directory"].iter().all(|key| {
        input.get(*key).is_none_or(|path| {
            path.as_str().is_some_and(|path| {
                path == "."
                    || (Path::new(path).is_absolute()
                        && comparable_root(Path::new(path)) == comparable_root(root))
            })
        })
    })
}

fn clean_exit(value: &Value) -> bool {
    value.get("exit_code").and_then(Value::as_i64) == Some(0)
        && value.get("signal").is_none_or(Value::is_null)
        && value.get("error").is_none_or(Value::is_null)
        && value.as_object().is_some_and(complete_flags)
}

fn complete_flags(fields: &serde_json::Map<String, Value>) -> bool {
    [
        "timed_out",
        "truncated",
        "partial",
        "failed",
        "output_truncated",
        "outputTruncated",
    ]
    .iter()
    .all(|key| fields.get(*key).is_none_or(|flag| flag == false))
}

fn command(input: &Value) -> Option<String> {
    let mut fields = ["command", "cmd", "CommandLine"]
        .into_iter()
        .filter_map(|key| input.get(key));
    let value = fields.next()?;
    // Do not mistake a truncated command or an ambiguous refinement of a
    // previous command for the original invocation.
    if fields.next().is_some() {
        return Some(String::new());
    }
    match value {
        Value::String(text) => Some(bounded_command(text)),
        Value::Array(argv) => Some(argv_command(argv).unwrap_or_default()),
        _ => None,
    }
}

fn bounded_command(text: &str) -> String {
    if text.len() <= MAX_COMMAND {
        text.to_owned()
    } else {
        String::new()
    }
}

fn argv_command(argv: &[Value]) -> Option<String> {
    if let [shell, flag, script] = argv {
        if matches!(
            shell.as_str()?,
            "sh" | "bash"
                | "zsh"
                | "/bin/sh"
                | "/bin/bash"
                | "/bin/zsh"
                | "/usr/bin/bash"
                | "/usr/bin/zsh"
        ) && matches!(flag.as_str()?, "-c" | "-lc")
        {
            return Some(bounded_command(script.as_str()?));
        }
    }
    // Only flatten words that are unambiguous without quoting.
    let mut command = String::new();
    for arg in argv {
        let word = arg.as_str()?;
        if !command.is_empty() {
            command.push(' ');
        }
        if word.is_empty()
            || command.len() + word.len() > MAX_COMMAND
            || !word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        {
            return None;
        }
        command.push_str(word);
    }
    Some(command)
}

fn complete_text(text: &str) -> bool {
    text.len() <= MAX_OUTPUT
        && !text.trim().is_empty()
        && !text.contains("<persisted-output>")
        && !text.contains(" tokens truncated...")
}

// Claude supplies a string or ordered content blocks. A passing suffix is
// not proof when another suite's summary could have been dropped.
fn claude_output(output: &Value) -> Option<String> {
    if let Some(text) = output.as_str() {
        return complete_text(text).then(|| text.to_owned());
    }
    let mut result = String::new();
    for block in output.as_array()? {
        if !complete_flags(block.as_object()?) {
            return None;
        }
        match block.get("type")?.as_str()? {
            "image" => continue,
            "text" => {}
            _ => return None,
        }
        let text = block.get("text")?.as_str()?;
        if text.is_empty() {
            continue;
        }
        if result.len() + usize::from(!result.is_empty()) + text.len() > MAX_OUTPUT {
            return None;
        }
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str(text);
    }
    complete_text(&result).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_exact_commands_or_unambiguous_argv_are_usable() {
        let direct = "python3 -B -m unittest -v";
        for input in [
            json!({"cmd":["python3", "-B", "-m", "unittest", "-v"]}),
            json!({"command":["/bin/zsh", "-lc", direct]}),
            json!({"CommandLine":direct}),
        ] {
            assert_eq!(command(&input).as_deref(), Some(direct));
        }
        assert_eq!(command(&json!({"title":direct})), None);
        for input in [
            json!({"cmd":["python3", "-m unittest"]}),
            json!({"cmd":direct, "command":"false"}),
            json!({"cmd":"a".repeat(MAX_COMMAND + 1)}),
        ] {
            assert_eq!(command(&input).as_deref(), Some(""));
        }
    }

    #[test]
    fn codex_process_output_is_bound_to_execution_scope_and_success() {
        let command = "cargo test --offline";
        let transcript = "test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
        let start = json!({"sessionUpdate":"tool_call","toolCallId":"exec-1","kind":"execute","status":"in_progress",
            "title":command, "rawInput":{"command":["/bin/zsh","-lc",command],"cwd":"/tmp/worktree"}});
        let result = json!({"sessionUpdate":"tool_call_update","toolCallId":"exec-1",
            "rawOutput":{"exit_code":0,"formatted_output":transcript}});
        let end =
            json!({"sessionUpdate":"tool_call_update","toolCallId":"exec-1","status":"completed"});
        let mut combined = result.clone();
        combined["status"] = json!("completed");
        combined["_meta"] =
            json!({"terminal_exit":{"exit_code":0,"signal":null,"terminal_id":"exec-1"}});
        let receive = |messages: &[Value]| {
            let mut codex = CodexCommands::new("/tmp/worktree".into());
            let mut deliveries = Vec::new();
            for message in messages {
                let update: SessionUpdate = serde_json::from_value(message.clone()).unwrap();
                assert!(metadata(&update, false, None)
                    .and_then(|data| data.output)
                    .is_none());
                if let Some(data) = metadata(&update, false, Some(&mut codex)) {
                    if let Some(text) = data.output {
                        assert_eq!(data.command.as_deref(), Some(command));
                        assert_eq!(data.tool, "acp:exec-1");
                        deliveries.push(text);
                    }
                }
            }
            deliveries
        };
        assert_eq!(receive(&[start.clone(), combined.clone()]), [transcript]);
        assert_eq!(
            receive(&[start.clone(), result.clone(), end.clone()]),
            [transcript]
        );
        assert!(receive(&[start.clone(), result.clone()]).is_empty());
        assert!(receive(&[combined.clone()]).is_empty());
        for (key, value) in [
            ("/rawInput", json!({})),
            ("/rawInput/cwd", json!("/tmp/elsewhere")),
            ("/rawInput/command", json!("cargo test\necho ok")),
            ("/kind", json!("read")),
            ("/status", json!("completed")),
        ] {
            let mut bad = start.clone();
            *bad.pointer_mut(key).unwrap() = value;
            assert!(receive(&[bad, combined.clone()]).is_empty(), "{key}");
        }
        for changed in [
            json!({"rawInput":{"command":"cargo test --ignored"}}),
            json!({"rawOutput":{"exit_code":101,"formatted_output":transcript}}),
            json!({"rawOutput":{"exit_code":0,"formatted_output":"conflicting"}}),
            json!({"rawOutput":{"exit_code":0,"formatted_output":transcript,"signal":"SIGKILL"}}),
            json!({"rawOutput":{"exit_code":0,"formatted_output":transcript,"truncated":true}}),
            json!({"rawOutput":{"exit_code":0,"formatted_output":"x".repeat(MAX_OUTPUT + 1)}}),
            json!({"rawOutput":{"formatted_output":transcript}}),
            json!({"rawOutput":transcript}),
            json!({"_meta":{"terminal_exit":{"exit_code":137}}}),
            json!({"_meta":{"terminal_exit":{"exit_code":0,"terminal_id":"exec-2"}}}),
        ] {
            let mut other = json!({"sessionUpdate":"tool_call_update","toolCallId":"exec-1"});
            other
                .as_object_mut()
                .unwrap()
                .extend(changed.as_object().unwrap().clone());
            assert!(
                receive(&[start.clone(), result.clone(), other, end.clone()]).is_empty(),
                "{changed}"
            );
        }
        for (key, value) in [("status", "failed"), ("toolCallId", "exec-2")] {
            let mut bad = end.clone();
            bad[key] = json!(value);
            assert!(receive(&[start.clone(), result.clone(), bad]).is_empty());
        }
    }

    #[test]
    fn claude_preserves_full_text_or_rejects_the_receipt() {
        let first = "test result: FAILED. 0 passed; 1 failed; 0 ignored";
        let last = "test result: ok. 7 passed; 0 failed; 0 ignored";
        let middle = "🐈".repeat(2048);
        let blocks = json!([
            {"type":"text","text":first},
            {"type":"text","text":middle},
            {"type":"image","text":"ignore"},
            {"type":"text","text":last},
        ]);
        let expected = format!("{first}\n{middle}\n{last}");
        assert_eq!(claude_output(&blocks).unwrap(), expected);
        assert_eq!(claude_output(&json!(expected)).unwrap(), expected);
        let full = "🐈".repeat(MAX_OUTPUT / 4);
        assert_eq!(claude_output(&json!(full)).unwrap(), full);
        for bad in [
            json!(format!("{full}x")),
            json!([{"type":"text","text":full},{"type":"text","text":last}]),
            json!([{"type":"text","text":"x".repeat(MAX_OUTPUT - 1)},{"type":"text","text":"y"}]),
            json!([{"type":"text","text":last,"partial":true}]),
            json!([{"type":"text","text":last,"truncated":true}]),
            json!([{"type":"text"},{"type":"text","text":last}]),
            json!([{"type":"unknown"},{"type":"text","text":last}]),
            json!({"stdout":"arbitrary"}),
            json!("  \n"),
        ] {
            assert_eq!(claude_output(&bad), None);
        }
    }

    fn codex_update(codex: &mut CodexCommands, message: Value) -> Option<String> {
        let update = serde_json::from_value(message).unwrap();
        metadata(&update, false, Some(codex))?.output
    }

    fn start(codex: &mut CodexCommands, id: &str) {
        let update = json!({"sessionUpdate":"tool_call","toolCallId":id,"kind":"execute",
            "status":"in_progress","title":"cargo test","rawInput":{"command":"cargo test","cwd":"/tmp/worktree"}});
        assert!(codex_update(codex, update).is_none());
    }

    #[test]
    fn both_adapters_keep_complete_long_logs_and_reject_partial_evidence() {
        let mut codex = CodexCommands::new("/tmp/worktree".into());
        let text = "test result: ok. 6 passed; 0 failed; 0 ignored\n".repeat(200);
        for (log, flags, accepted) in [
            (text.clone(), json!({}), true),
            ("x".repeat(MAX_OUTPUT), json!({}), true),
            ("x".repeat(MAX_OUTPUT + 1), json!({}), false),
            (text.clone(), json!({"truncated":true}), false),
            (text.clone(), json!({"partial":true}), false),
            (
                format!("...220 tokens truncated...\n{text}"),
                json!({}),
                false,
            ),
            (format!("<persisted-output>\n{text}"), json!({}), false),
        ] {
            start(&mut codex, "exec-1");
            let mut result = json!({"sessionUpdate":"tool_call_update","toolCallId":"exec-1",
                "_meta":flags,"status":"completed","rawOutput":{"exit_code":0,"formatted_output":log}});
            let expected = accepted.then_some(log.as_str());
            assert_eq!(
                codex_update(&mut codex, result.clone()).as_deref(),
                expected
            );
            result["rawOutput"] = json!(log);
            let update = serde_json::from_value(result).unwrap();
            let output = metadata(&update, true, None).and_then(|data| data.output);
            assert_eq!(output.as_deref(), expected);
        }
    }

    #[test]
    fn pending_output_is_bounded_and_released_when_calls_close() {
        let mut codex = CodexCommands::new("/tmp/worktree".into());
        let log = "x".repeat(MAX_OUTPUT);
        let capacity = MAX_PENDING_BYTES / MAX_OUTPUT;
        let hold = |codex: &mut CodexCommands, id: &str| {
            start(codex, id);
            let fragment = json!({"sessionUpdate":"tool_call_update","toolCallId":id,
                "rawOutput":{"exit_code":0,"formatted_output":log}});
            assert!(codex_update(codex, fragment).is_none());
        };
        let finish = |codex: &mut CodexCommands, id: &str| {
            codex_update(
                codex,
                json!({"sessionUpdate":"tool_call_update","toolCallId":id,
                "status":"completed"}),
            )
        };
        for n in 0..capacity {
            hold(&mut codex, &format!("exec-{n}"));
        }
        // The last transcript would exceed the budget including argv and IDs.
        assert_eq!(codex.active.len(), capacity - 1);
        assert_eq!(finish(&mut codex, &format!("exec-{}", capacity - 1)), None);
        assert_eq!(finish(&mut codex, "exec-0").as_deref(), Some(log.as_str()));
        hold(&mut codex, "exec-new");
        assert_eq!(
            finish(&mut codex, "exec-new").as_deref(),
            Some(log.as_str())
        );
    }
}
