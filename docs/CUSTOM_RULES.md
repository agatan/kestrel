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

Implementation notes:

- Engine: goja (pure Go). It has no ES modules, so a rule module is rewritten to a script that
  evaluates to its default export. No engine exists unless scripts are configured. (The former
  Rust implementation embedded QuickJS; the API is the same.)
- ktrs selects nodes from the kind index and calls JS once per subscribed kind and file with all
  node ids; files without such nodes never enter JS. Engines are pooled per script set (a goja
  runtime is single-threaded); scripts are compiled once per engine, and every file sees fresh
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

### Tier 2, two-phase rules — cross-file project index (WS-6) — implemented

A single-file rule cannot see other files. A two-phase script rule collects facts from every
file, then checks them all at once. Typical rules: the same table name defined in two modules,
a declaration that is never registered, an input class that only one other file uses.

```js
// rules/duplicateTableName.js
const TABLE = new RegExp('^Table\\(\\s*"([^"]*)"\\s*\\)$');

export default {
  id: "DuplicateTableName",
  // Phase 1, once per file (in parallel): same handlers as `visit`, but ctx.emit, no ctx.report.
  collect: {
    SUPER_TYPE_CALL_ENTRY(node, ctx) {             // object Users : Table("users")
      const m = TABLE.exec(node.text);
      if (!m) return;
      let decl = node.parent;
      while (decl && decl.kind !== "OBJECT_DECLARATION") decl = decl.parent;
      if (decl) ctx.emit(m[1], { name: decl.name }, decl);   // key, data, anchor
    },
  },
  // Phase 2, once per run, over the facts of all files.
  finish(index, ctx) {
    for (const key of index.keys()) {
      const [first, ...rest] = index.get(key);
      for (const e of rest) {
        if (e.module !== first.module) {
          ctx.reportAt(e, `"${key}" is already defined by ${first.data.name} in ${first.module}`);
        }
      }
    }
  },
};
```

For `module-a/.../Users.kt` (`object Users : Table("users")`) and
`module-b/.../FakeUsers.kt` (`object FakeUsers : Table("users")`), the rule reports
`FakeUsers.kt:3:1: "users" is already defined by Users in module-a`.

API:

- `collect` takes the same node handlers as `visit`. A rule has either `visit` or `collect`
  and `finish`, never both.
- `ctx.emit(key, data, anchor?)` records a fact. `key` is converted to a string. `data` must be
  JSON data: `null`, booleans, finite numbers, strings, and arrays and plain objects of those,
  without cycles. Anything else (a function, a symbol, `undefined` inside an object or array,
  `NaN`, a `BigInt`, a `Map`, a class instance) is a `TypeError` that names its position, such
  as `data.items[2] is a function`. An omitted `data` is `null`. `anchor` is the node that
  findings on this fact point to. It defaults to the visited node. `ctx.options` and
  `ctx.semantic` are the same as in `visit`.
- `finish(index, ctx)` runs once, after every file is collected, also when no file emitted a
  fact (the index is then empty):
  - `index.keys()` returns the distinct keys, sorted.
  - `index.get(key)` returns the entries of a key (`[]` if there are none).
  - `index.entries()` returns all entries.
  - Each entry is `{ key, data, file, range, line, col, module }`:
    - `file` is the path relative to the base directory (`--base`, or the project root under
      `ktrs check`).
    - `range` is the anchor's `[start, end]` byte offsets.
    - `line` and `col` are the 1-based position of the anchor.
    - `module` is the Gradle project path of the detekt task under `ktrs check` (`:module-a`).
      Under `ktrs lint`, it is the top-level directory of `file` (`module-a`). It is `""` for a
      file directly in the base directory or outside of it.
  - `ctx.reportAt(entry, message)` reports a finding at the entry's anchor. An object with
    the `file` and `range` of an entry is accepted too. Any other object is an error.
  - `ctx.options` is available. `ctx.semantic` is `null`: there is no single file.
- Determinism: entries are sorted by file path, then by anchor offset. Facts of one offset keep
  the order they were emitted in. The findings do not depend on the number of worker threads or
  on the order in which files are linted. A test checks `-j1` against `-j8` and shuffled files.
- Suppression: `@Suppress("DuplicateTableName")` (and `ignoreAnnotated`/`ignoreFunction`) on the
  anchor or around it drops the findings anchored there. The suppressed file is still
  collected, so its facts still count for the findings of other files. This also applies to
  `@file:Suppress`.
- Path filters: `includes`/`excludes` of the rule or rule set limit the files that `collect`
  visits. Excluded files contribute no facts.
- Baselines: findings carry the anchor's signature, so detekt baselines list them like other
  findings.
- Scope: `ktrs lint` builds one index over all files of the run. `ktrs check` builds one index
  per lint group (the detekt tasks with identical settings, linted by one engine). Two tasks
  with different detekt configs therefore do not share an index.
- Cache: under `ktrs check`, the facts of a file are stored with its cached lint result (the
  `facts` of the file's entry in `build/ktrs/go-cache/lint.json`). The cache key covers the file
  content and the rule scripts. An incremental run collects only the changed files, then
  `finish` runs over cached and fresh facts.
- Not in v1: auto-correct from `finish` (findings only), and `ctx.semantic` in `finish`.
  Collect the type facts you need in `collect` instead.
- Module rewriting limitation: the rule-module rewriter does not tokenize regular-expression
  literals. A regex literal that contains a quote character fails to load ("unterminated
  string"). Use `new RegExp('...')` for such patterns.

More examples, all tested in `internal/lint/project_test.go`:

- **Unregistered table.** `object Archive : Table("archive")` is not referenced from any
  `Schema(tables = listOf(...))`. `collect` emits `declared` facts (anchored at the object) and
  `registered` facts (the `listOf` arguments). `finish` reports the declared facts that are not
  registered.
- **Single-use input class.** `data class RenameFooInput(...)` in `Inputs.kt` is only used in
  `FooMutation.kt`. `collect` emits the declaration and every `USER_TYPE` use under the class
  name. `finish` reports a declaration whose uses are all in one other file.

Implementation notes: Engine.lint returns the issues and the facts (`lint.Fact`) of a file.
`Engine.Finish` sorts all facts, groups them by rule, and runs each rule's `finish` in a fresh
goja runtime, bounded by the script timeout. `ktrs lint` (`Engine.LintFiles`) calls it after the
parallel per-file pass. `ktrs check` calls it per lint group over the cached and fresh results.

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
