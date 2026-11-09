// The script rule API on top of the native bridge `__k` (see script/mod.rs). Nodes, types and
// symbols are lazy handles: properties are fetched from Rust when they are read.
"use strict";
const K = globalThis.__k;

// The current file's tree (`__setTree`, see `FileArrays` in script/mod.rs) and the kind tables.
let T = null;
let KINDS = null;
let TRIVIA = null;
globalThis.__initKinds = function (names, trivia) { KINDS = names; TRIVIA = trivia; };
globalThis.__setTree = function (kinds, parents, subtreeEnds, starts, starts16, len, len16) {
  T = { kinds, parents, subtreeEnds, starts, starts16, len, len16, text: null };
};
const endOf = (id) => { const e = T.subtreeEnds[id]; return e < T.kinds.length ? T.starts[e] : T.len; };
const end16Of = (id) => { const e = T.subtreeEnds[id]; return e < T.kinds.length ? T.starts16[e] : T.len16; };

class Node {
  constructor(id) { this.id = id; }
  get kind() { return KINDS[T.kinds[this.id]]; }
  get text() {
    const text = T.text === null ? (T.text = K.fileText()) : T.text;
    const s = T.starts16[this.id], e = end16Of(this.id);
    return s === 0 && e === T.len16 ? text : text.substring(s, e);
  }
  get range() { return [T.starts[this.id], endOf(this.id)]; }
  get parent() { const p = T.parents[this.id]; return p < 0 ? null : new Node(p); }
  get children() {
    const out = [];
    const end = T.subtreeEnds[this.id];
    for (let c = this.id + 1; c < end; c = T.subtreeEnds[c]) if (!TRIVIA[T.kinds[c]]) out.push(new Node(c));
    return out;
  }
  /** Declared name (`fun f`, `val x`, `class C`, parameters), or null. */
  get name() { return K.name(this.id); }
  /** Callee of a call (`f` in `f(x)`), or null. */
  get callee() { const c = K.callee(this.id); return c < 0 ? null : new Node(c); }
  /** Receiver of a qualified expression (`a` in `a.b`), or null. */
  get receiver() { const c = K.receiver(this.id); return c < 0 ? null : new Node(c); }
  /** Selector of a qualified expression (`b` in `a.b`), or null. */
  get selector() { const c = K.selector(this.id); return c < 0 ? null : new Node(c); }
  /** Argument expressions of a call (value arguments, then trailing lambdas). */
  get arguments() { return K.args(this.id).map((i) => new Node(i)); }
  is(kind) { return this.kind === kind; }
  equals(other) { return other instanceof Node && other.id === this.id; }
  toString() { return this.text; }
}

const type = (h) => (h < 0 ? null : new Type(h));
const symbol = (h) => (h < 0 ? null : new Sym(h));

class Type {
  constructor(handle) { this.handle = handle; this._info = null; }
  get info() { return this._info || (this._info = JSON.parse(K.typeInfo(this.handle))); }
  /** FQ name of the classifier (`kotlin.collections.List`), or null. */
  get fqName() { return this.info.fqName; }
  /** Written with `?`. */
  get nullable() { return this.info.markedNullable; }
  /** May hold null (nullable, platform type, nullable type parameter). */
  get canBeNull() { return this.info.canBeNull; }
  /** Java platform type. */
  get platform() { return this.info.platform; }
  get arguments() { return this.info.arguments.map(type); }
  /** The classifier is `fqName` or one of its subclasses (arguments and nullability ignored). */
  isSubtypeOf(fqName) { return K.subtype(this.handle, String(fqName)); }
  toString() { return this.info.rendered; }
}

class Sym {
  constructor(handle) { this.handle = handle; this._info = null; }
  get info() { return this._info || (this._info = JSON.parse(K.symInfo(this.handle))); }
  get kind() { return this.info.kind; }
  get name() { return this.info.name; }
  get fqName() { return this.info.fqName; }
  /** `CallableId`/`ClassId` form, e.g. `java/time/LocalDate.now`. */
  get id() { return this.info.id; }
  get containingClass() { return this.info.containingClass; }
  get origin() { return this.info.origin; }
  get visibility() { return this.info.visibility; }
  get modality() { return this.info.modality; }
  get modifiers() { return this.info.modifiers; }
  get isExtension() { return this.info.isExtension; }
  get annotations() { return JSON.parse(K.symAnnotations(this.handle)); }
  hasAnnotation(fqName) { return this.annotations.some((a) => a.fqName === fqName); }
  get parameters() { return JSON.parse(K.symParams(this.handle)).map((p) => ({ ...p, type: type(p.type) })); }
  get returnType() { return type(K.symReturn(this.handle)); }
  get overridden() { return K.symOverridden(this.handle).map(symbol); }
  equals(other) { return other instanceof Sym && other.handle === this.handle; }
}

const semantic = {
  /** The resolved call of a call-like node, or null. */
  call(node) {
    const j = K.call(node.id);
    if (j == null) return null;
    const c = JSON.parse(j);
    return {
      kind: c.kind,
      fqName: c.fqName,
      symbol: symbol(c.symbol),
      dispatchReceiver: type(c.dispatch),
      extensionReceiver: type(c.extension),
      returnType: type(c.returnType),
      arguments: c.arguments.map(([n, p]) => ({ node: new Node(n), parameter: p })),
      typeArguments: c.typeArguments.map(type),
      implicitInvoke: c.implicitInvoke,
    };
  },
  /** Type of an expression (after smart casts), or of a type reference. */
  typeOf(node) { const t = K.typeOf(node.id); return type(t < 0 ? K.typeRef(node.id) : t); },
  reference(node) { return symbol(K.reference(node.id)); },
  declaration(node) { return symbol(K.declaration(node.id)); },
  /** Compiler diagnostics reported on the node: [{factory, message}]. */
  diagnostics(node) { return JSON.parse(K.diagnostics(node.id)); },
};

globalThis.__makeCtx = function (options, typed) {
  return {
    options,
    semantic: typed ? semantic : null,
    report(node, message) { K.report(node.id, String(message)); },
  };
};

globalThis.__dispatch = function (handler, ids, ctx) {
  for (let i = 0; i < ids.length; i++) handler(new Node(ids[i]), ctx);
};
