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
| `comment: "<regex>"` / `comment: {...}` | the node has an attached comment whose content matches (see [Comments, KDoc and files](#comments-kdoc-and-files)) | no |
| `kdoc: true \| false \| {...}` | the node has (no) KDoc, or a matching one | no |
| `file: { path, notPath, name, package }` | the linted file's path, name or package | no |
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

#### Fixes (`fix:`)

A rule with `fix:` is auto-correctable: `ktrs lint --auto-correct` and `ktrs check --fix` (alias
`--auto-correct`) write its fixes, through the same pipeline as detekt's and ktlint's
corrections. Without the flag the findings are reported and no file changes.

```yaml
rules:
  - id: NoSleepInSuspend
    message: "Thread.sleep($MS) blocks the thread; use delay($MS)"
    match: { pattern: Thread.sleep($MS), inside: { kind: FUN, modifier: suspend } }
    fix:
      replace: "delay($MS)"                    # `fix: "delay($MS)"` is the short form
      addImport: kotlinx.coroutines.delay      # or a list

  - id: NoPrintln
    message: use the logger
    match: { pattern: "println($$$ARGS)" }
    fix: "logger.info($$$ARGS)"

  - id: NoDebugCall
    message: remove debug output
    match: { pattern: "debug($$$)" }
    fix: { delete: true }

  - id: CheckedRisky
    message: wrap in checked
    match: { pattern: risky($X), not: { inside: { kind: LAMBDA_EXPRESSION } } }
    fix: { insertBefore: "checked { ", insertAfter: " }" }
```

| Key | Effect |
|---|---|
| `replace: "<template>"` | replaces the matched node's text |
| `delete: true` | removes the matched node; a node alone on its line takes the line with it |
| `insertBefore` / `insertAfter: "<template>"` | inserts text around the matched node (together, not with `replace`/`delete`) |
| `addImport: a.b.C` (or a list) | adds `import a.b.C` unless the file already sees `C`: the same import, a star import of `a.b`, the file's package `a.b`, or a default import (`kotlin.*`, `kotlin.collections.*`, `kotlin.io.*`, `kotlin.text.*`, ..., `kotlin.jvm.*`, `java.lang.*`). It goes before the first import that sorts after it (else after the last); without imports, after the package directive, else after the `@file:` annotations, else at the start of the file, followed by a blank line. Imports that several fixes add to a file without imports form one block, and an import several fixes add is added once. When another `C` is imported, the fix is not made; when a fix made before it in the same run imports another `C`, it waits for the next run (where the import makes it a clash) |
| `removeImport: a.b.C` (or a list) | removes the exact `import a.b.C` (not aliased, not a star import) when the fixed file no longer mentions `C`: no occurrence of the word `C` outside the import and the spans the fix replaces (code, strings, comments and KDoc count), and none in the fix's replacement texts. Imports of names Kotlin calls without writing them (operators such as `plus`/`get`/`contains`/`compareTo`/`plusAssign`, `getValue`/`setValue`/`provideDelegate`, `invoke`, `iterator`/`next`/`hasNext`, `componentN`) are never removed. Conservative: each fix sees only its own edits, so when one run fixes several uses, the import stays (remove it by hand or with ktlint's `NoUnusedImports`); a fix that writes `C` and a fix that removes the import of `C` are not made in the same run (the one whose first edit comes first is) |

Templates can use the rule's options: `${options.name}` is the option `name` of the rule's
effective configuration, the rule's detekt.yml entry over its own `options:` mapping:

```yaml
  - id: InjectClock
    message: pass the clock
    options: { clockName: clock }            # defaults; detekt.yml `custom: { InjectClock: { clockName: c } }` wins
    match: { pattern: LocalDate.now() }
    fix: "LocalDate.now(${options.clockName})"
```

The value must be a string, number or boolean; a missing or other option fails the run when the
rules are configured (exit 2), naming the rule. Option names in `options:` cannot be rule
settings (`active`, `severity`, `includes`, `excludes`, `aliases`, `autoCorrect`).

The matched node is the node the matcher matched: the root of the `pattern` (e.g. the whole
`LocalDate.now()`), or the `CALL_EXPRESSION` (`now()`) of a bare `call:` matcher.

Templates interpolate metavariables: `$X` is the bound node's text, `$$$ARGS` the source text
from the first to the last bound node (separators and comments as written; empty for an empty
sequence). Any other `$` is literal, so Kotlin string templates (`"$name"`, `"${x}"`) pass
through. A template may only reference metavariables every match binds: those of a `pattern`
of the rule (also inside `all` and `call.arguments`), and those bound by every `any`
alternative; metavariables under `not`, `inside` and `has` and the anonymous `$_`/`$$$` are
rejected when the file is loaded, as are unknown keys.

Detekt settings apply: `@Suppress("Id")` and the other suppressions drop the finding with its
fix, baselined findings are still corrected (as detekt does), and `autoCorrect: false` on the
rule in detekt.yml turns the correction off (the rule's default is `true`). A corrected
finding does not fail the build; a finding whose fix is not made does.

All edits of one fix apply together or not at all. Fixes apply in one pass, in offset order;
a fix that overlaps a fix applied before it (e.g. a match nested in another match) is not made
and its finding stays (not auto-corrected): the next run makes it. Equal edits of several fixes
(the same import) are made once.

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
  (qualified expressions), `arguments` (call argument expressions), `comments` /
  `getComments({ maxBlankLines })` (see below), `is(kind)`, `equals(other)`.
- `ctx.report(node, message, fix?)` (a node, comment or KDoc; fixes: see below); `ctx.options`:
  the rule's detekt.yml entry as an object; `ctx.file`: the linted file (see below);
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

Fixes: `ctx.report(node, message, fix)` takes an edit built with `ctx.fix`, or an array of them
applied together (all or nothing):

```js
CALL_EXPRESSION(node, ctx) {
  if (ctx.semantic.call(node)?.fqName !== "java.time.LocalDate.now" || node.arguments.length > 0) return;
  ctx.report(node, "pass the clock", [
    ctx.fix.replaceRange(node.range[1] - 2, node.range[1], "(clock)"),
    ctx.fix.addImport("java.time.Clock"),
  ]);
},
```

| Builder | Edit |
|---|---|
| `ctx.fix.replace(node, text)` | replace the node's text (`replace`, `delete`, `insertBefore` and `insertAfter` also take a comment or KDoc) |
| `ctx.fix.delete(node)` | remove the node's text |
| `ctx.fix.insertBefore(node, text)` / `insertAfter(node, text)` | insert text before / after the node |
| `ctx.fix.replaceRange(start, end, text)` | replace the bytes `[start, end)` of the file (offsets as `node.range` reports them) |
| `ctx.fix.addImport(fqName)` | add `import fqName` as Tier 1 `addImport` does |
| `ctx.fix.removeImportIfUnused(fqName)` | remove `import fqName` as Tier 1 `removeImport` does |
| `ctx.fix.addArgument(call, text)` | append an argument to the parentheses of a call (or of the call a qualified expression selects): `f()` → `f(x)`, `f(a)` → `f(a, x)`, `f(a,)` → `f(a, x,)`, on a new line with the last argument's indentation when the arguments are one per line, `f { }` → `f(x) { }` |
| `ctx.fix.removeArgument(call, nameOrIndex)` | remove an argument in the parentheses by its name (`name = value`) or its index, with its comma: `f(a)` → `f()`, `f(a, b, c)` → `f(b, c)` / `f(a, c)` / `f(a, b)`; a trailing comma stays |

`addArgument` and `removeArgument` each replace the call's whole argument list (an end-of-line
comment after the last argument stays on its line), so one fix cannot combine two of them on
one call (the edits overlap: a `TypeError`); write the new list with `ctx.fix.replace` instead.
Two fixes of one run that change one call's arguments: the second waits for the next run.

Fixes are written only under `--auto-correct`/`--fix` and follow the Tier 1 rules above
(suppressions, `autoCorrect`, overlaps, one pass). A fix with an invalid range (outside the
file, `start > end`, not on a UTF-8 character boundary), with overlapping edits, with a value
not built by `ctx.fix`, with an import name that is not fully qualified, or an
`addArgument`/`removeArgument` on a node that is not a call or an argument that does not exist
throws a
`TypeError`: the run fails (exit 2) with the script's error before that lint's fixes are
written. A fix that changes
nothing is ignored (the finding is reported as not correctable).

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

### Comments, KDoc and files

Comments are trivia tokens of the tree (`children` skips them); rules reach them through the
nodes they belong to, through the file, or by visiting the comment kinds. A `//` or `/*` inside
a string literal is never a comment. Findings on comments are suppressed like any other: a
comment inside a `@Suppress("Id")` declaration (including the comments the parser binds to the
declaration, such as the ones directly before it) is suppressed.

**Attached comments.** For any node:

- *leading*: the comments directly before the node's first token (before its annotations and
  modifiers): a comment on the node's line, or a comment that starts its own line, with at most
  `maxBlankLines` (default 0) blank lines between it and the node or the next comment. A comment
  that ends a code line (`val a = 1 // a`) is that line's trailing comment, not the next
  node's leading one.
