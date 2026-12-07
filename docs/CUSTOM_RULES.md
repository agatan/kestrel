# Custom rules without a build

Requirement: teams add project-specific, type-aware rules without a toolchain or a
custom kestrel build, so CI stays "download one binary, run it".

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

## Running custom rules: built-in rules are opt-in

`kestrel lint` and `kestrel check` run the custom rules and, by default, no built-in detekt/ktlint
rule, so kestrel can run next to an existing detekt job. Select built-in rules in
`.kestrel/config.yml` (project root; for `kestrel lint` the `--base` directory) or with
`--builtin-rules` (which wins):

```yaml
# .kestrel/config.yml
builtinRules: [potential-bugs, style:MagicNumber]   # presets: all, detekt, detekt-2.0-alpha.7, ktlint; true = all, false/[] = none
```

```sh
kestrel lint src/                                        # custom rules only (.kestrel/rules.yml)
kestrel lint --builtin-rules detekt,ktlint src/          # plus every built-in rule
kestrel check . --custom-only                            # custom rules only, whatever .kestrel/config.yml selects
```

An entry is a preset (`all`; `detekt`: every detekt rule set; `ktlint`: the ktlint wrapper, or
detekt 1.x's `formatting`), a dialect preset (`detekt-1.x`, `detekt-2.0-alpha.6`,
`detekt-2.0-alpha.7`: `detekt`, with the rule configuration read in that detekt release's dialect,
its rule sets and defaults; the default dialect is 2.0.0-alpha.6, and two dialect presets together
are an error), a rule set (`potential-bugs`) or a rule as reports print it (`style:MagicNumber`);
one that matches no built-in rule is an error. `.kestrel/config.yml` configures the selected
built-in rules and every custom rule: `active`, `autoCorrect`,
`excludes`/`includes`, `severity` and the rules' options, under the rule set of the rule
(`custom` unless the rules file sets `ruleSet:`):

```yaml
# .kestrel/config.yml
custom:
  NoSleep:
    excludes: ['**/test/**']
```

`kestrel check` lints per compilation: its Kotlin sources, with type resolution, so typed custom
rules and the built-in rules work without detekt at all. Without any active rule `kestrel check`
skips the lint (`no rule is active: lint skipped`), and `kestrel lint` exits 2.

### Moving off detekt.yml: `kestrel migrate-detekt`

`.kestrel/config.yml` takes detekt's config format, so it holds all of a project's rule
configuration. `kestrel migrate-detekt` writes it from the existing detekt configs:

```sh
kestrel migrate-detekt --from config/detekt/detekt.yml --detekt-version 2.0.0-alpha.7 --dry-run
kestrel migrate-detekt --from config/detekt/detekt.yml --detekt-version 2.0.0-alpha.7   # writes .kestrel/config.yml
kestrel check --write-baseline .kestrel/baseline.json
```

`builtinRules` lists the rule sets detekt runs under the config (the `detekt` preset when all run;
not those with `active: false`; `ktlint` when the config has the ktlint wrapper's rule set). With
`--detekt-version` it is that release's dialect preset instead (`[detekt-2.0-alpha.7, ktlint]`),
and the rule sets detekt does not run keep their `active: false`. Then
every rule set's and rule's settings are carried over as written (regexes and quoting included;
the file is read back before it is written). Left out, and reported on stderr: detekt's run
settings (`config`, `processors`, `console-reports`, `output-reports`, and `build` except for 1.x,
whose `maxIssues` kestrel applies), rules the dialect does not have, and the rule sets of detekt
plugins. Those stay in the file as comments: port their rules to `.kestrel/rules.yml` and move
their configuration back under the rule set. A rule set `.kestrel/rules.yml` already defines is
carried over. Later `--from` files override earlier ones; `--out` writes elsewhere, an existing
file is kept unless `--force`.

### Legacy detekt compatibility

Existing setups that read detekt's files directly keep working; new setups use the `.kestrel/`
files above, and `kestrel migrate-detekt` moves an old one over.

- `kestrel lint --config detekt.yml` and `kestrel check --detekt-config FILE`: a detekt config
  under `.kestrel/config.yml`. A `kestrel-rules.yml` next to it applies to its files.
- `kestrel check --detekt-task NAME` and `detektTasks:` lint the model's detekt tasks (each with
  its `detekt.yml` and baseline) instead of the compilations; `kestrelModel` exports them only
  for `detektTasks` or `-Pkestrel.includeDetekt`. Without detekt tasks, `detekt.yml` at the root
  is read under `.kestrel/config.yml`.
