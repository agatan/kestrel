# Custom rules without a build

Requirement: teams add project-specific, type-aware rules without a toolchain or a
custom ktrs build, so CI stays "download one binary, run it".

## Prior art

| Tool | Mechanism | Type-aware | Build step |
|---|---|---|---|
| ast-grep (Rust) | YAML rules: code patterns with `$META` variables, `kind`/`has`/`inside`/`not`/`all`/`any` combinators, constraints, fixes | no | none |
| Semgrep | YAML patterns, metavariable constraints, typed metavariables | partly | none |
| go-ruleguard (Go) | rules file in a Go DSL loaded at runtime: `m.Match("$t.Now()").Where(m["t"].Type.Is("time.Time"))` | yes | none |
| Biome (Rust) | GritQL plugins (`.grit` files) | no | none |
| oxlint (Rust) | JS plugins with the ESLint API, executed in an embedded JS runtime; AST shared with JS without serialization | yes (via tsgolint) | none |
| deno lint (Rust) | JS plugins (ESLint-like visitor API) | no | none |
| golangci-lint (Go) | Go module plugins compiled into a custom binary | yes | **custom build** (the pain we avoid) |

Lessons: most project rules are "forbid/require this call/type/annotation shape", which a
declarative pattern language covers with zero runtime cost (ast-grep, ruleguard); the long
tail needs a real language, and embedding JS (oxlint, deno) is the proven way to ship that
without a build step. Type information is what makes rules precise (ruleguard).

## Design: two tiers, both configured in YAML next to detekt.yml

### Tier 1 — declarative pattern rules (`ktrs-rules.yml`) — implemented

