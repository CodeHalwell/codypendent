// Run with node --test browser.test.mjs. Chrome stays in a disposable profile.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { connect } from 'node:net';
import { setTimeout as sleep } from 'node:timers/promises';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

const chrome = process.env.CODYPENDENT_BROWSER_PATH ??
  (process.platform === 'darwin' ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : '/usr/bin/chromium');
const driver = await readFile(new URL('browser.mjs', import.meta.url), 'utf8');

function control(cwd, action, params = {}) {
  return new Promise((resolve, reject) => {
    const socket = connect(join(cwd, 'view'));
    let data = '';
    socket.on('error', reject).on('data', chunk => { data += chunk; });
    socket.on('end', () => {
      const result = JSON.parse(data || '{}');
      if (result.error) reject(new Error(result.error));
      else resolve(result);
    });
    socket.end(JSON.stringify({ action, ...params }));
  });
}

async function run(url, steps = [], watch = null, viewport) {
  const cwd = await mkdtemp(join(tmpdir(), 'cody-browser-test-'));
  try {
    const node = spawn(process.execPath, ['--input-type=module', '--eval', driver, chrome, watch ? 'live' : 'single'], {
      cwd, env: { PATH: '/usr/bin:/bin', HOME: cwd, TMPDIR: cwd },
      stdio: ['pipe', 'pipe', 'inherit'], timeout: 32500,
    });
    let output = '';
    node.stdout.setEncoding('utf8').on('data', data => { output += data; });
    const done = once(node, 'close');
    node.stdin.end(JSON.stringify({ url, steps, viewport, screenshot: !!watch }));
    let failure;
    if (watch) {
      try { await watch(cwd); }
      catch (e) { failure = e; await control(cwd, 'stop').catch(() => {}); }
    }
    const [status] = await done;
    if (status !== 0 && output) throw new Error(output);
    if (failure) throw failure;
    if (watch && !status) {
      const image = await readFile(join(cwd, 'screen.jpg'));
      assert.equal(image.subarray(0, 3).toString('hex'), 'ffd8ff');
      assert.ok(image.length > 2048);
    }
    assert.ok(Buffer.byteLength(output) <= 32768);
    if (status !== 0) throw new Error(output || 'browser driver failed');
    return JSON.parse(output);
  } finally {
    await rm(cwd, { recursive: true, force: true, maxRetries: 3 });
  }
}

