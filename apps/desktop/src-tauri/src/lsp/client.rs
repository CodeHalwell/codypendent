use super::{edits, results, Action, Answer, Command, Document, Events, Kind};
use crate::language_servers::Launch;
use anyhow::{bail, ensure, Context, Result};
use codypendent_knowledge::lsp::transport::{Incoming, Transport};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, process::Stdio, time::Duration};
use tauri::Url;
use tokio::{
    io::{Empty, Sink},
    process::{Child, ChildStdin, ChildStdout},
    sync::mpsc,
    time::{timeout, Instant},
};

type Reader = Transport<ChildStdout, Sink>;
type Writer = Transport<Empty, ChildStdin>;
const RESPONSE_TIME: Duration = Duration::from_secs(12);

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self
            .0
            .id()
            .and_then(|pid| rustix::process::Pid::from_raw(pid as i32))
        {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

struct Pending {
    kind: Kind,
    line: u32,
    character: u32,
    reply: Answer,
    expires: Instant,
}

struct Client<'a> {
    doc: Document,
    uri: String,
    folders: Value,
    language: String,
    options: Value,
    emit: &'a Events,
    writer: Writer,
    pending: HashMap<i64, Pending>,
    incremental: bool,
    pull: bool,
    diagnostic_id: Option<i64>,
    diagnostics: Vec<Value>,
}

fn uri(path: &Path) -> Result<String> {
    Ok(Url::from_file_path(path)
        .map_err(|_| anyhow::anyhow!("Invalid file path"))?
        .into())
}

fn enabled(capabilities: &Value, key: &str) -> bool {
    matches!(
        capabilities.get(key),
        Some(Value::Bool(true) | Value::Object(_))
    )
}

fn offer_action(caps: &Value, name: &str) -> bool {
    let Some(groups) = caps["codeActionProvider"]["codeActionKinds"].as_array() else {
        return true;
    };
    let filter = match name {
        "organizeimports" => "source.organizeImports",
        "addimports" => "source.addMissingImports",
        "removeimports" => "source.removeUnusedImports",
        "fixall" => "source.fixAll",
        "refactor" => "refactor",
        _ => return true,
    };
    let under = |item: &str, group: &str| {
        item.strip_prefix(group)
            .is_some_and(|tail| tail.starts_with('.'))
    };
    groups
        .iter()
        .filter_map(Value::as_str)
        .any(|item| item == filter || under(item, filter) || under(filter, item))
}

fn capability_names(caps: &Value) -> Value {
    let mut names = vec!["diagnostics"];
    for (name, key) in [
        ("hover", "hoverProvider"),
        ("definition", "definitionProvider"),
        ("references", "referencesProvider"),
        ("completion", "completionProvider"),
        ("symbols", "documentSymbolProvider"),
        ("rename", "renameProvider"),
        ("format", "documentFormattingProvider"),
        ("rangeformat", "documentRangeFormattingProvider"),
        ("fixes", "codeActionProvider"),
        ("refactor", "codeActionProvider"),
        ("fixall", "codeActionProvider"),
        ("organizeimports", "codeActionProvider"),
        ("addimports", "codeActionProvider"),
        ("removeimports", "codeActionProvider"),
    ] {
        if enabled(caps, key) && offer_action(caps, name) {
            names.push(name);
        }
    }
    if caps["renameProvider"]["prepareProvider"] == true {
        names.push("preparerename");
    }
    json!({"capabilities":names})
}

fn start(root: &Path, mut command: std::process::Command) -> Result<(Process, Reader, Writer)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = tokio::process::Command::from(command)
        .kill_on_drop(true)
        .spawn()
        .context("Could not start language server")?;
    let reader = Transport::new(
        child.stdout.take().context("No server output")?,
        tokio::io::sink(),
    );
    let writer = Transport::new(
        tokio::io::empty(),
        child.stdin.take().context("No server input")?,
    );
    Ok((Process(child), reader, writer))
}