Rules live in `ktrs-rules.yml` next to the detekt config (loaded automatically by
`ktrs check` for each detekt task's config directory, and by `ktrs lint --config
detekt.yml` / `--base dir`), or are passed with `--rules file.yml` (repeatable).

```yaml
ruleSet: custom              # rule set id used in detekt.yml, @Suppress and reports (default: custom)
rules:
  - id: NoLocalDateNow       # rule id: @Suppress("NoLocalDateNow"), detekt.yml key
    message: "Use LocalDate.now(clock) with an injected Clock"
    severity: error          # error (default) | warning | info
    active: true             # default true
    excludes: ['**/test/**'] # detekt path filters (includes/excludes)
    match:
      call:                                   # resolved callee, not text
        callee: [java.time.LocalDate.now, java.time.Instant.now]
        argumentCount: 0

  - id: NoSleepInSuspend
    message: "Thread.sleep($MS) blocks the coroutine's thread; use delay($MS)"
    match:
      pattern: Thread.sleep($MS)              # Kotlin code with metavariables
      inside: { kind: FUN, modifier: suspend }
      not: { inside: { kind: LAMBDA_EXPRESSION } }

  - id: NoSecretsInLogs
    message: "Do not log $MSG"
    match:
      any:
        - pattern: $LOGGER.info($MSG)
        - pattern: $LOGGER.warn($MSG)
      where:
        $LOGGER: { type: org.slf4j.Logger }
        $MSG: { has: { kind: REFERENCE_EXPRESSION, regex: "(?i)password|token|secret" } }

  - id: ExplicitSeparator
    message: joinToString needs an explicit separator
    match:
      call: { callee: kotlin.collections.joinToString, missingArgument: separator }
```

Worked examples (forbid `Any?.toString()`, forbid Exposed transactions inside `*Repository*`
classes), tested by `internal/harness/customlint_test.go`: `docs/examples/ktrs-rules.yml`.

`detekt.yml` configures custom rules like built-in ones and wins over the rules file
(`custom: { NoLocalDateNow: { active: false } }`, `severity`, `excludes`, ...). Findings are
reported, suppressed (`@Suppress`, `@file:Suppress`, aliases) and fail the build exactly like
detekt findings.

#### Matchers

A matcher is a mapping; all its keys must match the same node (AND).

| Key | Matches | Needs types |
|---|---|---|
| `pattern: "<kotlin>"` | the code shape (see below) | no |
| `kind: CALL_EXPRESSION` | node kind (ktrs or PSI name: `FUN`/`FUNCTION`, `PROPERTY`, `CLASS`, `DOT_QUALIFIED_EXPRESSION`, ...) | no |
| `regex: "..."` | the node's text contains a match | no |
| `name: "..."` | the declaration's name contains a match (`{ kind: CLASS, name: Repository }`) | no |
| `modifier: suspend` | the declaration has the modifier keyword | no |
| `call: {...}` | the resolved call of the node (see below) | yes |
| `type: <type>` | the expression's type; on a class or object declaration, the declared class | yes |
| `subtypeOf: a.B` / `notSubtypeOf: a.B` | shorthands of `type: { subtypeOf: ... }` / `type: { notSubtypeOf: ... }` (`inside: { kind: CLASS, subtypeOf: a.BaseRepository }`) | yes |
| `annotatedWith: a.b.Ann` | the declared symbol, or the called/referenced declaration, is annotated | yes |
| `all: [m...]`, `any: [m...]`, `not: m` | combinators | — |
| `inside: m` / `has: m` | some ancestor / descendant matches | — |
| `where: { $X: m }` | constraints on metavariables bound by the matcher's pattern(s) | — |

Each rule visits only the node kinds its matcher can match (`pattern` root kind, `kind`, or
`CALL_EXPRESSION` for a bare `call`), taken from the per-file kind index; a rule whose kinds
cannot be determined is rejected when the file is loaded. Rules without type predicates also run
without type resolution (plain `detekt` tasks); rules with type predicates run only with type
resolution (detekt tasks with a classpath such as `detektMain`), like detekt's
`RequiresAnalysisApi` rules.

#### Patterns

Kotlin source, parsed with the ktrs parser into the PSI-shaped tree and compared structurally:
node kinds and token texts must be equal; whitespace, comments and list commas are ignored.

- `$NAME` matches any single node (an expression, a name, a type, an argument);
  `$_` matches without binding. A metavariable used twice must match equal text.
- `$$$NAME` (or `$$$`) matches any sequence of nodes, e.g. `log($FIRST, $$$REST)`.
- Expressions and statements (`a.b($X)`, `$X == $X`, `if ($C) $A else $B`) and declarations
  (`fun $NAME() {}`) are supported; the pattern must parse as Kotlin with metavariables in
  node positions.
- Messages may reference metavariables: `"Thread.sleep($MS) ..."`.

#### Call predicates (`call:`)

| Key | Meaning |
|---|---|
| `callee` | FQ name(s) of the resolved callee or of a declaration it overrides, directly or transitively (`java.time.LocalDate.now`; constructors `a.B.<init>`); `*` is a wildcard. `a.Db.transaction` also matches calls of `transaction` overrides in implementations of `a.Db`, not same-named members of unrelated classes |
| `receiverType` | type of the extension receiver, else of the dispatch receiver |
| `returnType` | substituted return type |
| `argumentCount` | number of arguments written at the call site (incl. a trailing lambda) |
| `missingArgument` | parameter name(s) the call does not pass (by name or position) |
| `arguments` | `{ <parameter name or index>: matcher }` for the mapped argument expressions |
| `annotatedWith` | the callee is annotated |

#### Type predicates

`type: a.b.C` (or a list) is a subtype check of the classifier, ignoring nullability and type
arguments (`kotlin.collections.List` matches `List<String>?` and `MutableList<Int>`). The mapping
form combines: `is` (exact class), `subtypeOf`, `notSubtypeOf`, `nullable` (`canBeNull`: marked
nullable, platform, nullable bounds) and `platform` (Java platform type).

On a class-like declaration (`CLASS`, `OBJECT_DECLARATION`) the predicates apply to the declared
class: `is` is the class itself; `subtypeOf`/`notSubtypeOf` match the class itself and every
direct or transitive superclass and interface (as `type.isSubtypeOf`); the class type is neither
nullable nor a platform type.

### Tier 2 — script rules (JavaScript / TypeScript) — implemented

For logic that patterns can't express, a rule is a JavaScript (or TypeScript) module run by an
embedded QuickJS engine inside ktrs — no Node, no build step. List the scripts in
`ktrs-rules.yml` (paths relative to the file, `*` globs in the file name), or pass a script
directly with `--rules rule.js`:

```yaml
ruleSet: custom
scripts: ['rules/*.js', 'rules/*.ts']
```

```js
// rules/noSecretInLogs.js
export default {
  id: "NoSecretInLogs",                 // rule id (detekt.yml key, @Suppress name)
  description: "Secrets must not be logged",
  requiresTypes: true,                  // needs ctx.semantic: runs only with type resolution
  // optional: active (default true), severity
  visit: {
    // Called for each node of the kind (ktrs or PSI kind names: CALL_EXPRESSION, FUN/FUNCTION, ...).
    CALL_EXPRESSION(node, ctx) {
      const call = ctx.semantic.call(node);
      if (!call || !call.symbol.containingClass?.startsWith("org.slf4j.")) return;
      const words = ctx.options.words ?? ["password", "token"];   // detekt.yml options
      for (const arg of node.arguments) {
        if (words.some((w) => arg.text.toLowerCase().includes(w))) ctx.report(arg, `do not log ${arg.text}`);
      }
    },
  },
};
```

API (all handles are lazy: properties call into ktrs when read):

- `node`: `kind`, `text`, `range` (`[start, end]` offsets), `parent`, `children` (without
  whitespace/comments), `name` (declarations), `callee` (calls), `receiver`/`selector`
  (qualified expressions), `arguments` (call argument expressions), `is(kind)`, `equals(other)`.
- `ctx.report(node, message)`; `ctx.options`: the rule's detekt.yml entry as an object;
  `ctx.semantic` (`null` unless `requiresTypes`), mirroring the resolver's semantic view (`internal/resolve/semantic`):
  - `call(node)` → `{ kind: "function" | "variable" | "reference", fqName, symbol,
    dispatchReceiver, extensionReceiver, returnType, arguments: [{ node, parameter }],
    typeArguments, implicitInvoke }` or `null`;
  - `typeOf(node)` (expressions after smart casts, and type references), `reference(node)`,
    `declaration(node)`, `diagnostics(node)` (`[{ factory, message }]`);
  - types: `fqName`, `nullable` (written `?`), `canBeNull`, `platform`, `arguments`,
    `isSubtypeOf(fqName)`, `toString()`;
  - symbols: `kind`, `name`, `fqName`, `id`, `containingClass`, `origin`, `visibility`,
    `modality`, `modifiers`, `isExtension`, `annotations` (`[{ fqName, arguments }]`),
    `hasAnnotation(fq)`, `parameters` (`[{ name, type, hasDefaultValue, vararg }]`),
    `returnType`, `overridden` (directly overridden declarations), `allOverridden` (directly or
    transitively overridden, each once), `supertypes` (declared direct supertypes of a class-like
    symbol, `[]` otherwise), `isSubtypeOf(fqName)` (a class-like symbol that is `fqName` or
    extends/implements it, directly or transitively; `false` for other symbols).

Script rules are configured, suppressed (`@Suppress("Id")`), path-filtered and reported like
built-in rules. A script error stops the run with the script's message and stack.

TypeScript files (`.ts`) are type-stripped before evaluation (annotations, `as`/`satisfies`,
generic parameter lists, `interface`/`type` declarations, `import type`, `!`); syntax that needs
code generation (`enum`, `namespace`, decorators) is rejected — compile such rules to JS.

#### Shared helpers: modules, `ktrs:std`, node helpers

Rules share code through ES module imports between script files:

```yaml
ruleSet: custom
scripts: ['rules/*.js', 'rules/*.ts']
lib: ['rules/lib']          # optional: files here are never registered as rules
```

```js
// rules/lib/table.js — a library: no `export default` rule
import { snakeToCamel } from "ktrs:std";
export function tableColumns(object) {
  return (object.body?.children ?? []).filter((p) => p.kind === "PROPERTY").flatMap((p) => {
    const column = p.initializer?.argument("name", 0)?.stringValue;
    return column == null ? [] : [{ property: p.name, column, expected: snakeToCamel(column), node: p }];
  });
}

// rules/ColumnNames.js
import { tableColumns } from "./lib/table.js";
export default {
  id: "ColumnNames",
  visit: {
    OBJECT_DECLARATION(node, ctx) {
      if (!node.supertypes.some((s) => s.shortName === "Table")) return;
      for (const c of tableColumns(node)) if (c.property !== c.expected) ctx.report(c.node, `expected \`${c.expected}\``);
    },
  },
};
```

- Specifiers: `ktrs:std`, or a path relative to the importing file (`./lib/table.js`,
  `../shared/x.ts`). `./x.js` also finds `x.ts` (the TypeScript convention); a specifier
  without an extension tries `.js`, then `.ts`. TypeScript libraries are type-stripped like rules.
- Forms: `import x from`, `import { a, b as c } from`, `import * as ns from`, `import "m"`,
  `export const/let/var/function/class`, `export default`, `export { a as b }`,
  `export { a as b } from`, `export * from`, `export * as ns from`. Not supported: dynamic
  `import()`, import attributes, destructuring in `export const` (declare, then `export { }`).
- Rules vs. libraries: a listed script without a `default` export is a library, not a rule; files
  under a `lib:` directory are never registered, even with a `default` export. A file given
  directly with `--rules` must export a rule.
- Load-time errors name the importing file and the specifier: a missing module, an import cycle
  (with the cycle's path), a bare specifier (`lodash`, `node:fs`, absolute paths), a path outside
  the rules directories (the rules file's directory, the `lib:` directories and the listed
  scripts' directories; symlinks are resolved), a name the imported module does not export.
  Scripts never read the network or files.
- Evaluation: each module is compiled once per rules file and shared by all worker threads. An
  engine evaluates a module the first time it is imported, so a library imported by several rules
  runs once per engine and its top-level state is **shared by those rules**. Engines are per file,
  so module state starts fresh for each file; still, keep per-file state in `ctx`, not in module
  scope, so rules do not depend on evaluation order.
- Imports are bound when the importing module starts (after the imported module ran); bindings
  are snapshots of the exported values, while `ns.x` of `import * as ns` reads the live value.

`ktrs:std` (pure functions): `camelToSnake("parseHTTPResponse")` → `parse_http_response`,
`snakeToCamel("created_at")` → `createdAt` (`USER_ID` → `userId`, leading `_` kept),
`isScreamingSnake("MAX_SIZE")`, `isCamel("displayName")`.

Node helpers (syntax only, no types needed; `null`/`[]` on nodes they do not apply to):

| Property | Meaning |
|---|---|
| `stringValue` | unescaped content of a `STRING_TEMPLATE` without `$x`/`${}` entries, else `null` |
| `stringParts` | one part per template entry: `{ literal, raw, range, offset(i) }` for text and escapes (`literal` unescaped; `raw` and the byte `range` as written; `offset(raw.indexOf(s))` is the byte offset of `s` in the file, also for non-ASCII text, where JS string indices are UTF-16 units), `{ expr, range }` for `$x` / `${...}` |
| `valueArguments` | parenthesized arguments of a call, annotation or supertype call: `[{ name, expr, node, spread }]` |
| `trailingLambda` | the lambda after the parentheses (`LAMBDA_EXPRESSION`), or `null` |
| `argument(nameOrIndex, index?)` | `argument("sep")`: the named argument; `argument(i)`: the i-th written argument, the trailing lambda last; `argument("sep", 0)`: named first, else the unnamed argument at position 0 |
| `modifiers` | modifier keywords as written (`["private", "data"]`) |
| `annotations` | `[{ shortName, name, useSiteTarget, text, arguments, node }]` from the modifier list, a file's annotation list or an annotated expression (`@field:[A B]` gives two entries) |
| `supertypes` | written supertypes of a class/object: `[{ text, name, shortName, typeReference, node, isCall, arguments, delegate }]` |
| `typeReference` | the declared type (property, parameter, function return type, `typealias` right-hand side) |
| `defaultValue` | a parameter's default value expression |
| `initializer` | a property's initializer expression |
| `body` | function/accessor/constructor block or expression, class `CLASS_BODY`, lambda/`init` block, loop body |
| `isExpressionBody` | a function or accessor declared with `= expression` |

`ctx.option(name, default)`: the detekt.yml option or `default` when unset; with a list default, a
string value is split on commas (`forbidden: 'a, b'` → `["a", "b"]`); keys that are not set (also `toString` and other `Object.prototype` names) give `default`. `ctx.options` keeps strings,
numbers, lists and maps as JS values.

Implementation notes:

- Engine: goja (pure Go). It has no ES modules, so every module is rewritten to a factory
  function whose imports call back into ktrs's loader (`internal/lint/script_modules.go`). No
  engine exists unless scripts are configured. (The former
  Rust implementation embedded QuickJS; the API is the same.)
- ktrs selects nodes from the kind index and calls JS once per subscribed kind and file with all
  node ids; files without such nodes never enter JS. Engines are pooled per script set (a goja
  runtime is single-threaded); modules are compiled once per rules file, and every file sees fresh
  module state.
- `kind`, `parent`, `children`, `range` and `text` are read in JS from typed arrays of the file's
  tree (kinds, parents, subtree ends, byte and UTF-16 starts), handed to the engine once per
  file; the file text crosses once per file and `text` is a substring of it. Other properties
  (`name`, `callee`, `receiver`, `selector`, `arguments`, `ctx.semantic`) call into ktrs.
- The cost is per visited node, so subscribe to the narrowest kind and prefer Tier 1 patterns
  (which run natively) for simple shapes.
- Pattern that made a project's 38 script rules ~2x faster as a whole (lint phase 6.6 -> 3.4 s):
  handlers run in `visit` key order and `ctx` is per rule and file, so put `KT_FILE` first,
  check a necessary text condition of the file (e.g. the called name appears in the file text)
  and store it, imports etc. in `ctx`; then do the real work in narrow kinds
  (`CALL_EXPRESSION`, `PROPERTY`, ...) and return immediately when the gate failed. Do not
  walk the whole tree from `KT_FILE`.

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
