// Makes MathJax quicker in Boa, the JavaScript engine src/math.rs runs it in,
// without changing what it draws.
//
// Boa interprets, so some JavaScript that browsers make free costs a lot here:
// a regex literal is compiled again every time it's reached, and every
// for-of, [a, b] = c and f(...args) builds an iterator plus an object per step.
// MathJax does thousands of those per equation. build.mjs rewrites them, as it
// bundles, into plain loops, indexes and calls that do the same thing.
//
// Each edit must match MathJax's source exactly the number of times given, so
// a new MathJax version stops the build instead of quietly losing an edit. The
// general rewrites at the end are counted too (see expected).

/** [file, how many matches, text to find, replacement] */
const edits = [
  // Making nodes, wrappers and stack items.
  ['core/Tree/Factory.js', 1,
    `return (this.node[kind] || this.node[this.defaultKind])(...args);`,
    `const make = this.node[kind] || this.node[this.defaultKind];
        switch (args.length) {
            case 0: return make();
            case 1: return make(args[0]);
            case 2: return make(args[0], args[1]);
            default: return make(...args);
        }`],
  ['core/Tree/Factory.js', 1,
    `return new KIND(this, ...args);`,
    `switch (args.length) {
                case 0: return new KIND(this);
                case 1: return new KIND(this, args[0]);
                case 2: return new KIND(this, args[0], args[1]);
                default: return new KIND(this, ...args);
            }`],
  ['core/Tree/WrapperFactory.js', 1,
    `return this.create(node.kind, node, ...args);`,
    `return args.length === 1 ? this.create(node.kind, node, args[0]) : this.create(node.kind, node, ...args);`],
  ['core/Tree/Node.js', 1,
    `for (const child of children) {
            this.appendChild(child);
        }`,
    `for (let i = 0; i < children.length; i++) {
            this.appendChild(children[i]);
        }`],
  ['input/tex/NodeFactory.js', 1,
    `const node = func(this, rest[0], ...rest.slice(1));`,
    `let node;
        switch (rest.length) {
            case 1: node = func(this, rest[0]); break;
            case 2: node = func(this, rest[0], rest[1]); break;
            case 3: node = func(this, rest[0], rest[1], rest[2]); break;
            case 4: node = func(this, rest[0], rest[1], rest[2], rest[3]); break;
            default: node = func(this, rest[0], ...rest.slice(1));
        }`],

  // Looking up characters and \\commands.
  ['input/tex/MapHandler.js', 4,
    `for (const { item: map } of this._configuration) {`,
    `for (let i = 0, items = this._configuration.items; i < items.length; i++) {
            const map = items[i].item;`],
  ['input/tex/TokenMap.js', 5, `    parse([env, token]) {`, `    parse(input) {
        const env = input[0];
        const token = input[1];`],
  ['input/tex/TokenMap.js', 1,
    `    contains(token) {
        return this._regExp.test(token);
    }`,
    `    parse(input) {
        const token = input[1];
        const parser = this.contains(token) ? this.parser : null;
        return parser && token ? parseResult(parser(input[0], token)) : null;
    }
    contains(token) {
        return this._regExp.test(token);
    }`],
  ['input/tex/TokenMap.js', 2, `const parser = this.parserFor(token);
        if (`, `const parser = macro ? this.parserFor(token) : null;
        if (`],
  ['input/tex/TokenMap.js', 1,
    `return parseResult(parser(env, macro.token, ...macro.args));`,
    `const args = macro.args;
        return parseResult(args.length === 0 ? parser(env, macro.token)
            : args.length === 1 ? parser(env, macro.token, args[0])
                : parser(env, macro.token, ...args));`],
  ['input/tex/TokenMap.js', 1,
    `const result = parser(env, '\\\\' + macro.token, ...macro.args);`,
    `const args = macro.args;
        const result = args.length === 0 ? parser(env, '\\\\' + macro.token)
            : args.length === 1 ? parser(env, '\\\\' + macro.token, args[0])
                : parser(env, '\\\\' + macro.token, ...args);`],
  ['input/tex/Stack.js', 1,
    `for (const node of args) {`,
    `for (let i = 0; i < args.length; i++) {
            const node = args[i];`],
  ['input/tex/Stack.js', 1,
    `const [top, success] = this.stack.length
                ? this.Top().checkItem(item)
                : [null, true];`,
    `const checked = this.stack.length ? this.Top().checkItem(item) : null;
            const top = checked ? checked[0] : null;
            const success = checked ? checked[1] : true;`],
  ['util/FunctionList.js', 1,
    `for (const item of this) {
            const result = item.item(...data);`,
    `for (let i = 0, items = this.items; i < items.length; i++) {
            const item = items[i];
            const result = data.length === 1 ? item.item(data[0]) : item.item(...data);`],
  ['core/MmlTree/MmlNode.js', 1, `const [node, value] = attributes[key];`,
    `const node = attributes[key][0];
                const value = attributes[key][1];`],

  // Building the SVG and writing it out.
  ['adaptors/lite/Element.js', 1,
    `constructor(kind, attributes = {}, children = []) {
        this.kind = kind;
        this.attributes = Object.assign({}, attributes);
        this.children = [...children];
        for (const child of this.children) {
            child.parent = this;
        }`,
    `constructor(kind, attributes = null, children = null) {
        this.kind = kind;
        this.attributes = attributes ? Object.assign({}, attributes) : {};
        this.children = children ? children.slice() : [];
        for (let i = 0; i < this.children.length; i++) {
            this.children[i].parent = this;
        }`],
  ['adaptors/liteAdaptor.js', 1, `return [...node.children];`, `return node.children.slice();`],
  ['core/DOMAdaptor.js', 1,
    `this.setAttributes(node, def);
        for (const child of children) {
            this.append(node, child);
        }`,
    `if ('style' in def || 'properties' in def) {
            this.setAttributes(node, def);
        }
        else {
            const names = Object.keys(def);
            for (let i = 0; i < names.length; i++) {
                const value = def[names[i]];
                node.attributes[names[i]] = typeof value === 'string' ? value : String(value);
            }
        }
        for (let i = 0; i < children.length; i++) {
            this.append(node, children[i]);
        }`],
  ['adaptors/lite/Parser.js', 1,
    `    serialize(adaptor, node, xml = false) {`,
    `    serialize(adaptor, node, xml = false) {
        return xml ? this.serializeXML(adaptor, node, xml) : this.serializeHTML(adaptor, node);
    }
    serializeHTML(adaptor, node) {
        const tag = node.kind;
        const attributes = node.attributes;
        const names = Object.keys(attributes);
        let html = '<' + tag;
        for (let i = 0; i < names.length; i++) {
            html += ' ' + names[i] + '="' + this.protectAttribute(attributes[names[i]], false) + '"';
        }
        html += '>';
        if (this.constructor.SELF_CLOSING[tag]) {
            return html;
        }
        if (Object.hasOwn(this.constructor.PCDATA, tag)) {
            return html + this.serializeInner(adaptor, node, false) + '</' + tag + '>';
        }
        const children = node.children;
        for (let i = 0; i < children.length; i++) {
            const child = children[i];
            const kind = child.kind;
            html += kind === '#text' ? this.protectHTML(child.value)
                : kind === '#comment' ? child.value
                    : this.serializeHTML(adaptor, child);
        }
        return html + '</' + tag + '>';
    }
    serializeXML(adaptor, node, xml) {`],
  ['adaptors/lite/Parser.js', 1,
    `text = text.replace(/&/g, '&amp;').replace(/"/g, '&quot;');`,
    `if (text.includes('&')) {
            text = text.replace(/&/g, '&amp;');
        }
        if (text.includes('"')) {
            text = text.replace(/"/g, '&quot;');
        }`],
  ['output/svg/Wrapper.js', 1,
    `for (const i of parents.keys()) {`,
    `for (let i = 0; i < parents.length; i++) {`],
  ['output/common.js', 1,
    `return m.toFixed(n).replace(/\\.?0+$/, '');`,
    `const digits = m.toFixed(n);
        return digits.endsWith('0') ? digits.replace(/\\.?0+$/, '') : digits;`],

  // Small functions called for every node.
  ['core/Tree/Node.js', 1,
    `return this.factory.nodeIsKind(this, kind);`,
    `return this instanceof this.factory.nodeMap.get(kind);`],
  ['core/MmlTree/Attributes.js', 1,
    `for (const name of names) {
            values[name] = this.get(name);
        }`,
    `for (let i = 0; i < names.length; i++) {
            values[names[i]] = this.get(names[i]);
        }`],
  ['input/tex/FilterUtil.js', 1,
    `const keep = new Set((mml.getProperty('keep-attrs') || '').split(/ /));`,
    `const attrs = mml.getProperty('keep-attrs');
            const keep = attrs ? new Set(attrs.split(/ /)) : null;`],
  ['input/tex/FilterUtil.js', 1, `if (!keep.has(key) &&`, `if (!(keep && keep.has(key)) &&`],
  ['input/tex/TexParser.js', 1,
    `(tex.match(/(?:^|[^\\\\])(?:\\\\\\\\)*\\\\\\s+$/) ? ' ' : '')`,
    `(tex.includes('\\\\') && tex.match(/(?:^|[^\\\\])(?:\\\\\\\\)*\\\\\\s+$/) ? ' ' : '')`],
  ['util/string.js', 1,
    `return Array.from(text).map((c) => c.codePointAt(0));`,
    `return text.length === 1 ? [text.charCodeAt(0)] : Array.from(text).map((c) => c.codePointAt(0));`],
];

