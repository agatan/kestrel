// The script rule API on top of the native bridge `__k` (see script/mod.rs). Nodes, types and
// symbols are lazy handles: properties are fetched from Rust when they are read.
"use strict";
const K = globalThis.__k;

// The current file's tree (`__setTree`, see `FileArrays` in script/mod.rs) and the kind tables,
// in top-level bindings: these are read for every visited node.
let KINDS = null, TRIVIA = null;
let KIND_OF = null, PARENT = null, SUBTREE_END = null, START = null, START16 = null;
let N = 0, LEN = 0, LEN16 = 0, TEXT = null;
globalThis.__initKinds = function (names, trivia) { KINDS = names; TRIVIA = trivia; };
globalThis.__setTree = function (kinds, parents, subtreeEnds, starts, starts16, len, len16) {
  KIND_OF = kinds; PARENT = parents; SUBTREE_END = subtreeEnds; START = starts; START16 = starts16;
  N = kinds.length; LEN = len; LEN16 = len16; TEXT = null;
};

class Node {
  constructor(id) { this.id = id; }
  get kind() { return KINDS[KIND_OF[this.id]]; }
  get text() {
    if (TEXT === null) TEXT = K.fileText();
    const id = this.id, e = SUBTREE_END[id];
    const s = START16[id], end = e < N ? START16[e] : LEN16;
    return s === 0 && end === LEN16 ? TEXT : TEXT.substring(s, end);
  }
  get range() { const e = SUBTREE_END[this.id]; return [START[this.id], e < N ? START[e] : LEN]; }
  get parent() { const p = PARENT[this.id]; return p < 0 ? null : new Node(p); }
  get children() {
    const out = [];
    const end = SUBTREE_END[this.id];
    for (let c = this.id + 1; c < end; c = SUBTREE_END[c]) if (TRIVIA[KIND_OF[c]] === 0) out.push(new Node(c));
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
  /** The declarations this one overrides directly. */
  get overridden() { return K.symOverridden(this.handle).map(symbol); }
  /** The declarations this one overrides directly or transitively, each once. */
  get allOverridden() { return K.symAllOverridden(this.handle).map(symbol); }
  /** The declared direct supertypes of a class-like symbol (`[]` for other symbols). */
  get supertypes() { return K.symSupertypes(this.handle).map(type); }
  /** A class-like symbol that is `fqName` or extends/implements it, directly or transitively. */
  isSubtypeOf(fqName) { return K.symSubtype(this.handle, String(fqName)); }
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

// The node being dispatched: the default anchor of ctx.emit.
let CURRENT = -1;

// checkJSON throws a TypeError unless v is JSON data that JSON.stringify keeps as is: null,
// booleans, finite numbers, strings, arrays and plain objects of those, without cycles.
function checkJSON(v, path, seen) {
  switch (typeof v) {
    case "string": case "boolean": return;
    case "number":
      if (!Number.isFinite(v)) throw new TypeError(`ctx.emit: ${path} is ${v}, not JSON`);
      return;
    case "object":
      if (v === null) return;
      if (seen.includes(v)) throw new TypeError(`ctx.emit: ${path} is circular`);
      const proto = Object.getPrototypeOf(v);
      if (Array.isArray(v)) {
        seen.push(v);
        for (let i = 0; i < v.length; i++) checkJSON(v[i], `${path}[${i}]`, seen);
      } else if (proto === Object.prototype || proto === null) {
        seen.push(v);
        for (const k of Object.keys(v)) checkJSON(v[k], `${path}.${k}`, seen);
        if (Object.getOwnPropertySymbols(v).length > 0) throw new TypeError(`ctx.emit: ${path} has symbol keys, not JSON`);
      } else {
        throw new TypeError(`ctx.emit: ${path} is not a plain object or array, not JSON`);
      }
      seen.pop();
      return;
  }
  throw new TypeError(`ctx.emit: ${path} is ${v === undefined ? "undefined" : `a ${typeof v}`}, not JSON`);
}

globalThis.__makeCtx = function (options, typed, twoPhase) {
  const ctx = { options, semantic: typed ? semantic : null };
  if (twoPhase) {
    /** Records a fact for `finish`: `data` must be JSON-serializable; `anchor` defaults to the visited node. */
    ctx.emit = function (key, data, anchor) {
      if (anchor != null && !(anchor instanceof Node)) throw new TypeError("ctx.emit: the anchor must be a node");
      // An omitted data is null; anything else must be JSON data (nothing is dropped silently).
      if (data === undefined) data = null;
      checkJSON(data, "data", []);
      K.emit(anchor == null ? CURRENT : anchor.id, String(key), JSON.stringify(data));
    };
  } else {
    ctx.report = function (node, message) { K.report(node.id, String(message)); };
  }
  return ctx;
};

globalThis.__dispatch = function (handler, ids, ctx) {
  for (let i = 0; i < ids.length; i++) {
    CURRENT = ids[i];
    handler(new Node(ids[i]), ctx);
  }
};
