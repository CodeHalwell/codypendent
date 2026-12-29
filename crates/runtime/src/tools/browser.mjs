// Embedded by browser.rs. Only the fixed functions below execute in the page.
// Arguments are CDP values, never source code.
import { spawn } from 'node:child_process';
import { basename } from 'node:path';
import { createServer } from 'node:net';
import { writeFile } from 'node:fs/promises';
import { text } from 'node:stream/consumers';
import { setTimeout as sleep } from 'node:timers/promises';

// Strip URL arguments and keep a rolling, metadata-only network log. Never
// return request bodies, cookies, headers or values from password fields.
function safeLog(line, fills) {
  const text = line.replace(/[?#][^\s]*/g, '').replace(/[\u0000-\u001f]/g, ' ');
  if (fills.some(value => text.includes(value))) return '[redacted]';
  if (/authorization|api[-_ ]?key|bearer|cookie|password|passphrase|secret|session[_-]?id|token|credential|private[_ -]?key/i.test(text)) return '[redacted]';
  return text.replace(/(?:sk-|gh[pousr]_|AKIA|eyJ)[\w.\-]+|[\w-]{28,}|[\w.+-]+@[\w.-]+\.[a-z]{2,}/gi, '[redacted]');
}

function safeUrl(raw) {
  const url = URL.parse(raw);
  return url ? url.origin + safeLog(url.pathname, []) : '';
}

function diagnostics(input, origin) {
  const fills = input.steps.filter(step => step.action === 'fill' && step.value).map(step => step.value);
  let muted = false;
  const logs = { console: [], network: [] };
  const requests = new Map();
  function push(list, row) {
    list.push(safeLog(row, fills).slice(0, 220));
    if (list.length > 30) list.shift();
  }
  function logRuntime(method, p) {
    if (method === 'Runtime.consoleAPICalled') {
      const args = p.args.slice(0, 8).map(a => String(a.value ?? a.description ?? a.type).slice(0, 180));
      push(logs.console, p.type + '  ' + args.join(' '));
    } else if (method === 'Runtime.exceptionThrown') {
      const info = p.exceptionDetails;
      push(logs.console, 'error  ' + (info.exception?.description ?? info.text));
    }
  }

  function event(method, p) {
    if (method.startsWith('Runtime.')) {
      if (!muted) logRuntime(method, p);
      return;
    }
    logNetwork(method, p);
  }

  function logNetwork(method, p) {
    if (method === 'Network.requestWillBeSent') {
      if (requests.size >= 100) requests.delete(requests.keys().next().value);
      const path = local(p.request.url, origin) ? URL.parse(p.request.url).pathname : '[blocked]';
      requests.set(p.requestId, (p.request.method + ' ' + path).slice(0, 180));
    } else if (method === 'Network.responseReceived' || method === 'Network.loadingFailed') {
      const row = requests.get(p.requestId);
      if (row) push(logs.network, (p.response?.status ?? 'failed') + '  ' + row);
      requests.delete(p.requestId);
    }
  }
  return { logs, event, mute(active) { muted = active; } };
}

// Executed in an isolated world. Never copy markup, inline handlers, scripts
// or form values into the evidence. Return a bounded structural tree.
function tree(selector) {
  const root = document.querySelector(selector);
  if (!root) return null;
  const lines = [];
  function visit(el, depth) {
    if (depth > 12 || lines.length >= 60 || ['style', 'script', 'noscript'].includes(el.localName)) return;
    let line = '  '.repeat(depth) + el.localName;
    if (el.id) line += '#' + el.id;
    for (const attr of ['class', 'name', 'role', 'type', 'aria-label']) {
      const value = el.getAttribute(attr);
      if (value) line += ' ' + attr + '=' + JSON.stringify(value.slice(0, 80));
    }
    lines.push(line.slice(0, 160));
    for (const child of el.children) {
      if (lines.length >= 60) break;
      visit(child, depth + 1);
    }
  }
  visit(root, 0);
  return lines.join('\n').slice(0, 4800);
}

const sizes = new Map([['phone', [390, 844]], ['tablet', [820, 1180]], ['desktop', [1440, 900]]]);
const preview = sizes.get(process.argv[2]);
let [width, height] = preview || [1080, 720];
async function screenshot(send, quality) {
  const { data } = await send('Page.captureScreenshot', { format: 'jpeg', quality, fromSurface: true });
  if (data.length > 1900000) throw new Error('browser screenshot too large');
  return data;
}

async function humanKey(send, frameId, key) {
  const sensitive = await inPage(send, frameId, () =>
    document.activeElement?.matches('input[type=password],[autocomplete=current-password],[autocomplete=new-password],[autocomplete=one-time-code],[autocomplete^="cc-"]'));
  if (sensitive) throw new Error('Do not enter secrets in the shared browser');
  if (typeof key !== 'string') throw new Error('invalid key');
  if (Array.from(key).length === 1) return send('Input.insertText', { text: key });
  const codes = { Enter: 13, Backspace: 8, Delete: 46, Tab: 9, Escape: 27, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40 };
  if (!Object.hasOwn(codes, key)) throw new Error('unsupported key');
  const event = { key, code: key, windowsVirtualKeyCode: codes[key] };
  await send('Input.dispatchKeyEvent', { ...event, type: 'keyDown', text: key === 'Enter' ? '\r' : '' });
  return send('Input.dispatchKeyEvent', { ...event, type: 'keyUp' });
}

async function humanInput(send, frameId, { action, key, x, y, delta }) {
  if (action === 'key') {
    return humanKey(send, frameId, key);
  }
  if (![x, y].every(Number.isInteger) || x < 0 || x >= width || y < 0 || y >= height) throw new Error('invalid pointer');
  if (action === 'scroll' && Number.isInteger(delta)) {
    return send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY: Math.max(-800, Math.min(800, delta)) });
  }
  if (action !== 'click') throw new Error('unsupported action');
  const event = { x, y, button: 'left', clickCount: 1 };
  await send('Input.dispatchMouseEvent', { ...event, type: 'mousePressed' });
  await send('Input.dispatchMouseEvent', { ...event, type: 'mouseReleased' });
}

