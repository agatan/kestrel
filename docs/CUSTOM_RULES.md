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
- `ctx.report(node, message)` (a node, comment or KDoc); `ctx.options`: the rule's detekt.yml
  entry as an object; `ctx.file`: the linted file (see below);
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

The instance inherits the base's behaviour: `match`, `message`, `description` and `severity` of
a pattern rule (`message`/`description`/`severity` can be overridden; `match` cannot), the script
and its exported `severity` of a script rule. It does not inherit `active`, `includes`,
`excludes`, `aliases`, `options`, nor the base's detekt.yml entry, also along a chain of
`extends`: each instance is configured, suppressed (`@Suppress("ForbiddenImportTest")`) and
reported under its own id. `options` apply to script rules only. Each script instance runs in a
script engine of its own, so module state is never shared between instances; `ctx.file` is
per rule. Built-in detekt rules cannot be extended.

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
