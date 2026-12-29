import { execFileSync } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const desktop = fileURLToPath(new URL('../', import.meta.url));
const brand = join(desktop, '../../assets/brand');
const cli = join(desktop, 'node_modules/@tauri-apps/cli/tauri.js');
const icons = join(desktop, 'src-tauri/icons');
const web = join(desktop, 'public');
const variants = ['midnight', 'ember', 'petrol', 'cobalt', 'lilac', 'mint', 'rose', 'graphite', 'fold'];
const staging = await mkdtemp(join(tmpdir(), 'codypendent-icons-'));

function generate(name) {
  const output = join(staging, name);
  const source = name === 'fold' ? join(brand, 'codypendent-icon-master.png') : output + '.png';
  if (name !== 'fold') {
    execFileSync('rsvg-convert', ['-w', '1024', '-h', '1024', '-o', source, join(brand, 'terminal-cat', name + '.svg')]);
  }
  const sizes = name === 'midnight' ? [] : ['--png', '128', '--png', '512'];
  execFileSync(process.execPath, [cli, 'icon', source, '--output', output, ...sizes]);
}

// Tauri emits the same ICNS representations in a different order on each run.
async function stableIcns(source) {
  const data = await readFile(source);
  const chunks = [];
  for (let start = 8; start < data.length;) {
    const size = data.readUInt32BE(start + 4);
    if (size < 8 || start + size > data.length) throw new Error('Invalid ICNS entry');
    chunks.push(data.subarray(start, start + size));
    start += size;
  }
  return Buffer.concat([data.subarray(0, 8), ...chunks.sort(Buffer.compare)]);
}

try {
  for (const name of variants) generate(name);
  const standard = join(staging, 'midnight');
  await mkdir(join(icons, 'variants'), { recursive: true });
  await mkdir(join(web, 'icons'), { recursive: true });
  for (const name of variants) {
    const native = name === 'midnight' ? 'icon.png' : '512x512.png';
    await copyFile(join(staging, name, native), join(icons, 'variants', name + '.png'));
    await copyFile(join(staging, name, '128x128.png'), join(web, 'icons', name + '.png'));
  }
  for (const name of ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.png']) {
    await copyFile(join(standard, name), join(icons, name));
  }
  await writeFile(join(icons, 'icon.icns'), await stableIcns(join(standard, 'icon.icns')));
  await copyFile(join(standard, '128x128.png'), join(web, 'codypendent-mark.png'));
  await copyFile(join(standard, '32x32.png'), join(web, 'codypendent-favicon.png'));
  console.log('Updated the Midnight desktop icon, sidebar mark, favicon and nine icon choices.');
} finally {
  await rm(staging, { recursive: true, force: true });
}