// One private Unix socket inside the daemon's owner-only temporary directory.
// Only fixed viewer gestures are accepted here, never caller-supplied CDP.
function sharing(input, cdp, fail, extend) {
  const live = process.argv[2] === 'live';
  const state = { id: basename(process.cwd()), url: safeUrl(input.url), width, height,
    step: 0, total: input.steps.length, control: 'agent', stage: 'Starting browser' };
  let active = false, closed = false, busy = false, editor, capture;
  let lastSeen = 0;
  async function watch() {
    lastSeen = Date.now();
    active = true;
    return capture ? { ...await capture(), ...state } : state;
  }

  async function respond(cmd) {
    if (cmd.action === 'watch') return watch();
    if (cmd.action === 'stop') {
      fail(new Error('Browser stopped by operator'));
      return state;
    }
    if (cmd.action === 'take') {
      state.control = 'human';
      cdp.mute(true);
      extend();
    } else if (cmd.action === 'resume') {
      state.control = 'agent';
      cdp.mute(false);
    } else {
      if (state.control !== 'human' || !editor) throw new Error('Take over first');
      await editor(cmd);
    }
    return state;
  }
  async function handle(client) {
    client.on('error', () => {});
    client.setTimeout(3000, () => client.destroy());
    try {
      let msg = '';
      await new Promise((resolve, reject) => {
        client.on('data', chunk => {
          msg += chunk;
          if (msg.length > 256) client.destroy(new Error('control too large'));
        });
        client.on('end', resolve).on('error', reject).on('close', reject);
      });
      if (busy) throw new Error('Browser is updating');
      busy = true;
      try { client.end(JSON.stringify(await respond(JSON.parse(msg)))); }
      finally { busy = false; }
    } catch (e) { client.end(JSON.stringify({ error: e.message.slice(0, 120) })); }
  }
  const server = live ? createServer({ allowHalfOpen: true }, handle).on('error', fail).listen(process.cwd() + '/view') : null;
  async function gate() {
    const start = Date.now();
    while (state.control === 'human' && !closed) await sleep(65);
    if (closed) throw new Error('Browser closed');
    return Date.now() - start;
  }
  return {
    start(send, frameId) {
      editor = cmd => humanInput(send, frameId, cmd);
      capture = async () => {
        const { frameTree } = await send('Page.getFrameTree');
        if (!local(frameTree.frame.url, cdp.origin)) throw new Error('blocked cross-origin navigation');
        state.url = safeUrl(frameTree.frame.url).slice(0, 2048);
        return { image: await screenshot(send, 55), dom: await inPage(send, frameId, tree, 'body'), ...cdp.logs };
      };
    },
    gate,
    async checkpoint(stage, index, ms) {
      state.stage = stage;
      state.step = index;
      if (active && Date.now() - lastSeen < 2000) await sleep(ms);
      await gate();
    },
    close() { closed = true; server?.close(); },
  };
}

