// Keep debugger helpers out of the project scope reported by V8.
(function runDebugger() {
  const fs = require("node:fs");
  const path = require("node:path");
  const { pathToFileURL, fileURLToPath } = require("node:url");
  const { Session } = require("node:inspector");
  const inspector = new Session();
  const file = path.resolve(process.argv[1]);
  const breaks = JSON.parse(process.argv[2]);
  const root = process.cwd();
  const { conditions, watches, args = [], modules = [], skipEntry } = JSON.parse(process.argv[3]);
  const hidden = /secret|token|password|key|cookie|authorization|credential/i;
  const operators = {
    "==": (x, y) => x === y,
    "!=": (x, y) => x !== y,
    ">": (x, y) => x > y,
    "<": (x, y) => x < y,
    ">=": (x, y) => x >= y,
    "<=": (x, y) => x <= y,
    "+": (x, y) => x + y,
    "-": (x, y) => x - y,
    "*": (x, y) => x * y,
    "/": (x, y) => x / y,
    "%": (x, y) => x % y,
  };
  function evaluate(expr, locals) {
    const match = /^([a-zA-Z_$][\w$]*)(?:\s*(==|!=|>=|<=|[><+*/%-])\s*(.+))?$/.exec(expr);
    if (!match || hidden.test(match[1]) || !locals.has(match[1])) return undefined;
    const [, name, op, raw] = match;
    const x = locals.get(name);
    if (!op || x === undefined) return x;
    let y;
    try {
      y = JSON.parse(raw);
    } catch {
      return undefined;
    }
    if (y !== null && typeof y === "object") return undefined;
    if ("+-*/%".includes(op) && (typeof x !== "number" || typeof y !== "number")) return undefined;
    return operators[op](x, y);
  }
  const conditional = new Map();
  const scripts = new Map();
  function call(method, params = {}) {
    let result, error;
    inspector.post(method, params, (err, data) => {
      result = data;
      error = err;
    });
    if (error) throw error;
    return result;
  }
  function value({ name, value }) {
    if (hidden.test(name)) return "[hidden]";
    if (!value || value.type === "object" || value.type === "function")
      return value?.className ?? value?.subtype ?? "…";
    return String(value.value ?? value.description ?? value.type).slice(0, 120);
  }
  function addProperty(property, locals, variables) {
    if (locals.has(property.name)) return;
    locals.set(property.name, property.value?.value);
    if (variables.length < 35) variables.push({ name: property.name.slice(0, 80), value: value(property) });
  }
  function readScope(item) {
    const variables = [];
    const locals = new Map();
    for (const { type, object } of item.scopeChain) {
      if (!["local", "block", "closure", "module", "script"].includes(type)) continue;
      const { result } = call("Runtime.getProperties", { objectId: object.objectId, ownProperties: true });
      for (const property of result) addProperty(property, locals, variables);
    }
    return { variables, locals };
  }
  function frame(item, condition) {
    const { scriptId, lineNumber } = item.location;
    const script = scripts.get(scriptId);
    if (!script) return null;
    const { variables, locals } = readScope(item);
    if (condition) {
      const result = evaluate(condition, locals);
      if (result === undefined) fs.writeSync(1, "Condition unavailable. Paused for inspection.\n");
      else if (!result) return null;
    }
    const watched = watches.map((name) => {
      const result = evaluate(name, locals);
      return { name, value: result === undefined ? "[unavailable]" : String(result).slice(0, 120) };
    });
    return { watches: watched, name: item.functionName || "(module)", path: script, line: lineNumber + 1, variables };
  }
  function action() {
    let command = "";
    const buffer = Buffer.alloc(1);
    while (fs.readSync(0, buffer, 0, 1, null) && buffer[0] !== 10) command += String.fromCharCode(buffer[0]);
    return { next: "stepOver", into: "stepInto", out: "stepOut", continue: "resume" }[command] || "resume";
  }
  inspector.connect();
  inspector.on("Debugger.scriptParsed", ({ params: { scriptId, url } }) => {
    if (!url.startsWith("file:")) return;
    const rel = path.relative(root, fileURLToPath(url));
    if (!rel.startsWith("..") && !rel.includes("node_modules/")) scripts.set(scriptId, rel);
  });
  let first;
  inspector.on("Debugger.paused", ({ params }) => {
    if (first) {
      call("Debugger.removeBreakpoint", { breakpointId: first });
      first = null;
    }
    if (!scripts.has(params.callFrames[0].location.scriptId)) return call("Debugger.stepOut");
    const condition = params.hitBreakpoints?.map((id) => conditional.get(id)).find(Boolean);
    const top = frame(params.callFrames[0], condition);
    if (!top) return call("Debugger.resume");
    const frames = [
      top,
      ...params.callFrames
        .slice(1, 12)
        .map((item) => frame(item))
        .filter(Boolean),
    ];
    fs.writeSync(1, "\n@@CODY@@" + JSON.stringify({ frames }) + "\n");
    call("Debugger." + action());
  });
  call("Debugger.enable");
  const url = pathToFileURL(file).href;
  if (!skipEntry && !breaks.includes(1))
    first = call("Debugger.setBreakpointByUrl", { url, lineNumber: 0 }).breakpointId;
  function install(target, lines, guards = {}) {
    for (const line of lines) {
      const { breakpointId } = call("Debugger.setBreakpointByUrl", { url: target, lineNumber: line - 1 });
      if (guards[line]) conditional.set(breakpointId, guards[line]);
    }
  }
  install(url, breaks, conditions);
  for (const item of modules) install(pathToFileURL(path.resolve(item.path)).href, item.lines, item.conditions);
  process.argv = [process.execPath, file, ...args];
  require("node:module").runMain(file);
})();