- *trailing*: the comments after the node's last token on the same line (a `,` or `;` in
  between is skipped).
- *KDoc*: the declaration's doc comment, else the closest KDoc among the leading comments.

Tier 1:

| Key | Matches |
|---|---|
| `comment: "<regex>"` | an attached comment (leading or trailing) whose content (text without `//`, `/*`, `*/`, KDoc `*`) matches |
| `comment: { regex, position: leading \| trailing \| any, maxBlankLines }` | the same, restricted by position; without `regex` any attached comment |
| `kdoc: true` / `kdoc: false` | the node has / has no KDoc |
| `kdoc: { regex, hasTag, tagSubjects }` | the node has a KDoc whose content matches `regex`, that has a tag of each `hasTag` name (`property`, `param`, ...), and whose tags (of a `hasTag` name, if given) name each subject of `tagSubjects`; a `$X` subject is the text bound to the metavariable `X` |
| `kind: EOL_COMMENT \| BLOCK_COMMENT \| KDOC` | the comment itself (`regex` matches its text with the markers) |
| `file: { path, notPath, name, package }` | `path`/`notPath`: detekt globs (as `includes`/`excludes`, tried on the `./`-prefixed and the plain project-relative path); `name`: regex on the file name; `package`: regex on the package name. AND with the other keys; it complements the rule-level `includes`/`excludes` |