function local(raw, origin) {
  const url = URL.parse(raw);
  return url && ['http:', 'https:'].includes(url.protocol)
    && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)
    && (!origin || origin === url.origin)
    && !url.username && !url.password && url.port !== '0';
}

function launch(url) {
  const port = url.port || (url.protocol === 'https:' ? 443 : 80);
  return spawn(process.argv[1], [
    '--headless', '--remote-debugging-pipe', '--user-data-dir=' + process.cwd() + '/profile',
    // A fresh profile alone still prompts macOS for the login keychain.
    '--password-store=basic', ...(process.platform === 'darwin' ? ['--use-mock-keychain'] : []),
    '--no-first-run', '--no-default-browser-check', '--disable-extensions', '--disable-sync',
    '--disable-background-networking', '--disable-component-update', '--disable-quic',
    '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
    // Fail closed for traffic outside the inspected tab too, e.g. workers and
    // WebSockets. No proxy is started and Chrome cannot resolve its address.
    '--proxy-server=http://blocked.invalid:80',
    '--proxy-bypass-list=<-loopback>;' + url.protocol + '//' + url.hostname + ':' + port,
    '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE ' + url.hostname,
    'about:blank',
  ], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] });
}

// Chrome frames its private debugging pipe with NUL-delimited JSON.
function connect(browser, fail, origin, input) {
  const pending = new Map();
  const { logs, event, mute } = diagnostics(input, origin);
  let id = 0, buffer = '', blocked = 0;
  function call(method, params, sessionId) {
    const reply = Promise.withResolvers();
    pending.set(++id, reply);
    browser.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
    return reply.promise;
  }
  function intercept(params, sessionId) {
    const { requestId, request, resourceType } = params;
    if (local(request.url, origin)) {
      call('Fetch.continueRequest', { requestId }, sessionId).catch(fail);
    } else {
      ++blocked;
      call('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }, sessionId).catch(fail);
      if (resourceType === 'Document') fail(new Error('blocked cross-origin navigation'));
    }
  }

  function receive(packet) {
    const { id, result, error, method, params, sessionId } = packet;
    if (id) {
      const reply = pending.get(id);
      pending.delete(id);
      return error ? reply.reject(new Error(error.message)) : reply.resolve(result);
    }
    event(method, params);
    if (method === 'Page.windowOpen' || method === 'Page.fileChooserOpened') {
      return fail(new Error('browser does not allow popups or file pickers'));
    }
    if (method === 'Fetch.requestPaused') {
      intercept(params, sessionId);
    }
  }
  browser.stdio[3].on('error', fail);
  browser.stdio[4].on('error', fail).setEncoding('utf8').on('data', chunk => {
    try {
      const packets = (buffer + chunk).split('\0');
      buffer = packets.pop();
      if (buffer.length > 2 ** 21) throw new Error('browser message too large');
      for (const packet of packets) receive(JSON.parse(packet));
    } catch (e) { fail(e); }
  });
  return { call, origin, logs, mute, blocked: () => blocked };
}

function interact({ action, selector, value }) {
  const element = document.querySelector(selector);
  if (!element || !element.checkVisibility({ visibilityProperty: true })) return null;
  if (action === 'text') return (element.innerText ?? element.textContent).slice(0, 1024);
  if (action === 'wait') return true;
  if (element.matches(':disabled')) return null;
  element.scrollIntoView({ block: 'center' });
  if (action === 'click') {
    if (element.matches('input[type=file]')) throw new Error('cannot open a file picker');
    element.click();
  } else if (action === 'fill') {
    if (element.matches('input[type=password],[autocomplete=current-password],[autocomplete=new-password],[autocomplete=one-time-code],[autocomplete^="cc-"]')) {
      throw new Error('Do not enter secrets in the shared browser');
    }
    if (!element.matches('input:not([type=file]),textarea,select') || element.readOnly) {
      throw new Error('fill requires an editable input, textarea or select');
    }
    element.focus();
    element.value = value;
    element.dispatchEvent(new Event('input', { bubbles: true }));
    element.dispatchEvent(new Event('change', { bubbles: true }));
  }
  return true;
}

function snapshot(layout) {
  function selectorFor(el) {
    const path = [];
    for (let node = el; node; node = node.parentElement) {
      const tag = node.localName;
      let part = node.id ? '#' + CSS.escape(node.id) : tag;
      if (!node.id && node.name) part += '[name=' + CSS.escape(node.name) + ']';
      path.unshift(part);
      if (document.querySelectorAll(path.join(' > ')).length === 1) break;
      const index = Array.prototype.indexOf.call(node.parentElement.children, node);
      path[0] = tag + ':nth-child(' + (index + 1) + ')';
    }
    return path.join(' > ');
  }
  function measure(el) {
    const r = el.getBoundingClientRect();
    if (!r.width || !r.height || r.right <= 0 || r.bottom <= 0 || r.x >= innerWidth || r.y >= innerHeight) return null;
    const x = Math.max(0, r.x), y = Math.max(0, r.y);
    const w = Math.min(innerWidth, r.right) - x, h = Math.min(innerHeight, r.bottom) - y;
    if (!el.contains(document.elementFromPoint(x + w / 2, y + h / 2))) return null;
    const selector = selectorFor(el);
    if (selector.length > 512) return null;
    const style = getComputedStyle(el);
    const label = el.getAttribute('aria-label') || (el.matches('input,textarea,select,[contenteditable]') ? '' :
      [...el.childNodes].find(node => node.nodeType === 3 && node.textContent.trim())?.textContent || '');
    return { selector, label: label.trim().slice(0, 80), tag: el.localName,
      className: (el.getAttribute('class') || '').slice(0, 100),
      source: (el.getAttribute('data-source') || el.getAttribute('data-component') || '').slice(0, 120),
      rect: [x, y, w, h].map(Math.round), color: style.color, font: style.fontSize, display: style.display };
  }

  function layoutBoxes() {
    const boxes = [];
    let size = 0;
    for (const el of document.body.querySelectorAll('*')) {
      if (boxes.length === 450 || size > 175000) break;
      const box = measure(el);
      if (!box) continue;
      size += new TextEncoder().encode(JSON.stringify(box)).length + 1;
      boxes.push(box);
    }
    return { boxes, truncated: boxes.length === 450 || size > 175000 };
  }

  if (layout) return layoutBoxes();
  const targets = [];
  for (const el of document.querySelectorAll('a[href],button,input,select,textarea,[role=button]')) {
    if (!el.checkVisibility({ visibilityProperty: true })) continue;
    const selector = selectorFor(el);
    if (selector.length > 512) continue;
    const label = el.getAttribute('aria-label') || el.labels?.[0]?.innerText || el.placeholder || el.innerText || '';
    targets.push({ selector, label: label.slice(0, 120), disabled: !!el.disabled });
    if (targets.length === 48) break;
  }
  const body = document.body?.innerText ?? '';
  return { url: location.href.slice(0, 2048), title: document.title.slice(0, 256),
    body: body.slice(0, 10000), targets, truncated: body.length > 10000 || targets.length === 48 };
}

// A click can replace the document. Reacquire its isolated execution context
// before each action, including retries while the next page is loading.
async function inPage(send, frameId, fn, argument) {
  const { executionContextId } = await send('Page.createIsolatedWorld', { frameId, worldName: 'inspection' });
  const { result, exceptionDetails } = await send('Runtime.callFunctionOn', {
    executionContextId, functionDeclaration: fn.toString(), arguments: [{ value: argument }],
    returnByValue: true,
  });
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description?.slice(0, 240) || 'browser action failed');
  return result.value;
}

