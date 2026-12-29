// Rebuilds ../mathjax.js.gz and ../fonts.bin, the MathJax that src/math.rs runs.
//
//   cd vendor/mathjax/build && npm ci && node build.mjs && rm -rf node_modules
//
// mathjax.js.gz: entry.js and MathJax bundled into one plain script (with
// faster.mjs's edits, which make it quicker in QuickJS), gzipped.
// fonts.bin: the MathJax New Computer Modern font's on-demand glyph files
// (\mathbb, \mathcal, arrows, ...), turned into plain scripts that call
// globalThis.__mc_font.dynamicSetup, each one gzipped. Layout, repeated:
// u16 name length, name, u32 data length, data (little-endian).
import * as esbuild from 'esbuild';
import fs from 'node:fs';
import zlib from 'node:zlib';
import {faster, hoistRegexes} from './faster.mjs';

const out = '..';
const built = await esbuild.build({
  entryPoints: ['entry.js'], bundle: true, format: 'iife', target: 'es2020',
  minify: true, legalComments: 'none', write: false,
  plugins: [faster],
});
const main = Buffer.from(hoistRegexes(built.outputFiles[0].text));
fs.writeFileSync(`${out}/mathjax.js.gz`, zlib.gzipSync(main, {level: 9}));

const dir = 'node_modules/@mathjax/mathjax-newcm-font/mjs/svg/dynamic';
const parts = [];
let raw = 0;
for (const f of fs.readdirSync(dir).filter((f) => f.endsWith('.js')).sort()) {
  let src = fs.readFileSync(`${dir}/${f}`, 'utf8')
    .replace(/^import .*$/gm, '')
    .replace(/MathJaxNewcmFont\.dynamicSetup\(/g, 'globalThis.__mc_font.dynamicSetup(');
  // The files import V and H (stretch directions) from MathJax.
  src = `(()=>{const V='v',H='h';\n${src}\n})();`;
  src = (await esbuild.transform(src, {minify: true, target: 'es2020'})).code;
  raw += src.length;
  const name = Buffer.from(f.replace(/\.js$/, ''));
  const data = zlib.gzipSync(src, {level: 9});
  const n = Buffer.alloc(2);
  n.writeUInt16LE(name.length);
  const l = Buffer.alloc(4);
  l.writeUInt32LE(data.length);
  parts.push(n, name, l, data);
}
const fonts = Buffer.concat(parts);
fs.writeFileSync(`${out}/fonts.bin`, fonts);
console.log(`mathjax.js ${main.length} bytes (gzipped ${fs.statSync(`${out}/mathjax.js.gz`).size}); fonts ${raw} bytes (fonts.bin ${fonts.length})`);
