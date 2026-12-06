
// Node and ctx helpers (string literals, call arguments, declarations, ctx.option), computed in
// JS from the file's tree arrays; no type information needed. Appended to the prelude.

const childOfKind = (node, kind) => node.children.find((c) => c.kind === kind) || null;

// The child after the first child of kind `after` that satisfies pred, or null.
function childAfter(node, after, pred) {
  let seen = false;
  for (const c of node.children) {
    if (seen && pred(c)) return c;
    if (c.kind === after) seen = true;
  }
  return null;
}

const ARGUMENT_SYNTAX = new Set(["VALUE_ARGUMENT_NAME", "EQ", "MUL"]);

function argumentsOf(list) {
  if (!list) return [];
  return list.children.filter((c) => c.kind === "VALUE_ARGUMENT").map((a) => {
    const cs = a.children;
    const name = cs.find((c) => c.kind === "VALUE_ARGUMENT_NAME");
    let expr = null;
    for (let i = cs.length - 1; i >= 0; i--) if (!ARGUMENT_SYNTAX.has(cs[i].kind)) { expr = cs[i]; break; }
    return { name: name ? name.text : null, expr, node: a, spread: cs.some((c) => c.kind === "MUL") };
  });
}

// The UTF-8 length of s (ranges are byte offsets; JS string indices are UTF-16 units).
function utf8Length(s) {
  let n = 0;
  for (const ch of s) {
    const cp = ch.codePointAt(0);
    n += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
  }
  return n;
}

// A literal part of a string template: `offset(i)` is the byte offset in the file of the
// UTF-16 index i of `raw` (`raw.indexOf(s)` -> source offset).
function literalPart(literal, raw, range) {
  return { literal, raw, range, offset(i) { return range[0] + utf8Length(raw.slice(0, i)); } };
}

const ESCAPES = { t: "\t", b: "\b", n: "\n", r: "\r", "'": "'", '"': '"', "\\": "\\", $: "$" };

function unescapeKotlin(raw) {
  if (raw.startsWith("\\u")) return String.fromCharCode(parseInt(raw.slice(2), 16));
  const c = ESCAPES[raw.charAt(1)];
  return c === undefined ? raw : c;
}

// The written type name of a TYPE_REFERENCE (`a.B` of `a.B<C>?`) and its last segment.
function userTypeOf(typeRef) {
  let t = typeRef;
  while (t && t.kind !== "USER_TYPE") t = t.children.find((c) => c.kind === "USER_TYPE" || c.kind === "NULLABLE_TYPE") || null;
  return t;
}
function typeNames(typeRef) {
  const u = typeRef && userTypeOf(typeRef);
  if (!u) return { name: typeRef ? typeRef.text : null, shortName: null };
  const ref = u.children.filter((c) => c.kind === "REFERENCE_EXPRESSION").pop();
  const args = childOfKind(u, "TYPE_ARGUMENT_LIST");
  const name = args ? u.text.slice(0, args.range[0] - u.range[0]).trimEnd() : u.text;
  return { name, shortName: ref ? ref.text : null };
}

function annotationOf(entry, useSiteTarget) {
  const callee = childOfKind(entry, "CONSTRUCTOR_CALLEE");
  const names = typeNames(callee && childOfKind(callee, "TYPE_REFERENCE"));
  const target = childOfKind(entry, "ANNOTATION_TARGET");
  return {
    shortName: names.shortName,
    name: names.name,
    useSiteTarget: target ? target.text : useSiteTarget,
    text: entry.text,
    arguments: argumentsOf(childOfKind(entry, "VALUE_ARGUMENT_LIST")),
    node: entry,
  };
}

const BODY_KINDS = new Set(["BLOCK", "CLASS_BODY"]);
const EXPRESSION_BODY_OWNERS = new Set(["FUN", "PROPERTY_ACCESSOR"]);