async function step(send, frameId, action, share) {
  let deadline = Date.now() + 4000;
  do {
    deadline += await share.gate();
    const result = action.action === 'dom'
      ? await inPage(send, frameId, tree, action.selector)
      : await inPage(send, frameId, interact, action);
    if (result !== null) return result;
    await sleep(80);
  } while (Date.now() < deadline);
  throw new Error('timed out waiting for ' + action.selector);
}

function encode(result) {
  while (Buffer.byteLength(JSON.stringify(result)) > 32768) {
    result.truncated = true;
    if (result.body.length > 1000) result.body = result.body.slice(0, -1000);
    else if (result.targets.length) result.targets.pop();
    else if (result.console.length) result.console.shift();
    else if (result.network.length) result.network.shift();
    else if (result.text.length) result.text.pop();
    else if (result.dom) result.dom = result.dom.slice(0, -500);
    else throw new Error('browser response too large');
  }
  return JSON.stringify(result);
}

async function previewImage(send, frameId, origin) {
  await sleep(450);
  await ready(send, frameId, origin);
  const layout = await inPage(send, frameId, snapshot, true);
  const image = await screenshot(send, 82);
  await writeFile('screen.jpg', Buffer.from(image, 'base64'), { flag: 'wx', mode: 0o600 });
  for (const box of layout.boxes) {
    for (const key of ['label', 'className', 'source']) box[key] = safeLog(box[key], []);
    if (/pass(word)?|token|secret|credential|[\w-]{28,}/i.test(box.selector)) box.selector = box.tag;
  }
  return JSON.stringify({ ...layout, width, height });
}

