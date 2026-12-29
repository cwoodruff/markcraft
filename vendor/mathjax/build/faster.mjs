// Makes MathJax quicker in QuickJS, the JavaScript engine src/math.rs runs it
// in, without changing what it draws.
//
// QuickJS interprets, so some JavaScript that browsers make free costs a lot
// here, such as making a regex each time its literal is reached, and for-of,
// [a, b] = c and f(...args), which go through an iterator. (These edits were
// chosen for Boa, the engine until 1.2.6. In QuickJS they save about a third.)
// MathJax does thousands of those per equation. build.mjs rewrites them, as it
// bundles, into plain loops, indexes and calls that do the same thing.
//
// A few edits at the end of the list are for something else: they tell
// src/math.rs what an equation defines.
//
// Each edit must match MathJax's source exactly the number of times given, so
// a new MathJax version stops the build instead of quietly losing an edit. The
// general rewrites at the end are counted too (see expected).

/** [file, how many matches, text to find, replacement] */
const edits = [
  // Making nodes, wrappers and stack items.
  ['core/Tree/Factory.js', 1,
    `return (this.node[kind] || this.node[this.defaultKind])(...args);`,
    `const KIND = this.nodeMap.get(kind);
        if (KIND !== undefined) {
            switch (args.length) {
                case 0: return new KIND(this);
                case 1: return new KIND(this, args[0]);
                case 2: return new KIND(this, args[0], args[1]);
            }
        }
        const make = this.node[kind] || this.node[this.defaultKind];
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
                attributes[names[i]] = typeof value === 'string' ? value : String(value);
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
            const value = attributes[names[i]];
            html += ' ' + names[i] + '="' + (typeof value === 'string' && !value.includes('&') && !value.includes('"')
                ? value : this.protectAttribute(value, false)) + '"';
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
        let end = digits.length;
        if (digits.charCodeAt(end - 1) !== 48) return digits;
        do end--; while (digits.charCodeAt(end - 1) === 48);
        return digits.slice(0, digits.charCodeAt(end - 1) === 46 ? end - 1 : end);`],

  // Objects made for every node. A constructor that sets a dozen fields looks
  // through every parent class for each one; one object literal doesn't. A
  // base class may return the object its subclasses go on to fill in.
  ['core/Tree/Wrapper.js', 1,
    `        this.factory = factory;
        this.node = node;`,
    `        const jax = factory.jax;
        return {
            __proto__: new.target.prototype, factory, node, jax, adaptor: jax.adaptor, parent: null, childNodes: null,
            dom: null, removedStyles: null, styles: null, styleData: null, variant: '', bboxComputed: false,
            _breakCount: -1, lineBBox: null, stretch: null, font: jax.font, bbox: null, dx: 0, utext: '',
        };`],
  ['output/common/Wrapper.js', 1,
    `        this.parent = null;
        this.dom = null;
        this.removedStyles = null;
        this.styles = null;
        this.styleData = null;
        this.variant = '';
        this.bboxComputed = false;
        this._breakCount = -1;
        this.lineBBox = [];
        this.stretch = NOSTRETCH;
        this.font = null;
        this.parent = parent;
        this.font = factory.jax.font;`,
    `        this.lineBBox = [];
        this.stretch = NOSTRETCH;
        this.parent = parent;`],
  ['output/svg/Wrapper.js', 1, `        this.dx = 0;
        this.utext = '';`, ``],
  ['util/BBox.js', 1, `return new BBox({ h: 0, d: 0, w: 0 });`,
    `return {
            __proto__: BBox.prototype,
            w: 0, h: 0, d: 0, L: 0, R: 0, ic: 0, oc: 0, sk: 0, dx: 0, scale: 1, rscale: 1, pwidth: '',
        };`],
  ['util/BBox.js', 1,
    `        this.w = def.w || 0;
        this.h = 'h' in def ? def.h : -BIGDIMEN;
        this.d = 'd' in def ? def.d : -BIGDIMEN;
        this.L = this.R = this.ic = this.oc = this.sk = this.dx = 0;
        this.scale = this.rscale = 1;
        this.pwidth = '';`,
    `        return {
            __proto__: new.target.prototype,
            w: def.w || 0, h: 'h' in def ? def.h : -BIGDIMEN, d: 'd' in def ? def.d : -BIGDIMEN,
            L: 0, R: 0, ic: 0, oc: 0, sk: 0, dx: 0, scale: 1, rscale: 1, pwidth: '',
        };`],
  ['core/Tree/Node.js', 1,
    `        this.factory = factory;
        this.parent = null;
        this.properties = {};
        this.childNodes = [];
        for (const name of Object.keys(properties)) {
            this.setProperty(name, properties[name]);
        }
        if (children.length) {
            this.setChildren(children);
        }`,
    `        const node = {
            __proto__: new.target.prototype, factory, parent: null, properties: {}, childNodes: [],
            prevClass: null, prevLevel: null, texclass: null,
        };
        for (const name of Object.keys(properties)) {
            node.setProperty(name, properties[name]);
        }
        if (children.length) {
            node.setChildren(children);
        }
        return node;`],
  ['core/MmlTree/MmlNode.js', 1,
    `        this.prevClass = null;
        this.prevLevel = null;
        this.texclass = null;
        if`, `        if`],
  ['core/MmlTree/Attributes.js', 1,
    `        this.global = global;
        this.defaults = Object.create(global);
        this.inherited = Object.create(this.defaults);
        this.attributes = Object.create(this.inherited);
        Object.assign(this.defaults, defaults);`,
    `        const own = { __proto__: global, ...defaults };
        const inherited = { __proto__: own };
        return { __proto__: new.target.prototype, global, defaults: own, inherited, attributes: { __proto__: inherited } };`],
  ['input/tex/StackItem.js', 1,
    `        this._nodes = _nodes;
        this.startStr = '';
        this.startI = 0;
        this.stopI = 0;`,
    `        return {
            __proto__: new.target.prototype, _nodes, startStr: '', startI: 0, stopI: 0,
            factory: null, global: null, _properties: null,
        };`],
  ['adaptors/lite/Element.js', 1,
    `        this.kind = kind;
        this.attributes = attributes ? Object.assign({}, attributes) : {};
        this.children = children ? children.slice() : [];
        for (let i = 0; i < this.children.length; i++) {
            this.children[i].parent = this;
        }
        this.styles = null;`,
    `        const element = {
            __proto__: new.target.prototype, kind,
            attributes: attributes ? Object.assign({}, attributes) : {},
            children: children ? children.slice() : [], styles: null, parent: undefined,
        };
        for (let i = 0; i < element.children.length; i++) {
            element.children[i].parent = element;
        }
        return element;`],

  // Lengths, numbers and long chains of small calls.
  ['util/lengths.js', 1, `export function length2em(length, size`,
    `// What each length says, once read: the same few come up all the time.
const lengths = new Map();
function readLength(length) {
    let read = lengths.get(length);
    if (read === undefined) {
        const match = length.match(/^\\s*([-+]?(?:\\.\\d+|\\d+(?:\\.\\d*)?))?(pt|em|ex|mu|px|pc|in|mm|cm|%)?/);
        read = !match || match[0] === '' ? null : { m: parseFloat(match[1] || '1'), unit: match[2] };
        if (lengths.size >= 1000) lengths.clear();
        lengths.set(length, read);
    }
    return read;
}
export function length2em(length, size`],
  ['util/lengths.js', 1,
    `    const match = length.match(/^\\s*([-+]?(?:\\.\\d+|\\d+(?:\\.\\d*)?))?(pt|em|ex|mu|px|pc|in|mm|cm|%)?/);
    if (!match || match[0] === '') {
        return size;
    }
    const m = parseFloat(match[1] || '1');
    const unit = match[2];`,
    `    const read = readLength(length);
    if (!read) {
        return size;
    }
    const m = read.m;
    const unit = read.unit;`],
  ['output/common/Wrapper.js', 1,
    `const factor = lookup(length, { medium: 1, thin: 2 / 3, thick: 5 / 3 }, 0);`,
    `const factor = length === 'medium' ? 1 : length === 'thin' ? 2 / 3 : length === 'thick' ? 5 / 3 : 0;`],
  ['core/MmlTree/Attributes.js', 1,
    `return this.hasExplicit(name) ? this.attributes[name] : undefined;`,
    `const attributes = this.attributes;
        return Object.hasOwn(attributes, name) ? attributes[name] : undefined;`],
  ['output/svg/Wrapper.js', 1,
    `return this.jax.svg(type, def, content);`,
    `return this.adaptor.node(type, def, content, SVGNS);`],
  ['output/svg/Wrapper.js', 1, `import { XLINKNS } from '../svg.js';`, `import { SVGNS, XLINKNS } from '../svg.js';`],
  ['core/DOMAdaptor.js', 1, `const node = this.create(kind, ns);`,
    `const node = this.create(kind, ns);
        const attributes = node.attributes;`],
  ['output/svg/Wrapper.js', 1,
    `this.dom = parents.map((_parent) => this.svg('g', { 'data-mml-node': this.node.kind }));`,
    `if (parents.length === 1) {
            const g = this.adaptor.node('g', { 'data-mml-node': this.node.kind }, [], SVGNS);
            this.dom = [g];
            if (!this.node.attributes.get('href')) {
                this.adaptor.append(parents[0], g);
                return this.dom;
            }
        }
        else {
            this.dom = parents.map((_parent) => this.svg('g', { 'data-mml-node': this.node.kind }));
        }`],
  ['output/svg/Wrapper.js', 1, `const [, , w, data] = this.getVariantChar(variant, n);`,
    `const char = this.getVariantChar(variant, n);
        const w = char[2];
        const data = char[3];`],
  ['output/common/Wrappers/TextNode.js', 1, `const [h, d, w, data] = this.getVariantChar(variant, chars[i]);`,
    `const char = this.getVariantChar(variant, chars[i]);
                    const h = char[0];
                    const d = char[1];
                    const w = char[2];
                    const data = char[3];`],
  ['output/svg/Wrappers/TextNode.js', 1, `for (const n of chars) {`,
    `for (let i = 0; i < chars.length; i++) {
                        const n = chars[i];`],
  ['output/common/Wrapper.js', 1,
    `chars = chars.map((n) => {`,
    `if (chars.length === 1) {
                const found = map[chars[0]];
                const smp = found && found[3] && found[3].smp;
                return smp ? [smp] : chars;
            }
            chars = chars.map((n) => {`],
  ['output/common/LineBBox.js', 1,
    `        const nbox = new this();
        Object.assign(nbox, bbox);
        nbox.lineLeading = leading;`,
    `        const nbox = { __proto__: this.prototype, indentData: null, isFirst: false, originalL: 0, ...bbox, lineLeading: leading };`],
  ['input/tex/Stack.js', 1,
    `NodeUtil.isNode(node)`, `(node instanceof AbstractMmlNode || node instanceof AbstractMmlEmptyNode)`],
  ['input/tex/Stack.js', 1, `import NodeUtil from './NodeUtil.js';`,
    `import { AbstractMmlNode, AbstractMmlEmptyNode } from '../../core/MmlTree/MmlNode.js';`],
  ['core/MmlTree/MmlNode.js', 1,
    `        const defaults = this.attributes.getAllDefaults();
        for (const key of Object.keys(attributes)) {`,
    `        const defaults = this.attributes.defaults;
        const inherited = this.attributes.inherited;
        const kind = this.kind;
        const noInherit = AbstractMmlNode.noInherit;
        const always = AbstractMmlNode.alwaysInherit;
        const stop = AbstractMmlNode.stopInherit[kind];
        for (const key of Object.keys(attributes)) {`],
  ['core/MmlTree/MmlNode.js', 1, `Object.hasOwn(AbstractMmlNode.alwaysInherit, key)`, `Object.hasOwn(always, key)`],
  ['core/MmlTree/MmlNode.js', 1,
    `if (!((_b = (_a = AbstractMmlNode.noInherit[node]) === null || _a === void 0 ? void 0 : _a[this.kind]) === null || _b === void 0 ? void 0 : _b[key])) {
                    this.attributes.setInherited(key, value);
                }`,
    `_a = noInherit[node];
                _b = _a && _a[kind];
                if (!(_b && _b[key])) {
                    inherited[key] = value;
                }`],
  ['core/MmlTree/MmlNode.js', 1,
    `if ((_c = AbstractMmlNode.stopInherit[this.kind]) === null || _c === void 0 ? void 0 : _c[key]) {`,
    `if (stop && stop[key]) {`],

  ['core/Tree/NodeFactory.js', 1, `return this.node[kind](properties, children);`,
    `const KIND = this.nodeMap.get(kind);
        return KIND === undefined ? this.node[kind](properties, children) : new KIND(this, properties, children);`],
  ['adaptors/liteAdaptor.js', 1,
    `name = ns.replace(/.*\\//, '') + ':' + name.replace(/^.*:/, '');`,
    `name = (ns === XLINKNS ? 'xlink' : ns.replace(/.*\\//, '')) + ':' + (name.includes(':') ? name.replace(/^.*:/, '') : name);`],
  ['adaptors/liteAdaptor.js', 1, `export class LiteBase extends`,
    `const XLINKNS = 'http://www.w3.org/1999/xlink';
export class LiteBase extends`],
  ['input/tex/StackItem.js', 1, `this._nodes.push(...nodes);`,
    `for (let i = 0; i < nodes.length; i++) {
            this._nodes.push(nodes[i]);
        }`],
  ['input/tex/StackItem.js', 1, `return this.factory.configuration.nodeFactory.create(kind, ...rest);`,
    `const factory = this.factory.configuration.nodeFactory;
        return rest.length === 3 ? factory.create(kind, rest[0], rest[1], rest[2]) : factory.create(kind, ...rest);`],
  ['input/tex/TexParser.js', 1, `const node = this.configuration.nodeFactory.create(kind, ...rest);`,
    `const factory = this.configuration.nodeFactory;
        const node = rest.length === 3 ? factory.create(kind, rest[0], rest[1], rest[2])
            : rest.length === 2 ? factory.create(kind, rest[0], rest[1]) : factory.create(kind, ...rest);`],
  ['input/tex/TexParser.js', 1, `return !!this.string.charAt(this.i).match(/\\s/);`,
    `const c = this.string.charCodeAt(this.i);
        return c < 128 ? c === 32 || (c >= 9 && c <= 13) : !!this.string.charAt(this.i).match(/\\s/);`],
  ['input/tex/ParseOptions.js', 1,
    `for (const node of list) {
            if (this.inTree(node)) {`,
    `for (let i = 0; i < list.length; i++) {
            const node = list[i];
            if (this.inTree(node)) {`],
  ['core/Tree/Node.js', 1,
    `for (const name of names) {
            delete this.properties[name];
        }`,
    `for (let i = 0; i < names.length; i++) {
            delete this.properties[names[i]];
        }`],
  ['input/tex/bussproofs/BussproofsUtil.js', 1, `x.match(prefix_pattern)`, `x.startsWith(property_prefix)`],
  ['output/svg/Wrappers/mrow.js', 1,
    `for (const dom of child.dom) {`,
    `for (let j = 0; j < child.dom.length; j++) {
                        const dom = child.dom[j];`],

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

// Everything MathJax remembers from one equation to the next goes through one
// of these edits, which say so to src/math.rs: \newcommand, \def, \let and the
// like, colours, labels, and the sizes and fonts given to \unicode. math.rs uses
// it to put them back when MathJax had to be started again. __mc_defined(what,
// changed) is math.rs's; it returns true to have the equation stop there.
// They change nothing about speed or drawing.
edits.push(
  ['input/tex/Token.js', 1, `export class Token {`,
    `function same(a, b) {
    if (a === b) return true;
    if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
    const type = Object.getPrototypeOf(a);
    if (type !== Object.getPrototypeOf(b)) return false;
    if (type !== Object.prototype && type !== Array.prototype && type !== Token.prototype && type !== Macro.prototype) return false;
    const names = Object.keys(a);
    return names.length === Object.keys(b).length && names.every((name) => Object.hasOwn(b, name) && same(a[name], b[name]));
}
export function defined(what, before, now) {
    if (globalThis.__mc_defined(what, !same(before, now))) throw new Error('stop');
}
export function define(map, name, token) {
    const before = map.lookup(name);
    map.add(name, token);
    defined(map.name + ' ' + name, before, token);
}
export function forget(map, name) {
    const before = map.lookup(name);
    map.remove(name);
    defined(map.name + ' ' + name, before, undefined);
}
export class Token {`],
  ['input/tex/newcommand/NewcommandUtil.js', 1, `import { Macro, Token } from '../Token.js';`,
    `import { Macro, Token, define, forget } from '../Token.js';`],
  ['input/tex/newcommand/NewcommandUtil.js', 1, `macros.remove(name);`, `forget(macros, name);`],
  ['input/tex/newcommand/NewcommandUtil.js', 1, `macros.remove(cs);`, `forget(macros, cs);`],
  ['input/tex/newcommand/NewcommandUtil.js', 1, `delims.remove(cs);`, `forget(delims, cs);`],
  ['input/tex/newcommand/NewcommandUtil.js', 2, `macros.add(cs, `, `define(macros, cs, `],
  ['input/tex/newcommand/NewcommandUtil.js', 2, `delims.add(cs, `, `define(delims, cs, `],
  ['input/tex/newcommand/NewcommandUtil.js', 1, `envs.add(env, `, `define(envs, env, `],
  ['input/tex/color/ColorUtil.js', 1, `this.userColors.set(name, normalized);`,
    `const before = this.userColors.get(name);
        this.userColors.set(name, normalized);
        defined('color ' + name, before, normalized);`],
  ['input/tex/color/ColorUtil.js', 1, `import TexError from '../TexError.js';`,
    `import TexError from '../TexError.js';
import { defined } from '../Token.js';`],
  ['input/tex/Tags.js', 1, `        Object.assign(this.allLabels, this.labels);`,
    `        const text = (label) => label && label.tag + ' ' + label.id;
        Object.keys(this.labels).forEach((name) => {
            const before = this.allLabels[name];
            this.allLabels[name] = this.labels[name];
            defined('label ' + name, text(before), text(this.labels[name]));
        });`],
  ['input/tex/Tags.js', 1, `import TexParser from './TexParser.js';`,
    `import TexParser from './TexParser.js';
import { defined } from './Token.js';`],
  ['input/tex/unicode/UnicodeConfiguration.js', 1, `        const variant = parser.stack.env.font;`,
    `        if (HDsplit || font) {
            if (font) UnicodeCache[N][2] = font;
            defined('unicode ' + N, before, UnicodeCache[N].join());
        }
        const variant = parser.stack.env.font;`],
  ['input/tex/unicode/UnicodeConfiguration.js', 1, `        if (!UnicodeCache[N]) {`,
    `        const before = UnicodeCache[N] ? UnicodeCache[N].join() : undefined;
        if (!UnicodeCache[N]) {`],
  ['input/tex/unicode/UnicodeConfiguration.js', 1, `import TexError from '../TexError.js';`,
    `import TexError from '../TexError.js';
import { defined } from '../Token.js';`],
);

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
  'regexes made once': 204,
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
