/** Measure the production entry and all its static JS imports, once per file. */
import { gzipSync } from 'node:zlib';
import { build } from 'vite';

const buildResult = await build({ logLevel: 'error', build: { write: false } });
const chunks = [buildResult].flat().flatMap(result => result.output)
  .filter(item => item.type === 'chunk');
const byName = new Map(chunks.map(chunk => [chunk.fileName, chunk]));
const startup = new Set(chunks.filter(chunk => chunk.isEntry));
if (!startup.size) throw new Error('No production JavaScript entry found');

// Newly added members of a Set are visited by for...of. Dynamic imports
// are intentionally excluded until the user opens the corresponding feature.
for (const chunk of startup) {
  for (const name of chunk.imports) {
    const dependency = byName.get(name);
    if (!dependency) throw new Error(`Missing static import ${name}`);
    startup.add(dependency);
  }
}
let bytes = 0;
let gzip = 0;
for (const { fileName, code } of startup) {
  const size = Buffer.byteLength(code);
  console.log(`${fileName}  ${size} bytes`);
  bytes += size;
  gzip += gzipSync(code).length;
}
console.log(`Startup JS: ${bytes} bytes (${gzip} gzip)`);