async function inspect(cdp, input, share) {
  const { call } = cdp;
  const { browserContextId } = await call('Target.createBrowserContext', { disposeOnDetach: true });
  await call('Browser.setDownloadBehavior', { behavior: 'deny', browserContextId });
  const { targetId } = await call('Target.createTarget', { url: 'about:blank', browserContextId });
  const { sessionId } = await call('Target.attachToTarget', { targetId, flatten: true });
  const send = (method, params = {}) => call(method, params, sessionId);
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Network.enable', { maxPostDataSize: 0 });
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
  await send('Page.setInterceptFileChooserDialog', { enabled: true });
  await send('Fetch.enable');
  const { frameId, errorText } = await send('Page.navigate', { url: input.url });
  if (errorText) throw new Error('browser navigation failed: ' + errorText);
  await ready(send, frameId, cdp.origin);
  share.start(send, frameId);
  const observations = [];
  for (const [index, action] of input.steps.entries()) {
    await share.checkpoint(action.action + ' ' + action.selector, index + 1, index === 0 ? 1350 : 700);
    await ready(send, frameId, cdp.origin);
    const result = await step(send, frameId, action, share);
    if (action.action === 'text' || action.action === 'dom') observations.push(result);
  }
  await ready(send, frameId, cdp.origin);
  await share.checkpoint('Reviewing page', input.steps.length, 2400);
  if (preview) {
    return previewImage(send, frameId, cdp.origin);
  }
  const page = await inPage(send, frameId, snapshot);
  if (!local(page.url, cdp.origin)) throw new Error('blocked cross-origin navigation');
  page.url = safeUrl(page.url);
  const dom = await inPage(send, frameId, tree, 'body') ?? '';
  if (input.screenshot) {
    const data = await screenshot(send, 85);
    await writeFile('screen.jpg', Buffer.from(data, 'base64'), { flag: 'wx', mode: 0o600 });
  }
  return encode({ ...page, width, height, dom, ...cdp.logs, text: observations, blocked_requests: cdp.blocked() });
}

async function ready(send, frameId, origin) {
  await sleep(100);
  for (let i = 0; i < 80; i++) {
    const { frameTree } = await send('Page.getFrameTree');
    if (!local(frameTree.frame.url, origin)) throw new Error('blocked cross-origin navigation');
    const state = await inPage(send, frameId, () => document.readyState);
    if (state !== 'loading') return;
    await sleep(80);
  }
  throw new Error('browser timed out loading the app');
}

async function main() {
  const input = JSON.parse(await text(process.stdin));
  if (input.viewport && !preview) [width, height] = sizes.get(input.viewport) ?? [1080, 720];
  if (!local(input.url)) throw new Error('browser requires a loopback HTTP(S) URL');
  const url = new URL(input.url);
  const browser = launch(url);
  const failure = Promise.withResolvers();
  const exited = new Promise(resolve => {
    browser.once('error', failure.reject);
    browser.once('close', () => {
      failure.reject(new Error('Chrome exited before inspection finished'));
      resolve();
    });
  });
  const cdp = connect(browser, failure.reject, url.origin, input);
  const timedOut = () => failure.reject(new Error('browser timed out'));
  let deadline = setTimeout(timedOut, 28000), extended = false;
  const share = sharing(input, cdp, failure.reject, () => {
    if (extended) return;
    extended = true;
    clearTimeout(deadline);
    deadline = setTimeout(timedOut, 65000);
  });
  try {
    return await Promise.race([inspect(cdp, input, share), failure.promise]);
  } finally {
    clearTimeout(deadline);
    share.close();
    cdp.call('Browser.close').catch(() => {});
    const kill = setTimeout(() => browser.kill('SIGKILL'), 900);
    await exited;
    clearTimeout(kill);
  }
}

try {
  process.stdout.write(await main());
} catch (error) {
  process.stdout.write(safeLog(error.message, []).slice(0, 512));
  process.exitCode = 1;
}