- `kestrel lint --detekt-version` and `detektVersion:` select the config dialect. A dialect preset
  of `builtinRules` replaces them; `--detekt-version` wins over the preset, and a `detektVersion:`
  of another dialect than the preset is an error.
- `--baseline` and `--write-baseline` read and write detekt's `baseline.xml` for a `.xml` path.
- `kestrel.yml` and `kestrel-rules.yml` at the root are read when the `.kestrel/` file is absent.

### Baselines: `--write-baseline`, `--baseline`, `--fail-on-stale-baseline`

Adopting a rule on a code base with existing violations: snapshot them, fail on new ones, and
keep the snapshot from rotting.

```sh
kestrel check . --write-baseline .kestrel/baseline.json   # write today's findings; none is reported
kestrel check . --fail-on-stale-baseline                  # .kestrel/baseline.json is the default baseline
kestrel lint --base . --fail-on-stale-baseline src/
```

- `--write-baseline FILE` writes every finding of the run (also those `--baseline` suppresses;
  never `@Suppress`-ed ones nor those `--auto-correct`/`--fix` corrected) and reports none, so
  re-running with `--baseline FILE` reports nothing. (Legacy: a path ending in `.xml` writes
  detekt's `baseline.xml`, each id once, existing `<ManuallySuppressedIssues>` kept; a file of the
  other format at `FILE` is an error, never overwritten.)
- kestrel's format, one finding per line and sorted (the same findings always write the same
  file):

  ```json
  {
    "kestrelBaseline": 1,
    "issues": [
      {"rule":"custom:NoSleep","file":"src/main/kotlin/com/example/Jobs.kt","signature":"Thread.sleep(10)","count":2},
      {"rule":"project:DuplicateTableName","file":"src/test/kotlin/com/example/FakeUsers.kt","signature":"FakeUsers : Table"}
    ]
  }
  ```

  `rule` is `ruleSet:RuleId`, `file` is relative to the project (`kestrel check`: the root
  directory; `kestrel lint`: `--base`), `signature` is detekt's signature of the reported element
  (enclosing classes and the element; two-phase findings use the element `reportAt` names).
  No line numbers: an edit elsewhere in the file keeps the entry. `count` is the number of
  identical findings it covers (default 1).