pub(super) async fn serve(
    doc: Document,
    launch: Launch,
    mut receive: mpsc::Receiver<Command>,
    ready: Answer,
    emit: Events,
) {
    let mut opening = Some(ready);
    let run = async {
        let (_process, mut reader, writer) = start(&doc.root, launch.command)?;
        let mut client = Client {
            uri: uri(&doc.file)?,
            folders: json!([{"uri":uri(&doc.root)?,"name":"workspace"}]),
            language: launch.language,
            options: launch.initialization_options,
            doc,
            writer,
            emit: &emit,
            incremental: false,
            pending: HashMap::new(),
            pull: false,
            diagnostic_id: None,
            diagnostics: vec![],
        };
        let caps = timeout(Duration::from_secs(25), client.initialize(&mut reader))
            .await
            .context("Language server startup timed out")??;
        if opening.take().is_none_or(|tx| tx.send(Ok(caps)).is_err()) {
            return Ok(());
        }
        client.listen(&mut reader, &mut receive).await
    };
    if let Err(error) = run.await {
        let message = format!("{error:#}");
        if let Some(reply) = opening {
            let _ = reply.send(Err(message));
        } else {
            let _ = emit(json!({"type":"error","message":message}));
        }
    }
}

impl Client<'_> {
    async fn initialize(&mut self, reader: &mut Reader) -> Result<Value> {
        let id = self.writer.request("initialize", json!({
            "processId":std::process::id(), "rootUri":self.folders[0]["uri"],
            "clientInfo":{"name":"Codypendent"}, "workspaceFolders": self.folders,
            "initializationOptions":self.options,
            "capabilities":{
                "general":{"positionEncodings":["utf-16"]},
                "workspace":{"configuration":true,"workspaceFolders":true,"applyEdit":false, "workspaceEdit":{"documentChanges":true}},
                "textDocument":{
                    "publishDiagnostics":{"versionSupport":true},
                    "rename":{"dynamicRegistration":false,"prepareSupport":true},
                    "formatting":{"dynamicRegistration":false},
                    "rangeFormatting":{"dynamicRegistration":false},
                    "codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix","refactor","refactor.extract","refactor.inline","refactor.rewrite","source","source.fixAll","source.addMissingImports","source.organizeImports","source.removeUnusedImports"]}}},
                    "diagnostic":{"dynamicRegistration":false},
                    "documentSymbol":{"hierarchicalDocumentSymbolSupport":true},
                    "hover":{"contentFormat":["plaintext","markdown"]},
                    "completion":{"completionItem":{"snippetSupport":false}}
                }
            }
        })).await?;
        let caps = loop {
            let msg = reader
                .read()
                .await
                .context("Language server exited before initialising")?;
            if msg.method.is_none() && msg.id.as_ref().and_then(Value::as_i64) == Some(id) {
                if let Some(error) = msg.error {
                    bail!("{}", results::server_error(&error));
                }
                break msg
                    .result
                    .and_then(|v| v.get("capabilities").cloned())
                    .context("Missing server capabilities")?;
            }
            self.incoming(msg).await?;
        };
        ensure!(
            caps["positionEncoding"].as_str().unwrap_or("utf-16") == "utf-16",
            "Server does not support UTF-16 positions"
        );
        self.incremental = caps["textDocumentSync"] == 2 || caps["textDocumentSync"]["change"] == 2;
        self.pull = enabled(&caps, "diagnosticProvider");
        self.writer.notify("initialized", json!({})).await?;
        self.writer.notify("textDocument/didOpen",json!({"textDocument":{
            "uri":self.uri, "languageId":self.language,"version":self.doc.version,"text":self.doc.text
        }})).await?;
        self.refresh().await?;
        Ok(capability_names(&caps))
    }

    async fn listen(
        &mut self,
        reader: &mut Reader,
        receive: &mut mpsc::Receiver<Command>,
    ) -> Result<()> {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            // Keep the same frame read alive through commands and ticks.
            let read = reader.read();
            tokio::pin!(read);
            loop {
                tokio::select! {
                    message = &mut read => {
                        timeout(RESPONSE_TIME,self.incoming(message.context("Language server disconnected")?)).await??;
                        break;
                    }
                    command = receive.recv() => {
                        let Some(cmd) = command else { return Ok(()); };
                        timeout(RESPONSE_TIME,self.execute(cmd)).await??;
                    }
                    _ = tick.tick() => self.expire(),
                }
            }
        }
    }

    fn expire(&mut self) {
        let now = Instant::now();
        for (_, q) in self.pending.extract_if(|_, q| q.expires < now) {
            let _ = q
                .reply
                .send(Err("Language server request timed out.".into()));
        }
    }

    async fn execute(&mut self, cmd: Command) -> Result<()> {
        let Command {
            version,
            action,
            reply,
        } = cmd;
        let (action, name, end) = match action {
            Action::Rename(name, line, col) => {
                (Action::Request(Kind::Rename, line, col), Some(name), None)
            }
            Action::Range(kind, line, col, end) => (
                Action::Request(kind, line, col),
                None,
                Some((end.line, end.character)),
            ),
            other => (other, None, None),
        };
        match action {
            Action::Change(text) if version > self.doc.version => {
                self.change(version, text).await?;
                let _ = reply.send(Ok(Value::Null));
            }
            Action::Request(kind, line, character) if version == self.doc.version => {
                if self.pending.len() >= 8
                    || !results::position(&self.doc.text, line, character)
                    || end.is_some_and(|(row, col)| {
                        (row, col) < (line, character)
                            || !results::position(&self.doc.text, row, col)
                    })
                {
                    let _ =
                        reply.send(Err("Invalid position or too many pending requests.".into()));
                    return Ok(());
                }
                let (method, params) = request(
                    kind,
                    &self.uri,
                    line,
                    character,
                    name,
                    end,
                    &self.diagnostics,
                );
                let id = self.writer.request(method, params).await?;
                self.pending.insert(
                    id,
                    Pending {
                        kind,
                        line,
                        character,
                        reply,
                        expires: Instant::now() + RESPONSE_TIME,
                    },
                );
            }
            _ => {
                let _ = reply.send(Err("The document changed.".into()));
            }
        }
        Ok(())
    }

    async fn refresh(&mut self) -> Result<()> {
        if self.pull {
            self.diagnostic_id = Some(
                self.writer
                    .request(
                        "textDocument/diagnostic",
                        json!({"textDocument":{"uri":self.uri}}),
                    )
                    .await?,
            );
        }
        Ok(())
    }

    async fn change(&mut self, version: i32, text: String) -> Result<()> {
        let mut change = json!({"text":text});
        if self.incremental {
            change["range"] =
                json!({"start":{"line":0,"character":0},"end":results::end(&self.doc.text)});
        }
        self.writer
            .notify(
                "textDocument/didChange",
                json!({
                    "textDocument":{"uri":self.uri,"version":version},"contentChanges":[change]
                }),
            )
            .await?;
        self.diagnostics.clear();
        self.doc.version = version;
        self.doc.text = text;
        for (_, query) in self.pending.drain() {
            let _ = query.reply.send(Err("The document changed.".into()));
        }
        self.refresh().await
    }

    fn publish(&mut self, items: &Value) -> Result<()> {
        self.diagnostics = items
            .as_array()
            .into_iter()
            .flatten()
            .take(100)
            .cloned()
            .collect();
        (self.emit)(
            json!({"type":"diagnostics","version":self.doc.version,"items":results::diagnostics(items)}),
        )
    }

    async fn incoming(&mut self, msg: Incoming) -> Result<()> {
        let Some(method) = msg.method else {
            return self.response(msg);
        };
        let params = msg.params.unwrap_or_default();
        if let Some(id) = msg.id {
            let result = match method.as_str() {
                "workspace/configuration" => results::configuration(&self.options, &params),
                "workspace/workspaceFolders" => self.folders.clone(),
                "workspace/applyEdit" => json!({"applied":false}),
                _ => Value::Null,
            };
            self.writer.respond(id, result).await?;
        } else if method == "textDocument/publishDiagnostics"
            && results::same_file(&params["uri"], &self.doc.file)
            && params["version"]
                .as_i64()
                .is_none_or(|v| v == i64::from(self.doc.version))
        {
            self.publish(&params["diagnostics"])?;
        }
        Ok(())
    }

    fn response(&mut self, msg: Incoming) -> Result<()> {
        let Some(id) = msg.id.and_then(|v| v.as_i64()) else {
            return Ok(());
        };
        let data = msg.result.unwrap_or_default();
        if self.diagnostic_id == Some(id) {
            self.diagnostic_id = None;
            if data["items"].is_array() {
                self.publish(&data["items"])?;
            }
        } else if let Some(query) = self.pending.remove(&id) {
            let result = match msg.error {
                Some(error) => Err(results::server_error(&error)),
                None if edits::is_edit(query.kind) => {
                    edits::project(query.kind, &data, &self.doc).map_err(|err| err.to_string())
                }
                None => Ok(results::project(
                    query.kind,
                    &data,
                    &self.doc,
                    query.line,
                    query.character,
                )),
            };
            let _ = query.reply.send(result);
        }
        Ok(())
    }
}