/** The edits above, plus the loops over arrays that every file has. */
export const faster = {
  name: 'faster-in-boa',
  setup(build) {
    const left = new Set(edits);
    const found = {};
    build.onLoad({filter: /[\\/]@mathjax[\\/]src[\\/]mjs[\\/].*\.js$/}, async ({path}) => {
      const {readFile} = await import('node:fs/promises');
      const file = path.replace(/\\/g, '/').replace(/^.*\/@mathjax\/src\/mjs\//, '');
      let code = await readFile(path, 'utf8');
      for (const edit of edits) {
        const [name, times, from, to] = edit;
        if (name !== file) continue;
        const parts = code.split(from);
        if (parts.length !== times + 1) {
          throw new Error(`faster.mjs: ${parts.length - 1} matches, not ${times}, in ${file} for:\n${from}`);
        }
        code = parts.join(to);
        left.delete(edit);
      }
      const passesOn = /^(output\/(common|svg)\/Wrapper|core\/MmlTree\/Mml)/.test(file);
      if (passesOn) code = plainArguments(code, found);
      // core/Tree has the classes those files' classes are built on.
      if (passesOn || file.startsWith('core/Tree/')) checkArguments(code, file);
      return {contents: plainLoops(code, found), loader: 'js'};
    });
    build.onEnd(() => {
      if (left.size) throw new Error(`faster.mjs: not used: ${[...left].map((e) => e[0]).join(', ')}`);
      checkCounts(found, ['loops', 'constructor()', 'constructor(...args)']);
    });
  },
};

/**
 * How many times each general rewrite below must match in the whole bundle. If
 * a new MathJax version changes one, look at what it matches now before
 * changing the number.
 */
const expected = {
  'loops': 71,
  'constructor()': 24,
  'constructor(...args)': 4,
  'regexes made once': 205,
  'one-character splits': 23,
  'sticky regexes': 0,
};

function checkCounts(found, names) {
  const wrong = names.filter((name) => (found[name] ?? 0) !== expected[name])
    .map((name) => `${found[name] ?? 0} matches, not ${expected[name]}, for ${name}`);
  if (wrong.length) throw new Error(`faster.mjs: ${wrong.join('; ')}`);
}

/** Like code.replace(pattern, to), adding the number of matches to found[name]. */
function replaceCounted(code, pattern, to, found, name) {
  found[name] = (found[name] ?? 0) + [...code.matchAll(pattern)].length;
  return code.replace(pattern, to);
}

/** for-of over a node's children or an object's keys (always arrays), as counting loops. */
function plainLoops(code, found) {
  return replaceCounted(code, /for \((?:const|let) (\w+) of (this\.childNodes|Object\.keys\([\w.]+\)|\w+\.getExplicitNames\(\))\) \{/g,
    'for (let $i = 0, $list = $2; $i < $list.length; $i++) { const $1 = $list[$i];', found, 'loops');
}

/** Constructors that pass on all their arguments: checkArguments makes sure that three are enough. */
function plainArguments(code, found) {
  const to = 'constructor(a, b, c) {$1super(a, b, c);';
  code = replaceCounted(code, /constructor\(\) \{(\s+)super\(\.\.\.arguments\);/g, to, found, 'constructor()');
  return replaceCounted(code, /constructor\(\.\.\.args\) \{(\s+)super\(\.\.\.args\);/g, to, found, 'constructor(...args)');
}

/**
 * Stops the build if a constructor in a file plainArguments has rewritten, or
 * in the classes those build on, could use more than the three arguments it
 * passes on: a fourth would be lost without an error.
 */
function checkArguments(code, file) {
  const stop = (what) => {
    throw new Error(`faster.mjs: plainArguments passes on 3 arguments, but ${file} has ${what}`);
  };
  if (/\barguments\b/.test(code)) stop('a use of "arguments" that it does not rewrite');
  for (const {0: call, index} of code.matchAll(/\b(?:constructor|super)\(/g)) {
    let depth = 1, commas = 0, end = index + call.length;
    for (; depth && end < code.length; end++) {
      if ('([{'.includes(code[end])) depth++;
      else if (')]}'.includes(code[end])) depth--;
      else if (code[end] === ',' && depth === 1) commas++;
    }
    const text = code.slice(index, end);
    if (commas > 2 || text.startsWith('...', call.length) || /,\s*\.\.\./.test(text)) stop(text);
  }
}

/**
 * Regex literals handed straight to a string method, made once when MathJax
 * loads. Those methods start from the beginning of the text each time, so
 * sharing a regex can't change what it matches.
 */
export function hoistRegexes(code) {
  const start = '(()=>{';
  if (!code.startsWith(start) || code.includes('$re')) throw new Error('faster.mjs: the bundle looks different');
  const names = new Map();
  const found = {};
  const count = (name) => { found[name] = (found[name] ?? 0) + 1; };
  const literal = /(\.(?:replace|match|split|search)\()(\/(?![*\/])(?:[^\/\\\[\n]|\\.|\[(?:[^\]\\\n]|\\.)*\])+\/[a-z]*)(?=[,)])/g;
  const body = code.slice(start.length).replace(literal, (all, call, regex) => {
    // split makes its own copy of a regex, so give it plain text where that's the same.
    const char = /^\/([ ,;])\/$/.exec(regex);
    if (call === '.split(' && char) {
      count('one-character splits');
      return `${call}"${char[1]}"`;
    }
    if (/\/[a-z]*y[a-z]*$/.test(regex)) { // a sticky regex remembers where it stopped
      count('sticky regexes');
      return all;
    }
    count('regexes made once');
    if (!names.has(regex)) names.set(regex, `$re${names.size}`);
    return call + names.get(regex);
  });
  checkCounts(found, ['regexes made once', 'one-character splits', 'sticky regexes']);
  return `${start}var ${[...names].map(([regex, name]) => `${name}=${regex}`).join(',')};${body}`;
}
