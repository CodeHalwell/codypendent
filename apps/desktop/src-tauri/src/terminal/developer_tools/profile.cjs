(function runProfiler() {
  // Collect V8 samples over the lifetime of the main isolate, including async work.
  const fs = require("node:fs");
  const path = require("node:path");
  const { fileURLToPath } = require("node:url");
  const { Session } = require("node:inspector");
  const session = new Session();
  const root = process.cwd();
  const entry = path.resolve(process.argv[1]);
  const args = JSON.parse(process.argv[2]);

  function location({ functionName, url, lineNumber }) {
    if (!url.startsWith("file:") || lineNumber < 0) return;
    const file = path.relative(root, fileURLToPath(url));
    if (!file || file.startsWith("..") || path.isAbsolute(file) || file.split(path.sep).includes("node_modules"))
      return;
    return { path: file, line: lineNumber + 1, name: (functionName || "(module)").slice(0, 128) };
  }

  function index(nodes) {
    const frames = new Map();
    const parents = new Map();
    const rows = new Map();
    for (const node of nodes) {
      for (const child of node.children ?? []) parents.set(child, node.id);
      const place = location(node.callFrame);
      if (!place) continue;
      const key = JSON.stringify(place);
      if (!rows.has(key)) rows.set(key, { ...place, own: 0, total: 0, count: 0 });
      frames.set(node.id, rows.get(key));
    }
    return { frames, parents, rows };
  }
  function attribute({ frames, parents }, { id, hitCount }) {
    if (!hitCount) return;
    const leaf = frames.get(id);
    if (leaf) leaf.own += hitCount;
    // Attribute a sample to each project function once, even for recursion.
    const seen = new Set();
    for (let cursor = id; cursor !== undefined; cursor = parents.get(cursor)) {
      const row = frames.get(cursor);
      if (!row || seen.has(row)) continue;
      seen.add(row);
      row.total += hitCount;
    }
  }

  function summarize(nodes) {
    const tree = index(nodes);
    for (const node of nodes) attribute(tree, node);
    const ranked = [...tree.rows.values()]
      .filter((row) => row.total > 0)
      .sort((a, b) => b.own - a.own || b.total - a.total);
    return { rows: ranked.slice(0, 120), truncated: ranked.length > 120 };
  }

  session.connect();
  session.post("Profiler.enable");
  session.post("Profiler.start");
  process.once("exit", () => {
    session.post("Profiler.stop", (error, result) => {
      if (error) throw error;
      const profile = summarize(result.profile.nodes);
      fs.writeSync(1, "\n@@CODY_PROFILE@@" + JSON.stringify(profile) + "\n");
      session.disconnect();
    });
  });
  process.argv = [process.execPath, entry, ...args];
  require("node:module").runMain(entry);
})();