test('responsive agent inspections preserve DOM steps at each Workbench size', async t => {
  const server = createServer((req, res) => {
    res.setHeader('Content-Type', 'text/html');
    res.end('<b id="size"></b><script>document.querySelector("b").textContent=innerWidth+"x"+innerHeight</script>');
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.close());
  const url = 'http://127.0.0.1:' + server.address().port;
  for (const [name, size] of [['phone', '390x844'], ['tablet', '820x1180'], ['desktop', '1440x900']]) {
    const result = await run(url, [{ action: 'text', selector: '#size' }], null, name);
    assert.deepEqual(result.text, [size]);
    assert.equal(result.width + 'x' + result.height, size);
  }
});

test('local interaction, isolation, bounds and network policy', async t => {
  let crossOriginConnections = 0;
  const other = createServer();
  other.on('connection', socket => { crossOriginConnections++; socket.destroy(); });
  other.listen(0, '127.0.0.1');
  await once(other, 'listening');
  t.after(() => other.close());
  const crossPort = '127.0.0.1:' + other.address().port;
  const server = createServer((req, res) => {
    if (req.url === '/redirect') return res.writeHead(302, { Location: 'https://example.invalid/' }).end();
    if (req.url === '/cross-port') return res.writeHead(302, { Location: 'http://' + crossPort }).end();
    res.setHeader('Content-Type', 'text/html; charset=UTF-8');
    res.end(`<title>Demo</title><input id="name" placeholder="Name"><button id="go">Send</button>
      <img src="https://example.invalid/logo"><p id="state"></p><p id="output"></p>
      <script>
        new WebSocket('ws://${crossPort}/socket');
        fetch('http://${crossPort}/data', { mode: 'no-cors' }).catch(() => {});
        document.querySelector('#state').textContent = localStorage.visited || 'first visit';
        localStorage.visited = 'already visited';
        document.querySelector('#go').onclick = () => setTimeout(() => {
          const output = document.querySelector('#output');
          output.textContent = document.querySelector('#name').value;
          output.className = 'done';
        }, 200);
      </script><p>${'漢'.repeat(12000)}</p>`);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.close());
  const url = 'http://127.0.0.1:' + server.address().port;
  const value = "O'Reilly\n\"; throw Error('not code'); //";
  const result = await run(url, [
    { action: 'fill', selector: '#name', value },
    { action: 'click', selector: '#go' },
    { action: 'wait', selector: '.done' },
    { action: 'text', selector: '#output' },
  ]);
  assert.equal(result.title, 'Demo');
  assert.deepEqual(result.text, [value.replace('\n', '')]);
  assert.ok(result.targets.some(target => target.selector === '#go' && target.label === 'Send'));
  assert.ok(result.blocked_requests >= 2);
  assert.equal(result.truncated, true);
  assert.match((await run(url)).body, /first visit/);
  await assert.rejects(run(url + '/redirect'), /blocked cross-origin navigation/);
  await assert.rejects(run(url + '/cross-port'), /blocked cross-origin navigation/);
  assert.equal(crossOriginConnections, 0);
  await assert.rejects(run('file:///etc/hosts'), /loopback HTTP/);
});

test('live view takes control, edits the same page and returns it to the agent', async t => {
  const server = createServer((req, res) => {
    res.setHeader('Content-Type', 'text/html; charset=UTF-8');
    res.end(`<title>Fixture</title><input style="width:200px;height:40px" oninput="document.querySelector('p').textContent=this.value">
      <p id="message">Waiting</p><script>
        console.log('ready');
        console.warn('Authorization', 'Bearer omit-me');
        console.error('http://localhost/fixture?private=omit-me');
      </script>`);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.close());
  const url = 'http://127.0.0.1:' + server.address().port + '/fixture?private=omit-me';
  const result = await run(url, [
    { action: 'text', selector: '#message' },
    { action: 'dom', selector: 'body' },
  ], async cwd => {
    let frame;
    for (let i = 0; i < 130; i++) {
      await sleep(100);
      frame = await control(cwd, 'watch').catch(error => { if (error.code !== 'ENOENT') throw error; });
      if (frame?.image) break;
    }
    assert.ok(frame?.image?.startsWith('/9j/'), 'live JPEG');
    assert.equal((await control(cwd, 'take')).control, 'human');
    await control(cwd, 'click', { x: 40, y: 20 });
    await control(cwd, 'key', { key: 'Z' });
    await sleep(1500);
    assert.equal((await control(cwd, 'watch')).control, 'human');
    assert.equal((await control(cwd, 'resume')).control, 'agent');
    await assert.rejects(control(cwd, 'key', { key: 'X' }), /Take over first/);
  });
  assert.equal(result.text[0], 'Z');
  assert.match(result.text[1], /p#message/);
  assert.match(result.dom, /input/);
  assert.ok(result.console.includes('log  ready'));
  assert.ok(result.network.includes('200  GET /fixture'));
  assert.doesNotMatch(JSON.stringify(result), /omit-me/);
});

test('stop aborts a paused inspection without leaving the profile open', async t => {
  const server = createServer((_, res) => res.end('Waiting'));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.close());
  await assert.rejects(run('http://127.0.0.1:' + server.address().port, [], async cwd => {
    for (let i = 0; i < 100; i++) {
      await sleep(80);
      const state = await control(cwd, 'watch').catch(() => {});
      if (!state?.id) continue;
      await control(cwd, 'take');
      await control(cwd, 'stop');
      return;
    }
    throw new Error('browser did not appear');
  }), /Browser stopped by operator/);
});
