/**
 * node apps/desktop/test/parallel-agent-smoke.mjs <codypendent CLI> <desktop lib test binary>
 * Use the binary printed by cargo test --lib --features app --no-run in src-tauri.
 * No credentials or window required. The providers rendezvous while both worktrees exist.
 */
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, realpath, rm, stat, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as delay } from 'node:timers/promises';
import { fixtureEnvironment, stopOwnedChildren } from './native-smoke-support.mjs';

const [cli, tests] = process.argv.slice(2).map(file => path.resolve(file));
assert.ok(cli && tests, 'Pass the Codypendent CLI and desktop lib test binary paths.');
await Promise.all([stat(cli), stat(tests)]);
const directory = await realpath(await mkdtemp(path.join(tmpdir(), 'cody-ag-')));
const repository = path.join(directory, 'repo');
const env = fixtureEnvironment(directory, cli, { PATH: process.env.PATH, LANG: process.env.LANG });
env.CFFIXED_USER_HOME = env.HOME;
env.CODY_AGENTS_SMOKE_REPO = repository;
const git = (...args) => execFileSync('git', args, { cwd: repository, env, encoding: 'utf8' });
const models = ['local-alpha', 'local-beta'];
const waiting = new Set();
let release;
const paired = new Promise(resolve => { release = resolve; });

async function answer({ messages, model, tools = [] }) {
  const history = JSON.stringify(messages);
  if (history.includes('Extract at most 10 discrete')) return { content: '[]' };
  const write = tools.find(tool => /workspace[_.]write_file/.test(tool.function?.name))?.function.name;
  if (!write || !history.includes('CODY_PARALLEL_EDIT') || waiting.has(model)) return { content: 'Finished.' };
  waiting.add(model);
  if (waiting.size === models.length) {
    const worktrees = git('worktree', 'list', '--porcelain').match(/^worktree .+/gm);
    assert.equal(new Set(worktrees).size, 3, 'Both agents must have distinct active checkouts');
    release();
  }
  await paired;
  const args = { path: model + '.txt', content: 'Output from ' + model + '\n' };
  return { tool_calls: [{ index: 0, id: 'call_edit', type: 'function', function: { name: write, arguments: JSON.stringify(args) } }] };
}

async function handle(req, res) {
  if (req.url?.endsWith('/models')) return res.end(JSON.stringify({ data: models.map(id => ({ id })) }));
  if (!req.url?.endsWith('/chat/completions')) return res.writeHead(404).end();
  let source = '';
  for await (const chunk of req) source += chunk;
  const request = JSON.parse(source);
  assert.ok(models.includes(request.model));
  const message = { role: 'assistant', ...await answer(request) };
  const finish = message.tool_calls ? 'tool_calls' : 'stop';
  const base = { id: 'chatcmpl-fixture', created: 0, model: request.model };
  const chunk = (delta, finish_reason) => 'data: ' + JSON.stringify({ ...base, object: 'chat.completion.chunk',
    choices: [{ index: 0, delta, finish_reason }] }) + '\n\n';
  if (request.stream) {
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    res.end(chunk(message, null) + chunk({}, finish) + 'data: [DONE]\n\n');
  } else {
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ ...base, object: 'chat.completion', choices: [{ index: 0, message, finish_reason: finish }] }));
  }
}

let providerError;
const server = createServer((req, res) => {
  handle(req, res).catch(error => {
    providerError = error;
    release();
    res.writeHead(400).end();
  });
});

// The UI gets the final patch before the daemon finishes its Git checks.
// Dirty worktrees remain on disk after the daemon releases their leases.
async function waitForWorktreeRelease(daemon) {
  const db = new DatabaseSync(path.join(env.CODYPENDENT_DATA_DIR, 'codypendent.db'), { readOnly: true });
  try {
    const leases = db.prepare('SELECT state FROM workspace_leases WHERE repository_path = ?');
    const deadline = Date.now() + 30_000;
    for (;;) {
      const states = leases.all(repository).map(row => row.state);
      if (states.length === models.length && states.every(state => state === 'released')) {
        console.log('Parallel agent worktree leases released:', states.length);
        return;
      }
      assert.ok(daemon.exitCode === null && daemon.signalCode === null, 'Daemon exited before releasing worktrees');
      assert.ok(Date.now() < deadline, 'Timed out waiting for parallel worktree leases: ' + JSON.stringify(states));
      await delay(100);
    }
  } finally {
    db.close();
  }
}

const children = [];
function start(file, args) {
  const child = spawn(file, args, { cwd: repository, env, detached: true, stdio: 'inherit' });
  children.push(child);
  return child;
}
try {
  await Promise.all([repository, env.HOME, env.XDG_DATA_HOME, env.XDG_CACHE_HOME, env.XDG_STATE_HOME, env.XDG_RUNTIME_DIR,
    env.TMPDIR, env.CODYPENDENT_CONFIG_DIR, env.CODYPENDENT_DATA_DIR].map(dir => mkdir(dir, { recursive: true, mode: 0o700 })));
  git('init', '-q');
  git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '--allow-empty', '-qm', 'Initial');
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  await writeFile(path.join(env.CODYPENDENT_DATA_DIR, 'models.toml'), models.map(id => [
    '[[model]]', 'id = "' + id + '"', 'provider = "openai-compatible"',
    'base_url = "http://127.0.0.1:' + server.address().port + '/v1"', 'model = "' + id + '"',
    'api_key_env = ""', 'context_tokens = 32768', '',
  ].join('\n')).join('\n'));
  const daemon = start(cli, ['__daemon']);
  await once(daemon, 'spawn');
  const deadline = Date.now() + 20_000;
  while (!await stat(env.CODYPENDENT_SOCKET).then(s => s.isSocket(), () => false)) {
    assert.ok(Date.now() < deadline && daemon.exitCode === null, 'Private daemon failed to start');
    await delay(100);
  }
  const child = start(tests, ['--exact', 'agents::tests::parallel_live_smoke', '--ignored', '--nocapture']);
  const [code] = await once(child, 'exit', { signal: AbortSignal.timeout(135_000) });
  if (providerError) throw providerError;
  assert.equal(code, 0);
  assert.deepEqual(waiting, new Set(models));
  await waitForWorktreeRelease(daemon);
  assert.equal(git('status', '--porcelain'), '');
} finally {
  release();
  server.closeAllConnections();
  server.close();
  await stopOwnedChildren(children);
  await rm(directory, { recursive: true, force: true });
}