```yaml
rules:
  # A column with a non-default FK option needs a reason comment.
  - id: ForeignKeyNeedsReason
    message: a non-default onDelete needs a reason comment
    match:
      kind: PROPERTY
      has: { pattern: ReferenceOption.SET_NULL }
      not: { comment: { position: leading } }
  # Every column of a table object is documented with @property.
  - id: ColumnNeedsDoc
    message: "missing @property $NAME"
    match:
      pattern: val $NAME = $_
      inside:
        kind: OBJECT_DECLARATION
        subtypeOf: com.example.db.Table
        not: { kdoc: { hasTag: property, tagSubjects: [$NAME] } }
  # Marker comments only in test sources.
  - id: TempHackInMain
    message: TEMP-HACK markers are allowed in test sources only
    match: { kind: EOL_COMMENT, regex: 'TEMP-HACK\(', file: { path: '**/src/main/**' } }
```

Scripts:

- `node.comments` → `{ leading: [Comment], trailing: [Comment], kdoc: KDoc | null }`;
  `node.getComments({ maxBlankLines: 1 })` widens the leading window.
- `Comment`: `kind` (`"line"`, `"block"`, `"kdoc"`), `text`, `content` (without markers),
  `range`, `node` (the comment token: `ctx.report(comment, ...)` reports on it), `kdoc` (a
  `"kdoc"` comment's parsed KDoc).
- `KDoc`: `summary` (the text before the first tag), `sections` (`[{ tag, subject, text }]`, one
  per block tag, `tag` without `@`, `subject` null for tags without one), `tags(name)`,
  `content`, `text`, `range`, `node`.
- `ctx.file`: `path` (project-relative, `/` separators), `name` (`FooSpec.kt`), `extension`
  (`kt`, `kts`), `packageName` (`""` for the root package), `imports`
  (`[{ fqName, alias, star }]`, `fqName` without `.*`), `isScript` (a `.kts` file), `comments`
  (all comments of the file in text order, for marker-style rules).
- `visit` accepts `EOL_COMMENT`, `BLOCK_COMMENT` and `KDOC` (`DOC_COMMENT`); such nodes have
  `kind` `EOL_COMMENT`, `BLOCK_COMMENT`, `DOC_COMMENT` (`is("KDOC")` is true for the latter).

```js
// A test class must live in a file of its name; the package must match the directory.
export default {
  id: "TestFileLayout",
  visit: {
    KT_FILE(node, ctx) {
      const m = /^src\/test\/kotlin\/(.*)\/[^/]+$/.exec(ctx.file.path);
      if (m && m[1].replaceAll("/", ".") !== ctx.file.packageName) ctx.report(node, "package does not match the directory");
    },
    CLASS(node, ctx) {
      const base = ctx.file.name.replace(/\.kts?$/, "");
      if (node.parent.kind === "KT_FILE" && /Spec$/.test(node.name) && node.name !== base) ctx.report(node, `${node.name} belongs in ${node.name}.kt`);
    },
  },
};
```

### Rule instances (`extends`)

An entry with `extends: <ruleId>` is another instance of a rule of the same rules file (a
pattern rule, a script rule, or another `extends` entry, in any order) with its own `id`:

```yaml
scripts: ['rules/forbiddenCall.js']
rules:
  - id: ForbiddenImportMain
    message: "forbidden import $X"
    excludes: ['**/test/**']
    match: { pattern: import $X, regex: 'org\.junit' }
  - id: ForbiddenImportTest            # same match, other files and message
    extends: ForbiddenImportMain
    includes: ['**/test/**']
    message: "tests must not import $X"
  - id: ForbiddenCallInTests           # a script rule with other options
    extends: ForbiddenCall
    includes: ['**/test/**']
    options: { names: [sleep] }        # seen as ctx.options, under the instance's detekt.yml entry
```

The instance inherits the base's behaviour: `match`, `fix`, `message`, `description` and
`severity` of a pattern rule (`message`/`description`/`severity` can be overridden; `match` and
`fix` cannot), the script, its exported `severity` and its `autoCorrect` default of a script rule.
It does not inherit `active`, `includes`, `excludes`, `aliases`, the detekt.yml options of the
base, nor the base's detekt.yml entry, also along a chain of `extends`: each instance is
configured, suppressed (`@Suppress("ForbiddenImportTest")`) and reported under its own id. The
`options:` of a pattern instance are merged over the base's `options:` defaults (for
`${options.name}` in the inherited `fix`); a script instance's `options:` are its own. Each script instance runs in a
script engine of its own, so module state is never shared between instances; `ctx.file` is
per rule. Built-in detekt rules cannot be extended.

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
