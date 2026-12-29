"use strict";
// Fragment secrets never enter request URLs, browser history or local storage.
let token = location.hash.slice(1);
history.replaceState(null, "", "/");
const el = (id) => document.getElementById(id);
el("machine").textContent = location.host;
el("add").onclick = () => {
  try {
    const url = new URL(el("link").value.trim());
    if (
      url.protocol !== "http:" ||
      !["127.0.0.1", "localhost"].includes(url.hostname) ||
      !url.port ||
      url.pathname !== "/" ||
      url.search ||
      url.username ||
      url.password ||
      !/^#[a-zA-Z0-9_-]{43}$/.test(url.hash)
    )
      throw Error();
    window.open(url.href, "_blank", "noopener,noreferrer");
    el("link").value = "";
    el("link-error").textContent = "";
  } catch {
    el("link-error").textContent = " Use a forwarded Codypendent loopback link.";
  }
};
let last = "",
  snapshot,
  busy = false,
  notify = false,
  decisions = "",
  previous = "";
function node(tag, text) {
  const item = document.createElement(tag);
  item.textContent = text;
  return item;
}
function button(text, click) {
  const b = node("button", text);
  b.onclick = click;
  return b;
}
function renderDecision(item) {
  const box = node("div", item.text);
  const target = { id: item.id, decision: item.decisionRevision };
  if (item.approvalId) {
    box.append(node("pre", JSON.stringify(item.approvalAction, null, 2)));
    if (item.reviewable)
      box.append(
        button("Approve once", () => {
          if (confirm("Approve this exact action once?")) send({ ...target, action: "approve" });
        }),
      );
    box.append(button("Reject", () => send({ ...target, action: "reject" })));
  } else {
    const answers = item.questionPrompts.map((p, i) => {
      const group = node("fieldset", p.question);
      const inputs = p.options.map((o) => {
        const input = document.createElement("input");
        input.type = p.multiple ? "checkbox" : "radio";
        input.name = item.id + i;
        input.value = o.label;
        const label = node("label", "");
        label.append(input, " " + o.label + " " + (o.description || ""));
        group.append(label);
        return input;
      });
      const custom = document.createElement("input");
      custom.placeholder = "Other answer";
      custom.type = "text";
      if (p.custom) group.append(custom);
      box.append(group);
      return () =>
        custom.value.trim() ? [custom.value.trim()] : inputs.filter((x) => x.checked).map((x) => x.value);
    });
    box.append(button("Answer", () => send({ ...target, action: "answer", answers: answers.map((f) => f()) })));
  }
  return box;
}
function alertOnce(message) {
  if (notify)
    try {
      new Notification(message);
    } catch {
      notify = false;
      el("alerts").textContent = "Unavailable";
    }
}
function render(s) {
  snapshot = s;
  el("title").textContent = s.title;
  el("status").textContent = s.status;
  el("send").disabled = busy;
  el("send").textContent = s.running ? "Steer" : "Start";
  if (s.revision === last && el("messages").dataset.sequence === String(s.sequence)) return;
  last = s.revision;
  el("messages").dataset.sequence = String(s.sequence);
  el("notice").textContent = s.result || "";
  el("messages").replaceChildren(...s.messages.map((m) => node("pre", m)));
  const patch = el("changes");
  if (patch.dataset.key !== s.patchId) {
    patch.replaceChildren();
    patch.dataset.key = s.patchId;
    if (s.diff) {
      const details = node("details", "");
      details.append(node("summary", "Review changes"), node("pre", s.diff));
      patch.append(details);
    }
  }
  el("controls").replaceChildren();
  if (s.lifecycle)
    el("controls").append(
      button(s.lifecycle === "pause" ? "Pause" : "Resume", () => send({ action: s.lifecycle })),
    );
  const key = JSON.stringify(s.decisions);
  if (decisions !== key) {
    decisions = key;
    el("decisions").replaceChildren(...s.decisions.map(renderDecision));
    if (s.decisions.length) alertOnce("Codypendent needs attention");
  }
  if (previous === "running" && !s.running) alertOnce("Codypendent run stopped");
  previous = s.running ? "running" : "idle";
}
async function send(command = null) {
  if (busy || !token || (command && !snapshot)) return;
  busy = true;
  try {
    const response = await fetch("/sync", {
      method: "POST",
      headers: { Authorization: "Bearer " + token },
      body: JSON.stringify(command ? { ...command, revision: last } : null),
      signal: AbortSignal.timeout(5000),
    });
    if (!response.ok)
      throw Error(response.status === 409 ? "Changed or busy. Check current state." : "Pairing expired");
    const s = await response.json();
    if (s && token) {
      render(s);
      if (command) {
        el("notice").textContent = "Waiting for desktop…";
        if (command.text) el("draft").value = "";
      }
    }
  } catch (e) {
    snapshot = null;
    last = "";
    el("status").textContent = "Offline · " + e.message;
    el("send").disabled = true;
  } finally {
    busy = false;
    if (snapshot) el("send").disabled = false;
  }
}
el("send").onclick = () => {
  if (snapshot && el("draft").value.trim())
    send({ action: snapshot.running ? "steer" : "start", text: el("draft").value });
};
el("alerts").onclick = async () => {
  notify = "Notification" in window && (await Notification.requestPermission()) === "granted";
  el("alerts").textContent = notify ? "Alerts on" : "Unavailable";
};
el("disconnect").onclick = () => {
  token = "";
  location.replace("/");
};
if (!token) el("title").textContent = "Open a fresh pairing link from Codypendent.";
else {
  send();
  setInterval(() => send(), 1750);
}
