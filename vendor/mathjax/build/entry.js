// MarkCraft's MathJax: TeX in, SVG out, no browser (src/math.rs runs it).
//
// The same engine, font (New Computer Modern) and TeX packages Typora gets
// from MathJax 4's tex-svg component: the packages it preloads plus every
// one it would autoload. One difference: no "noundefined", so an unknown
// \command is reported as an error instead of being drawn in red.
import {mathjax} from '@mathjax/src/mjs/mathjax.js';
import {TeX} from '@mathjax/src/mjs/input/tex.js';
import {SVG} from '@mathjax/src/mjs/output/svg.js';
import {liteAdaptor} from '@mathjax/src/mjs/adaptors/liteAdaptor.js';
import {RegisterHTMLHandler} from '@mathjax/src/mjs/handlers/html.js';
import {MathJaxNewcmFont} from '@mathjax/mathjax-newcm-font/mjs/svg.js';
import '@mathjax/src/mjs/input/tex/base/BaseConfiguration.js';
import '@mathjax/src/mjs/input/tex/ams/AmsConfiguration.js';
import '@mathjax/src/mjs/input/tex/newcommand/NewcommandConfiguration.js';
import '@mathjax/src/mjs/input/tex/textmacros/TextMacrosConfiguration.js';
import '@mathjax/src/mjs/input/tex/action/ActionConfiguration.js';
import '@mathjax/src/mjs/input/tex/amscd/AmsCdConfiguration.js';
import '@mathjax/src/mjs/input/tex/bbox/BboxConfiguration.js';
import '@mathjax/src/mjs/input/tex/boldsymbol/BoldsymbolConfiguration.js';
import '@mathjax/src/mjs/input/tex/braket/BraketConfiguration.js';
import '@mathjax/src/mjs/input/tex/bussproofs/BussproofsConfiguration.js';
import '@mathjax/src/mjs/input/tex/cancel/CancelConfiguration.js';
import '@mathjax/src/mjs/input/tex/color/ColorConfiguration.js';
import '@mathjax/src/mjs/input/tex/enclose/EncloseConfiguration.js';
import '@mathjax/src/mjs/input/tex/extpfeil/ExtpfeilConfiguration.js';
import '@mathjax/src/mjs/input/tex/html/HtmlConfiguration.js';
import '@mathjax/src/mjs/input/tex/mhchem/MhchemConfiguration.js';
import '@mathjax/src/mjs/input/tex/unicode/UnicodeConfiguration.js';
import '@mathjax/src/mjs/input/tex/verb/VerbConfiguration.js';

// The font's extra glyph files (\mathbb, \mathcal, arrows, ...) load on first
// use: __mc_font_file(name), from Rust, returns the file's script.
globalThis.__mc_font = MathJaxNewcmFont;
mathjax.asyncLoad = (name) => {
  const file = String(name).replace(/^.*\//, '').replace(/\.js$/, '');
  const src = globalThis.__mc_font_file(file);
  if (typeof src !== 'string') throw new Error(`MathJax has no file ${name}`);
  (0, eval)(src);
  return {};
};

const adaptor = liteAdaptor();
RegisterHTMLHandler(adaptor);
const tex = new TeX({
  packages: ['base', 'ams', 'newcommand', 'textmacros', 'action', 'amscd', 'bbox', 'boldsymbol', 'braket',
    'bussproofs', 'cancel', 'color', 'enclose', 'extpfeil', 'html', 'mhchem', 'unicode', 'verb'],
  // Hand mistakes to the caller instead of drawing them.
  formatError: (jax, err) => { throw err; },
});
// Inline math stays one picture (in a browser MathJax 4 may split it into
// pieces to wrap at the end of a line).
const svg = new SVG({fontData: MathJaxNewcmFont, fontCache: 'local', linebreaks: {inline: false}});
const doc = mathjax.document('', {InputJax: tex, OutputJax: svg});

// One equation as <svg> text (sized in ex, coloured currentColor). Returns
// "\u0000retry" when a font file had to be loaded first: the caller runs the
// pending jobs and calls again. Throws an Error for bad TeX.
globalThis.__mc_render = (source, display) => {
  try {
    const node = doc.convert(String(source), {display: !!display, em: 16, ex: 8, containerWidth: 1280});
    return adaptor.outerHTML(adaptor.firstChild(node));
  } catch (err) {
    if (err && err.retry) return '\u0000retry';
    throw new Error(err && err.message ? err.message : String(err));
  }
};