fn request(
    kind: Kind,
    uri: &str,
    line: u32,
    character: u32,
    name: Option<String>,
    end: Option<(u32, u32)>,
    diagnostics: &[Value],
) -> (&'static str, Value) {
    let mut params =
        json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
    let method = match kind {
        Kind::Rename => {
            params["newName"] = json!(name);
            "textDocument/rename"
        }
        Kind::Format => {
            params =
                json!({"textDocument":{"uri":uri},"options":{"tabSize":4,"insertSpaces":true}});
            "textDocument/formatting"
        }
        Kind::RangeFormat => {
            let (row, col) = end.unwrap_or((line, character));
            params = json!({"textDocument":{"uri":uri},"options":{"tabSize":4,"insertSpaces":true},
                "range":{"start":{"line":line,"character":character},"end":{"line":row,"character":col}}});
            "textDocument/rangeFormatting"
        }
        Kind::PrepareRename => "textDocument/prepareRename",
        Kind::Fixes
        | Kind::Refactor
        | Kind::FixAll
        | Kind::OrganizeImports
        | Kind::AddImports
        | Kind::RemoveImports => {
            params = edits::code_actions(kind, uri, line, character, end, diagnostics);
            "textDocument/codeAction"
        }
        Kind::Hover => "textDocument/hover",
        Kind::Definition => "textDocument/definition",
        Kind::References => {
            params["context"] = json!({"includeDeclaration":true});
            "textDocument/references"
        }
        Kind::Symbols => {
            params = json!({"textDocument":{"uri":uri}});
            "textDocument/documentSymbol"
        }
        Kind::Completion => "textDocument/completion",
    };
    (method, params)
}

#[cfg(test)]
mod edit_tests {
    use super::*;
    #[test]
    fn format_selection_and_only_advertised_import_actions() {
        let caps = capability_names(
            &json!({"documentRangeFormattingProvider":true,"codeActionProvider":{"codeActionKinds":["source.organizeImports.ts","refactor.extract"]}}),
        );
        let names = caps["capabilities"].as_array().unwrap();
        assert!(names.contains(&json!("organizeimports")));
        assert!(names.contains(&json!("refactor")));
        assert!(!names.contains(&json!("removeimports")));
        assert!(names.contains(&json!("rangeformat")));
        let (method, params) = request(
            Kind::RangeFormat,
            "file:///file.ts",
            1,
            2,
            None,
            Some((3, 4)),
            &[],
        );
        assert_eq!(method, "textDocument/rangeFormatting");
        assert_eq!(
            params["range"],
            json!({"start":{"line":1,"character":2},"end":{"line":3,"character":4}})
        );
    }
}