Object.defineProperties(Node.prototype, {
  /** Unescaped content of a string literal without templates (`"a\n"` -> `a⏎`), else null. */
  stringValue: {
    get() {
      const parts = this.stringParts;
      if (parts === null || parts.some((p) => p.expr !== undefined)) return null;
      return parts.map((p) => p.literal).join("");
    },
  },
  /**
   * The entries of a string template, one per entry: `{ literal, raw, range, offset(i) }` for
   * text and escapes (`literal` unescaped, `raw` and `range` (bytes) as written, `offset(i)` the
   * byte offset of `raw`'s UTF-16 index i), `{ expr, range }` for `$x` and `${...}`. Null for
   * other nodes.
   */
  stringParts: {
    get() {
      if (this.kind !== "STRING_TEMPLATE") return null;
      const out = [];
      for (const c of this.children) {
        switch (c.kind) {
          case "LITERAL_STRING_TEMPLATE_ENTRY":
            out.push(literalPart(c.text, c.text, c.range));
            break;
          case "ESCAPE_STRING_TEMPLATE_ENTRY":
            out.push(literalPart(unescapeKotlin(c.text), c.text, c.range));
            break;
          case "SHORT_STRING_TEMPLATE_ENTRY":
          case "LONG_STRING_TEMPLATE_ENTRY": {
            const expr = c.children.find((x) => !x.kind.endsWith("_TEMPLATE_ENTRY_START") && x.kind !== "LONG_TEMPLATE_ENTRY_END");
            out.push({ expr: expr || null, range: c.range });
            break;
          }
        }
      }
      return out;
    },
  },
  /** Value arguments in parentheses: `[{ name, expr, node, spread }]` (`[]` without a list). */
  valueArguments: { get() { return argumentsOf(childOfKind(this, "VALUE_ARGUMENT_LIST")); } },
  /** The trailing lambda of a call (`{ ... }` in `f(x) { ... }`), or null. */
  trailingLambda: {
    get() {
      const l = this.children.filter((c) => c.kind === "LAMBDA_ARGUMENT").pop();
      return l ? l.children[0] || null : null;
    },
  },
  /** Modifier keywords as written (`["private", "data"]`), annotations excluded. */
  modifiers: {
    get() {
      const list = childOfKind(this, "MODIFIER_LIST");
      return list ? list.children.filter((c) => c.kind !== "ANNOTATION_ENTRY" && c.kind !== "ANNOTATION").map((c) => c.text) : [];
    },
  },
  /**
   * Annotations as written (no types): `[{ shortName, name, useSiteTarget, text, arguments,
   * node }]`, from the modifier list, a file's annotation list or an annotated expression.
   */
  annotations: {
    get() {
      const out = [];
      const collect = (owner) => {
        for (const c of owner.children) {
          if (c.kind === "ANNOTATION_ENTRY") out.push(annotationOf(c, null));
          else if (c.kind === "ANNOTATION") {
            const target = childOfKind(c, "ANNOTATION_TARGET");
            for (const e of c.children) if (e.kind === "ANNOTATION_ENTRY") out.push(annotationOf(e, target ? target.text : null));
          }
        }
      };
      const list = childOfKind(this, "MODIFIER_LIST") || childOfKind(this, "FILE_ANNOTATION_LIST");
      if (list) collect(list);
      if (this.kind === "ANNOTATED_EXPRESSION") collect(this);
      return out;
    },
  },
  /**
   * The written supertypes of a class or object: `[{ text, name, shortName, typeReference,
   * node, isCall, arguments, delegate }]` (`text` is the type as written, `name` without type
   * arguments).
   */
  supertypes: {
    get() {
      const list = childOfKind(this, "SUPER_TYPE_LIST");
      if (!list) return [];
      const out = [];
      for (const e of list.children) {
        let typeReference = null, delegate = null;
        if (e.kind === "SUPER_TYPE_CALL_ENTRY") {
          const callee = childOfKind(e, "CONSTRUCTOR_CALLEE");
          typeReference = callee && childOfKind(callee, "TYPE_REFERENCE");
        } else if (e.kind === "SUPER_TYPE_ENTRY" || e.kind === "DELEGATED_SUPER_TYPE_ENTRY") {
          typeReference = childOfKind(e, "TYPE_REFERENCE");
          if (e.kind === "DELEGATED_SUPER_TYPE_ENTRY") delegate = childAfter(e, "BY_KEYWORD", () => true);
        } else continue;
        const names = typeNames(typeReference);
        out.push({
          text: typeReference ? typeReference.text : e.text,
          name: names.name,
          shortName: names.shortName,
          typeReference,
          node: e,
          isCall: e.kind === "SUPER_TYPE_CALL_ENTRY",
          arguments: argumentsOf(childOfKind(e, "VALUE_ARGUMENT_LIST")),
          delegate,
        });
      }
      return out;
    },
  },
  /** The declared type (`Int` in `val x: Int`, a function's return type, `typealias A = B`), or null. */
  typeReference: {
    get() {
      const isType = (c) => c.kind === "TYPE_REFERENCE";
      return this.kind === "TYPEALIAS" ? childAfter(this, "EQ", isType) : childAfter(this, "COLON", isType);
    },
  },
  /** The default value of a parameter (`1` in `x: Int = 1`), or null. */
  defaultValue: { get() { return this.kind === "VALUE_PARAMETER" ? childAfter(this, "EQ", () => true) : null; } },
  /** The initializer of a property (`1` in `val x = 1`), or null. */
  initializer: { get() { return this.kind === "PROPERTY" ? childAfter(this, "EQ", (c) => c.kind !== "PROPERTY_ACCESSOR") : null; } },
  /**
   * The body: a function's, accessor's or constructor's block or expression, a class's
   * CLASS_BODY, a lambda's or initializer's block, a loop's body; null otherwise.
   */
  body: {
    get() {
      switch (this.kind) {
        case "FUN":
        case "PROPERTY_ACCESSOR":
        case "SECONDARY_CONSTRUCTOR":
          return childOfKind(this, "BLOCK") || childAfter(this, "EQ", () => true);
        case "CLASS":
        case "OBJECT_DECLARATION":
        case "ENUM_ENTRY":
          return childOfKind(this, "CLASS_BODY");
        case "LAMBDA_EXPRESSION": {
          const literal = childOfKind(this, "FUNCTION_LITERAL");
          return literal && childOfKind(literal, "BLOCK");
        }
        case "FUNCTION_LITERAL":
        case "CLASS_INITIALIZER":
          return childOfKind(this, "BLOCK");
        case "FOR":
        case "WHILE":
        case "DO_WHILE": {
          const b = childOfKind(this, "BODY");
          return b && (b.children[0] || null);
        }
      }
      return null;
    },
  },
  /** A function or accessor declared with `= expression`. */
  isExpressionBody: {
    get() {
      if (!EXPRESSION_BODY_OWNERS.has(this.kind)) return false;
      const b = this.body;
      return b !== null && !BODY_KINDS.has(b.kind);
    },
  },
});

