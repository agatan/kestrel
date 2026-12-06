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
| `returnType`, `parameterType`, `propertyType` | the written type of a declaration (regex); with type predicates, its declared or inferred type (see "Declaration and literal predicates") | text: no; type: yes |
| `defaultValue: m` / `hasDefault: true` | a parameter's default value matches `m` / the parameter has (or lacks) one | no |
| `stringValue: "..."` | the content of a string literal without templates contains a match (escapes resolved) | no |
| `argument: { name, index, named, value }` | some written value argument matches | no |
| `directlyInside: m` / `child: m` | the parent / a child matches, looking through wrapper nodes | — |
| `insideLoop: true` | inside a loop or the lambda of a loop function (`forEach`, `map`, ...) | no (types refine) |
| `supertype: "..."` | a written supertype of a class or object matches (whole text) | no |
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

#### Declaration and literal predicates

These keys answer questions that a `regex` over node text only approximates. Each one works on
the syntax tree; only the type forms of `returnType`, `parameterType` and `propertyType` need
type resolution. A key that implies node kinds also tells the rule which nodes to visit
(`stringValue` visits `STRING_TEMPLATE`, `hasDefault` visits `VALUE_PARAMETER`, and so on), and a
bare `argument` visits `CALL_EXPRESSION` like a bare `call`. An `any` visits the union of its
alternatives' kinds (`any: [{ argument: ... }, { stringValue: ... }]` visits calls and string
literals); inside an `all`, a `kind` or `pattern` decides over the call default of `call` and
`argument`.

| Key | Visits | Matches |
|---|---|---|
| `returnType: <regex>` | `FUN`, getter (`PROPERTY_ACCESSOR`) | the written return type; a getter without one uses the property's written type |
| `parameterType: <regex>` | `VALUE_PARAMETER` | the written parameter type |
| `propertyType: <regex>` | `PROPERTY`, constructor `val`/`var` parameters | the written property type |
| `returnType: { text, is, subtypeOf, notSubtypeOf, nullable, platform }` | as above | `text` is the regex form; the other keys are type predicates (see "Type predicates") on the declared or inferred type, so `fun f() = true` matches `{ is: kotlin.Boolean }`. Needs types |
| `defaultValue: m` | `VALUE_PARAMETER` | the default value expression matches `m` |
| `hasDefault: true` / `false` | `VALUE_PARAMETER` | the parameter has / has no default value |
| `stringValue: <regex>` or `{ regex: ... }` | `STRING_TEMPLATE` | the literal's content contains a match, without quotes and with escapes resolved (`"\u6CE8"` is `注`); a string with `$x`/`${...}` templates never matches |
| `argument: { name, index, named, value }` | call-like nodes | some written value argument satisfies every given key: `name` (written as `name = ...`), `index` (0-based position among the written arguments, the trailing lambda last), `named: true` / `false` (positional), `value: m` (the argument expression). Works on calls (also as the selector of `a.b(...)`), annotations and constructor calls of supertypes and delegations |
| `directlyInside: m` | any | the parent matches. Wrapper nodes are looked through: each ancestor up to and including the first one that is not a wrapper is tried |
| `child: m` | any | a child matches, looking through wrapper children (the inverse of `directlyInside`) |
| `insideLoop: true` / `false` / `{ functions, callees }` | any | inside the body or condition of `for`/`while`/`do-while` (not the iterated expression of `for`), or inside a lambda or anonymous function passed to a loop function, without crossing a named function, class or object declaration |
| `supertype: <regex>` | `CLASS`, `OBJECT_DECLARATION` | some entry of the written supertype list matches (the PSI-only counterpart of `subtypeOf`) |

Wrapper nodes are `BLOCK`, `CLASS_BODY`, `PRIMARY_CONSTRUCTOR`, `VALUE_PARAMETER_LIST`,
`VALUE_ARGUMENT_LIST`, `VALUE_ARGUMENT`, `LAMBDA_ARGUMENT`, `FUNCTION_LITERAL`, `THEN`, `ELSE`,
`BODY`, `CONDITION`, `LOOP_RANGE`, `PARENTHESIZED`, `ANNOTATED_EXPRESSION` and
`LABELED_EXPRESSION`. So a statement of a function body is `directlyInside: { kind: FUN }`, a
statement of an `if` branch is not, and a primary-constructor parameter is
`directlyInside: { kind: CLASS }`.

