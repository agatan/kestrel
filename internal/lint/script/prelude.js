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
  /** Attached comments: `{ leading, trailing, kdoc }` (see getComments). */
  get comments() { return this.getComments(); }
  /**
   * Comments directly before the node (on its line, or starting their own lines with at most
   * `maxBlankLines` blank lines in between), comments after it on the same line, and its KDoc.
   */
  getComments({ maxBlankLines = 0 } = {}) {
    const c = JSON.parse(K.comments(this.id, maxBlankLines));
    return { leading: c.leading.map(comment), trailing: c.trailing.map(comment), kdoc: c.kdoc < 0 ? null : new KDoc(c.kdoc) };
  }
  is(kind) { const k = this.kind; return k === kind || (k === "DOC_COMMENT" && (kind === "KDOC" || kind === "KDoc")); }
  equals(other) { return other instanceof Node && other.id === this.id; }
  toString() { return this.text; }
}

/** A comment: kind "line" | "block" | "kdoc", text, content (without markers), range, node. */
class Comment {
  constructor(c) { this.node = new Node(c.id); this.kind = c.kind; this.content = c.content; this.range = [c.start, c.end]; }
  get text() { return this.node.text; }
  /** The parsed KDoc of a "kdoc" comment, else null. */
  get kdoc() { return this.kind === "kdoc" ? new KDoc(this.node.id) : null; }
}
const comment = (c) => new Comment(c);

/** A parsed KDoc: summary, sections ([{ tag, subject, text }] for its block tags), range, node. */
class KDoc {
  constructor(id) { this.node = new Node(id); this._info = null; }
  get info() { return this._info || (this._info = JSON.parse(K.kdoc(this.node.id))); }
  get summary() { return this.info.summary; }
  get sections() { return this.info.sections; }
  get content() { return this.info.content; }
  get text() { return this.node.text; }
  get range() { return this.node.range; }
  /** The block tags named `tag` (without `@`). */
  tags(tag) { return this.sections.filter((s) => s.tag === tag); }
}

/** The linted file: path (repo-relative, '/' separators), name, extension, packageName, imports, isScript, comments. */
class File {
  constructor() { this._info = null; this._comments = null; }
  get info() { return this._info || (this._info = JSON.parse(K.fileInfo())); }
  get path() { return this.info.path; }
  get name() { return this.info.name; }
  get extension() { return this.info.extension; }
  get packageName() { return this.info.packageName; }
  /** [{ fqName, alias, star }] */
  get imports() { return this.info.imports; }
  get isScript() { return this.info.isScript; }
  /** All comments of the file, in text order. */
  get comments() { return this._comments || (this._comments = JSON.parse(K.fileComments()).map(comment)); }
}

/** A node of the file's base version (ctx.base): the read-only part of the Node API. */
class BaseNode {
  constructor(id) { this.id = id; }
  get kind() { return KINDS[K.baseKind(this.id)]; }
  get text() { return K.baseText(this.id); }
  get range() { return K.baseRange(this.id); }
  get parent() { const p = K.baseParent(this.id); return p < 0 ? null : new BaseNode(p); }
  get children() { return K.baseChildren(this.id).map((c) => new BaseNode(c)); }
  get name() { return K.baseName(this.id); }
  is(kind) { return this.kind === kind; }
  equals(other) { return other instanceof BaseNode && other.id === this.id; }
  toString() { return this.text; }
}

const headNode = (node) => {
  if (!(node instanceof Node)) throw new TypeError("expected a node of the linted file");
  return node.id;
};

/** ctx.base: null without --base-ref or when the base has no such file. */
const makeBase = () => {
  if (K.baseState() <= 0) return null;
  let text = null;
  return {
    file: {
      /** Path relative to the repository, '/' separators. */
      get path() { return K.basePath(); },
      get packageName() { return K.basePackage(); },
      get text() { return text === null ? (text = K.baseText(0)) : text; },
      get root() { return new BaseNode(0); },
    },
    /** The base declaration with the same key as `node`, or null. */
    find(node) { const b = K.baseFind(headNode(node)); return b < 0 ? null : new BaseNode(b); },
  };
};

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
  /** The symbol of the type's class (`classKind`, `origin`, `members()`, ...), or null. */
  get classSymbol() { return symbol(K.typeClass(this.handle)); }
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
  /** "class" | "interface" | "enum" | "enumEntry" | "object" | "annotation", or null (not class-like). */
  get classKind() { return this.info.classKind; }
  get isData() { return this.info.modifiers.data; }
  get isValue() { return this.info.modifiers.value; }
  get isSealed() { return this.info.modality === "Sealed"; }
  get isCompanion() { return this.info.modifiers.companion; }
  /** Declared members (constructors, functions, properties, enum entries, nested classes); with
   *  `{ inherited: true }` also the inherited functions and properties. */
  members(options) {
    return (options && options.inherited ? K.symAllMembers(this.handle) : K.symMembers(this.handle)).map(symbol);
  }
  /** Entry names of an enum class in declaration order (`[]` otherwise). */
  get enumEntries() { return K.symEnumEntries(this.handle).map((h) => new Sym(h).name); }
  /** Direct subclasses of a sealed class or interface (source: those of the analyzed module). */
  get sealedSubclasses() { return K.symSealedInheritors(this.handle).map(symbol); }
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
      dispatchReceiverKind: c.dispatchKind,
      extensionReceiverKind: c.extensionKind,
      implicitReceiverSymbol: symbol(c.implicitReceiver),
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
  /** Cases of a `when` node: { subjectType, subjectKind, hasElse, entries, coveredEntries,
   *  missingEntries, exhaustive }, or null for other nodes. */
  whenInfo(node) {
    const j = K.whenInfo(node.id);
    if (j == null) return null;
    const w = JSON.parse(j);
    return { ...w, subjectType: type(w.subjectType) };
  },
  /** Compiler diagnostics reported on the node: [{factory, message}]. */
  diagnostics(node) { return JSON.parse(K.diagnostics(node.id)); },
};

