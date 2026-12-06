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
| `receiver` | how the receivers are passed: `explicit` (the dispatch or extension receiver is written at the call site, `Orders.id`), `implicit` (none is written and one is an implicit `this` of a class, object, extension function or lambda with receiver), `none` (no receiver: top-level functions, Java statics) |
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
    dispatchReceiver, extensionReceiver, dispatchReceiverKind, extensionReceiverKind,
    implicitReceiverSymbol, returnType, arguments: [{ node, parameter }], typeArguments,
    implicitInvoke }` or `null` (receiver kinds: see "Semantic helpers for typed rules" below);
  - `whenInfo(node)`: the cases of a `when` (below);
  - `typeOf(node)` (expressions after smart casts, and type references), `reference(node)`,
    `declaration(node)`, `diagnostics(node)` (`[{ factory, message }]`);
  - types: `fqName`, `nullable` (written `?`), `canBeNull`, `platform`, `arguments`,
    `isSubtypeOf(fqName)`, `classSymbol` (the symbol of the type's class, or `null`), `toString()`;
  - symbols: `kind`, `name`, `fqName`, `id`, `containingClass`, `origin`, `visibility`,
    `modality`, `modifiers`, `isExtension`, `annotations` (`[{ fqName, arguments }]`),
    `hasAnnotation(fq)`, `parameters` (`[{ name, type, hasDefaultValue, vararg }]`),
    `returnType`, `overridden` (directly overridden declarations), `allOverridden` (directly or
    transitively overridden, each once), `supertypes` (declared direct supertypes of a class-like
    symbol, `[]` otherwise), `isSubtypeOf(fqName)` (a class-like symbol that is `fqName` or
    extends/implements it, directly or transitively; `false` for other symbols), `classKind`,
    `isData`, `isValue`, `isSealed`, `isCompanion`, `members(options)`, `enumEntries`,
    `sealedSubclasses` (below).

#### Semantic helpers for typed rules (WS-5)

Receivers, class shape and `when` cases, for rules that need more than the callee and types.

**Receiver kinds.** `call.dispatchReceiverKind` and `call.extensionReceiverKind` are each one
of `"explicit"` (written at the call site: `b.get()`, `Orders.id`, `1.plusV()`),
`"implicitThis"` (the implicit `this` of a class, object or extension function),
`"implicitLambdaReceiver"` (the implicit `this` of a lambda or anonymous function with receiver:
`with(b) { get() }`, `fun Box.() { get() }`)
or `"none"` (the call has no such receiver). `call.implicitReceiverSymbol` is the symbol whose
implicit `this` was used — the class or object, the extension function, or the lambda (kind
`AnonymousFunction`); the dispatch receiver's owner wins when both receivers are implicit;
`null` when neither is. Tier 1 has the coarser `call: { receiver: explicit | implicit | none }`.

```yaml
  - id: ImplicitColumn            # `id` resolved through the table object's `this`, not `Orders.id`
    message: qualify the column with its table
    match:
      kind: REFERENCE_EXPRESSION  # a property access; a bare `call` visits CALL_EXPRESSION only
      call: { receiver: implicit, returnType: com.example.repo.Column }
      inside: { kind: LAMBDA_EXPRESSION }
```

**Class shape.** On class-like symbols (from `declaration(node)`, `reference(node)`,
`type.classSymbol`, ...):

| Property | Value |
|---|---|
| `classKind` | `"class"`, `"interface"`, `"enum"`, `"enumEntry"`, `"object"` (also anonymous objects and companions), `"annotation"`; `null` for functions, properties and type aliases |
| `isData`, `isValue`, `isSealed`, `isCompanion` | the class is a `data`/`value` class, `sealed` (class or interface), a `companion object` |
| `members()` | declared members as symbols (`kind`, `name`, `fqName`, ...): constructors, functions, properties, enum entries, nested classes, including compiler-generated ones (`copy`, `componentN`, `values`, `entries`) |
| `members({ inherited: true })` | the declared members, then the inherited functions and properties of the member scope |
| `enumEntries` | entry names of an enum class in declaration order (`["ADMIN", "MEMBER"]`), `[]` otherwise |
| `sealedSubclasses` | direct subclasses of a sealed class or interface as symbols; for a source class those of the analyzed module (Kotlin requires them in the same module and package) |

`origin` (`"Source"`, `"Library"`, `"JavaLibrary"`, ...) tells source classes from library ones.

```js
// Non-scalar parameters of API classes must be source classes named *Input; enums are exempt.
FUN(node, ctx) {
  const f = ctx.semantic.declaration(node);
  if (!f?.containingClass) return;
  for (const p of f.parameters) {
    const c = p.type?.classSymbol;
    if (c && c.origin === "Source" && c.classKind !== "enum" && !c.name.endsWith("Input")) {
      ctx.report(node, `${p.name}: ${c.name} is not an *Input class`);
    }
  }
},
```

**`when` cases.** `ctx.semantic.whenInfo(node)` on a `WHEN` node (else `null`) returns:

| Field | Value |
|---|---|
| `subjectType` | the type of the subject expression or of `when (val x = ...)`; `null` without a subject |
| `subjectKind` | `"enum"`, `"sealed"`, `"boolean"`, or `"other"` (no closed set of cases) |
| `hasElse` | the `when` has an `else` branch |
| `entries` | the cases of the subject: enum entry names, FQ names of the direct sealed subclasses (preceded by the class itself for a sealed Java class that is not abstract), or `"true"`, `"false"`; plus `"null"` for a nullable subject; `[]` for `"other"` |
| `coveredEntries` | the entries a branch names: `Role.ADMIN`/`ADMIN`, `is T` (covers the entries that are `T` or its subtypes), `Obj` (a non-nullable value of an object type compared by equality), `true`/`false`, `null`/`is T?`; a sealed subclass that is itself sealed (and abstract) is covered when all its subclasses are, an enum subclass when all its entries are compared. Branches with a guard (`is A if cond`) and negated `!is` cover nothing; `else` covers nothing |
| `missingEntries` | the other entries, in entry order |
| `exhaustive` | an `else` branch, no missing entry, or the compiler found the `when` exhaustive |

```js
// A when over an enum must not hide a sentinel entry in `else`.
WHEN(node, ctx) {
  const w = ctx.semantic.whenInfo(node);
  if (w.subjectKind === "enum" && w.hasElse && w.missingEntries.includes("UNKNOWN")) {
    ctx.report(node, "UNKNOWN is absorbed by else");
  }
},
```

Tests: `internal/harness/customlint_semantic_test.go`.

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

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