/**
 * An argument expression of a call (or annotation, or supertype call): `argument("name")` is the
 * named argument, `argument(i)` the i-th written argument (the trailing lambda last),
 * `argument("name", i)` the named argument or else the unnamed argument at position i.
 */
Node.prototype.argument = function (nameOrIndex, index) {
  const args = this.valueArguments;
  if (typeof nameOrIndex === "string") {
    const named = args.find((a) => a.name === nameOrIndex);
    if (named) return named.expr;
    if (typeof index !== "number") return null;
    nameOrIndex = index;
    const a = args[nameOrIndex];
    if (a) return a.name === null ? a.expr : null;
  }
  const a = args[nameOrIndex];
  if (a) return a.expr;
  return nameOrIndex === args.length ? this.trailingLambda : null;
};

{
  const makeCtx = globalThis.__makeCtx;
  globalThis.__makeCtx = function (options, ...rest) {
    const ctx = makeCtx(options, ...rest);
    /**
     * The option `name` of the rule's detekt.yml entry, or `def` when it is not set. With a list
     * default, a string value is split on commas (detekt's list-as-string form).
     */
    ctx.option = function (name, def) {
      if (!Object.prototype.hasOwnProperty.call(options, name)) return def;
      const v = options[name];
      if (v === undefined || v === null) return def;
      if (Array.isArray(def) && typeof v === "string") return v.split(",").map((s) => s.trim()).filter((s) => s !== "");
      return v;
    };
    return ctx;
  };
}