- `--baseline FILE` reads a baseline (also detekt's, when the file starts with `<`). As in
  detekt, a listed finding is not reported however often it occurs. Without it
  `.kestrel/baseline.json` applies when it exists (legacy detekt tasks: else their own baselines).
- `--fail-on-stale-baseline` (or `failOnStaleBaseline: true` in `.kestrel/config.yml`) makes each entry
  that suppressed no finding an error: `error: stale baseline entry: "custom:NoSleep"
  "src/main/kotlin/com/example/Jobs.kt" "Thread.sleep(10)" (.kestrel/baseline.json)` on stderr
  (detekt ids for an XML baseline), `staleBaseline` entries in `kestrel check --format json`, and
  exit 1 even without new findings. Each entry is used by one finding: an entry of `count` 2
  with one finding left reports one stale entry. A finding `--auto-correct`/`--fix` corrected
  uses no entry (its violation is gone), so its entry is stale in the same run. Without a
  baseline, or with a baseline file that does not exist, the run exits 2. Combined with
  `--write-baseline` it exits 2 (the run replaces the baseline); `failOnStaleBaseline` of
  `.kestrel/config.yml` does not apply to a `--write-baseline` run. A finding several detekt tasks report
  for one file uses one entry.
- The stale check is for full runs: run it on every file the baseline covers. `kestrel lint` on a
  few files (or `kestrel check --detekt-task` on some tasks) leaves the other files' entries unused
  and reports them as stale.

## Design: two tiers, both configured in YAML in `.kestrel/`

### Tier 1 — declarative pattern rules (`.kestrel/rules.yml`) — implemented

Rules live in `.kestrel/rules.yml` at the project root (loaded automatically for every linted
file by `kestrel check`, and by `kestrel lint` from `--base dir`), or are passed with `--rules
file.yml` (repeatable). (Legacy: a `kestrel-rules.yml` next to a detekt config applies to that
config's files; at the root it is read only without `.kestrel/rules.yml`.)

```yaml
ruleSet: custom              # rule set id used in .kestrel/config.yml, @Suppress and reports (default: custom)
rules:
  - id: NoLocalDateNow       # rule id: @Suppress("NoLocalDateNow"), .kestrel/config.yml key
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
classes), tested by `internal/harness/customlint_test.go`: `docs/examples/kestrel-rules.yml`.

`.kestrel/config.yml` configures custom rules like built-in ones and wins over the rules file
(`custom: { NoLocalDateNow: { active: false } }`, `severity`, `excludes`, ...). Findings are
reported, suppressed (`@Suppress`, `@file:Suppress`, aliases) and fail the build exactly like
detekt findings.

#### Matchers

A matcher is a mapping; all its keys must match the same node (AND).

| Key | Matches | Needs types |
|---|---|---|
| `pattern: "<kotlin>"` | the code shape (see below) | no |
| `kind: CALL_EXPRESSION` | node kind (kestrel or PSI name: `FUN`/`FUNCTION`, `PROPERTY`, `CLASS`, `DOT_QUALIFIED_EXPRESSION`, ...) | no |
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
| `supertype: "..."` | a written supertype of a class or object matches (whole type text, without constructor arguments) | no |
| `comment: "<regex>"` / `comment: {...}` | the node has an attached comment whose content matches (see [Comments, KDoc and files](#comments-kdoc-and-files)) | no |
| `kdoc: true \| false \| {...}` | the node has (no) KDoc, or a matching one | no |
| `file: { path, notPath, name, package }` | the linted file's path, name or package | no |
| `new: true` / `new: false` | the declaration is absent from / present in the base revision (`--base-ref`, see [Base revision](#base-revision---base-ref-git-ref)) | no |
| `changed: true` / `changed: false` | the declaration is new or its text differs from the base revision / is unchanged | no |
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

Kotlin source, parsed with the kestrel parser into the PSI-shaped tree and compared structurally:
node kinds and token texts must be equal; whitespace, comments and list commas are ignored.

- `$NAME` matches any single node (an expression, a name, a type, an argument);
  `$_` matches without binding. A metavariable used twice must match equal text.
- `$$$NAME` (or `$$$`) matches any sequence of nodes, e.g. `log($FIRST, $$$REST)`.
- Expressions and statements (`a.b($X)`, `$X == $X`, `if ($C) $A else $B`) and declarations
  (`fun $NAME() {}`) are supported; the pattern must parse as Kotlin with metavariables in
  node positions.
- Messages may reference metavariables: `"Thread.sleep($MS) ..."`.

#### Fixes (`fix:`)

A rule with `fix:` is auto-correctable: `kestrel lint --auto-correct` and `kestrel check --fix` (alias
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
effective configuration, the rule's .kestrel/config.yml entry over its own `options:` mapping:

```yaml
  - id: InjectClock
    message: pass the clock
    options: { clockName: clock }            # defaults; .kestrel/config.yml `custom: { InjectClock: { clockName: c } }` wins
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
rule in .kestrel/config.yml turns the correction off (the rule's default is `true`). A corrected
finding does not fail the build; a finding whose fix is not made does.

All edits of one fix apply together or not at all. Fixes apply in one pass, in offset order;
a fix that overlaps a fix applied before it (e.g. a match nested in another match) is not made
and its finding stays (not auto-corrected): the next run makes it. Equal edits of several fixes
(the same import) are made once.

A fix that makes a line longer than `max_line_length` leaves the wrapping to ktlint's built-in
rules, and they may need more than one run to converge: run `--auto-correct` (or `--fix`) again
until it reports nothing new to correct.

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
| `supertype: <regex>` | `CLASS`, `OBJECT_DECLARATION` | the type text of some entry of the written supertype list matches, without the constructor call's arguments (the PSI-only counterpart of `subtypeOf`) |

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
`Repository<User>` matches `supertype: 'Repository<.*>'`, not `supertype: Repository`. A supertype
is matched by its type only, never by the constructor invocation: `object Orders : Table("orders")`
matches `supertype: Table` (or `com.example.Table` when written qualified), not
`supertype: 'Table\("orders"\)'`; match the arguments with `has:` and `argument:` (on the
supertype's constructor call).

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

For logic that patterns can't express, a rule is a JavaScript (or TypeScript) module run by the
goja engine (pure Go) embedded in kestrel — no Node, no build step. List the scripts in
`.kestrel/rules.yml` (paths relative to the file, so `.kestrel/rules/*.js`; `*` globs in the file name), or pass a script
directly with `--rules rule.js`:

```yaml
ruleSet: custom
scripts: ['rules/*.js', 'rules/*.ts']
```

```js
// rules/noSecretInLogs.js
export default {
  id: "NoSecretInLogs",                 // rule id (.kestrel/config.yml key, @Suppress name)
  description: "Secrets must not be logged",
  requiresTypes: true,                  // needs ctx.semantic: runs only with type resolution
  // optional: active (default true), severity, aliases (a name or a list: more @Suppress names,
  // as detekt's `aliases`); any other key is a load error
  visit: {
    // Called for each node of the kind (kestrel or PSI kind names: CALL_EXPRESSION, FUN/FUNCTION, ...).
    CALL_EXPRESSION(node, ctx) {
      const call = ctx.semantic.call(node);
      if (!call || !call.symbol.containingClass?.startsWith("org.slf4j.")) return;
      const words = ctx.options.words ?? ["password", "token"];   // .kestrel/config.yml options
      for (const arg of node.arguments) {
        if (words.some((w) => arg.text.toLowerCase().includes(w))) ctx.report(arg, `do not log ${arg.text}`);
      }
    },
  },
};
```

API (all handles are lazy: properties call into kestrel when read):

- `node`: `kind`, `text`, `range` (`[start, end]` offsets), `parent`, `children` (without
  whitespace/comments), `name` (declarations), `callee` (calls), `receiver`/`selector`
  (qualified expressions), `arguments` (call argument expressions), `comments` /
  `getComments({ maxBlankLines })` (see below), `is(kind)`, `equals(other)`.
- `ctx.report(node, message, fix?)` (a node, comment or KDoc; fixes: see below); `ctx.options`:
  the rule's .kestrel/config.yml entry as an object; `ctx.file`: the linted file (see below);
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

#### Semantic helpers for typed rules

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

#### Shared helpers: modules, `kestrel:std`, node helpers

Rules share code through ES module imports between script files:

```yaml
ruleSet: custom
scripts: ['rules/*.js', 'rules/*.ts']
lib: ['rules/lib']          # optional: files here are never registered as rules
```

```js
// rules/lib/table.js — a library: no `export default` rule
import { snakeToCamel } from "kestrel:std";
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

- Specifiers: `kestrel:std`, or a path relative to the importing file (`./lib/table.js`,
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

`kestrel:std` (pure functions): `camelToSnake("parseHTTPResponse")` → `parse_http_response`,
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

`ctx.option(name, default)`: the .kestrel/config.yml option or `default` when unset; with a list default, a
string value is split on commas (`forbidden: 'a, b'` → `["a", "b"]`); keys that are not set (also `toString` and other `Object.prototype` names) give `default`. `ctx.options` keeps strings,
numbers, lists and maps as JS values.

Implementation notes:

- Engine: goja (pure Go). It has no ES modules, so every module is rewritten to a factory
  function whose imports call back into kestrel's loader (`internal/lint/script_modules.go`). No
  engine exists unless scripts are configured. (The former
  Rust implementation embedded QuickJS; the API is the same.)
- kestrel selects nodes from the kind index and calls JS once per subscribed kind and file with all
  node ids; files without such nodes never enter JS. Engines are pooled per script set (a goja
  runtime is single-threaded); modules are compiled once per rules file, and every file sees fresh
  module state.
- `kind`, `parent`, `children`, `range` and `text` are read in JS from typed arrays of the file's
  tree (kinds, parents, subtree ends, byte and UTF-16 starts), handed to the engine once per
  file; the file text crosses once per file and `text` is a substring of it. Other properties
  (`name`, `callee`, `receiver`, `selector`, `arguments`, `ctx.semantic`) call into kestrel.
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
    options: { names: [sleep] }        # seen as ctx.options, under the instance's .kestrel/config.yml entry
```

The instance inherits the base's behaviour: `match`, `fix`, `message`, `description` and
`severity` of a pattern rule (`message`/`description`/`severity` can be overridden; `match` and
`fix` cannot), the script, its exported `severity` and its `autoCorrect` default of a script rule.
It does not inherit `active`, `includes`, `excludes`, `aliases`, the .kestrel/config.yml options of the
base, nor the base's .kestrel/config.yml entry, also along a chain of `extends`: each instance is
configured, suppressed (`@Suppress("ForbiddenImportTest")`) and reported under its own id. The
`options:` of a pattern instance are merged over the base's `options:` defaults (for
`${options.name}` in the inherited `fix`); a script instance's `options:` are its own. Each script instance runs in a
script engine of its own, so module state is never shared between instances; `ctx.file` is
per rule. Built-in detekt rules cannot be extended.

### Two-phase script rules (cross-file project index)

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
  findings on this fact point to. It defaults to the visited node. `ctx.options`,
  `ctx.option(name, default)`, `ctx.semantic` and `ctx.file` are the same as in `visit`;
  `ctx.report` and `ctx.fix` are not available (findings come from `finish`). Two-phase rules
  can import modules and `kestrel:std` like other scripts, and can be instantiated with `extends:`
  (each instance collects and finishes on its own).
- `finish(index, ctx)` runs once, after every file is collected, also when no file emitted a
  fact (the index is then empty):
  - `index.keys()` returns the distinct keys, sorted.
  - `index.get(key)` returns the entries of a key (`[]` if there are none).
  - `index.entries()` returns all entries.
  - Each entry is `{ key, data, file, range, line, col, module }`:
    - `file` is the path relative to the base directory (`--base`, or the project root under
      `kestrel check`).
    - `range` is the anchor's `[start, end]` byte offsets.
    - `line` and `col` are the 1-based position of the anchor.
    - `module` is the Gradle project path of the detekt task under `kestrel check` (`:module-a`).
      Under `kestrel lint`, it is the nearest directory of `file` below the base with a
      `build.gradle.kts`, `build.gradle` or `pom.xml` (`services/orders`), else the directory
      that holds its `src` directory, else its top-level directory (`module-a`); paths are
      relative to the base, with `/`. It is `""` for a file directly in the base directory or
      outside of it.
  - `ctx.reportAt(entry, message)` reports a finding at the entry's anchor. An object with
    the `file` and `range` of an entry is accepted too. Any other object is an error.
  - `ctx.options` and `ctx.option(name, default)` are available. `ctx.semantic` is `null`:
    there is no single file.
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
- Scope: `kestrel lint` builds one index over all files of the run. `kestrel check` builds one index
  per lint group (the detekt tasks with identical settings, linted by one engine). Two tasks
  with different detekt configs therefore do not share an index.
- Cache: under `kestrel check`, the facts of a file are stored with its cached lint result (the
  `facts` of the file's entry in `build/kestrel/cache/lint.json`). The cache key covers the file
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
goja runtime, bounded by the script timeout. `kestrel lint` (`Engine.LintFiles`) calls it after the
parallel per-file pass. `kestrel check` calls it per lint group over the cached and fresh results.

### Base revision (`--base-ref <git-ref>`)

Some rules are about a change, not about the code as it is: removing a parameter's default
breaks callers that omit the argument (invisible in a generated schema diff), and a convention
can apply to new API only. `--base-ref` gives custom rules each file's version in a git revision:

```sh
kestrel lint --base-ref origin/main src/          # --base <dir> stays the project directory
kestrel check --base-ref origin/main              # the lint half; not with --types-only
./gradlew kestrelCheck -Pkestrel.baseRef=origin/main # the same through the Gradle plugin
```

- The base version of a file is read with `git cat-file` at `<git-ref>`, by the file's path
  relative to the repository's top level (no rename detection: a moved file is new). The
  repository is the one containing the `--base` directory (`kestrel lint`, default: the working
  directory) or the project directory (`kestrel check`). An invalid ref, a directory outside a git
  repository or a failing read is an error (exit 2), never a silent pass.
- A file the base does not have (new, or outside the repository) is entirely new.
- Declarations of the two versions are matched by a stable key: the containing declarations'
  keys from the package, plus the declaration's name; functions and constructors add their
  parameter names (and functions their receiver type), parameters are the function's key plus
  their name. Examples: `com.example.api.FooQuery.search(q,limit)`,
  `com.example.api.FooQuery.search(q,limit)#limit`, `com.example.api.FooQuery.constructor(id)`,
  `com.example.api.FooQuery.Companion.create()`. Classes, objects (a companion without a name is
  `Companion`), enum entries, type aliases, properties, functions, constructors and their
  parameters have keys; declarations in lambdas, object literals, initializers, accessors and
  anonymous functions do not (they are never new or changed, `find` returns `null`). Renaming a
  parameter or adding one makes the function (and all its parameters) a new declaration; a
  changed parameter type is a change of the same function. Overloads with the same parameter
  names (`fun f(x: Int)`, `fun f(x: String)`, in either revision) are told apart by their
  parameter types: such an overload with a changed parameter type is new.
- "Changed" compares the declaration's text without comments and with whitespace between tokens
  normalized; KDoc and layout edits are no change, a trailing comma or an annotation is.
- Without `--base-ref`, a Tier 1 rule that uses `new:` or `changed:` anywhere (also under
  `not:`) does not run, `ctx.base` is `null` and `ctx.isNew`/`ctx.isChanged` are `false`: the
  rules report nothing and never fail. An empty `--base-ref ""` is an error.
- Only files with candidate nodes of such a rule read their base version (once per file). The
  resolved commit is part of `kestrel check`'s lint cache keys.

Tier 1: `new:` and `changed:` constrain a matcher like any other key; they need a `kind` or
`pattern` to anchor the rule. New API may only use `= null` defaults:

```yaml
rules:
  - id: NewApiNullDefaults
    message: "new API: parameter defaults must be null"
    match:
      kind: VALUE_PARAMETER
      new: true            # also true for a new parameter of an existing function
      regex: '='
      not:
        regex: '=\s*null$'
```

`fun listBars(page: Int = 1)` added to a class is reported; `fun listFoos(page: Int = 1)`, which
the base has, is not.

Tier 2: `ctx.base` is `null` without `--base-ref` or for a file the base does not have; else
`{ file, find(node) }`:

- `file`: `path` (relative to the repository, `/` separators), `packageName`, `text`, `root`
  (the base file's `KT_FILE` node);
- `find(node)`: the base declaration with the key of `node` (a node of the linted file), or
  `null`. Base nodes have `kind`, `text`, `range`, `parent`, `children`, `name`, `is(kind)`,
  `equals(other)`, `toString()` (no semantic model: the base is not type-checked).
- `ctx.isNew(node)`: the declaration is absent from the base; `ctx.isChanged(node)`: new, or
  its normalized text differs.

A default removed from a parameter:

```js
export default {
  id: "RemovedParameterDefault",
  visit: {
    VALUE_PARAMETER(node, ctx) {
      const before = ctx.base?.find(node);
      if (before && hasDefault(before) && !hasDefault(node)) {
        ctx.report(node, `default removed from '${node.name}': callers that omit it break`);
      }
    },
  },
};
const hasDefault = (p) => p.children.some((c) => c.kind === "EQ");
```

With `fun search(q: String, limit: Int? = null)` in the base and `fun search(q: String, limit:
Int?)` in the working tree, `limit` is reported.

### Tier 3 — compiled rules (removed)

The former Rust implementation could link rule crates into a custom binary
(`examples/custom-rules`). The Go implementation has no such API; Tiers 1 and 2 cover those rules
([EXTENSIBILITY.md](EXTENSIBILITY.md)).