// Fixes: ctx.fix builds edits, ctx.report(node, message, fix) takes one or an array of them.
// Offsets are byte offsets, as node.range reports them; kestrel validates them.
class FixEdit {
  constructor(start, end, text) { this.start = start; this.end = end; this.text = String(text); Object.freeze(this); }
}
class ImportFix {
  constructor(fqName, remove) { this.fqName = String(fqName); this.remove = remove; Object.freeze(this); }
}
const idOf = (node, what) => {
  if (!(node instanceof Node)) throw new TypeError(`ctx.fix.${what}: expected a node`);
  return node.id;
};
// Node edits also take comments and KDocs (ctx.file.comments, node.comments).
const rangeOf = (node, what) => {
  if (node instanceof Comment || node instanceof KDoc) return node.range;
  idOf(node, what);
  return node.range;
};
const fix = Object.freeze({
  /** Replaces the node's text. */
  replace(node, text) { const [s, e] = rangeOf(node, "replace"); return new FixEdit(s, e, text); },
  /** Removes the node's text. */
  delete(node) { const [s, e] = rangeOf(node, "delete"); return new FixEdit(s, e, ""); },
  /** Inserts text right before the node. */
  insertBefore(node, text) { const [s] = rangeOf(node, "insertBefore"); return new FixEdit(s, s, text); },
  /** Inserts text right after the node. */
  insertAfter(node, text) { const [, e] = rangeOf(node, "insertAfter"); return new FixEdit(e, e, text); },
  /** Replaces the bytes [start, end) of the file. */
  replaceRange(start, end, text) { return new FixEdit(start, end, text); },
  /** Adds `import fqName` unless the file already sees it by its simple name. */
  addImport(fqName) { return new ImportFix(fqName, false); },
  /** Removes `import fqName` when the fixed file no longer mentions its simple name. */
  removeImportIfUnused(fqName) { return new ImportFix(fqName, true); },
  /** Adds an argument to a call: `f()`, `f(a)`, `f(a,)`, `f { }` (becomes `f(arg) { }`). */
  addArgument(call, text) {
    const [s, e, t] = K.addArgument(idOf(call, "addArgument"), String(text));
    return new FixEdit(s, e, t);
  },
  /**
   * Removes a call's argument by parameter name (named arguments) or by position in the parentheses.
   * addArgument and removeArgument replace the whole argument list: one fix cannot combine two of
   * them on one call (use replace).
   */
  removeArgument(call, nameOrIndex) {
    const key = typeof nameOrIndex === "number" ? nameOrIndex : String(nameOrIndex);
    const [s, e, t] = K.removeArgument(idOf(call, "removeArgument"), key);
    return new FixEdit(s, e, t);
  },
});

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
  let file = null, base;
  const ctx = {
    options,
    semantic: typed ? semantic : null,
    get file() { return file || (file = new File()); },
    get base() { return base === undefined ? (base = makeBase()) : base; },
    /** The declaration is absent in the base revision (false without --base-ref). */
    isNew(node) { return K.isNew(headNode(node)); },
    /** The declaration is new or its normalized text differs from the base revision. */
    isChanged(node) { return K.isChanged(headNode(node)); },
  };
  if (twoPhase) {
    /** Records a fact for `finish`: `data` must be JSON-serializable; `anchor` defaults to the visited node. */
    ctx.emit = function (key, data, anchor) {
      if (anchor != null && !(anchor instanceof Node)) throw new TypeError("ctx.emit: the anchor must be a node");
      // An omitted data is null; anything else must be JSON data (nothing is dropped silently).
      if (data === undefined) data = null;
      checkJSON(data, "data", []);
      K.emit(anchor == null ? CURRENT : anchor.id, String(key), JSON.stringify(data));
    };
    return ctx;
  }
  ctx.fix = fix;
  ctx.report = function (node, message, f) {
    const id = (node instanceof Comment || node instanceof KDoc ? node.node : node).id;
    if (f === undefined || f === null) { K.report(id, String(message)); return; }
    const edits = [], imports = [], removeImports = [];
    for (const part of Array.isArray(f) ? f : [f]) {
      if (part instanceof FixEdit) edits.push(part.start, part.end, part.text);
      else if (part instanceof ImportFix) (part.remove ? removeImports : imports).push(part.fqName);
      else throw new TypeError("ctx.report: a fix is an edit of ctx.fix (replace, delete, insertBefore, insertAfter, replaceRange, addImport, removeImportIfUnused, addArgument, removeArgument) or an array of them");
    }
    K.report(id, String(message), edits, imports, removeImports);
  };
  return ctx;
};

globalThis.__dispatch = function (handler, ids, ctx) {
  for (let i = 0; i < ids.length; i++) {
    CURRENT = ids[i];
    handler(new Node(ids[i]), ctx);
  }
};
