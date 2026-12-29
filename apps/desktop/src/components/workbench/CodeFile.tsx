import { MediaPreview, mediaPath, useMarkdown } from "./EditorPreview.js";
import { Notebook, validNotebook } from "./Notebook.js";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { Chronicle } from "./Chronicle.js";
import { IdeCode, type CodeOptions } from "./IdeCode.js";
import { Message, useWorkspace, type Preview, type RequestContext } from "./workspace.js";
import type { Buffer, Buffers } from "./useBuffers.js";

interface Props {
  context: RequestContext;
  ide: CodeOptions;
  path: string;
  files: Buffers;
}

function Actions({ files, path, preview, busy, editing, dirty, saved, cancel }: {
  files: Buffers; path: string; preview: Preview; busy: boolean;
  editing: boolean; dirty: boolean; saved: boolean;
  cancel: () => void;
}) {
  if (preview.truncated) return <span>Preview limited to the first 512 KB.</span>;
  if (!editing) return <div className="wb-actions-row">
    {saved && <span>Saved</span>}
    <button type="button" disabled={busy} onClick={() => files.edit(path, preview.text)}>Edit file</button>
  </div>;
  if (files.discard === path && !busy) return <div className="wb-actions-row">
    <span>Discard unsaved edits?</span>
    <button type="button" onClick={() => files.ask("")}>Keep editing</button>
    <button type="button" className="wb-discard" onClick={cancel}>Discard</button>
  </div>;
  return <div className="wb-actions-row">
    <span>{dirty ? "Unsaved edits" : saved ? "Saved" : "Editing"}</span>
    <button type="button" disabled={busy} onClick={() => dirty ? files.ask(path) : cancel()}>Cancel</button>
    <button type="button" disabled={!dirty || busy} onClick={() => void files.save(path)}>{busy ? "Saving…" : "Save"}</button>
  </div>;
}

function DraftNotice({ file, data, error }: { file?: Buffer; data?: Preview; error?: string }) {
  if (file?.error || error) return <Message error>{file?.error ?? error}</Message>;
  if (file && data && !file.saved && file.expected !== data.text) {
    return <Message error>File changed on disk. The original draft is preserved. Copy it before discarding or reloading.</Message>;
  }
  if (file?.recovered) return <Message>Recovered draft · review and save manually</Message>;
  return null;
}

function usePreview(data: Preview | undefined, draft?: Buffer) {
  const before = useRef<Preview | undefined>(undefined);
  useLayoutEffect(() => {
    if (draft?.saving) before.current = data;
  }, [draft?.saving, data]);
  const hold = draft && (!draft.saved || before.current === data);
  if (hold) return { text: draft.expected, truncated: false };
  return data;
}

function writable(ide: CodeOptions, readOnly: boolean, preview?: Preview, draft?: Buffer) {
  if (preview?.truncated) return false;
  if (draft && (!draft.saved || draft.automatic)) return true;
  return !!ide.settings.options.direct && !readOnly;
}

export function CodeFile(props: Props) {
  if (mediaPath.test(props.path)) return <MediaPreview context={props.context} path={props.path}/>;
  return <TextFile {...props}/>;
}

function TextFile(props: Props) {
  const { context, path, files } = props;
  const { data, error } = useWorkspace<Preview>(context, "workspace_read_file", path);
  const draft = files.buffers.get(path);
  const preview = usePreview(data, draft);
  if (!preview) return error ? <Message error>{error}</Message> : <Message>Opening file…</Message>;
  return <DocumentEditor {...props} draft={draft} preview={preview}
    notice={<DraftNotice file={draft} data={data} error={error}/>}/>;
}

interface DocumentProps extends Props {
  preview: Preview;
  draft?: Buffer;
  notice: React.ReactNode;
}

function useNotebook(path: string, text: string, truncated: boolean) {
  const [source, viewSource] = useState(false);
  const notebook = useMemo(() => !truncated && /\.ipynb$/i.test(path) && validNotebook(text), [path, truncated, text]);
  const toggle = notebook && <button type="button" onClick={() => viewSource(!source)}>{source ? "View notebook" : "View source"}</button>;
  return { showNotebook: notebook && !source, toggle };
}

function DocumentEditor({ context, path, ide, files, preview, draft, notice }: DocumentProps) {
  const [history, showHistory] = useState(false);
  const [readOnly, setReadOnly] = useState(false);
  const editing = writable(ide, readOnly, preview, draft);
  const dirty = !!draft && draft.text !== draft.expected;
  const text = dirty ? draft.text : preview.text;
  const busy = !!draft?.saving || ide.edits.busy;
  const markdown = useMarkdown(path, text, preview.truncated);
  const { showNotebook, toggle } = useNotebook(path, text, preview.truncated);
  useLayoutEffect(() => {
    if (editing && !ide.secondary && context.active) ide.input.current?.focus();
  }, [editing, ide.secondary, ide.input, context.active, showNotebook]);
  const propose = (value: string) => files.edit(path, preview.text, value, true);
  const actions = <>
    {toggle}
    {markdown.button}
    <Actions files={files} path={path} preview={preview} editing={editing} dirty={dirty} busy={busy}
      saved={!!draft?.saved} cancel={() => { setReadOnly(true); files.remove(path); }}/>
  </>;
  const onSave = () => void files.save(path);
  const locked = ide.edits.busy || (!!draft?.saving && !draft.automatic);
  const onChange = editing && !locked ? (value: string) => files.edit(path, preview.text, value) : undefined;
  if (showNotebook) return <div className="wb-editor">
    {notice}
    <div className="ide-breadcrumbs"><bdi className="ide-trail">{path}</bdi>{actions}</div>
    <Notebook linked={ide.linked} path={path} repository={context.repository} value={text} onSave={onSave} onChange={onChange}/>
  </div>;
  return <div className="wb-editor">
    {notice}
    {history && <Chronicle repository={context.repository} path={path} current={text} onClose={() => showHistory(false)}
      persistent={!!ide.recovery?.enabled} onRestore={initial => { showHistory(false); propose(initial); }} />}
    <IdeCode previewPane={markdown.pane} ide={ide} path={path} text={text} actions={actions} dirty={dirty} saving={locked} truncated={preview.truncated}
      onHistory={preview.truncated || busy || dirty ? undefined : () => showHistory(true)}
      onDraft={propose} onChange={onChange} onSave={onSave}/>
  </div>;
}
