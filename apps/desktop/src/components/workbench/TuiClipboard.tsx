import { attach } from "../ContextShelf.js";
import type { Terminal } from "@xterm/xterm";
import { ClipboardPaste, Copy } from "lucide-react";
import { useEffect, useState } from "react";
import { transcriptSelection } from "./tuiSelection.js";

export function TuiClipboard({ term }: { term: Terminal }) {
  useEffect(()=>{
    const insert=(event:Event)=>{
      const detail=(event as CustomEvent<{text:string;accepted:boolean}>).detail;
      if(detail.accepted||!term.textarea?.isConnected||!term.textarea.closest(".workbench-terminal:not([hidden])"))return;
      // A single printable line also works in terminals without bracketed paste.
      const text=detail.text.replace(/[\u0000-\u001f\u007f-\u009f]+/g," ");
      term.focus();term.paste(text);detail.accepted=true;
    };
    window.addEventListener("cody-tui-insert",insert);
    return ()=>window.removeEventListener("cody-tui-insert",insert);
  },[term]);
  const [selected, setSelected] = useState(false);
  const [message, setMessage] = useState("");
  useEffect(() => {
    const subscription = term.onSelectionChange(() => {
      setSelected(term.hasSelection());
      setMessage("");
    });
    return () => subscription.dispose();
  }, [term]);
  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(() => setMessage(""), 3000);
    return () => window.clearTimeout(timer);
  }, [message]);
  async function copy() {
    term.focus();
    if (!term.hasSelection()) return;
    try {
      await navigator.clipboard.writeText(transcriptSelection(term));
      setMessage("Copied");
    } catch {
      setMessage(document.execCommand?.("copy") ? "Copied" : "Use the system Copy shortcut");
    }
  }
  async function paste() {
    term.focus();
    try {
      const text = await navigator.clipboard.readText();
      if (term.textarea?.isConnected && document.activeElement === term.textarea) term.paste(text);
    } catch {
      setMessage("Use the system Paste shortcut");
    }
  }
  useEffect(() => {
    const input = term.textarea;
    function shortcut(event: KeyboardEvent) {
      if (event.altKey || event.isComposing) return;
      const macCopy = event.metaKey && !event.shiftKey && !event.ctrlKey && event.key.toLowerCase() === "c";
      // Keep native paste events on macOS, including WebKit's paste permission.
      if (!macCopy && !(event.ctrlKey && event.shiftKey)) return;
      const key = event.key.toLowerCase();
      if (key !== "v" && !(key === "c" && term.hasSelection())) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (key === "c") void copy();
      else void paste();
    }
    input?.addEventListener("keydown", shortcut, true);
    return () => input?.removeEventListener("keydown", shortcut, true);
  }, [term]);
  return <div className="tui-transfer tui-clipboard">
    <button type="button" disabled={!selected} title="Drag to select text, then copy"
      onMouseDown={event => event.preventDefault()} onClick={copy}><Copy size={13}/> Copy</button>
    <button type="button" disabled={!selected} onMouseDown={e=>e.preventDefault()}
      onClick={()=>attach({kind:"TUI",source:"Transcript",text:transcriptSelection(term)})}>+ Attach</button>
    <button type="button" onClick={paste}><ClipboardPaste size={13}/> Paste</button>
    <span aria-live="polite">{message}</span>
  </div>;
}