Written types (`returnType`, `parameterType`, `propertyType`, `supertype` regexes) must match the
**whole** type text, so `returnType: Boolean` does not match `Boolean?` or `List<Boolean>`. The
text drops comments and annotations and normalizes whitespace: `Map<String, Int>`, `String?`,
`(Int) -> Unit`, `suspend () -> Unit`. Type arguments are part of the text: a supertype written
`Repository<User>` matches `supertype: 'Repository<.*>'`, not `supertype: Repository`.

`insideLoop` loop functions are, by default, `forEach`, `forEachIndexed`, `onEach`, `map`,
`mapNotNull`, `flatMap`, `filter`, `associate*`, `groupBy`, `sumOf`, `fold`, `reduce`, `any`,
`all`, `none`, `count`, `find`, `first`, `repeat` and similar (`defaultLoopFunctions` in
`internal/lint/custom_decl.go`). `functions: [...]` replaces that list. Without types, the
callee's name decides. With types, the call must also resolve to a declaration matching one of
`callees` (globs; default `kotlin.collections.*`, `kotlin.sequences.*`, `kotlin.text.*`,
`kotlin.repeat`, `java.lang.Iterable.forEach`, `java.util.Map.forEach`), so a project's own
`forEach` member does not count. A rule using `insideLoop` therefore runs in every detekt task and
turns on type resolution in tasks with a classpath, even when no other rule needs types.

Examples (tested in `internal/lint/custom_decl_test.go` and
`internal/harness/customlint_decl_test.go`):

```yaml
rules:
  - id: MutationReturnsBoolean          # declared or inferred: needs types
    message: mutations return the changed entity, not Boolean
    match:
      returnType: { is: kotlin.Boolean }
      inside: { kind: CLASS, name: 'Mutation$' }

  - id: InputDefaultsToNull             # data class SearchInput(val limit: Int = 20)
    message: input properties default to null
    match:
      kind: VALUE_PARAMETER
      directlyInside: { kind: CLASS, name: 'Input$' }
      defaultValue: { not: { pattern: 'null' } }

  - id: NamedSwitchArguments            # Switch.of(Foo.A, Foo.B, Foo.C)
    message: name the arguments of Switch.of
    match:
      pattern: Switch.of($$$)
      argument: { named: false }

  - id: InsertInLoop                    # rows.forEach { Items.insert(it) }
    message: batch the inserts
    match:
      pattern: Items.insert($$$)
      insideLoop: true

  - id: JapaneseTestNames               # test("cancels an order") { ... }
    message: test names are written in Japanese
    match:
      kind: CALL_EXPRESSION
      regex: '^test\b'
      argument:
        index: 0
        value: { not: { stringValue: '\p{Han}|\p{Hiragana}|\p{Katakana}' } }
```

#### Regex dialect

Tier-1 regexes (`regex`, `name`, `stringValue`, and the type-text keys) use Go's RE2 syntax:
matching takes linear time, so a rule cannot hang the lint run. RE2 has no lookahead or
lookbehind, no backreferences, no atomic groups and no possessive quantifiers, and it spells
Unicode scripts `\p{Han}`, `\p{Hiragana}`, `\p{Katakana}` (not Java's `\p{IsHan}`). Loading a
rule that uses one of these fails with an error that names the construct and the alternative:

```text
rule `A`: `regex` regex "foo(?!bar)": lookahead is not supported (RE2, Go regexp syntax); use a
`not:` matcher for the excluded case, or a Tier-2 script rule (JavaScript regexes support it)
```

Express an exclusion with `not:` (`{ regex: foo, not: { regex: foobar } }`) or write the rule as a
Tier-2 script, whose JavaScript regexes support lookaround and backreferences.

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

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
