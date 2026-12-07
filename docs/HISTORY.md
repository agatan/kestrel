# kestrel history (dated logs of past passes)

Sections before "Rename to kestrel" use the project's former name, ktrs.


Moved out of docs/STATUS.md on 2026-11-10. Each section records what a pass changed, why, and
its numbers at the time; later sections supersede statements made here (in particular "the
real-project goal is met": it meant no false errors, see STATUS.md C2). Nothing here is current:
the current state is docs/STATUS.md. The last section archives the old 1,240-line STATUS.md
(evidence, plans, merge logs of 2026-11-10 to 2026-11-24).

## v0.4.2: checkstyle stdout, build/ excludes, action report guard (2026-12-08)

Goal: the GitHub Action's reviewdog reporter posts kestrel's findings on projects with compiler
warnings, and migrated configs do not lint generated sources.

- **`kestrel check --format checkstyle`** printed kotlinc's diagnostics (`w: file://...
  is deprecated`) on stdout before the XML. reviewdog (latest, `-f=checkstyle`) reads such a
  report as no findings and exits 0, so nothing was posted and the step passed. `check.Output` now prints the diagnostics
  and internal errors on stderr under checkstyle; text and JSON are unchanged. Tests:
  `internal/check` `TestCheckstyleOutputPrintsDiagnosticsOnStderr`, `internal/cli`
  `TestCheckCheckstyleStdoutIsXMLAlone` (a real `@Deprecated` call; both fail without the fix).
- **`kestrel migrate-detekt`** writes `excludes: [build/**, **/build/**]`, merged into a
  top-level `excludes` list of the input without duplicates. `**/build/**` alone does not match a
  root-level `build/` (measured with `lint.Glob`), hence both. A source package directory named
  `build` is excluded too.
- **action.yml**: the Run step posts only a report that starts with `<?xml` and ends with
  `</checkstyle>` (this also guards older releases pinned with `version:`); a reviewdog parse
  error is an error, not the fork-token warning; either fails the last step after kestrel's own
  exit code. `actions/cache`, `cache/restore` and `cache/save` v4 -> v5 (node24), also in
  `ci.yml`. Checked with actionlint 1.7.12 (workflows) and shellcheck 0.11.0 on every `run:`
  block of action.yml.

## Config boundary: .kestrel/ first, detekt dialect presets (2026-12-07)

Goal: `.kestrel/config.yml`, `.kestrel/rules.yml` and `.kestrel/baseline.json` are the one
configuration surface; flags and keys that read detekt's files directly are legacy.

- **Dialect presets** (`internal/lint/builtin.go`): `builtinRules` takes `detekt-1.x`,
  `detekt-2.0-alpha.6` and `detekt-2.0-alpha.7`, the `detekt` preset with the rule configuration
  read in that release's dialect. Two dialects in one selection exit 2. The dialect resolves as
  `--detekt-version`, then the effective selection's preset (`--builtin-rules` over
  `.kestrel/config.yml`), then the legacy `detektVersion` key; a `detektVersion` of another
  dialect than the file's preset exits 2.
- **`kestrel migrate-detekt --detekt-version`** writes the dialect preset (plus `ktlint` when
  configured) instead of `detektVersion` and a rule-set list: the rule sets detekt does not run
  keep their `active: false`, so the preset runs the same rules (the CLI test lints with the
  generated file).
- **Help text, README, CUSTOM_RULES.md, skills/kestrel-rules**: `--config`, `--detekt-config`,
  `--detekt-task`/`detektTasks`, `--detekt-version`/`detektVersion`, XML baselines and the root
  `kestrel.yml`/`kestrel-rules.yml` moved to a "Legacy detekt compatibility" block.

## v0.4.1: kestrel migrate-detekt, .kestrel/config.yml for kestrel lint (2026-12-07)

Goal: a project drops `detekt.yml` and configures `kestrel lint` and `kestrel check` only through
`.kestrel/config.yml`.

- **One project file for both commands** (`lint.ProjectFile`, `internal/lint/settings.go`): parsed
  once; its rule configuration lies over the detekt config (`kestrel lint`: over `--config`), its
  `excludes` drop files (`kestrel lint`: relative to `--base`), and the new `detektVersion` picks
  the config dialect (`kestrel lint`: under `--detekt-version`; `kestrel check`: for tasks the model
  has no detekt version for, which includes the compilations' lint without detekt tasks; a 1.x
  value has detekt-formatting as under `kestrel lint`).
- **`kestrel migrate-detekt`** (`internal/lint/migrate.go`, `internal/cli/migrate.go`): reads
  detekt configs with kestrel's YAML parser, merges later `--from` files over earlier ones, writes
  `detektVersion`, `builtinRules` (the rule sets detekt runs under the config) and every known
  rule set's settings; reports and leaves out detekt's run sections (`build` stays for 1.x),
  rules the dialect lacks and plugin rule sets (kept as comments; a rule set of
  `.kestrel/rules.yml` is carried over). `FormatYAML` quotes only what needs it, and the output
  is parsed back and compared with the generated tree before it is written.
- **Review fixes**: `--out` is created exclusively, or with `--force` replaced by renaming a
  temporary file over it; a directory or symbolic link is refused. Folded scalars (`>`) fold as
  YAML 1.2 does (one empty line is one line break, more-indented lines keep their breaks); they
  gained a blank line per paragraph break and folded more-indented lines before. `kestrel lint
  --detekt-version` takes the versions `detektVersion` takes. The header names the `--from`
  files relative to the project.

## v0.4.0: .kestrel/, GitHub Action (2026-12-07)

Goal: a Kotlin/Gradle repository adopts kestrel in CI with a few lines of workflow YAML, without
detekt's Gradle plugin or a build change.

- **Project files in `.kestrel/`** (`internal/lint/layout.go`): `config.yml`, `rules.yml` (applies
  to every linted task; `scripts:`/`lib:` relative to `.kestrel/`) and `baseline.json` (the
  baseline without `--baseline`, for `kestrel check` and `kestrel lint`). The root `kestrel.yml`
  and `kestrel-rules.yml` are read when the `.kestrel/` file is absent; a `kestrel-rules.yml`
  next to a task's `detekt.yml` still applies to that task.
- **Detekt tasks only when selected.** `kestrelModel` collects Gradle's detekt tasks only for
  `detektTasks` of `.kestrel/config.yml` (else `kestrel.yml`) or `-Pkestrel.includeDetekt`
  (`-Pkestrel.typesOnly` still leaves them out); the configuration file is a configuration-cache
  input. `kestrel check` on a model without them lints the compilations with the custom rules
  and the selected built-in rules, configured by `.kestrel/config.yml` (before: an error when
  built-in rules were selected).
- **Cache soundness.** `--no-stat-cache` (default under `CI=true`) hashes jars, class
  directories, the executable and the JDK image on every run instead of trusting their recorded
  size and mtime (sources are keyed by inode and ctime as well and stay memoized). `--base-ref`
  lint keys include each file's repository path, so retargeting a symbolic link of a source
  directory misses. `types.json`, `lint.json` and `files.json` with missing fields, malformed
  keys, entries without a result or malformed ranges are ignored whole with a warning.
- **Release assets.** `release.yml` adds `kestrel-gradle-plugin-<version>.jar`,
  `kestrel-init.gradle` (applies the jar next to it, `-Dkestrel.pluginJar` or
  `KESTREL_PLUGIN_JAR`) and their `.sha256`, with a smoke test of the init script. The plugin
  installer accepted only a bare digest and rejected the `sha256sum`-format `.sha256` files
  releases ship since v0.3.1; it accepts both now.
- **GitHub Action** (`action.yml`, composite): resolves the release from its own ref and
  repository (`github.action_*`, else the `_actions/<owner>/<name>/<ref>` path), downloads and
  verifies the assets, caches them and `build/kestrel/cache` (pull requests restore only), runs
  `kestrelModel` through the init script and `kestrel check` (or `kestrel lint`), optionally posts
  the checkstyle report with reviewdog, and fails with kestrel's exit code after the cache save.

Not run: the action end to end on GitHub (its scripts were run locally with simulated inputs and
pass shellcheck), and the release workflow (its jar packaging and init script smoke test were run
locally).

## Content-hash check cache (2026-12-07)

A cache directory restored with `actions/cache` on a fresh CI runner missed 127 of 197 sessions
after a one-line comment edit of a leaf file (and after reverting it). Causes in
`internal/check/cache.go`: the binary classpath entries (jars, class directories), the kestrel
executable and the JDK image were keyed by `statKey`, the size and modification time of every
file below them, and a class directory's key also hashed each entry's absolute path. A fresh
runner gives every built or downloaded file a new modification time, so every session with such
an entry on its classpath, and every dependent through the closure key, missed. Gradle's jar task
also stores the files' times in the jar, so a jar rebuilt from the same classes differs in bytes.

Now the keys are of contents: a jar by its entries' names and uncompressed contents in name
order, a class directory by its files' relative paths and contents, the executable and the JDK
image by their bytes, without their paths. `files.json` gains a `binaries` table, (path, metadata
key, content key), whose metadata key is the size and mtime of the files below the path: a
matching path is not read (a restored Gradle cache keeps its tar mtimes), only a changed one is
hashed, in parallel. Both tables now record every path's content key (a zero metadata key for
paths not yet settled, which never matches), so `--explain-cache` can name the files that
changed. `types.json` stores each session's inputs (environment, settings, classpath, sources,
exports, upstream) instead of one key. The format string is `kestrel-go-check-cache-2`: older
caches are ignored. Measured on the test project (two sessions, the Kotlin library jars, a
141 MB JDK image, a 42 MB executable): first run fingerprints 46 ms, unchanged runs 0.4-0.7 ms,
after touching every file 2 hits, 0 misses.

## Rename to kestrel (2026-12-07)

The project is renamed from ktrs to kestrel everywhere: the Go module (`github.com/agatan/kestrel`),
`cmd/kestrel`, the CLI's messages, `kestrel.yml`, `kestrel-rules.yml`, the baseline format's version key `kestrelBaseline`,
`build/kestrel/` (model and cache), the `kestrel:std` script module, the `KESTREL_*` environment
variables, `scripts/heavy.sh`'s lock (`/tmp/kestrel-heavy.lock`), the Gradle plugin (id and
group `dev.kestrel`, `Kestrel*` classes, tasks `kestrelModel`/`kestrelCheck`, `-Pkestrel.*`),
the workflows' binary and archive names, and the docs. No compatibility aliases: projects
rename their `ktrs.yml`/`ktrs-rules.yml` and imports of `ktrs:std`, and rewrite
baselines written with `"ktrsBaseline"` (unreleased, from the section below). `cmd/kestrel/default.pgo`
is removed: it held local absolute paths, and its kestrel function names carried the module's
former `/go/` path segment, so only its runtime and standard library samples still matched (the
binary differs from a `-pgo=off` build; the speed effect was not measured). A new profile needs a
measured gain first (GO_REWRITE.md, Phase 12-13). The `kestrel-rules` agent skill is in `skills/kestrel-rules/`. Earlier sections keep
the old name.

## Custom rules by default, baselines (2026-12-07)

Owner's direction: ktrs runs only the custom rules by default; the project chooses the built-in
rules in its config. `builtinRules` in ktrs.yml (a list of presets `all`/`detekt`/`ktlint`, rule
sets and `ruleSet:RuleId`, or true/false) and `--builtin-rules` on `ktrs lint`/`ktrs check`
(`--custom-only` = none) select them; an unknown name is an error. The detekt config still
configures the custom rules. `ktrs check` lints the compilations' sources (with type
resolution) when the model has no detekt tasks, so typed custom rules need no detekt; without
any active rule it skips the lint, `ktrs lint` exits 2. `ktrs lint` reads these settings from
`<base>/ktrs.yml`. Detekt-parity tests, the public corpus script and the instruction-count
script pass `--builtin-rules all`.

Baselines (internal/lint/baseline.go): `--write-baseline FILE` writes ktrs's format (JSON, one
entry per line: `ruleSet:RuleId`, file relative to the project, detekt's entity signature,
`count`; no line numbers) or detekt's XML for a `.xml` path, and the run reports none of the
written findings. `--baseline` reads both (`ktrs check`: replaces the tasks' baselines).
`--fail-on-stale-baseline` (`failOnStaleBaseline` in ktrs.yml) counts the findings each entry
suppressed; entries left over are errors (stderr, `staleBaseline` in the JSON document) and exit
1; a finding `--auto-correct`/`--fix` wrote uses no entry. Without a baseline, or with a missing
file, the run exits 2. `ktrs check --detekt-config` replaces the tasks' config files.

## Base-revision comparison for custom rules (2026-12-07)

`ktrs lint --base-ref <git-ref>` and `ktrs check --base-ref <git-ref>` (`-Pktrs.baseRef` on
`ktrsCheck`) give custom rules each file's version in a git revision, read with one
`git cat-file --batch` per run (internal/gitbase) and parsed lazily per file. Declarations are
matched by a stable key (containing declarations, name, parameter names). Tier 1 gains
`new:`/`changed:`, scripts `ctx.base` (`{ file, find(node) }`), `ctx.isNew`, `ctx.isChanged`;
without a base they match nothing. The flag is not `--base`, which stays `ktrs lint`'s project
directory. The commit is part of `ktrs check`'s lint cache keys. Docs: CUSTOM_RULES.md, "Base
revision".

## Two-phase cross-file script rules (2026-12-07)

Script rules can now check facts across files (CUSTOM_RULES.md, "two-phase rules"): `collect`
handlers `ctx.emit(key, data, anchor)` per file, and `finish(index, ctx)` runs once over all
facts and reports with `ctx.reportAt(entry, message)`. Facts are sorted by file and offset, so
`-j1` and `-j8` give the same findings. Suppression, `ignoreAnnotated` and baselines apply at the
anchor; `includes`/`excludes` limit the collected files. Entries carry a module (the Gradle
project under `ktrs check`, else the top-level directory). `ktrs check` caches the facts with
each file's lint result, so an incremental run collects only the changed files. Auto-correct and
`ctx.semantic` are not available in `finish`.

## Auto-fixable custom rules (2026-12-07)

Custom rules can correct what they report, through the built-in rules' edit pipeline
(`Finding.Edits`, `ApplyEdits`, `unmarkDiscardedCorrections`):
- ktrs-rules.yml `fix:` (`replace` with `$X`/`$$$ARGS` interpolation, `delete`, `insertBefore`,
  `insertAfter`, `addImport`), validated at load time (unknown keys, metavariables the matcher
  does not bind on every match); such rules default to `autoCorrect: true`.
- Scripts: `ctx.report(node, message, fix)` with `ctx.fix.replace/delete/insertBefore/
  insertAfter/replaceRange/addImport`, one edit or an array; invalid ranges and overlapping
  edits throw (the run exits 2).
- A custom fix is atomic (`Issue.AtomicFix`): its edits apply all or none; equal edits of
  several fixes (the same import) apply once. Built-in rules keep detekt's per-edit selection.
- `ktrs check --auto-correct` is an alias of `--fix`.
- Follow-up: imports added in sorted position and grouped across fixes, default and same-package
  imports skipped; `removeImport` / `ctx.fix.removeImportIfUnused` (conservative: no mention of
  the simple name left); `${options.name}` in Tier 1 templates (rule `options:` under detekt.yml);
  `ctx.fix.addArgument` / `removeArgument`.
Tests: `internal/lint/custom_fix_test.go`, `internal/cli/fix_test.go`,
`internal/check/customfix_test.go`. Docs: CUSTOM_RULES.md, "Fixes".

## CI readiness on large Gradle + detekt 2 projects (2026-12-06)

Five generic blockers found while running ktrs next to Gradle detekt in CI, fixed:
- Rule-setting regexes with Java-only syntax (lookaround, possessive quantifiers, ...) exited 2:
  they now fall back from RE2 to regexp2; a pattern neither compiles skips its rule with a
  warning.
- detekt 2.0.0-alpha.7 (detected from the task's detekt-cli, or `--detekt-version`) gets its own
  defaults and rule sets (`standard-library`, `NoUnusedImports` off, `UnusedParameter` typed,
  `maxDestructuringEntries` 5, ...); alpha.6 and older models are unchanged (ARCHITECTURE.md).
- `ktrs lint --baseline` reads a detekt baseline (the reader moved to internal/lint).
- `ktrs check --detekt-task` / `detektTasks` in ktrs.yml select the detekt tasks to lint (by name
  or path), so the lint can match CI's plain `detekt` instead of every typed task.
- The model records verified source roots; ktrs lists them at load time, so added, removed or
  renamed files no longer need a new Gradle export. YAML multi-line plain scalars are accepted.

## Diagnostic messages: kotlinc 2.4.21 texts (2026-11-10)

Branch `wip/messages`. `ktrs check` printed `FACTORY: args`; it now prints the kotlinc message
(`w: file://path:line:col <message>`, multi-line messages included), measured against released
kotlinc 2.4.21.

| Measure | Before | After |
|---|---|---|
| Real project: warning messages identical to kotlinc's Gradle log (positions/count identical to `r14.out`, 0 errors) | 0 / 1,265 | **1,265 / 1,265** |
| Conformance cases (checker suite, single module): ktrs messages at the position and severity of a kotlinc 2.4.21 diagnostic, kotlinc run on the same files | (raw output) | 12,807 / 13,739 (93.2%) |
| `.diag.txt` full-text expectations of the test data (development compiler; `MESSAGES` line of the checker runner) | (raw output) | 272 / 338 |
| Checker / body scores | unchanged (FN/FP lines of the checker report identical to compat pass 4) | |

How it works: `checkers/message_table.rs` is generated from the released compiler
(`scripts/gen_message_table.sh 2.4.21` dumps `FirErrorsDefaultMessages` /
`FirJvmErrorsDefaultMessages` by reflection: patterns as registered, deprecation warning suffixes
included, and the parameter renderer names). Diagnostics keep FIR-rendered string arguments;
`messages::render` is `MessageFormat` (choice elements included; parameterless factories print
the pattern verbatim). `checkers/symbol_renderer.rs` ports the `FirDiagnosticRenderers` symbol
renderers (`SYMBOL`, `SYMBOL_WITH_ALL_MODIFIERS`, `SYMBOL_WITH_CONTAINING_DECLARATION`,
`TYPE_PARAMETER_OWNER_SYMBOL`, ...), `renderers.rs` the readability/adaptive type renderers.
Report sites were ported for deprecations (no `ReplaceWith` in 2.4.21; class deprecation wins
ties for constructors), call diagnostics (candidates, `NONE_APPLICABLE` nested messages,
`UNRESOLVED_REFERENCE` operator/receiver, `INVISIBLE_REFERENCE`, one `RENDER_TYPE` context per
diagnostic), overrides, not-implemented members, conflicting declarations, type-ref and import
diagnostics (header phases render with declared statuses). Factories the released compiler does
not know print `FACTORY: args`.

Tooling: `scripts/messages/compare_conformance.sh 2.4.21 <dir> [--mismatches]` dumps the checker
suite's cases and ktrs messages, compiles every case with kotlinc in one JVM
(`BatchKotlinc.java`, ~7,200 cases, ~1 h; `KEEP_KOTLINC=1` reuses the kotlinc output) and
compares (`compare_messages.py`, also lists factories whose argument count differs from the
message's). `KOTLINC_GRADLE_STYLE=1 scripts/kotlinc.sh` prints kotlinc diagnostics in the
`ktrs check` format. Regression: `crates/ktrs_resolve/tests/diagnostic_messages.rs`.

Remaining differences (mostly not message rendering): types substituted/inferred differently
(`ARGUMENT_TYPE_MISMATCH` 686/1,061, `UNSAFE_CALL` 'Nothing?'), different factories at the same
position (`TYPEALIAS_EXPANSION_DEPRECATION`, `INVISIBLE_ABSTRACT_MEMBER_FROM_SUPER`, unresolved
for-loop operators, dev-only `PLACEHOLDER_PROJECTION_IN_TYPEREF`), candidate order of
`NONE_APPLICABLE` (`Int.minus` overloads) and member order of `ABSTRACT_MEMBER_NOT_IMPLEMENTED`
(ktrs sorts by name), `NONE_APPLICABLE` does not report the diagnostics shared by all candidates,
captured-type disambiguation (`CapturedType(...)#1`), error-type reasons of inference
(`Unknown lambda return type`, lambda parameters inferred in argument checking), invisible
companion/constructor symbol choice of `INVISIBLE_REFERENCE`, type-ref `OVERLOAD_RESOLUTION_AMBIGUITY`
(no candidates), `NO_VALUE_FOR_PARAMETER` names of function-type parameters, and trailing
`NOT_RENDERED` arguments not passed (`*_TYPE_MISMATCH`, `UNSAFE_CALL`; they do not change texts).
The CLI decapitalizes the first letter for plain terminal output; ktrs keeps Gradle's form.

## Compatibility pass 8: annotation argument constness (2026-11-10)

Branch `wip/compat9` (rebased onto `d383a86`). Reports in `target/compat9/` of the worktree.

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`750cb98`) | | 6,950 / 3,963 | 5,894 / 283 |
| ANNOTATION_ARGUMENT_MUST_BE_CONST 99/125, NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION 80/110, ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT 21/21, `_ENUM_CONST` 5/5, `_KCLASS_LITERAL` 9/9, `_WITH_CONTROL_FLOW_NOT_SUPPORTED` 3/3, CONST_VAL_WITH_CONTROL_FLOW_IN_INITIALIZER 7/7; CONST_VAL_WITH_NON_CONST_INITIALIZER -38 FP / -22 FN | FirAnnotationExpressionChecker (argument constness) and the default-value check of FirAnnotationClassDeclarationChecker were not ported; FirConstPropertyChecker reported every failure of the raw-HIR CONSTANT_EVALUATION evaluator on the initializer. New `checkers::evaluator`: a port of `EvaluationVisitor` (checker stage) over resolved HIR returning result kinds and sources; undecidable cases (values it does not compute, `const val`s of other sessions without a value, uncompleted candidates, IntrinsicConstEvaluation intrinsics) count as evaluated. kotlinc before 2.5 (`compiler_before(2, 5)`) reports on the argument / initializer and has no local-val, control-flow, division-by-zero and `trimMargin` kinds (checked against kotlinc 2.4.21). Parameter annotations of non-local functions were resolved inside the parameters' scope (`fun f(@A(x) x: String)` saw the parameter; kotlinc does not; local functions and constructors do in 2.4). Annotations of `val` parameters are checked once (on the parameter), not again on the property/field/accessors or the data class `copy` | 6,950 / 3,963 | 6,141 / 248 |

The 3 new FP lines: `annotationOnLocalFunctionObservesParameter.kt` (master resolves local function
parameter annotations outside the parameters, KT-78002; 2.4.21 like ktrs), `lambdaInCallInAnnotation.kt`
(`listOf({ it })`), `problems/invalidCode.kt` (syntax error). FN left: header annotations of inner
classes resolving outer members (`annotationArgumentScopeForNestedClass.kt`), annotations on
delegated property accessors (`@get:Anno(foo)` of `var foo by ...`), unresolved operator calls
(`sit-amet`), `const val` chains through other sessions. Real project: `ktrs check` output identical
to `r16.out` (0 errors, 1,265 warnings). Messages not re-measured (new factories are
parameterless). Regression (kotlinc 2.4.21): `crates/ktrs_resolve/tests/annotation_argument_constness.rs`.
`cargo test --release --workspace`: 6,233 passed, 0 failed, 126 ignored.

Next (unchanged from pass 7 minus the above): CFA checkers (VAL_REASSIGNMENT 215, UNINITIALIZED_VARIABLE
204, MUST_BE_INITIALIZED* ~180), FirInlineDeclarationChecker (NOTHING_TO_INLINE 66,
NON_PUBLIC_CALL_FROM_PUBLIC_INLINE 59), REPEATED_ANNOTATION 64, MULTIPLE_VARARG_PARAMETERS 45,
NESTED_CLASS_NOT_ALLOWED 40, EXTENSION_SHADOWED_BY_MEMBER 34 (raw test-data counts), inner class type
rendering `Outer<A>.Inner<B>` in messages.

## Compatibility pass 7: unported declaration and type checkers (2026-11-10)

Branch `wip/compat8` from `37011d7`. FN factories of the test data were ranked by count among
factories no ported checker reports; the simplest unported checkers with the most expected
diagnostics were ported. Full body + checker runs diffed per case after every step (reports in
`target/compat8/` of the worktree).

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`37011d7`) | | 6,950 / 3,963 | 5,475 / 285 |
| 1. INAPPLICABLE_OPERATOR_MODIFIER 138/138 | FirOperatorModifierChecker not ported. OperatorFunctionChecks (ported for Java operator enhancement, outcome only) moved to `operator_checks.rs` and returns the upstream diagnostics (EqualsOverridesEqualsOfAny over the class scope; `of` behind CollectionLiterals reports UNSUPPORTED_FEATURE; kotlinc 2.4 does not check `equals` of anonymous objects/enum entries) | 6,950 / 3,963 | 5,613 / 285 |
| 2. INAPPLICABLE_LATEINIT_MODIFIER 63/63 | FirInapplicableLateinitChecker not ported (`LateinitVals` not modeled) | 6,950 / 3,963 | 5,676 / 285 |
| 3. TYPE_VARIANCE_CONFLICT_ERROR 120/120, _IN_EXPANDED_TYPE 4/4 | FirClassVarianceChecker not ported; resolved header types are walked with argument sources from the written type refs (`extractArgumentsTypeRefAndSource`) | 6,950 / 3,963 | 5,799 / 283 |
| 4. CONFLICTING_PROJECTION 28/28, CONFLICTING_PROJECTION_IN_TYPEALIAS_EXPANSION 19/19, REDUNDANT_PROJECTION 48/48 | FirProjectionRelationChecker not ported (type alias expansions use the alias argument substitution of `session.rs`); the declared return type ref of `fun(): T {}` was not visited by type ref checkers | 6,950 / 3,963 | 5,894 / 283 |

No step adds a FP or FN line; the 2 FP lines that disappear in step 3 are PCLA cases
(`pcla/issues/kt67993.kt`, `kt47989a.kt`) that depend on the order of cases in a shared child
(not reproducible in a filtered run). Real project: `ktrs check` output identical to `r15.out`
after every step. Messages vs kotlinc 2.4.21: 13,023 / 13,926 -> 13,418 / 14,341; the new
mismatches are type renderings of inner classes (ktrs prints `Outer.Inner<B, A>`, kotlinc
`Outer<A>.Inner<B>`: `FirAdaptiveTypeRenderingKey.appendClassLikeTemplate`, which needs the
`isInner` status and own type parameter counts of the containing classes; `TypeRenderer` has no
symbol access). Self-written regressions (kotlinc 2.4.21):
`crates/ktrs_resolve/tests/{operator_modifier_checker,lateinit_checker,class_variance_checker,projection_relation_checker}.rs`.
`cargo test --release --workspace`: 6,224 passed, 0 failed, 126 ignored.

Next FN candidates by expected count (unported, non-experimental): ANNOTATION_ARGUMENT_MUST_BE_CONST
/ NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION / ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT
(~560, FirAnnotationExpressionChecker: needs FirExpressionEvaluator result kinds over resolved
annotation arguments; the CONSTANT_EVALUATION evaluator works on raw HIR), CFA checkers
(VAL_REASSIGNMENT, UNINITIALIZED_VARIABLE, MUST_BE_INITIALIZED*), FirInlineDeclarationChecker
(NOTHING_TO_INLINE, NON_PUBLIC_CALL_FROM_PUBLIC_INLINE, ...), REPEATED_ANNOTATION,
EXTENSION_SHADOWED_BY_MEMBER, MULTIPLE_VARARG_PARAMETERS, NESTED_CLASS_NOT_ALLOWED.

## Compatibility pass 6: repeated diagnostics, error expressions, delegated property checker (2026-11-10)

Branch `wip/compat7` from `0bc3854`. Full body + checker runs diffed per case after every step
(reports in `target/compat7/` of the worktree). The checker runner now matches positions as
multisets (two diagnostics of one factory at one position count twice, as in the test data);
the baseline re-measured that way is TP 5,292 / FP 282 (set scoring: 5,293 / 281).

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`0bc3854`, multiset scoring) | | 6,948 / 4,012 | 5,292 / 282 |
| 1. CANNOT_WEAKEN_ACCESS_PRIVILEGE 34 -> 59/59 (regression of `444c90c`) | `finish_file` merged diagnostics with equal (node, factory, args); once an overridden accessor renders as `'accessor'` (DECLARATION_NAME), getter and setter diagnostics became equal. FIR keeps every `reportOn`; kotlinc's `GroupingMessageCollector` (a `LinkedHashMultimap`) prints a repeated message at one location once, so the merge moved to `ktrs check` output. Two checkers relied on the merge: CONFLICTING_OVERLOADS compared top-level constructors at file level too (`collectTopLevel` pairs them with named functions only), WRONG_ANNOTATION_TARGET checked `val` parameter annotations on the parameter and its property (`moveOrDeleteIrrelevantAnnotations` keeps one) | 6,948 / 4,012 | 5,321 / 279 |
| 2. Error expressions: UNDERSCORE_IS_RESERVED / MULTIPLE_LABELS_ARE_FORBIDDEN on labels, literal errors (INT_LITERAL_OUT_OF_RANGE, WRONG_LONG_SUFFIX, ILLEGAL_ESCAPE, character literals, ILLEGAL_UNDERSCORE, ...), UNSUPPORTED_CLASS_LITERALS_WITH_EMPTY_LHS | `ErrorNodeDiagnosticCollectorComponent.visitErrorExpression` not ported; `ConeDiagnosticWithSource` reports on the label (`hir::Diagnostic.source`); nothing on desugared `for` loops (`DesugaredForLoop` sources are skipped); labeled loops (`nonExpressionElement`) are walked | 6,951 / 4,012 | 5,424 / 279 (13 factories scored) |
| 3. FirDelegatedPropertyChecker (DELEGATE_SPECIAL_FUNCTION_MISSING / _AMBIGUITY / _NONE_APPLICABLE / _RETURN_TYPE_MISMATCH) | getValue/setValue call errors were reported as the call's own diagnostics (ARGUMENT_TYPE_MISMATCH, TOO_MANY_ARGUMENTS, UNRESOLVED_REFERENCE on the delegate); upstream skips them for DelegatedPropertyAccessor sources and the checker reports on `by`. The error kind and rendered candidates are recorded with the call diagnostic (`body::cone::DelegateCallError`) | 6,950 / 3,963 | 5,475 / 285 (4 factories scored) |

No step adds a FP or FN line of an already scored factory. The 10 new checker FP lines of step 3
are pre-existing resolution differences now reported under the delegate factories: a `Nothing`
delegate (`by TODO()`) resolves getValue to an ambiguity instead of unresolved (kotlinc:
MISSING), delegate inference (`notNullAssertionInLocalDelegated.kt`, `kt32249.kt`) and PCLA.
Real project: `ktrs check` output identical to `r15.out` after every step. Messages vs kotlinc
2.4.21 (conformance cases): 12,873 / 13,748 after step 1, 13,023 / 13,926 after step 3; delegate
messages differ in the property reference type of unresolved calls (kotlinc renders
`KProperty1<*, *>` when the call is unresolved and `KProperty0<String>` where ktrs has
`KProperty0<*>`: callable-reference argument types of error calls). Self-written regressions
(kotlinc 2.4.21): `crates/ktrs_resolve/tests/{repeated_diagnostics,labeled_error_expressions,delegated_property_checker}.rs`.
`cargo test --release --workspace`: 6,219 passed, 0 failed, 126 ignored.

Remaining gaps found on the way: FirReservedUnderscore declaration/expression checkers
(UNDERSCORE_IS_RESERVED on declarations, `unnamedParameterOnOverride.kt`), EXPRESSION_EXPECTED
family of error expressions (factory depends on the element type), error expressions outside
body arenas (default values, annotation arguments), `ConeConstraintSystemHasContradiction` of
delegate calls, NOT_FUNCTION_AS_OPERATOR, the largest non-experimental body FP files listed
under pass 5 (PCLA, inner-class type aliases are experimental-only).

## Compatibility pass 5: root-package qualifiers, error expressions, captured receiver types (2026-11-10)

Branch `wip/compat6`, rebased onto `444c90c`. Full body + checker runs were diffed per case after
every step (reports in `target/compat6/{body,checkers}-{base,s1..s5,main}.txt` of the worktree).
Steps are measured on `52bc41b`; `s5` (rebased tip) has the same FP/FN lines as `s4`.

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`52bc41b`) | | 6,943 / 4,172 | 5,302 / 287 |
| 1. Root-package classes without import (`Root.Nested()`, `Obj.h()` from `package pkg`, KT-72173) | `resolveRootPartOfQualifier` ends with `continueQualifierInPackage(ROOT, name)`, kept for receivers or packages; not ported. `continueQualifier` in a package now checks the package before the class, as FIR | 6,945 / 4,126 | 5,302 / 287 |
| 2. `(l2@ l1@ s)()`, `(_@ s).invoke()` (CANNOT_INFER_PARAMETER_TYPE, NO_VALUE_FOR_PARAMETER) | A forbidden label wraps the expression in an error expression, whose type is the wrapped expression's (`FirErrorExpressionImpl.coneTypeOrNull`); ktrs gave it an error type, and `invoke` resolved to `DeepRecursiveFunction.invoke` | 6,945 / 4,101 | 5,303 / 284 |
| 3. Type parameters of anonymous functions (`fun <T> (t: T): T`: UNRESOLVED_REFERENCE `T`) | `transformAnonymousFunctionExpression` runs inside `withTypeParametersOf(anonymousFunction)`; FirAnonymousFunctionTypeParametersChecker (TYPE_PARAMETERS_NOT_ALLOWED) ported | 6,945 / 4,019 (3+4) | 5,303 / 284 |
| 4. MEMBER_PROJECTED_OUT (`a.foo("")` with `a: A<out CharSequence>`) | `argumentTypeMismatch` reported ARGUMENT_TYPE_MISMATCH for expected types captured from out/star projections of the receiver (MEMBER_PROJECTED_OUT is not scored in the body suite) | (with 3) | 5,303 / 284 |
| 5. Captured receiver types (`a.set(0, a.get(0))` on `Array<*>`, `x.foo = invOf()` on `Base<*>`) | No `LocalVariableScopeStorage` (CacheLocalVariableScopes, 2.4): every receiver lookup captured `*` anew; now scopes of stored local variables are cached per (data flow variable, type) in the tower data context, and explicit `this` uses its implicit receiver's scope. The results writer approximated call result types with FinalApproximation (captured types became `Any?`); FIR uses IntermediateApproximation for calls and no approximation for lambdas / callable references. Resolved references left of `=` were not approximated to a subtype (`storeTypeFromCallee(isLhsOfAssignment)`) | 6,948 / 4,012 | 5,306 / 281 |

No step adds a FP or FN line. Real project: `ktrs check` output (0 errors, 1,265 warnings) identical
to `r14.out` after step 2 and, rebased, to `r15.out` including message texts. Self-written
regressions (kotlinc 2.4.21): `crates/ktrs_resolve/tests/{root_package_qualifiers,labeled_error_expressions,anonymous_function_type_parameters,member_projected_out}.rs`.
`cargo test --release --workspace` (rebased tip): 6,217 passed, 0 failed, 126 ignored.

Remaining gaps found on the way: diagnostics stored in error expressions (MULTIPLE_LABELS_ARE_FORBIDDEN,
UNDERSCORE_IS_RESERVED on labels) are not reported; INITIALIZER_TYPE_MISMATCH on
`val c: String = (l2@ l1@ s)().plus(1)` is at the initializer, kotlinc reports it at `=`; the
largest remaining non-experimental body FP files are PCLA (`pcla/stubTypes/memberScope.kt`,
`fixationOnDemand/*GenericCallableReference.kt`, `kt67993.kt`), inner-class type aliases
(`nestedTypeAliases/innerRHSInGeneric.kt`, `typeAliasToInnerConstructors.kt`, 2.5 inner-class LHS),
delegate inference (`delegatedProperty/inference/{differentDelegatedExpressions,noErrorsForImplicitConstraints}.kt`)
and Java sources the JLS parser rejects (`inference/flexibleConstraints.kt`: `import` without `;`).
Most of the 4,012 body FPs are experimental features (collection literals, name-based
destructuring, context-sensitive resolution, strict equals, holdsIn/impliesReturn contracts).

## Compatibility pass 4: local class members, constraint errors, annotation types, callable references (2026-11-10)

Branch `wip/compat5` from `1515dc9`. Full body + checker runs were diffed per case after every
step (reports in `target/compat5/{body,checkers}-{base,s1..s4}.txt` of the worktree).

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`1515dc9`) | | 6,886 / 4,227 | 5,287 / 287 |
| 1. Members of local classes / anonymous objects used before their declaration | No local variant of `ReturnTypeCalculatorWithJump`: their implicit types were "not resolved yet" errors. Now a local class body registers its functions/properties (`designationMapForLocalClasses`, `body/implicit.rs`) with the context of the class body; a candidate symbol without a type (`ResolutionHost::prepare_return_type`, called before candidate creation) is transformed on demand in that context with the Computing status, and skipped by its class body afterwards. The CFG builder decides local function nodes by the symbol's local visibility (a member entered inside another body keeps the flow of its class enter node, `cfg/localClassesWithImplicit.kt`) | 6,886 / 4,153 | 5,287 / 287 |
| 2. NewConstraintError at argument/lambda/receiver positions | `mapConstraintSystemError` mapped every such error to TYPE_MISMATCH; now ARGUMENT_TYPE_MISMATCH / RETURN_TYPE_MISMATCH on the argument / lambda result, TYPE_MISMATCH only for the expected type. RETURN_TYPE_MISMATCH of call candidates had its type arguments swapped. These errors only arise from explicit type arguments and fork points in ktrs (argument mismatches come from the argument checks), so the suites do not change | 6,886 / 4,153 | 5,287 / 287 |
| 3. OPT_IN_USAGE / DEPRECATION on annotation usages (`@EAnno fun f()`, `@Old class C`) | The annotation call's `annotationTypeRef` was never visited by the type ref checkers. Runners now skip cases using `IntroducedAt` (stable in the 2.5 stdlib the test data assumes; the 2.4 stdlib requires ExperimentalVersionOverloading and kotlinc 2.4.21 reports it like ktrs) | 6,886 / 4,153 | 5,302 / 287 |
| 4. CANNOT_INFER_PARAMETER_TYPE on callable references (`if (c) ::bar4 else ::foo4`, `val f = ::foo4`) | Uninferred type arguments were reported for calls and qualified accesses only, not for callable references | 6,943 / 4,172 | 5,302 / 287 |

New FPs: step 4 adds 19, all exposing known gaps: 13 inner-class constructor references
(`callableReference/generic/innerConstructors.kt`, `innerClasses/inCallableReferenceLHS/classReference.kt`:
2.5 ProperSupportOfInnerClassesInCallableReferenceLHS, implicit outer arguments not ported) and 6
generic callable references in PCLA lambdas (`pcla/fixationOnDemand/.../GenericCallableReference.kt`).
Real project: `ktrs check` output (0 errors, 1,265 warnings) is line-for-line identical to `r13.out`
after every step. Self-written regressions (kotlinc 2.4.21):
`crates/ktrs_resolve/tests/{local_class_implicit_types,argument_type_mismatches,annotation_type_checks,callable_reference_inference}.rs`;
the formerly ignored `checkers::tests::local_class_members_use_implicit_types_of_later_functions` passes. `cargo test --release --workspace`: 6,211 passed, 0 failed, 126 ignored.

Remaining gaps found on the way: TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM is never reported
(also top-level `fun a() = b(); fun b() = a()`); a member of a nested class of a local class that
is not entered yet (`fun b() = N().a(); class N { fun a() = 1 }`) is not resolved on demand;
`(::foo)()` inside a PCLA lambda (kt67993) reports NO_VALUE_FOR_PARAMETER / CANNOT_INFER; OPT_IN of
`vararg x: UInt` (the checker sees the element type, FIR the `UIntArray` parameter type) and of
annotations of anonymous functions in implicit-type property initializers; the
`j+k/collectionOverrides` and `targetedBuiltIns/getOrDefault` ARGUMENT_TYPE_MISMATCH FNs are a
runner artifact (the runners put kotlin-stdlib on the classpath of `tests/`, whose expectations
assume no stdlib extensions; with stdlib kotlinc reports TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR).

## Compatibility pass 3: callable references, constants, annotation targets, upper bounds (2026-11-10)

Branch `wip/compat4` (rebased onto `ab4a980`). Full body + checker runs were diffed per case after
every step (reports in `target/compat4/{body,checkers}-{base,s1..s6,r1}.txt` of the worktree).

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`9f4da45`) | | 6,725 / 4,212 | 5,102 / 325 |
| 1. All callable-reference errors reported (OVERLOAD_RESOLUTION_AMBIGUITY, INAPPLICABLE_CANDIDATE, NONE_APPLICABLE, ...) | `computeSignatureTypes` did not apply `removeTypeVariableTypes(TypeParameter)` to the reference's resulting type, so `fun f(Long, Long)` and `fun <T> f(T, T)` were equally specific (`::maxOf` for `(Long, Long) -> Long` or a Java SAM). `getCallableReferenceAdaptation` lacked vararg adaptation (`varargParameterTypeByExpectedParameter`, RefinedVarargConversionRulesForCallableReferences) and the suspend conversion of references (`Receiver::ext` for `suspend Receiver.() -> Unit`). `resolveLhsAsType` built the LHS from the expanded class, losing type alias arguments. Unsafe receivers are UNSAFE_CALLABLE_REFERENCE (now scored: 9 TP / 4 FP) | 6,887 / 4,227 | 5,102 / 323 |
| 2. CONST_VAL_WITH_NON_CONST_INITIALIZER on `1 < 2`, `a && b`, `x == y`, `'\n'.code.toByte()`, `"s".length`, `'a' + 1`, `(-7).mod(3)` | The CONSTANT_EVALUATION evaluator lacked comparisons, equality, boolean operators, builtin properties and most `isCompileTimeBuiltinCall` functions (FirExpressionEvaluator without IntrinsicConstEvaluation). Shadowed stdlib extensions (`fun Int.mod`) stay non-constant | 6,887 / 4,227 | 5,102 / 286 |
| 3. WRONG_ANNOTATION_TARGET on `y: @A Int`, `@A 0`, local functions/variables/parameters and local class type parameters | FirTypeAnnotationChecker and the target check of FirExpressionAnnotationChecker were not ported; type annotations' classes were not recorded; local annotations without arguments have no `ResolvedAnnotation` (the call's type is used); local type parameter annotations were never resolved | 6,887 / 4,227 | 5,233 / 287 |
| 4. UPPER_BOUND_VIOLATED for explicit call type arguments and function type parts | FirUpperBoundViolatedQualifiedAccessExpressionChecker was not ported, and every NewConstraintError of an inapplicable candidate became TYPE_MISMATCH (FIR: only argument/expected-type positions); function type refs were skipped as nested | 6,886 / 4,227 | 5,287 / 287 |

New FPs: step 1 adds 41 (companion extensions and contextual references, experimental; 6
INAPPLICABLE_CANDIDATE in `pcla/issues/kt67993.kt` from anonymous-object members referenced before
their implicit return type is known, see next steps) and removes 14; step 3 adds 1
(`annotationTargetResolvedAmbiguously.kt`, a user class named `Target`). Step 4 drops one
duplicate ARGUMENT_TYPE_MISMATCH. The real project's 9 false errors of reporting all reference
errors are gone: `ktrs check` output (0 errors, 1,265 warnings) is line-for-line identical to
`r12.out` after every step and after the rebase. Self-written regressions (kotlinc 2.4.21):
`crates/ktrs_resolve/tests/{callable_reference_expected_types,const_evaluation,annotation_targets,upper_bound_violations}.rs`.
`cargo test --release --workspace` (after the rebase): 6,206 passed, 0 failed, 127 ignored.

## Compatibility pass 2: qualifiers, local overloads, intersection overrides, raw scopes, callable references (2026-11-10)

Branch `wip/compat3` from `a844542`, continuing the deferred items of the pass below. Each step
was followed by full body + checker runs diffed per case against the previous run (reports in
`target/compat3/{body,checkers}-{base,s1,...,s7}.txt` of the worktree).

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline (`a844542`) | | 6,514 / 4,318 | 4,861 / 322 |
| 1. DEPRECATION of a deprecated companion used through its class (`Owner.member()`, `Owner.CONST`, `val x = Owner`) | `markNotUsedAsExpression` was not ported (the unused `qualifiers_not_used_as_expression` set was a stub) and `resolvedToCompanionObject` was always false. Ported at FIR's sites (`FirCallResolver` calls/variable accesses/`continueQualifier`, callable references in the results writer, `transformGetClassCall`) as `ResolutionHost::mark_qualifier_not_used_as_expression`; `FirDeprecatedQualifierChecker` reports the companion, with the 2.4 migration warning when `ConeResolvedToCompanionObjectWasRecentlyFixed` is set | 6,514 / 4,318 | 4,868 / 325 |
| 2. CONFLICTING_OVERLOADS of local functions / local class constructors | `FirConflictsExpressionChecker` (block checker) was not ported; local declarations never have a hidden deprecation (their `deprecationsProvider` is not resolved) | 6,514 / 4,318 | 5,070 / 325 |
| 3. CANNOT_WEAKEN_ACCESS_PRIVILEGE(_WARNING) on classes inheriting intersection overrides (`class E : C(), T` with a protected `C.foo` implementing `T.foo`) | `FirOverrideChecker` iterates the class scope (`processAllProperties/Functions`), ktrs only the declarations. Intersection overrides created in the class's own scope are now checked (visibility only, reported on the class; accessors with a visibility different from the property's use the `_WARNING` factories). Only classes with several supertypes are scanned | 6,514 / 4,318 | 5,102 / 325 |
| 4. Java sources of dependency modules were invisible (UNRESOLVED_REFERENCE) | Class/package lookups consulted only the dependencies' Kotlin sources. Now their Java sources too, after the binaries (a dependency's `java.util.Date` does not shadow the JDK's) | 6,512 / 4,181 | 5,102 / 325 |
| 5. ARGUMENT_TYPE_MISMATCH on members of raw Java types | `ConeRawScopeSubstitutor` was not ported: raw receivers substituted the erased arguments only, so `List<Map<K, T>>` parameters stayed generic. Port in `java/raw_scope.rs`, used by `class_scope`/`scope_for_supertype` for types with the RAW attribute (`ScopeSubstitutor` links are a map or the raw substitutor); the erasure helpers of `type_conversion.rs` take a `TypeContext` | 6,513 / 4,169 | 5,102 / 325 |
| 6. UNRESOLVED_REFERENCE of callable references (`::missing`, `Holder::absent`) | The results writer dropped the error reference of a completed callable reference. Unresolved names are kept; an unresolved left-hand side suppresses the reference's error (`FirCallableReferenceAccess` is a qualified access for `cannotBeResolved`) | 6,725 / 4,212 | 5,102 / 325 |

New FPs, all from pre-existing resolution gaps that the steps exposed: step 1 adds 3
DEPRECATION_ERROR in `contextSensitiveResolutionUsingExpectedType/*/hiddenQualifier.kt`
(experimental feature off in ktrs; kotlinc 2.4.21 without it reports the same); step 4 adds 2 FNs
in `jvm/modules/unnamedDoesNotReadNotAdded.kt` (JPMS module graphs are not modeled); step 5 adds 1
CANNOT_INFER_PARAMETER_TYPE in `problems/malformedRawTypes.kt` (raw inner classes, as the existing
`rawTypes/genericInnerClass.kt` FPs); step 6 adds 43 UNRESOLVED_REFERENCE (20 in
`typeAliasToInnerConstructors.kt`, type arguments on object/`this` qualifiers, a local class
referenced as `::C` inside the lambda declaring it, `::foo` on a smart cast implicit receiver).
Step 6 deliberately keeps other callable-reference errors unreported: with all of them the
private project got 9 false errors (`::maxOf` for a Java `LongBinaryOperator`/`BiFunction`
parameter: OVERLOAD_RESOLUTION_AMBIGUITY; `Receiver::extension` for an extension-function
parameter: INAPPLICABLE_CANDIDATE). Those two resolution gaps are the next step before reporting
the remaining callable-reference errors (+150 TP / +140 FP in the suite when enabled).

Self-written regressions (expectations confirmed with kotlinc 2.4.21):
`crates/ktrs_resolve/tests/{companion_deprecations,local_conflicting_overloads,intersection_override_visibility,raw_type_scopes,unresolved_callable_references}.rs`.
Private real project: `ktrs check` output (0 errors, 1,265 warnings) is line-for-line identical
to the `a844542` binary's after every step. `cargo test --release --workspace`: 6,195 passed,
0 failed, 127 ignored.

## Compatibility pass: hidden JDK overrides, unstable smart casts, accessors (2026-11-10)

Branch `wip/compat-recall` from `0917cbf`. Factories chosen from the per-case FN/FP reports for
relevance to ordinary JVM application code (experimental-feature directories such as
collection literals, name-based destructuring and context-sensitive resolution were left out).
Each fix was followed by full body + checker runs diffed per case against the previous run
(reports in `target/compat-recall/{body,checkers}-{base,1,2,3,4}.txt`).

| Step | Root cause | Body TP / FP | Checkers TP / FP |
|---|---|---|---|
| baseline | | 6,514 / 4,395 | 4,805 / 320 |
| 1. JDK 21 `List.getFirst`/`getLast` overrides (DEPRECATION, DEPRECATION_ERROR) | `isHiddenForThisCallSite` lacked the overridden-symbol walk and `computeGetterCompatibility` the hidden-status checks; `ConeCallToDeprecatedOverrideOfHidden` was never produced. Now ported; the non-fatal diagnostic is kept in `ResolvedAccess.non_fatal_diagnostics` (also for accesses resolved without completion) and read by the deprecation checker through `BodyResults::cone` | 6,514 / 4,395 | 4,840 / 324 |
| 2. SMARTCAST_IMPOSSIBLE instead of UNRESOLVED_REFERENCE (mutable properties, captured `var`s) | `FirUnstableSmartcastTypeScope` was not ported: unstable smart cast receivers were resolved on the original type only. Port in `scopes/member/unstable_smartcast.rs` (shared per scope pair; "from the smart cast" is answered by asking the original scope), `CheckDispatchReceiver` rejects such candidates; SMARTCAST_IMPOSSIBLE from calls now has FIR's arguments and the implicit-invoke variant | 6,514 / 4,318 | 4,840 / 324 |
| 3. CANNOT_WEAKEN/CHANGE_ACCESS_PRIVILEGE on `private set` of overrides | `checkVisibility` did not delegate to property accessors | 6,514 / 4,318 | 4,849 / 324 |
| 4. DEPRECATION of `@Deprecated get` / `@get:Deprecated` accessors | Kotlin property deprecations ignored accessor annotations (per-use-site lookup was only done for Java synthetic properties) | 6,514 / 4,318 | 4,861 / 323 |

The 4 checker FPs added in step 1 are all in `testsWithJava17/newListMethods.kt`, whose
expectations assume a JDK 17 runtime; the runners use `JAVA_HOME` (JDK 21 here), where kotlinc
reports these deprecations too (compare `testsWithJava21/newListMethods.kt`). No other case gained
an FP, FN or internal error in either runner. Self-written regressions:
`crates/ktrs_resolve/tests/{hidden_jdk_overrides,unstable_smart_casts,override_accessor_visibility,accessor_deprecations}.rs`
(`hidden_jdk_overrides` needs a JDK 21+ runtime image). `cargo test --release --workspace`:
6,187 passed, 0 failed, 127 ignored. Private real project: `ktrs check` output (0 errors, 1,265
warnings) is line-for-line identical to the `0917cbf` binary's.

Left for later (done in pass 2 above): deprecated companions accessed through their class,
class-level override checks of intersection overrides, CONFLICTING_OVERLOADS of local functions.

## Unit lambda usage and parameter defaults (2026-11-09)

Baseline: `c2ab65e` on `wip/compat-tests`. Ported `FirUnusedExpressionChecker`,
`FirUnusedCheckerBase` usage propagation and conservative `hasSideEffect`. The resolver
already computes block Unit coercion while analyzing postponed lambdas, but discarded that
fact when publishing the arena. `ResolvedBody` now retains it through ordinary and deferred
completion. The checker uses that fact rather than treating every lambda returning Unit as
coerced: `every { values.add(1); Unit }` uses its last expression to infer T, whereas the
subsequent `answers { values.add(2); Unit }` discards it. Both this distinction and the
`every { run() } answers { ...; Unit }` shape were confirmed with released kotlinc 2.4.21.
Its `FirUnusedCheckerBase.UsageVisitorBase` bytecode also confirms the lambda-body Used
state and the block's `isUnitCoerced` override.

Parameter defaults already have collector traversal. They were skipped in implicit-type
resolution, then a named function whose body had been published during return-type inference
returned early in the full pass. Full resolution now processes signature content even when
the body is cached, matching FIR's `transformFunctionContent`; `with_body` still reuses the
published body. Deprecation and other expression checkers consequently see the resolved
defaults. The original block-body example already worked; inferred expression-body functions,
including nested default lambdas, reproduce the missing diagnostics.

Changed implementation files: `body/{declarations,mod,transformer}.rs`,
`checkers/common.rs`, `checkers/declaration/{mod,unused_expression}.rs` under
`crates/ktrs_resolve/src/`. Self-written regressions:
`crates/ktrs_resolve/tests/{unused_expressions,default_value_checkers}.rs` (four tests).
They check exact positions, inferred versus coerced Unit, side effects, suppression, function
body forms, constructors, local functions, nested defaults and unnecessary `!!`.
Kotlinc 2.4.21 confirms the expectations. Resolver release tests pass: **302 passed,
0 failed, 9 ignored**, excluding the duplicated child-process summary of java_meta_annotations.
The final four focused tests also pass. All release/conformance runs used
`scripts/heavy.sh`.

`tests/conformance_checkers.rs` now scores both unused-expression factories. It follows
upstream `JvmDiagnosticConfiguration` / `DEFAULT_UNUSED_DIAGNOSTICS`: unused diagnostics
are disabled by default, enabled in the applicable directories and overridden by signed
DIAGNOSTICS directives (including comma-separated entries). The upstream directory-wide
`LANGUAGE: +CollectionLiterals` setting is now treated like explicit LANGUAGE directives:
its 132 cases are skipped because custom collection-literal resolution is unported. These
experimental cases cannot be compared to default-language results: released 2.4.21 without
`-Xcollection-literals` also reports Array-versus-custom-collection mismatches.
No production diagnostic is suppressed for these cases. This corrects the checker harness's
coverage and scoring; its new totals are not directly comparable to the earlier 7,498-case table.

Full before/after checker runs rebuilt the baseline and final implementations with the
**same corrected harness**, including the newly scored unused factories:

| Suite | Before TP / FP | After TP / FP |
|---|---|---|
| Body (10,150 cases, 1,133 skipped, 0 aborted) | 6,514 / 4,395 | 6,514 / 4,395 |
| Checkers (7,366 cases, 3,817 skipped, 100 aborted) | 4,649 / 320 | 4,805 / 320 |

Body reports are byte-identical. Checker reports have no new FP/FN/internal-error entries:
145 UNUSED_EXPRESSION, nine UNUSED_LAMBDA_EXPRESSION and two other FNs are removed.
The existing checker shard abort at 1200..1300 and body inference fixation error remain.
Both full runners exit successfully. Filtered body/checker runs with
`KTRS_CONFORMANCE_FILTER=UnusedExpression` also exit successfully; the checker matches
107/109 with no FP (two type-LHS callable-reference FNs remain).
Reports/logs are in `target/unit-default-validation/`: `{body,checkers}-{before,after}.{txt,log}`,
`{body,checkers}-filtered.{txt,log}`, `resolver.log`, `focused-final.log`, and `paired.log`.
The paired checker script restores final source files even if the baseline command fails.
Changes remain uncommitted. The private project's supplied 1,257/1,265 warning-position count
was not remeasured here.

## Java enum deprecation and JVM names (2026-11-09)

Baseline: `62f9d97` on `wip/compat-java-enum`. Java-source and class-file enum
constants already retain their annotations; the deprecation checker incorrectly disabled
Java enum deprecations before compiler 2.5. Released kotlinc 2.3.21 does not warn, while
2.4.0 and 2.4.21 do. The boundary is now 2.4, and Java enum diagnostic arguments render
`enum entry OLD: JavaEnum` with `Deprecated in Java.`. Both plain references and when
conditions are covered, for both Java origins; older-compiler behavior is preserved.

Ported FIR's JVM invalid/dangerous-name checker: regular classes, named functions,
properties, type/value parameters, enum entries, type aliases and package segments;
functional-type parameter names share the same check. Fake sources and internal special
names are excluded. Illegal characters take precedence over dangerous characters;
characters are deduplicated in FIR's fixed order. References are not checked as declarations.

The four self-written tests in `tests/java_enum_and_jvm_names.rs` cover Java sources and
javac class files, compiler versions, exact positions/messages, nondeprecated constants,
ordinary fields, suppression, all declaration kinds, functional types, illegal-character
precedence and escaped names beginning with `<`. These and the seven existing Java interop
tests pass; resolver library tests: 165 passed, 1 ignored. All release tests/conformance
commands used `scripts/heavy.sh`.

Filtered body/checker conformance (`KTRS_CONFORMANCE_FILTER=declarationChecks/nameWithDangerousCharacters`)
passes; dangerous names match 8/8 with no FP. Full before/after runs use identical scoring
(including the newly scored INVALID_CHARACTERS and DANGEROUS_CHARACTERS factories):

| Suite | Before TP / FP | After TP / FP |
|---|---|---|
| Body (10,150 cases, 1,133 skipped, 0 aborted) | 6,514 / 4,395 | 6,514 / 4,395 |
| Checkers (7,498 cases, 3,685 skipped, 100 aborted) | 4,645 / 599 | 4,654 / 599 |

The body report is unchanged. The checker report only removes nine FNs (eight dangerous
names and one invalid package name); no new FP/FN/internal-error report lines. The existing
checker shard abort at 1200..1300 and inference fixation error remain unchanged. Full runs
exit successfully. Reports and final logs are under `target/compat-validation/`
(`{body,checkers}-{before,after}.txt`, `{body,checkers}-final.log`, `regressions.log`,
`resolver-lib.log`). The private project's warning count was not remeasured in this worktree.

## Delegated-property validation (2026-11-08)

Baseline: `ee34fbe` on `wip/member-delegate-session`, measured before applying either patch.
All release tests and conformance runs use `scripts/heavy.sh`.

The 14 focused tests in `tests/member_delegated_properties.rs` check member and top-level
property types and completed delegate-call type arguments for inject, lazy, notNull,
provideDelegate and mutable delegates (including setter-only constraints). They also cover
parallel publication, delayed/error-call lambdas, generic function-valued properties and
factories returning a type variable. A successful provideDelegate returning a type variable
uses the upstream temporary binding to expose its result scope without prematurely fixing
outer variables. Revised lambda expected types do not register an unused return variable;
delegate operators are exempt from TypeVariablesInExplicitReceivers, as in Kotlin.

The baseline full resolver suite has 268 passing tests and 9 ignored (excluding the duplicated
child-process summary from java_meta_annotations); body_smoke has 25 passing and 1 ignored.
Baseline body: 10,150 cases, 1,133 skipped, 0 aborted; expected 8,828, TP 5,705, FP 4,016.
Baseline checkers: 7,498 cases, 3,685 skipped, 100 aborted; expected 5,684, TP 4,636, FP 611.
After the session port, body has the same case counts: TP 5,717 (+12), FP 4,018 (+2).
Checkers has the same case counts: TP 4,639 (+3), FP 611 (unchanged). Its report
only removes three FNs. No case without a baseline FP/FN/internal error acquires one
in either runner.
The baseline body report contains eight internal-error entries; seven CFG errors are fixed
by completing delegate lambdas before their CFG exit. Private-project validation is performed
separately by the supervisor; it is not part of this worktree's measurements.

## In progress / next (priority order; item 0 is the real project, items 1-6 general compatibility)

0. Real project: `ktrs check` reports 0 errors like kotlinc. 2026-11-09 fixes of false errors in
   a newer revision (body +63 TP / -9 FP, checkers +4 TP, no new FP/FN per case): bodies of
   functions, accessors and lambdas are resolved with `withFullBodyResolve` also while an
   implicit type is computed (local declarations with explicit types were skipped and unresolved),
   and `InaccessibleReceiverKind::ClassHeader` produces inapplicable candidates as in FIR (unlabeled
   `this` in an anonymous object's supertype call is the enclosing receiver); the applicable kind is
   the separate `SecondaryConstructor` (LV without ImprovedResolutionInSecondaryConstructors, also in
   delegated-call arguments). Its INSTANCE_ACCESS_BEFORE_SUPER_CALL checker is not ported.
   (`ktrs check` runs the KSP tasks when
   their generated files are missing; other generators must have run). Warnings match kotlinc
   position for position (compiler 2.3: Java enum entries carry no deprecation before 2.4, Kotlin
   enum entries of other modules are deserialized without one). The former suspected false negative (a Kotlin property implemented by an
   abstract Java getter of another supertype) is reported like kotlinc 2.3.21
   (ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED). Checker behaviour that differs by compiler version
   goes through `DiagnosticSettings::compiler_version` (`compiler_before(major, minor)`; so far
   IMPOSSIBLE_IS_CHECK via smart casts is USELESS_IS_CHECK before 2.4, Java enum entries are
   deprecated since 2.4); add cases when a project on another compiler differs.
   Check upstream behaviour of a reduced case with `scripts/kotlinc.sh <version> a.kt B.java`
   (released kotlinc from the Gradle cache).
   Debugging method: copy one failing file to a scratch dir, point the file's compilation at the
   copy in a copy of the full model (keep all compilations), reduce, write a synthetic test.
   Harness `project.diagnostics` has no checker diagnostics; use `checkers::tests::check_resolved`.
   Nondeterminism: compare several parallel runs and `RAYON_NUM_THREADS=1`.

1. Body/calls compatibility. Next: PCLA stub-type member scopes and `(::foo)()` in PCLA lambdas; `Nothing` receivers of delegate getValue (ambiguity vs unresolved); callable-reference argument types of error calls; delegate inference FPs; TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM; on-demand types
   of members of not yet entered nested classes of local classes; implicit outer-class arguments of
   inner classes on callable-reference LHSs (2.5 `ProperSupportOfInnerClassesInCallableReferenceLHS`,
   `innerClasses/inCallableReferenceLHS`); `x::hashCode` on a nullable receiver
   (UNSAFE_CALLABLE_REFERENCE FN); local classes declared in a lambda referenced
as `::C` there; raw inner classes. Done: synthetic calls (when/try/?:/!!/==, ACCEPT_SPECIFIC_TYPE for
   callable references and 2.3 top-level lambdas), delegated properties (local, member and
   top-level, including provideDelegate), contract recursion guard, initialTypeOfCandidate,
   CFG levels for annotations/collection literals/augmented assignments. Delegate expressions
   and accessors share one inference session; non-local accessor arenas remain private until
   completion writes and final property/accessor types are ready. Completion reads and writes
   preserve arena identity. Lambda analysis finishes before the delegate's CFG exit.
   Known FP left: UPPER_BOUND_VIOLATED on recursive Java bounds (ignored test in
   `tests/fork_point_completion.rs`), PCLA+delegate FPs in `pcla/issues/kt67993.kt`,
   RefinedTypeForDataFlow attribute. The body runner still reports the pre-existing
   `pcla/unsafeAssignmentExtra.kt` fixation error; the checker runner still aborts its
   1200..1300 chunk with a stack overflow (100 cases), as on the baseline.
2. Recall: CANNOT_INFER_PARAMETER_TYPE is reported (labeled returns in lambdas take the
   lambda's expected return type; safe calls on receivers smart-cast to `Nothing?` resolve on
   the original type, `propagateTypeFromOriginalReceiver`). Stable-feature FPs include PCLA, capturedTypes
   (`docs/wip/captured-receiver-scopes.patch`), root-package quirk (KT-72170), and
   inner classes of anonymous objects as supertypes.
3. Checkers: CFA checkers (the CFG is not kept with resolved bodies; UNREACHABLE_CODE, an
   extended checker, is computed when a file-level declaration's graph completes and is only
   reported to the lint semantic view, like kotlinc without `-Wextra`; bodies first resolved
   in implicit-type mode build no graph and are not checked), const evaluation with
   IntrinsicConstEvaluation (2.5: unsigned and String intrinsics),
   JVM checkers, inline/suspend, use-site annotation targets, REDUNDANT_MODALITY_MODIFIER,
   annotation argument constness (see pass 7 for the ranked FN list), inner class type rendering
   in messages (`Outer<A>.Inner<B>`).
4. Resolver facts needed by lint rules: UNREACHABLE_CODE, extension `invoke`, `this.x =` in object literals, delegated local types, sources
   of for-loop/delegate calls, suspend conversion of callable references, `suspend {}`.
5. All 93 detekt type-resolution rules are ported (CanBeNonNullable and
   UnnecessaryFullyQualifiedName were the last, with all their upstream cases; the only
   ignored ones are the 5 CanBeNonNullable cases detekt itself disables); see
   `crates/ktrs_lint/src/rules/detekt/TYPE_RESOLUTION_RULES.md`. Lint release tests: 5,719
   passed, 0 failed, 114 ignored. Script-rule cost (~1.5x parse): add Rust-side selectors such as ESLint-style
   callee filters before calling JS.
6. Performance: cold `ktrs check` of the full real project is 6.6 s wall / 64 s CPU on 12 cores
   (8 performance + 4 efficiency cores; 44 s with RAYON_NUM_THREADS=1, so the parallel overhead
   is mostly the efficiency cores and all-core clocks), 8.0 GB max RSS. Measure with
   `/usr/bin/time -l` and compare "instructions retired" (stable to ~0.15%) besides wall time;
   always pair candidate runs with baseline runs (the project's `ktrs.yml` changes the lint
   workload). Data-layout pass (2026-11-09, paired cold runs with the current `ktrs.yml`):
   max RSS 8.14 GB -> 6.35 GB (-22%), instructions 841.4 G -> 825.1 G (-1.9%), output
   identical. Done there: niche-carrying u32 handles (`IdNz`: Name/ClassId/TypeId, HIR arena
   ids, class/callable/type-parameter symbols, ConeDiagnosticId: `Option` of them is 4 bytes),
   `Expr` 112 -> 80 (boxed `BoundThis`/`ResolvedError`/error payloads, `Reference` 48 -> 24,
   annotations in a
   per-arena side table), `TypeRef` 136 -> 80, `Decl` 232 -> 136 (boxed class bodies and
   contracts, thin vectors), `ResolvedAccess` 112 -> 40, `TypeData` 88 -> 56 (thin type
   annotations, boxed `ErrorKind`; the TypeKind 40 -> 32 step alone was -1.3% instructions),
   `CallableData` 320 -> 256, tower `Step` 160 -> 128, interner tables hold ids only, 4-shard
   per-name caches inside scopes (`ScopeMap`; scope structs were 3 KB and spread a few dozen
   entries over 64 tiny tables), shrink-to-fit of raw HIR, published body arenas and CST
   node vectors, thin vectors in the Java class model, CST nodes without stored end offsets
   (20 -> 16 bytes); after the pass max RSS is ~5.8 GB (main at the start of the second
   round: 6.25 GB). Heap profiles: `cargo build --release -p ktrs --features heap-profile`
   (sampling profiler, `crates/ktrs/src/heap_profile.rs`; ~15% slower), run `ktrs check`,
   then `scripts/heap_profile_report.py target/release/ktrs <stderr> [depth] [rows]`; the
   snapshot is taken right before linting (the peak). Peak live heap then (5.1 GB live of
   6.2 GB RSS, before the Java/CST changes): CST trees 675 MB (28M nodes + 107 MB text), raw
   HIR arenas 555 MB, resolved body arenas ~500 MB, Java class models ~600 MB, callable arena
   ~550 MB, use-site member caches ~310 MB (~250 MB of it filled by the not-implemented
   override checker, which asks every class for every member name), types ~400 MB.
   Dropping raw body arenas once their resolution is published (the largest duplication) is
   not safe: raw bodies are read after publication with raw semantics by legacy contract
   extraction (`contracts/source.rs`, `with_private_body` on the callee's possibly published
   body), the local-variable assignment analyzer (its root can be a class whose member bodies
   it walks; IMPLICIT_TYPES may have published them), the CFG builder's `hir_decl`, deferred
   publication in `resolve_code` (re-resolves a private clone without checking for a
   published body) and on-demand constant evaluation (`phases/annotations.rs`). A safe way to
   remove the duplication is a copy-on-write resolved arena (raw nodes shared, resolution
   types in a side array, only modified/new nodes stored), which costs an indirection on every
   node access. Its ceiling, measured on the real project: of 3.96M raw body expressions 61%
   change kind during resolution (resolved callees, replaced nodes), 26% only get a type, 14%
   stay as they are; type refs 31% and declarations 32% change. Sharing the unchanged ones
   saves ~180 MB at most (types side array and overlay index deducted). The not-implemented
   checker answers inherited-only names without filling the per-name caches
   (`FirScope::process_callables_by_name_once`, -110 MB). Tried without gain: member cache
   entries stored by value instead of boxed (bigger hash buckets ate the saving); CST kinds
   in a separate array (14-byte nodes: -55 MB but +0.25% instructions, worse locality for the
   kind+subtree walks). CPU profile (macOS `sample` over a cold run, ~48k non-idle samples):
   no single hot spot; tower `resume` 5% self, memmove 3.4%, `Resolver::class_like` 2.3%,
   the custom-rule JS engine ~5% (QuickJS allocated through the system malloc; now through
   the Rust global allocator: -15.6% instructions, -1.45 s wall, lint 4.1 -> 2.5 s), CallableData
   accessors well under 1% (so no hot/cold split of CallableData). Wall time of the lint phase
   varies by +-0.3 s between identical runs: compare several alternating pairs.
   Rewriting the real project's script rules (in that project, not here) to subscribe to narrow
   kinds behind a `KT_FILE` text gate stored in `ctx`, with pruned walks, took the cold lint
   phase to 3.3-3.5 s (from ~6.6 s) with identical findings; see CUSTOM_RULES.md performance.
   Lint phase (2026-11-09, real project with its JS script rules, cold): `KTRS_LINT_PROFILE=1`
   prints per-rule wall time summed over threads. 84 s summed, ~85% of it in the project's
   QuickJS script rules (most walk the whole tree from `KT_FILE`: ~30 tree walks per file in
   JS); built-in rules and the semantic index are a few percent. The scripts' `node.kind`
   (a Debug-formatted String per call), `children`, `parent`, `range` and `text` (the root's
   text re-decoded to UTF-16 on every read) were native calls; they are now JS reads of typed
   arrays of the file's tree, handed over once per file, with the file text crossing once.
   Paired cold runs on a quiet machine: lint 8.8/8.0 s -> 6.6/6.55 s, total 21.5/18.2 s ->
   17.1/17.1 s, instructions 1386 G -> 1210 G (-12.6%), output identical, max RSS unchanged
   within noise (6.8-7.5 GB). After this, ~85% of the lint samples are the QuickJS interpreter
   running the scripts' own logic (getter calls, `new Node`, spreads, JS regex ~5%); the
   remaining native calls, options JSON and per-rule setup are ~2%. Rejected: linting the
   largest files first (lint 6.7 -> 23-24 s with the same CPU time, so workers waited; not
   investigated further), caching `Node` objects per id (changes `===`/expando semantics of
   scripts). Not tried: overlapping lint with the type check (the body phase already keeps
   ~9 cores busy, and lint needs the published bodies).
   Body-phase pass (2026-11-09; the real project now has 195 compilations / 15,441 files; 4
   alternating cold pairs, quiet machine): body 6.01 s -> 5.48 s (-8.7%), type check 7.70 s ->
   6.99 s, total 10.74 s -> 10.29 s, instructions 798.4 G -> 758.5 G (-5.0%), max RSS 7.37 GB
   -> 6.99 GB (-5.1%), stdout identical, conformance unchanged. The body phase is work-bound:
   62 s single-threaded, 9.9 s on 8 threads and no faster on 12 under background load, no long
   tail (the last 12 files finish within 50 ms). Landed: (1) Java class file headers and binary
   class models shared across sessions (`ktrs_java::session`): 191 distinct classpaths had built
   42.8k models of 9.0k classes; a binary-only session reuses a model only if its classpath
   resolves every class the build asked about (`class_exists`/`class_shape`/
   `binary_class_maps_internal_name`, recorded by `Recorder`) to the same root (-3.7%
   instructions, -410 MB); (2) per-thread memo of the Java accessor-name conventions
   (`possible_get_method_names`: ~3% of body samples rebuilt strings and interned names on
   every property lookup through a Java scope; body -5.2%); (3) interner misses allocate and
   append the value before taking the shard write lock, 256 shards (~4.5M types are interned
   during the body phase; type-interner shard locks were the largest lock wait; body -3.4%).
   Rejected (<3% or a cost): storing the low hash bits in interner entries (no value reads
   when rehashing/probing; -4.1% body with (3) but +0.9% RSS), lazy generation of the steps of
   an implicit receiver's tower block (`processCandidatesWithGivenImplicitReceiverAsValue`;
   -1.0% instructions, -2.7% body) and processing generated tower steps without the deque
   round trip (no further gain). Sampled body profile after the pass: tower `resume` 7% self,
   memmove 3.6%, class lookups for alias expansion (`class_like` + `expand_type_alias` +
   `fully_expanded_type`) ~6%, malloc/free ~5%, lock waits ~8% (mostly type interning),
   `top_level_callables` 1.6% (Arc clones of memo values). Memory left on the table: 2.0M
   callables x 256 B (Java members 621k, locals 600k), 5.1M types (~77 B each incl. table and
   box), Java FIR classes and members still per library session. Sharing them was measured and
   rejected (2026-11-09): library facades build 43.7k Java class symbols of 9.1k distinct
   (root, class) and 584k declared members of 135k distinct (the JDK root 207k of the 449k
   repeats, one generated API jar 163k); counted by model variant (which every validated scheme
   must keep apart) 179k members remain distinct. Ceiling, measured with an unsound build that
   shares every library Java class by (root, class) without validation (2 alternating pairs,
   stdout identical here): instructions -0.85%, max RSS -3.8% (7.07 -> 6.80 GB), wall unchanged;
   Java FIR building is ~2.8% of non-idle samples. A sound scheme cannot be validated at
   adoption the way models are: every lazy part of a Java class (header completion in cycles,
   `ensure_members`, `class_default_qualifiers`, and the use-site member enhancement, which
   converts parameter annotations and member type-parameter bounds through the owning
   `JavaFacade` from any scope session) asks the owning session later, so its dependencies are
   unknown when another session adopts the symbol. Knowing them up front means computing
   members eagerly (transitively over member signatures: far more classes than are used) or a
   static over-approximation over the closure of referenced classes (too large to check per
   session). With at most ~90% of the ceiling reachable after the variant split, plus
   validation cost, the gain stays under the 3% bar. Not worth it unless enhancement stops
   querying the owning session lazily.
   Body-phase pass 2 (2026-11-10, 4 alternating cold pairs against main 9e9d36c, quiet
   machine): body 4.95 s -> 4.35 s (-12.0%), type check 6.38 s -> 5.71 s, total 9.22 s ->
   8.61 s, instructions 758.9 G -> 727.7 G (-4.1%), user 92.3 s -> 86.3 s, max RSS 6.99 ->
   6.96 GB (unchanged), stdout identical, conformance unchanged. Single-threaded the body phase
   is 33.5 s of CPU with the same instruction count as parallel runs, so the parallel cost is
   stalls on shared cache lines, not extra work. Landed: (1) inference checks against type
   variable, captured, intersection and integer literal constructors (`contains` walks,
   fixation, incorporation) use `non_class_type_constructor` / `rigid_as_captured_type_unwrapping_dnn`,
   which skip the type alias expansion (an expansion is a class or error type); bounds of
   prepared subtyping types are not expanded again; the class lookup front records whether a
   symbol is an alias, so alias checks read no `ClassData` (~250M expansions per run before:
   -5.1% instructions, -4.0% body); (2) scope-based tower levels refer to the task's local and
   non-local scopes by position (`LevelScope`) instead of cloning them into every step: importing
   scopes are `Arc`s whose counts bounced between threads (-4.4% body at -0.5% instructions);
   (3) interner values are stored under ids of per-thread blocks of 256 (`Values`: one shared
   counter update per block; boxcar bumped two shared counters per insert and threads wrote
   adjacent entries) and the type interner's shard tables are sized for ~4M types up front
   (a growing shard rehashed every value under its write lock; all lock waits of the body phase
   were type interning): -6.6% body. Ids of interned values are unique but no longer dense.
   Rejected (<3%): a per-thread front for `top_level_callables` with leaked memo slices (-0.8%
   body); per-thread id blocks for the symbol arenas (`Arena`, values inline: no gain);
   mimalloc options `purge_delay=0`, `page_reclaim_on_free`, `page_full_retain=0` (max RSS
   unchanged: the peak is live data). Measured, not acted on: the tower's eager
   `implicit_receiver_block_steps` is 1.7% of body self time (its lazy variant was rejected
   before); type interning is ~30M calls per run (4.5M inserts; type variable types are interned
   twice per fresh variable, integer literal constructors intern a normalized type per call);
   the peak is during lint (CSTs, 0.76 GB, live until lint ends; the lint phase adds ~0.45 GB),
   and a quarter of `_platform_memmove` is `Vec` growth. Conformance note: checkers FP was
   322 at a844542 (STATUS said 323). Benchmark hygiene: move the real project's
   `build/ktrs/cache` aside only inside `scripts/heavy.sh` (a script that moved it before taking
   the lock raced another agent's run on 2026-11-10 and the user's cache was lost; it was
   regenerated with a main build).
   Memory/lint pass 3 (2026-11-10, alternating cold pairs on a quiet machine, each step against
   the previous one): max RSS 6.86 -> 5.97 GB (-13%), total ~8.7 s -> ~8.35 s, stdout identical,
   conformance unchanged. Where the peak comes from (max RSS after each step, cold run): 1.2 GB
   after fingerprinting (CSTs), 2.6 GB after HIR building, 3.35 GB after the header phases,
   6.4 GB after BODY_RESOLVE, 6.7 GB after checkers, 6.85 GB at the end of lint: the peak is
   cumulative live data, so only data dead before the end (or shrunk) lowers it, and freeing
   before lint alone gains at most the 0.45 GB that checkers and lint add. Landed: (1) the typed
   lint group takes a resolved file's text from its syntax tree instead of reading the file
   again (14.5k opens; lint 2.20 -> 1.83 s, total -3.5%); (2) raw body arenas are released when
   their file's BODY_RESOLVE task has published them (`RawBodies`; resolution works on clones,
   so every resolved body was held twice), keeping the arenas raw HIR is read from on demand
   later (annotation arguments, `const val` initializers, parameter defaults, bodies of
   functions with contracts): max RSS -8.3%, +0.2% instructions; 180 MB of raw arenas stay
   (mostly bodies containing a local annotation); (3) CST nodes are 10 bytes instead of 16,
   stored as columns (kind, start, parent and subtree end relative to the index in 16 bits,
   overflow in two side tables): max RSS -4.8%, instructions +1.9%, time unchanged (the same 10
   bytes as an array of structs with the start in 16-bit halves: +1.8% total time). Rejected: overriding
   `String.prototype.includes` with an `indexOf`-based JS function (QuickJS's `includes`
   compares at every position, 18% of lint samples are in it, but most calls are on short
   strings: +1.4% instructions, lint +3%); NoUnusedImports without per-pair string building
   (normalized import paths computed once, ktlint's always-true `isValidImport` dropped: the
   rule 1.76 -> 0.83 s of lint CPU, lint -4.6% CPU, ~1% of total); freeing raw bodies only after
   the body phase (-3.2%, superseded by (2)). Measured: body phase wall vs threads (6/8/10/12:
   6.3/4.94/4.54/4.4 s, i.e. 37.8/39.5/45.4/52.8 thread-seconds vs 33.5 s single-threaded):
   beyond 8 threads the gain is small (efficiency cores, shared caches), contention itself is
   moderate. Left: lint CPU is 68% user JS rules (QuickJS), `ForbiddenComment` 3.7% (regexes
   per comment), the semantic index 2.4%; checkers 0.5 s (opt-in experimentalities 17% of
   checker CPU, Java nullability 14%: a global `RwLock` map read per qualified access
   (`enhanced_member_info`), conflicts 11%); `CallableData` is 256 B (Java members); the raw
   arenas kept for local annotations could be released if the evaluator read local annotation
   arguments from the resolved arena.
   Lint/checker pass 4 (2026-11-10, against main 37011d7; the machine was busy throughout, so
   wall times are noisy and instructions are the stable metric): instructions 757.0 G ->
   687.5 G (-9.2%), user 100.8 -> 89.7 s (-11%), checker phase ('diagnostics') ~0.78 ->
   ~0.60 s, lint ~2.9 -> ~2.5 s (4 alternating pairs; quiet-machine steps below), max RSS
   unchanged, stdout identical to main, conformance unchanged. Landed: (1) script rules:
   `String.prototype.includes` on the file's own string (`file.text`, the rule gates) is a
   native function that searches the file's UTF-8 text with `memmem` (QuickJS compared the
   needle at every position: 5% of all CPU samples; lone-surrogate needles and other strings
   go to the original): lint -12.5%, instructions -5.6%; (2) checkers: the deprecation checker
   renders the referenced symbol only for a report (it rendered every callee: 25% of checker
   CPU), opt-in experimentalities of referenced callables are memoized per file, and the
   enhanced Java member side table is sharded (its single `RwLock` showed as
   `lock_shared_slow`): checker phase -20%, instructions -1.9%; (3) NoUnusedImports
   normalizes import paths once per file, drops the always-true `isValidImport` recomputation
   and tests membership in an import directive by preorder range (the rule 2.66 -> 0.98 s of
   lint CPU, instructions -1.3%); (4) the lint engine matches each distinct
   `includes`/`excludes` filter once per file instead of per rule (glob regexes were ~7% of
   lint samples): lint -10%. Rejected: reserving tower step capacity (`VecDeque` growth in
   `run_resolver` is ~2% of body samples; -1.0% instructions, body change not measurable).
   Measured, not acted on: the cold fingerprint step (~0.65 s) is mostly reading the 15.4k
   sources (3.3 s CPU summed; reading the files with 1/4/12 threads takes 0.92/0.67/0.91 s on
   this machine, so the file system does not scale), parsing 2.1 s CPU, ABI summaries 1.05 s;
   overlapping lint preparation (~0.08 s) with the reads is the only easy gain. Heap profile
   at the lint peak: the callable arena is ~1.1 GB allocated (boxcar buckets; untouched bucket
   tails are not resident), CSTs 0.54 GB, published bodies ~0.6 GB. Left: `ForbiddenComment`
   ~4% of lint CPU, the semantic index ~3%, the project's script rules ~70%;
   `StarImportingScope::process_classifiers_by_name` interns a `ClassId` per star import and
   lookup (`ClassId::top_level`, ~1.4% of body samples); `process_default_star_callables` ~3%.
   Done: per-thread fronts for class lookups and every interner (shared lock cache lines were
   the main parallel cost), settings-independent checker output reused by the lint view, one
   big-stack pool, one file per body task (largest first), `FqName` text cached, `class_id!`,
   boxed candidate constraint system + shared `CallInfo`, HIR `Expr` 184 -> 112 bytes, fat LTO.
   Tried without gain: lock-free insert-only scope maps, inline interner storage, bigger fronts,
   one lint batch over all detekt tasks, skipping member tower levels by the scope's name sets
   (slower: some scopes build their name sets on demand). Tower statistics of a cold run: 2.36M
   resolver runs, 24M levels, 87% of them empty (member levels 93%, importing levels 88%),
   3.4M candidates; level processing is ~15-20% of body time, so pruning empty levels is worth
   at most ~10%. Exclusive-time breakdown of a single-threaded cold run (44 s, body 27 s;
   timers add overhead): tower task loop overhead 3.7 s (24M steps of a 160-byte `Step` moved
   through a `VecDeque`, priority queue, guard scans; `Step` is 128 bytes now), step building 1.8 s, level processing
   ~8 s (empty member levels 1.6 s, empty importing levels 1.6 s), resolution stages 7.2 s
   (CheckArguments 2.6 s, CheckExtensionReceiver 1.4 s, fresh type variable substitutor 1.0 s),
   completion of calls with type variables 6.4 s (simple calls 0.9 s), variable accesses 1.4 s. Not done: PGO (needs a public training project whose
   model can be exported), lint per-file semantic maps.
   Incremental pass 6 (2026-11-10, against main 750cb98): header-level edits are seen by name
   (see "Incremental cache" above): on a copy of the real project, sessions re-analyzed of 195
   for a new class / data class constructor change / new import / new type alias / revert:
   main 183/183/183/183/183, now 1/34/1/1/34, every step byte-identical to an uncached run
   of the same tree. Cold runs unchanged (2 alternating pairs: 686.3/685.3 G vs 686.8/686.3 G
   instructions, stdout identical); warm (unchanged) fingerprints ~0.29-0.31 s as on main (a
   first version that hashed paths per seen item and scanned all ids per session took them to
   0.39 s). Not attempted (ceiling under the 3% bar on the cold metric): body star-import
   callables (`process_default_star_callables` ~3% of body samples, ~1.5% of total),
   `ClassId::top_level` interning in star-import classifier lookups (~1.4% of body),
   ForbiddenComment (~4% of lint, ~1% of total) and the lint semantic index (~3% of lint).
   Possible next step for the incremental path: the data class case (34 sessions) is bounded
   by the sessions whose files mention the class name or see a member whose signature does.

## Experimental JVM headers

**Frozen (2026-11-09): kept as an experimental opt-in, no further work.** Each compiler plugin
(kotlinx-serialization, ...) needs its generated members reimplemented, and for some kotlinc's
own `-Xheader-mode` crashes, so there is no oracle: an open-ended patch stream. Priority is the
default mode's warm/cold speed and kotlinc/detekt compatibility instead.

**Experimental, explicit opt-in only.** `ktrs headers --compilation <input> [--task :module:compileKotlin] --out <dir>`
(see ARCHITECTURE). Default `ktrs check` and the Gradle plugin are unchanged. The Gradle plugin
wires it behind `ktrs { experimentalHeaders = true }` / `-Pktrs.experimentalHeaders=true`
(off by default; see How to run): KSP tasks read `ktrsHeaders<compileTask>` outputs instead of
compiled classes, so upstream `compileKotlin` tasks do not run in `ktrsCheck` builds
(`gradle-plugin/.../KtrsHeaders.groovy`, TestKit test `KtrsHeadersTest`: a KSP chain
`a` <- `b` <- `c` with configure-on-demand and parallel enabled, run with and without
`--no-configure-on-demand`; no `compileKotlin` is executed, each processor reads the upstream
class from header classes, a rerun is UP-TO-DATE, and a task that resolves its own project's
configuration at creation does not break configuration).

Real project (private, ~150 KSP tasks, 2026-11-09, `ktrsCheck` from `gradle clean`, no build
cache): default 142 s with 96 `compileKotlin` executed; experimental headers 75-85 s with 1
`compileKotlin` (an in-build KSP processor, which must run) and the rest emitted by
`ktrs headers` (+ `ktrsHeadersJava*` javac for mixed Kotlin/Java source sets); findings
identical. No-op rerun 11 s (header tasks UP-TO-DATE).

Oracle (`crates/ktrs/tests/headers_conformance.rs`, public fixtures under
`crates/ktrs/tests/headers/`, Kotlin 2.4.21 `-Xheader-mode`; a class passes when its decoded
class file without Code matches and `@kotlin.Metadata` is identical, d1/d2 included):
**216/223 classes, 29/34 cases** (2026-11-09). Both downstream kotlinc consumer fixtures
compile against the ktrs headers. Failing: annotation_args 9/10, delegated 4/6,
hierarchy_shapes 14/16 (collection stub methods), jvm_names 3/4, properties 1/2. On a large
private module (234 files) the javap-level member sets differ for 20 of 1412 classes (the gaps
below), after fixing what it exposed. Plugin cases list jars/options in `plugins.txt`; the jars come from the Gradle
cache or `$KTRS_KOTLIN_PLUGIN_DIR` (e.g. `kotlin-noarg-compiler-plugin-embeddable-2.4.21.jar`
from Maven Central).

Mixed Kotlin/Java source sets: `.java` files in `sources` are resolution inputs only (headers
are emitted for Kotlin declarations); the oracle case mixed_java also compiles its Java sources
with javac against the ktrs headers. Supported beyond plain declarations: inline value classes (unboxing, `-<hash>` mangling,
members, generic/nested value classes, stdlib `Result`/`UInt`/`Duration`), all-open (incl.
spring preset) and no-arg (incl. jpa preset). kotlinx-serialization is approximated (below); other
compiler plugins (parcelize, compose, ...) are rejected explicitly.

Known gaps (each a mismatch or an explicit error, never silent):
- Lambdas kept by header mode in delegate initializers (`x_delegate$lambda$0`), property
  references in delegates (`Settings$alias$2`), the optimized `getX$delegate` method for
  delegation to another property.
- Annotation arguments: Java class literals (`java.io.IOException::class`) are dropped by the
  shared constant evaluator and `Array<String>::class` evaluates to `Array<*>`; fixing it
  changes annotation values the checkers see, so it needs a checker-conformance run first.
- kotlinx-serialization is an approximation: generated companions (`Foo$Companion`, the
  `Companion` field, metadata) and `serializer()` factories (generic ones taking
  `KSerializer` parameters; objects' own) are emitted, kotlinc-identical in the oracle; the
  `$serializer` classes, the `SerializationConstructorMarker` constructor, `write$Self` and the
  private serializer caches of the serializable classes are omitted, with one warning per
  compilation. A header depending on an omitted declaration is a located error. The oracle
  case serialization_approx compares everything except the serializable classes themselves
  (`approximate` lines in plugins.txt), on default-value-free classes: kotlinc 2.4.21
  `-Xheader-mode` crashes in the serialization IR plugin for `@Serializable` classes with
  default property values.
- Collection stub methods of classes implementing Kotlin collections (`iterator()`,
  `size()`/`getSize()`, `remove`/`removeAt`, `toArray` bridges); bridges for Java map
  subclasses; private members kept for `access$` accessors of private inline functions.
- Not covered by the corpus yet: context parameters, multiplatform `expect`, `@JvmRecord`,
  `@JvmSuppressWildcards`/`@JvmWildcard`, multi-field value classes, value classes in
  `@JvmOverloads`/bridges of generic overrides.

Run: `scripts/heavy.sh cargo test --release -p ktrs --test headers_conformance -- --ignored --nocapture`
(`KTRS_CONFORMANCE_FILTER=<case>`); decoded dumps and javap output stay in
`target/headers-conformance/<case>/`.

## 2026-11-18 to 2026-11-24: verdict parity on the upstream test data (coordinator log)

Moved from docs/STATUS.md on 2026-11-24, unedited: the running log of the coordinator thread, newest
entries towards the end of the first list. The state it led to is in STATUS ("Handover").

**In flight (2026-11-18): read this first when taking over.**
- Owner's direction: kotlinc compatibility first, edge cases included; the per-test verdict on the
  upstream test data is the headline (below). Target: 0 false-error tests of stable 2.4 behaviour,
  every remaining missed-error test explained.
- **Plan revised 2026-11-18 (coordinator: thread "STATUS.md基準の互換性完全対応").** The missed errors
  are a long tail (at most 20 tests per expected factory, nearly every factory already reported
  somewhere by ktrs), so the work is per root cause, not per unported checker
  (`scripts/verdict_misses.py` lists the tests with the errors kotlinc expects).
- **Verdict parity merged (83527550).** The checker suite runs Java files and LANGUAGE directives
  (9,347 tests run, 1,457 skipped: unmodeled language feature 592, multiplatform 513, collection
  literals 215, ...). A FRONTEND test counts as rejected by kotlinc only when its markup has an
  error-severity factory or a `DIAGNOSTICS: -F` directive hides one; the 218 FRONTEND tests without
  error markup (CHECK_TYPE helper, backend failures; 3 confirmed with kotlinc 2.4.21) are their own
  class (`VERDICT unmarked-error` when ktrs reports an error there: 2). Runner bug fixed in both
  suites: `LANGUAGE_FEATURE_TOGGLED: F` runs with F enabled. Verdicts on main now: kotlinc accepts
  4,357, ktrs false errors 94 (21 stable); kotlinc rejects 4,752, ktrs misses 375. Ratchet totals:
  checkers FP 460 / FN 1,226 / CRASH 5; body 2,092 / 1,655 / 3; stable 964 / 923 / 3. 6,334 tests
  passed; public corpus as projects.tsv. False errors fixed: imported Java statics of a
  package-private base, `fun interface` lambdas outside calls, flexible elvis smart casts,
  VIRTUAL_MEMBER_HIDDEN on invisible members, hidden renamed `charAt` copies (CharBuffer), Java
  records implementing generic interfaces, narrowed Java getters, `noinline` default lambdas.
- **Integration merge b4241d23 (2026-11-18 midday; the three agents' commits so far).** Checker
  suite: kotlinc accepts 4,347, ktrs false errors 82; kotlinc rejects 4,761, ktrs misses 216 (was
  375; 512 before the metric fix); FP 501 / FN 1,015 / CRASH 5. Body 2,090 / 1,565 / 3; stable
  960 / 838 / 3. Workspace 6,338 passed; everyday corpus 678/679, 977/981, 0 false alarms on 293
  valid cases. **Not run on the merged tree: public corpus, mutants.** Blessed with the merge and
  assigned back: false WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET on `@all:`
  (`annotationAllUseSiteTargetCompilable.kt`, a false-error test) and on misplaced file
  annotations, NOT_YET_SUPPORTED_IN_INLINE in `tests/headerMode`, two ARGUMENT_TYPE_MISMATCH in
  `annotations/suppressInAnnotation.kt` (declaration agent); UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION
  lines in two LANGUAGE-directive tests (resolution agent). `resolve_root_part_of_qualifier` was
  merged by hand from two branches (per-scope unambiguous candidates + HIDDEN applicability); the
  resolution agent checks it against `FirTypeCandidateCollector`.
- **Resolution branch finished and merged (68608969).** Misses 211 of 4,761, false errors 82 of
  4,347; checkers FP 500 / FN 1,006; body 2,086 / 1,557; stable 956 / 830; 6,338 tests passed;
  public corpus as projects.tsv (release build at 68608969). Ported: upper bounds through type
  alias expansions, FirTypeInLhsOfCallableReferenceChecker, FirJavaGenericVarianceViolationTypeChecker,
  FirProjectionsOnNonClassTypeArgumentChecker, INVISIBLE_SETTER by FirVisibilityChecker,
  FirAmbiguousAnonymousTypeChecker, FirPackageOnLhsQualifierChecker, DSL markers on function types,
  FirJvmPolymorphicSignatureCallChecker, ConeCannotInferValueParameterType, Java source classes
  only through `<Name>.java`, type alias constructor visibility, deprecations of local class
  members, ambiguous classifiers of a scope, CheckReceiverShadowedByContextParameter. The merged
  `resolve_root_part_of_qualifier` was checked against FirTypeCandidateCollector (type parameters
  are still not candidates). **Finding: 31 of its remaining misses are the runner's environment,
  not ktrs:** the suites always use the full stdlib where upstream uses
  `kotlin-stdlib-jvm-minimal-for-test` (23 smart-cast tests: `x.hashCode()` resolves to the stdlib
  extension), no JSpecify jar, no mock JDK. A fourth agent, "Runner fidelity and inference misses"
  (worktree from 68608969), reproduces upstream's test environment (minimal stdlib jar built by a
  script, CI included), then takes the 26 real inference gaps (@NoInfer, PCLA, common supertype
  with non-fixed variables, FirEnumEntryInitializationChecker, ...).
- **Integration merge 19a48acd (2026-11-18 night): the headline now.** The suites run each test in
  upstream's environment (`tests/common/environment.rs`: minimal stdlib jar built by
  `scripts/build_minimal_stdlib.sh` and vendored in `third_party/kotlin_test_env/`, mock JDK
  fetched by `scripts/ci/fetch_kotlin_test_env.sh`, directive jars). Checker suite, 9,191 tests
  run: kotlinc accepts 4,292, **ktrs false errors 20 (0.47%)**; kotlinc rejects 4,661, **ktrs misses
  147 (3.15%)**; agreement 98.13%. FP 326 / FN 829 / CRASH 5; body 1,942 / 1,356 / 3; stable
  218 / 575 / 3 (was 956 / 830: mostly the environment). Workspace 6,339 passed; everyday corpus 0
  false alarms. **Not run on this tree: public corpus, mutants.** The 20 false errors: PCLA 9
  (`inference/pcla`), extended contracts 9 (`contracts/dsl/holdsIn`, `impliesReturn`,
  `withContext`: experimental API), `OptionalAnnotationClasses`,
  `platformTypes/comparingWithWrongNullability`. Blessed with the merge, open: 3 FP
  ASSIGNMENT_TYPE_MISMATCH in `generics/capturedParameters`, 1 FP INITIALIZER_TYPE_MISMATCH in
  `innerClasses/inCallableReferenceLHS/genericFunction.kt`. Top missed factories now: TYPE_MISMATCH
  8, UNSUPPORTED 6, JAVA_MODULE_DOES_NOT_EXPORT_PACKAGE 6 (`scripts/verdict_misses.py --by-factory`).
- **False-error branch finished and merged (7b6a1a02).** False errors 20, misses 145, unmarked 1;
  ratchet totals as above; public corpus as projects.tsv (release build of the branch head, models
  and kotlinc logs reused). Fixed: Java use-site scopes group supertype members with
  JavaOverrideChecker (every `class X : Hashtable<..>()`), `initialSignatureAttr` through
  enhancement, Java accessors overriding extension/context properties, `isTrivialIntersection`,
  `dnnTypesEqualToFlexible` in the override checkers, the approximation fast path in inference
  (`mutableListOf(a, b, c)` became an out-projected list), suspend conversion of receivers, local
  classes carrying outer function type parameters, `operator`/`infix` inherited by overrides in
  local classes and anonymous objects, delegate inference through `call()!!`, `this` with an
  expected type in builder lambdas (10 PCLA tests), reserved CoroutineContext checkers.
  `IGNORE_FIR_DIAGNOSTICS` tests count as rejected. **About 45 of the 74 false errors removed are
  runner skips, not fixes** (tests enabling ContextSensitiveResolutionUsingExpectedType,
  EagerLambdaAnalysis or ExplicitContextArguments, `tests/headerMode`): 146 fewer tests scored.
  Successor running: "Last 20 false errors: PCLA, contracts" (worktree from 7b6a1a02): 9 PCLA tests
  (default 2.4 behaviour; six `kt74819*` need semi-fixation by lambda return type), 9 extended
  contract tests (`holdsIn`, `implies returns`), OptionalAnnotationClasses, one legacy-mode test,
  and the FP lines blessed in 19a48acd. Left of the Java/LANGUAGE misses: 43 tests (context
  parameter declaration checks 7, IMPLEMENTATION_BY_DELEGATION_WITH_DIFFERENT_GENERIC_SIGNATURE 3,
  JAVA_CLASS_INHERITS_KT_PRIVATE_CLASS 2, UNSUPPORTED_FEATURE 4, singles), not assigned yet beyond
  the declaration agent's regenerated list.
- **Declaration branch finished and merged (30e73a81): current headline.** Checker suite, measured
  on the merged tree: kotlinc accepts 4,292, ktrs false errors 20 (0.47%); kotlinc rejects 4,661,
  ktrs misses 132 (2.83%); agreement 98.30%. FP 326 / FN 798 / CRASH 5; body 1,942 / 1,356 / 3;
  stable 218 / 575 / 3; workspace 6,339 passed; public corpus as projects.tsv on the branch head.
  Ported (21 commits): annotation arguments on type refs/receivers/type parameters,
  FirContractChecker errors, use-site targets and `@all:`, FirMultipleDefaultsInheritedFromSupertypesChecker,
  classifier redeclarations across files/Java/packages, FirCyclicTypeBoundsChecker, inconsistent
  type parameter values, opt-in to inheritance and marker declarations, eleven small declaration
  checkers, inline bodies (super calls, local declarations, inherited defaults), function type
  parameter syntax, FirFieldAccessShadowedByInvisibleKotlinProperty, FirRepeatableAnnotationChecker,
  FirDelegateUsesExtensionPropertyTypeParameterChecker, FirJvmDefaultChecker (`-jvm-default`),
  underscore names (reported, not scored: positions `_ + 1`, `_::toString` missing), `@Strictfp`,
  `@JvmSynthetic`, several delegates implementing one member, generated data class members.
  The runner's marker parser stopped at `{LT}`/`{PSI}` tags (fixed). Still blessed: 5 FP + 1
  false-error... none in headerMode now (skipped); two ARGUMENT_TYPE_MISMATCH in
  `annotations/suppressInAnnotation.kt` (latest-LV body suite; the test silences them with
  CollectionLiteralsBasedAnnotationResolution, not implemented).
- **Integration merge 1dd7cc55 (2026-11-21): current headline.** Checker suite, 9,157 tests run,
  measured on the merged tree: kotlinc accepts 4,262, ktrs false errors 18 (0.42%); kotlinc rejects
  4,655, ktrs misses 106 (2.28%); agreement 98.61%; FRONTEND tests without error markup 220, ktrs
  errors 0. Workspace 6,340 passed, everyday corpus 0 false alarms. **Not run on this tree: public
  corpus, mutants.** Merged since 30e73a81: directory default directives and IDE_MODE skips,
  OTHER_ERROR_WITH_REASON not a rejection, UNSIGNED_LITERAL_WITHOUT_DECLARATIONS_ON_CLASSPATH,
  TYPE_MISMATCH for a contradiction no position reports, raw upper bounds keeping star arguments,
  static members' implicit receiver, FirEnumEntryInitializationChecker; type arguments of a class
  continued in a package, explicit type arguments written from the final substitutor,
  OptionalAnnotationClassesProvider; repeated type annotations through type aliases, modifiers of
  type refs / projections / the package directive.
- **Test-environment branch finished and merged (7083df5f): current headline.** Kotlinc accepts
  4,262, ktrs false errors 18; kotlinc rejects 4,655, ktrs misses 103; checkers FP 317 / FN 734 /
  CRASH 5; body 1,935 / 1,250 / 3; stable 212 / 542 / 3; workspace 6,340 passed; everyday corpus
  700/701, 1,032/1,036, 0 false alarms on 318 valid cases; public corpus as projects.tsv (release
  build at 7083df5f, kotlinc logs reused). Added since 1dd7cc55: nested-class access through outer
  type arguments (`continueQualifier`), COMPONENT_FUNCTION_MISSING for uninferable components,
  trailing `return@label x` not counted as a lambda result (a false alarm on
  `run { return@run buildList { add(1) } }`). Environment table and the directives still ignored
  (JVM_TARGET, JDK_RELEASE, PROGRESSIVE_MODE, WITH_EXTRA_CHECKERS, Java module directives, ...):
  `tests/common/environment.rs`. Open from it: `conditionallyInitializedProperties`, PCLA misses
  (kt59426, kt63648, multiLambdaRestriction, ...), GENERIC_QUALIFIER_ON_CONSTRUCTOR_CALL_ERROR,
  bound checks of implicit call type arguments, the header suite still on the old classpath, the
  CI step for the test environment never ran on a hosted runner.
- **Next level started: "Diagnostic-level parity, checker suite"** (worktree from 7083df5f): the
  317 FP / 734 FN lines; INITIALIZER_TYPE_MISMATCH (202 FP / 193 FN) and ASSIGNMENT_TYPE_MISMATCH
  (34 / 33) are one positioning cause to be established with kotlinc itself.
- **Integration merge 2026-11-23 (baseline commit after 575e2745's merge): current headline. No
  false-error test is left.** Checker suite, 9,161 tests run, 0 panicked, measured on the merged
  tree: kotlinc accepts 4,264, **ktrs false errors 0**; kotlinc rejects 4,657, **ktrs misses 86
  (1.85%)**; agreement 99.04%. FP 58 / FN 422 / CRASH 1 (was 317 / 734 / 5); body 1,834 / 1,230 / 3;
  stable 109 / 520 / 3. Workspace 6,340 passed, everyday corpus 0 false alarms. **Not run on this
  tree: public corpus, mutants.** What did it: the suites score positions with the strategies of
  the test data's release (ASSIGNMENT_TYPE_MISMATCH / INITIALIZER_TYPE_MISMATCH mark `=` before
  2.5: about 460 lines; found independently by two agents, same fix); PCLA semi-fixation for
  overload resolution by lambda return type, PCLA declarations substituted after completion,
  `holdsIn` contract effects, smart casts on every call result (`addSmartcastIfNeeded`), stub and
  error types in overload specificity; opt-in on qualifiers / enum entries / overrides / componentN,
  FirObjectConstructorChecker, FirFiniteBoundRestrictionChecker,
  FirNonExpansiveInheritanceRestrictionChecker, FirAnyTypeAliasChecker, `_` parameters in the local
  scope, `@Suppress` names as constants, DONT_WARN_ON_ERROR_SUPPRESSION. Blessed, open: two FN
  TYPEALIAS_SHOULD_EXPAND_TO_CLASS in `classLiteral/typealiases.kt`.
- **False-error branch finished and merged (d652a05c).** All 20 false-error tests fixed at their
  cause, none skipped; public corpus as projects.tsv (release build of the branch head, models and
  kotlinc logs reused). Also from it: `a.b.c.D<String, Int>::foo` kept its type arguments (a real
  false error behind the `unmarked-error` label), VALUE_CLASS_WITHOUT_JVM_INLINE_ANNOTATION at the
  `value` keyword. Not measured: `ReturnTypeSlot` adds 8 bytes per callable symbol (RSS on a large
  project). Open: parameter types of anonymous function signatures are not substituted after PCLA.
- **Integration merge 5bd3fbb1 (2026-11-23 midday): current headline.** Checker suite, 9,161 tests
  run, measured on the merged tree: kotlinc accepts 4,264, ktrs false errors 0; kotlinc rejects
  4,657, **ktrs misses 66 (1.42%)**; agreement 99.26%. FP 42 / FN 322 / CRASH 0; body 1,808 / 1,205
  / 0; stable 79 / 495 / 0 (one KOTLINC-CRASH line per suite: `lambdaInCallInAnnotation.kt`, where
  kotlinc 2.4.21 throws the same internal error). Workspace 6,340 passed, everyday corpus 0 false
  alarms. **Public corpus on this tree** (release build at 5bd3fbb1, `STEPS="ktrs diff"`, kotlinc
  logs of earlier runs reused): detekt, moshi, spring-petclinic-kotlin, komga, ktor-openapi-tools
  identical, Exposed "same diagnostics, other messages": as projects.tsv. Not run: mutants, the
  private reference project.
  Merged: the diagnostic-positions branch (finished: FirConflictsDeclarationChecker positions,
  FirImportsChecker API status, `@Suppress` constants, FirCompanionExtensionChecker,
  INVISIBLE_ABSTRACT_MEMBER_FROM_SUPER_ERROR, modality of local class members,
  FirVisibilityQualifierChecker, PLATFORM_CLASS_MAPPED_TO_KOTLIN on imports and constructor calls,
  inner class types rendered `Outer<String>.Inner<Int>`; its list of the 42 FP left and the FN
  factories left is in its final report in the thread "Diagnostic-level parity, checker suite");
  from the running branches: context parameter declaration checkers, annotation class inheritance,
  FirOuterClassArgumentsRequiredChecker, JVM delegate name clash, SAM interface constructor
  references, block-body getters, named arguments of members delegated to Java; UNSUPPORTED_FEATURE
  for named context arguments, IS_ENUM_ENTRY, `@ParameterName`, Java imports without `;`, integer
  literal operators through error references, conditionally initialized do-while variables.
- **Body branch finished and merged (c4ae8c1d): current headline.** Kotlinc accepts 4,264, ktrs
  false errors 0; kotlinc rejects 4,657, ktrs misses 60 (1.29%); agreement 99.33%. Checkers FP 42 /
  FN 322; body 1,807 / 1,198; stable 78 / 488; no CRASH line. Workspace 6,340 passed; public corpus
  as projects.tsv (release build at c4ae8c1d by the agent; main is that commit). From it:
  `conditionallyInitializedProperties`, CANNOT_INFER_RECEIVER_PARAMETER_TYPE, error references
  rewritten at builder completion keep their source (3 PCLA misses), indexed augmented assignment
  resolved context-independently, receiver positions of contradictions, and a false "Unresolved
  reference" on valid code (`run { try { return@run build { value = ... } } catch ... }`: the
  leftover-lambda pass entered a `return@l call { }` of an enclosing lambda). Its list of the 78
  stable FP lines left is in its final report (thread "Stable body FP, crashes, inference misses").
- **Declaration branch finished and merged (f167ad38): current headline.** Kotlinc accepts 4,264,
  ktrs false errors 0; kotlinc rejects 4,657, **ktrs misses 32 (0.69%)**; agreement 99.64%.
  Checkers FP 42 / FN 317; body 1,807 / 1,198; stable 78 / 488; no CRASH line. Workspace 6,340
  passed; public corpus as projects.tsv (release build at f167ad38 by the agent; main is that
  commit). About 50 factories newly scored. Ported since 5bd3fbb1: FirReturnValueAnnotationsChecker,
  FirBadInheritedJavaSignaturesChecker, FirJvmModuleAccessibility* (unnamed module against the JDK
  image), FirDataClassConsistentDataCopyAnnotationChecker, non-constant Java source fields,
  FirUnsupportedSyntheticCallableReferenceChecker, FirJavaClassInheritsKtPrivateClass*,
  FirImplementationByDelegationWithDifferentGenericSignatureChecker, FirInlineExposedLessVisibleType*,
  UNDERSCORE_USAGE_WITHOUT_BACKTICKS complete and scored; the runner honours
  RETURN_VALUE_CHECKER_MODE. The 32 left: named Java modules 7, ACCIDENTAL_OVERRIDE_CLASH_BY_JVM_SIGNATURE
  4, FirJvmExposeBoxedChecker 2, 2 where kotlinc 2.4.21 accepts the code (a 2.5 feature toggled),
  3 inference, 14 singles (list in the final report of the thread "Remaining missed errors,
  declaration side"). **Seen once: `java_meta_annotations::parallel_meta_annotation_headers`
  failed in a workspace run and passed reruns: a race until shown otherwise.**
- **Scoring branch finished and merged (117cf611).** `tests/factory_inventory.rs` (normal test)
  fails when a factory named in `crates/ktrs_resolve/src` is scored by no suite and is not in its
  `UNSCORED` allow-list: 751 factories named, 746 scored (657 before), 5 allow-listed
  (OVERLOAD_RESOLUTION_AMBIGUITY 5 FP / 10 FN, UNRESOLVED_REFERENCE_WRONG_RECEIVER 7 / 75,
  UNSUPPORTED_FEATURE 5 / 47, INNER_CLASS_CONSTRUCTOR_NO_RECEIVER 1 FP,
  JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY 1 / 1). Four false diagnostics it showed, fixed:
  `PLACEHOLDER_PROJECTION_IN_TYPEREF` (not a FirErrors factory; `_` in a declared type is an
  unresolved reference), positions of NON_VARARG_SPREAD (the `*`),
  SMARTCAST_IMPOSSIBLE_ON_IMPLICIT_INVOKE_RECEIVER (the callee),
  ADAPTED_CALLABLE_REFERENCE_AGAINST_REFLECTION_TYPE (the whole `::f`). Totals: checkers FP 42 / FN
  547 (FN up by the newly scored factories: UNREACHABLE_CODE alone 158, never reported by
  `ktrs check`); body 1,807 / 1,147; stable 78 / 437. Verdicts unchanged (0 / 32). Workspace 6,343
  passed; public corpus as projects.tsv. **Still a measurement gap: tests with Java sources score
  only `JAVA_FACTORIES` + `ALL_CASES_FACTORIES`; scoring everything there adds 38 FP / 47 FN.**
- **Running (three agents):** "Last 32 missed errors, flaky test" (from f167ad38: the race first),
  "Stable body suite: remaining lines" (from c4ae8c1d: stable.txt FP / FN, the synthetic `arrayOf`
  call of annotation array literals, two inference misses), "Java-case scoring, unreachable code,
  unported" (from 117cf611: the 38 FP of Java cases and one scoring scope, whether kotlinc prints
  UNREACHABLE_CODE by default and then FirUnreachableCodeChecker, the allow-list,
  `scripts/checker_coverage.py` ports). `checkers/common.rs` registry conflicts are merged with
  a scratch `union_registry.py` (union per `vec![...]` field; not in the
  tree).
- The rate limit is account-wide and long: runs of about an hour on 2026-11-18 (four), 11-21 (one)
  and 11-23; the coordinator thread is limited too, so the scheduled resume (now every 6 hours)
  only helps when the limit has reset. Two agents doing the same fix is the cost of overlapping
  briefs: keep the areas disjoint.
- **Running (three agents, same threads as before, each resumed on 2026-11-21 with uncommitted
  work in its worktree):** `t3/conformance-test-environment` (inference misses),
  `t3/fix-conformance-false-errors` (the last 18 false errors: PCLA, extended contracts),
  `t3/checker-missed-errors` (declaration-side misses). A scheduled task in the coordinator thread
  ("ktrs: resume rate-limited agents", every 2 hours) resumes agents stopped by the rate limit and
  merges finished branches; before it the work stood still from 2026-11-18 23:05 to 2026-11-21.
- The checker registries in `checkers/common.rs` are one `vec![...]` per line of several thousand
  characters: every two branches that add a checker conflict there. One entry per line would end
  that (do it when no branch is open).
- The agents were stopped three times by the API rate limit (three concurrent agents use up the
  window in 50-70 minutes, then nothing runs for hours until someone resumes them); they commit per cause, and resuming is `t3_thread_send` to the same thread
  (same worktree). Uncommitted work in a worktree survives only by luck.
- **Running (three worktree agents, merged by the coordinator; re-measure and bless after each):**
  1. `t3/declaration-checker-verdicts`: the 202 tests of a scratch `declarations.txt`
     (annotations, contracts, redeclarations, type parameter bounds, overrides, inline, JVM
     declaration checks). Interrupted once by an API rate limit, resumed.
  2. `t3/resolution-verdict-missed-errors`: the 101 tests of `.../resolution.txt` (smart casts and
     UNSAFE_CALL, unresolved references, type arguments, JAVA_TYPE_MISMATCH, typealias bounds).
     Interrupted once, resumed.
  3. "False errors left and Java/LANGUAGE misses" (from 83527550): the 21 stable false errors (Java
     override/not-implemented group 8, delegate inference 3, receiver resolution 2, singles), a
     decision per non-stable false-error class (73 lines), then the 72 misses the newly run tests
     added (`.../java_language_misses.txt`; JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY 13).
  After these: re-rank on the merged tree, then diagnostic-level parity (FN/FP lines of the checker
  suite, stable body FP), then unscored factories.
- State on main 324a7114 (batches A and B merged): checker suite runs 8,384 tests (skipped 2,421:
  language directives 1,445... see the suite's `skip reasons`); verdicts: kotlinc accepts 4,042, ktrs
  false errors 66 (1.63%); kotlinc rejects 4,335, ktrs misses 512 (11.8%). The Java tests that
  batch B started running added 27 false-error tests, mostly Java interop: collection overrides
  (`charAt`/CharSequence, CharBuffer, Map methods implemented in Java), raw types in overrides,
  package-private visibility, static imports via inheritance, Java records with generics. These are
  the next C1 work. Checker suite TP 11,444 / expected 12,314 (97.1% precision, 92.9% recall);
  body and stable suites unchanged; everyday corpus 640/641, 883/887, 0 false alarms on 254 valid
  cases; 6,334 tests passed; public corpus unchanged.
- Batch B (declarations/JVM, merged): explicit API mode (LanguageVersionSettings carries the
  explicit API / explicit return types modes), tailrec, fun interface, enum companion, type
  parameter bounds, mixed functional supertypes, implementation mismatch, contract placement,
  property field type, PROPERTY_HIDES_JAVA_FIELD, @Synchronized, @JvmOverloads, @JvmName, array
  upper bounds, external, ConcurrentHashMap `in`, reflection API, Java annotations, protected
  companion calls, identity on value-based classes; OVERRIDE_DEPRECATION and access-privilege
  warnings scored. Not reached: FirOverrideJavaNullabilityWarningChecker,
  FirAccidentalOverrideClashChecker, FirJavaGenericVarianceViolationTypeChecker,
  FirRepeatableAnnotationChecker, stable parts of FirAnnotationChecker, ERROR_IN_CONTRACT_DESCRIPTION,
  DATA_CLASS_OVERRIDE_*, FirJvmRecordChecker, FirFieldAccessShadowedByInvisibleKotlinProperty,
  FirJavaClassInheritsKtPrivateClass*. Merge fixes: FirContractNotFirstStatementChecker was ported by
  both batches (batch A's copy removed); four factories were listed twice in the checker suite's
  FACTORIES since before (scores doubled), now a test (`scored_factories_are_unique`) forbids it.
- Next after verdict parity: the remaining unported checkers above (`scripts/checker_coverage.py`),
  the factories ktrs reports but no suite scores (OVERLOAD_RESOLUTION_AMBIGUITY,
  CONFLICTING_JVM_DECLARATIONS, UNRESOLVED_REFERENCE_WRONG_RECEIVER, ...), API_NOT_AVAILABLE
  (the model's `apiVersion` is ignored), the 3 open CRASH causes.

**Verdict on the Kotlin compiler's test data (headline since 2026-11-17, main 5834bd2e):** the
checker suite (full pipeline, Kotlin 2.4 defaults) compares per test kotlinc's verdict
(`RUN_PIPELINE_TILL`) with ktrs's (any error, every factory): of 3,338 tests kotlinc accepts ktrs
rejects 39 (1.17%; 16 stable 2.4 behaviour, 22 in experimental directories); of 3,800 tests kotlinc
rejects ktrs accepts 520 (13.7%; 510 stable). Not yet measured at this level: 1,423 tests with Java
files and 1,445 with language directives (skipped by that suite). Factory-level scores below cover
66% of the test data's expected diagnostics (429 of 984 factories scored; 197 of 336 registered
checkers have unported factories, `scripts/checker_coverage.py`, which skipped the common
registries before 2026-11-17).

Conformance on the Kotlin compiler's test data, main a93015be (2026-11-17): checkers TP 9,750 / FP
368 over 10,485 (96.4% / 93.0% precision / recall); body, latest-LV mode TP 7,072 / FP 2,307 (75.4%
precision; most FP are tests opting into CollectionLiterals / ContextSensitiveResolution, see
`scripts/conformance_triage.py`), stable 2.4 mode (`KTRS_CONFORMANCE_LV=stable`) TP 6,789 / FP 1,240;
header 97.9% / 94.3% and messages 93.6% identical (older). It is a porting aid, not a
headline: recall counts only the 138 factories of already ported checkers, and the test data is
dominated by experimental language features and corner cases, not by the mistakes people make.

**2026-11-24 evening: three parallel branches merged (c0229c27).** Started from main 403017bf.
- Stable body FP (7 commits, 7b11af9e..de4374ba): error candidates are processed so their
  arguments resolve; wildcard parameter types in invalid Java; qualified error access selectors;
  `super` type refs; implicit-invoke receiver smart casts; quoted packages with dots; supertype
  loops. Stable FP 68 -> 47, FN 406 -> 375.
- Checker FN (19 commits, 7079bdcb..01772ec7): see STATUS "What is left" 5. Checkers FN 309 -> 222.
- Checker FP (20 commits, a917671c..abeea414): see STATUS "What is left" 4. Checkers FP 58 -> 29,
  missed-error tests 6 -> 5.
- Merge: 6212d1b5 first split the checker registries to one entry per line; the backing-field
  annotation-target fixes of two branches (bf79a0ac's resolved modality in `DeclPosition` and
  77074992's property targets for a backing field without a field) were combined in
  `modifier.rs`; baselines merged three-way (removals only). On the merged tree: checkers 29 / 211,
  body 1,778 / 1,084, stable 47 / 366, 0 new lines; workspace 6,346 passed; everyday 778/779,
  1,198/1,202, 0 false alarms; public corpus six projects as `projects.tsv`.

**2026-11-25: SAM types with a cycle in their upper bounds.** `buildSubstitutorWithUpperBounds`
gives a star-projected type parameter whose first bound refers to the class's own type
parameters a `ConeCannotInferTypeParameterType` error type; ktrs made it `ErrorKind::Other`, so
the lambda parameters of `A.foo { a -> }` (`foo(Function1<?, ?>)`, `Function1<A extends B, B
extends A>`) were never CANNOT_INFER_PARAMETER_TYPE. New `ErrorKind::CannotInferTypeParameterType`
(not an uninferred parameter, rendered `uninferred ??? (Unknown type for type parameter A)`),
used by the Java SAM resolver and the type-alias SAM constructor; the lambda-parameter error
collector reads a type's lower bound, as `toFirResolvedTypeRef` does (these types are flexible).
Missed-error tests 5 -> 4; body FN 1,084 -> 1,074, stable FN 366 -> 358, 0 new lines; workspace
6,346 passed; `scripts/probe.sh` identical to kotlinc 2.4.21 on the test.

## 2026-12-02: cutover to the Go implementation

The Go port (`go/`, [GO_REWRITE.md](GO_REWRITE.md)) replaced the Rust workspace: `crates/`,
`Cargo.toml`, `Cargo.lock` and `rust-toolchain.toml` were deleted and the Go module moved to the
repository root (`github.com/agatan/ktrs`; `cmd/ktrs`, `internal/`). What changed for the tests:

- The fixtures shared with the Rust tests moved to `testdata/everyday` (the everyday-error
  corpus, now run by `internal/harness` `TestEverydayCorpus`, a port of `everyday_corpus.rs`) and
  `testdata/jvm` (compiled JVM fixtures); the syntax kind table to `internal/syntax/kinds.def`;
  the scored factories of the checker suite to `internal/conformance/testdata/scored_factories.txt`.
- The differential tests against the Rust ktrs and `ktrs-oracle` (tokens, trees, AST, HIR, JVM
  and library dumps, Java models, member scopes, header/body/checker dumps, calls, inference,
  `ktrs check` and `ktrs lint` reports) were deleted with it. The lint comparisons became golden
  tests: the 6,818 Kotlin snippets of the Rust rule tests and the 4,522 of the typed rule tests
  (`internal/harness/testdata/lint`, reports, checkstyle and `--auto-correct` results), the corpus
  lint under 12 configurations (digests) and a typed sample, and the `ktrs check` lint project
  (`internal/check/testdata/check_lint`), all generated by the Go ktrs when it was identical to
  the Rust one apart from the logged deviations (on the snippets: only R1's `'fun'` in KDoc
  messages). The typed custom-rule tests of `crates/ktrs_lint/src/custom/tests.rs` were ported.
- Gone with the Rust implementation, without a Go counterpart: the header and body conformance
  suites and their baselines (the checker suite stays, run by Go), the mutants harness, the
  experimental `ktrs headers` command and its conformance test, compiled custom rule crates, and
  the Rust unit tests themselves (their snippets survive in the golden tests above).
- Everyday corpus under Go: verdict recall 776/779 (Rust: 778/779; the 3 cases with
  `module-info.java`, unsupported in Go, are in `KNOWN_GAPS.txt`), 0 false alarms on 384 valid
  cases.

The metrics table and the Go rewrite plan of STATUS.md as they stood before the cutover:

### Former section 3: Verified Health Snapshot

One table, latest value per measure. "Verified" means counted or run on the stated tree; the
conformance baseline rows were recounted on 0dc9e733 from `crates/ktrs_resolve/tests/conformance_baseline/`.

| Measure | Value | Tree / date | How |
|---|---|---|---|
| Checker suite, verdict per upstream test (9,161 run, 1,647 skipped with a reason) | kotlinc accepts 4,264: **ktrs false errors 0**; kotlinc rejects 4,657: **ktrs misses 4 (0.09%)**; 220 FRONTEND tests without error markup: ktrs errors 0 | 3be0aa1a, 2026-11-24 | `scripts/verdict_misses.py` |
| Missed-error tests | 4: 3 need binary dependencies (ktrs reads dependencies from source like upstream's latest-LV run), 1 needs the JVM target of a dependency's class files per module | 0dc9e733 | baseline `checkers.txt` |
| Scored lines, checker suite | FP 29 / FN 211 | 0dc9e733 | baseline recount (**verified**) |
| Scored lines, body suite (latest LV) | FP 1,778 / FN 1,074 | 0dc9e733 | baseline recount (**verified**) |
| Scored lines, stable-body suite (2.4) | FP 47 / FN 358 (366 before #2, 2026-11-25) | 0dc9e733 | baseline recount (**verified**) |
| Conformance crashes | 0 `CRASH` lines; 1 `KOTLINC-CRASH` (`lambdaInCallInAnnotation.kt`: kotlinc 2.4.21 throws too) | 0dc9e733 | baselines |
| Workspace tests | 6,346 passed, 0 failed | c0229c27, 2026-11-24 | `cargo test --workspace` (iter) |
| Everyday corpus (kotlinc 2.4.21 expectations) | verdict recall 778/779; diagnostic recall 1,198/1,202; **0 false alarms on 384 valid cases**; warnings in valid cases 86/86, 0 extra | c0229c27 | `tests/everyday_corpus.rs` |
| Public corpus, 6 projects (compiler diagnostics vs kotlinc) | detekt, moshi, spring-petclinic-kotlin, komga, ktor-openapi-tools identical; Exposed: 0 errors, 516/516 warnings at kotlinc's positions, 8 with 2.4.21 texts (project on Kotlin 2.3) | c0229c27, `ktrs diff` against the kotlinc logs of 2026-11-17 | `scripts/public_corpus/` |
| Private reference project (~195 compilations, 15.4k files, one KSP processor) | 0 errors; 1,297/1,297 warnings identical to kotlinc, none extra | before 2026-11-16 | not re-run since (see warnings) |
| Mutants (7,814 of 221 valid cases) | verdict recall 5,975/5,978 = 99.9%; diagnostic recall 96.8%; 0 false alarms on 1,836 accepted mutants; 0 crashes | a93015be, 2026-11-17 | `scripts/mutants.sh` |
| C3 lint (private project, typed, vs Gradle `detektMain`) | 3,069/3,069 findings, 2 extra; detekt 1.x configs read as 1.23.8; public projects differ in rule behaviour (e.g. Exposed: detekt 594, ktrs 2,048, 410 matched; most differences are detekt 1.23's K1 failing on Kotlin 2.2+ code) | 2026-11-10 / 2026-11-17 | `scripts/public_corpus/` lint step |
| C4 speed, core (8-clone detekt workload, 552 sessions, 8,008 files, release) | cold 2.14 s, CPU 23.2 s, 3.25 GB; unchanged 0.06 s; body edit 0.11 s (2026-11-17) | eef1dd79, 2026-11-24 | `scripts/perf/bench.sh` |
| C4 speed, end to end (private project through Gradle) | `ktrs check` cold 8-9 s; unchanged 0.3 s; body edit 0.7 s. `ktrsCheck`: warm no-op 5.5 s, **clean checkout without build cache 4 min 34 s** (386 tasks, KSP needs compiled upstream classes), of which ktrs is 9 s. Plain-detekt PR lint job: 0.7 s | 2026-11-10 | by hand |
| CI (`.github/workflows/`) | No automatic trigger: `ci.yml` runs by hand (workflow_dispatch) or as the release gate; `release.yml` runs by hand on a tag (its tag-push trigger was removed for the Go rewrite). Takes effect on GitHub once pushed to main | 2026-11-30 | the workflows' `on:` |
| Go rewrite (`go/`, [GO_REWRITE.md](GO_REWRITE.md)) | Phases 1-4 done (CLI skeleton, lexer, parser, AST and navigation, binary dependencies `ktrs_jvm`), phase 5 part 1 done (`ktrs_sema` model and type system: identical to Rust on 338,091 random type system queries, 1.21-1.31x Rust), part 2 done (`ktrs_java`: binary models of 38,357 JDK/stdlib classes and source models of the whole JDK `src.zip`, 25,036 classes, identical to Rust; javac parity tests pass; 1.11x Rust with half the allocations. HIR and raw builder: dumps identical on 14,832/14,832 corpus files and 3,000 mutants; 1.47x Rust); `ktrs_resolve` part 1 done (library symbols: kotlin-stdlib and 12 Kotlin library jars, 10,436/10,436 dump blocks identical to Rust; cold pass 0.91-1.09x Rust, later passes 1.20x with 1/2.9 of the bytes; part 2a/2b done: the Java facade, 29,117/29,117 JDK and jar classes identical, and the member scopes, 29,135/29,135 class scopes identical, 1.47x/1.65x Rust with 0.57/0.72 of the bytes; part 2c done: sessions, type resolver and header phases, header diagnostics identical on 11,737/11,737 test data files and 14,832/14,832 corpus files, 1.63x Rust; part 3 done: STATUS phase, SAM resolver, synthetic properties scope and the checker framework with the first header checkers, all identical to Rust on the test data and the corpus, header + STATUS 1.30x Rust after the goroutine-key change; Phase 7 part 1 done: the inference constraint system and its completion, 360,000 random call-like systems identical to Rust including lambdas, 1.17-1.22x Rust with the same bytes; part 2 done: calls and overload resolution (tower resolver, stages, conflict resolvers, completion with PCLA and delegate sessions), 36,000 generated call expressions over kotlin-stdlib identical to Rust, 1.15x Rust; part 3a done: data flow analysis (flows, logic system, CFG builder, `FirDataFlowAnalyzer`), kotlinc's `.dot` dumps of 4 CFG tests identical and node flows identical to Rust on 23 scenarios, 0.84x Rust on a 2,000-variable function; part 3b done: body resolution and IMPLICIT_TYPES (expressions, declarations, control flow, synthetic calls, contracts, FirErrors of call diagnostics; control-flow analyses only as hooks), body dumps identical to Rust on 470/470 test data files and 14,830/14,832 corpus files; part 3c done: the control-flow analyses of `body/cfa` and all positioning strategies, body dumps with ranges and control-flow diagnostics identical on 470/470 test data files and 14,832/14,832 corpus files (3 kotlinc-following deviations R18/R21 logged), the two open differences fixed (a Go tower bug; R21), the class lookup memo made lock-free: 1.68x Rust sequential, 1.08x parallel); Phase 8 part 1 done: the checker stage over resolved bodies with `@Suppress`, `-Xwarning-level` and 60 checker factories (missing dependencies, type mismatches, property initialization, exhaustive when, reassignment), the whole `ktrs check` pipeline of a file identical to Rust on 470/470 test data files and 14,832/14,832 corpus files for those factories and every other phase's diagnostics; part 2a done: 36 more checker files (46 of 119, 134 compared factories) with a registry generated from the Rust one; part 2b-1 done: 58 of 119 files, 175 factories, still 470/470 and 14,832/14,832; part 2b-2 done: 86 of 119 files, 293 factories (deprecation, the constant evaluator, effective visibility, type compatibility, equality, casts, operator modifiers, Java interop checkers, ...), still 470/470 and 14,832/14,832, checker stage 5.4 ms with 137 Go checkers (Rust, all: 12.9 ms); part 2b-3 done: **all 119/119 checker files, the 254 checkers of the Rust registry, 679 compared factories**, still 470/470 and 14,832/14,832 apart from the logged deviations, kotlinc deviations of the Rust port fixed (R22-R26: bare types in function types of casts, elements inside error expressions, candidate renderings after resolution, error severities, nested `Suppress`), deviations pinned line by line in the oracle, parallel = sequential checked with `-race`; with every checker: checker stage Go 10.5 ms vs Rust 13.0 ms (0.81x), the pipeline after parsing (header phases, bodies, checkers) 1.5x Rust on one thread and 0.75x on 12 threads. Phase 9 part 1 done: `ktrs check --types-only` end to end in Go (model, sessions, settings, text/JSON output, exit codes, cache): stdout identical to the Rust ktrs on detekt (69 compilations), moshi and ktor-openapi-tools; part 2 done: the compiler plugin emulations (all-open with presets, no-arg, kotlinx.serialization): Exposed, komga and spring-petclinic-kotlin identical too (6/6 public projects, text and JSON); detekt pilot cold 0.68-0.84 s vs Rust 0.31 s (tower step stacks pooled: -30% allocation; the rest is body-resolution allocation and macOS heap growth), body edit 0.06 vs 0.05 s, unchanged 0.00 s. Phase 10 part 1 done: the lint infrastructure in Go (detekt config with buildUpon layering, engine, `@Suppress`, globs, text/checkstyle reports) and `ktrs lint` with the 15 empty-blocks rules, identical to the Rust ktrs on the corpus (unported active rules: listed, exit 2); CFG node arrays recycled (cold allocation -16%, cold 0.67-0.69 s vs Rust 0.31 s). Phase 10 part 2a done: all 134 detekt rules without type resolution (comments, complexity, coroutines, exceptions, naming, performance, potential-bugs, style), identical to the Rust ktrs on the corpus and on the 6,818 snippets of the Rust rule tests; lint phase 11.4-12.5 ms vs Rust 8.6-9.1 ms on the pilot (the gap is the parser). Phase 10 part 2b done: the 100 ktlint rules (with Indentation, Wrapping, the signature and naming rules), so plain `ktrs lint` runs every untyped rule (161 with the default config): reports and `--auto-correct` results identical to the Rust ktrs on the corpus, the 6,818 snippets and 6/6 public projects (95,283 findings; 1,230 files rewritten on moshi, komga and the pilot); pilot lint phase 22.4-22.9 ms vs Rust 19.4-20.7 ms, one thread 142 vs 137 ms (the rules alone 108 vs 111 ms; the gap is the parser and GC), process wall 0.04 s for both. Phase 10 part 2c done: the semantic model (1,484/1,484 corpus files identical), all 93 typed detekt rules (4,522/4,522 Rust test snippets and 1,484/1,484 corpus files identical), `ignoreAnnotated`/`ignoreFunction`, detekt 1.x (4 corpus configs identical), baselines, custom rules (YAML patterns; JS/TS scripts on goja, created only when configured: typed oracle 799/799, `ktrs lint --rules` on the corpus identical) and the lint stage of `ktrs check` (groups, `ktrs.yml`, plugins, cache, `--fix`, three formats). **Full `ktrs check` (type check + lint) identical to the Rust ktrs on 6/6 public projects**, also JSON/checkstyle/cached/`--fix` on three of them; `ktrs lint` identical on 6/6 (74,847 findings). Speed: unchanged and body edit at Rust's (pilot 0.01 s, 0.07 vs 0.06 s); cold 1.5-2.2x Rust (pilot 0.78 vs 0.35 s, Exposed 1.04 vs 0.49 s: the type check's gap); `ktrs lint` lint phase 1.0-1.5x Rust, same process wall. Phase 10 review fixes: script timeouts and errors instead of panics, deterministic per-file script engines, atomic and symlink-safe `--fix` writes, `--fix` across task groups, XML-parsed baselines, bounded YAML, corrections discarded by overlap no longer counted as auto-corrected (R27); still 6/6 identical. Phase 11 part 1: the Go port runs kotlinc 2.4.21's checker test data itself (`go/internal/conformance`, 9,150 tests in 4.5 s, JDK 17/21 for the `testsWithJava17/21` tests): FP 28 -> 7, FN 201 -> 170, missed-error tests 4, false errors 0, by nine kotlinc-following fixes (R28-R36: JDK HIDDEN_FAKE members, hidden companions, flexible Unit lambdas, Kotlin/Java supertype cycles, Kotlin file facades in Java, static references in inline functions, local class annotations, `@all:` repeated annotations, underscore type arguments); cold speed unchanged, still 6/6 identical. Part 2: FN 170 -> 126 by eight more (R37-R44: anonymous functions returned from lambdas, flexible Unit lambda return types, anonymous functions with modifiers, context function types in called signatures, nested intersections, invisible setters through unsafe calls, backing field type equality, non-abstract sealed Java classes); remaining FP 7 (JDK 8, `dynamic` x3, two SYNTAX placements, one when-lambda case), cold speed unchanged, 6/6 identical. Part 3: FN 126 -> 92 by R45-R55 (`@JvmStatic` on accessors, ERROR_SUPPRESSION on val parameters, FUNCTION_CALL_EXPECTED around inapplicable candidates, no constructors for interfaces, destructuring when subjects, type arguments on package parts, unnamed local variables, property context clashes, user-defined `contract` calls, overrides of hidden JDK members, suspend mismatches of intersection overrides); `-Xreturn-value-checker` enables UnnamedLocalVariables as in kotlinc; 6/6 identical, speed unchanged. Part 4: FN 92 -> 67 by R56-R64 (outer classes in visibility, opt-in on `this` receivers, substituted signatures, error references and explicit backing fields, captured types in overload conflicts, Java constructors of the module, SYNTAX on callee-less calls and on lambdas typed by broken function types); the OPT_IN, INVISIBLE_REFERENCE and SYNTAX clusters are gone (the `invalidCode.kt` SYNTAX pair is kotlinc's CLI behavior, not a parser gap); 6/6 identical, speed unchanged. Part 5: FP 7 -> 6 (the last real JVM FP: `when`-branch lambdas, R65) and FN 67 -> 46 by R65-R75 (delegates in the class graph, contract-phase implicit types, local declarations, annotation calls with type arguments, ...); the 4 missed-error tests are binary-module tests (3) and one delegate inference case; 6/6 identical, speed unchanged. Part 5 review fixes (delegate replay with provideDelegate, contract fake overrides, arena-scoped cone ids) and Part 6: FN 46 -> 31 by R76-R84 (`.fail` tests skipped, enhanced Java type parameter bounds, upstream foreign annotations, annotation aliases, local data classes, ...); 6/6 identical, speed unchanged. Part 7: FN 31 -> 16 by R85-R93 (error-typed `this`, lazy candidate systems, shared super type refs and lambda type refs, named functions in expression position, deprecation on error references, `@field:`/`@delegate:` JvmField, ...); kotlinc's runner of these tests uses binary module dependencies (3 missed-error tests need compiled library modules); 6/6 identical, speed unchanged. Part 8: FP 6 -> 4, FN 16 -> 10, missed-error tests 4 -> 3 by R94-R99 (provideDelegate result types, FirDynamicScope, delegate operators found as properties, implicit `dynamic` type arguments, comma ranges, lambda return type refs); the rest is classified in GO_REWRITE.md (binary modules, JDK 8, CLI SYNTAX placement are environment limits); 6/6 identical, speed unchanged. Part 6-8 review fixes: completed calls written to the expression they were completed as (R100), candidate systems read the current inference session, built test-env jars verified, oracle pins order-strict; FP 4, FN 10 unchanged, 6/6 identical. Part 9: FP 4 -> 3, FN 10 -> 4 by R101-R106 (provideDelegate implicit invoke copies, postponed nested lambda returns, the explicit type argument attribute, Java annotation argument mapping, parameter-property annotation copies, deferred Java enhancement); left: the binary-module tests (3 + 1 FN), ClassId identity of redeclared classes (1 FN), and the JDK 8 / CLI SYNTAX environment items; 6/6 identical, speed unchanged. Part 10: FN 4 -> 2, missed-error tests 3 -> 0 by R107-R109 (bound contradictions of explicit type arguments, redeclared nested classes keep their symbol, binary module dependencies as in kotlinc's runner: `scripts/ci/build_kotlin_test_modules.sh`); only the environment items (JDK 8 DEPRECATION FP, CLI SYNTAX pair) remain; 6/6 identical, speed unchanged. Phase 12 part 1 (performance): lock-free side tables, the type check's settings-independent checker output reused by the typed lint, persistent tower data appended in place, fewer per-call allocations, `default.pgo` from full cold checks: cold `ktrs check` pilot 0.79 -> 0.63 s (Rust 0.35), Exposed 1.08 -> 0.93 s (Rust 0.48), komga 0.89 -> 0.72 s (Rust 0.43); typed lint phase pilot 91 -> 29 ms (Rust 27), Exposed 165 -> 76 ms (Rust 52); unchanged, body edit and `ktrs lint` at their previous Rust-level numbers; RSS about the same (GC headroom over a ~580 MB live heap); checker suite unchanged, 6/6 identical. Phase 12 part 2: the goroutine-key stubs kept (owner's decision: an explicit guard context would touch 1,500-2,500 functions for no speed), profiling with Instruments (`KTRS_BENCH_WRAP`) shows the remaining gap is allocation, GC and map cost spread uniformly (Go/Rust 1.7-1.85 per stage); global injector pool, allocation-free tower steps and transactions, memoized type and scope queries, JDK module descriptors parsed once: cold pilot 0.64 -> 0.62 s, Exposed 0.94 -> 0.91 s, komga 0.72 -> 0.68 s (CPU -4-5.5%), RSS, body edit and typed lint unchanged; 6/6 identical. Phase 12 part 3: candidate systems with their storage in one object (336-byte storage), 416-byte candidates with rare fields on demand, Java type contexts kept, pooled collectors (`KTRS_MEMSTATS=1` for exact allocation totals): pilot 0.60 s / 32.0M objects (Part 1: 0.65 s / 36.8M), Exposed 0.89 s (0.94), komga 0.68 s (0.73) vs Rust 0.35 / 0.49 / 0.42 s; the rest of the gap is the memory model (GO_REWRITE.md Phase 12 part 3); 6/6 identical. Phase 13 (toward a Go ktrs faster than Rust): part 1 measured the timeline (every stage about 2x Rust, per-thread work); part 2 rejects certainly inapplicable overloads before their constraint systems (191k of 212k losing candidates on the pilot); part 3 measured the GC ceiling (no GC at all: -5% wall on 12 threads, so no arena rewrite), then memoized JVM class ids (komga -11%), pipelined the checkers into the body workers, schedules largest files first, changes tower steps in place and cuts 12% of the objects: cold pilot 0.57 -> 0.50 s, Exposed 0.88 -> 0.81 s, komga 0.65 -> 0.54 s vs Rust 0.35 / 0.49 / 0.42 s, RSS +1-9%; a latent TYPES-phase rendering race found (GO_REWRITE.md part 3); 6/6 identical. Part 4: that race fixed (type resolver diagnostics render when taken), and the idle header phases traced to workers waiting on single-flight library loads, now loaded in the background while sources are parsed: cold pilot 0.49 s, Exposed 0.77 s, komga 0.51 s (Rust 0.36 / 0.49 / 0.42); 6/6 identical. Part 5: no IMPLICIT_TYPES barrier before the bodies, the typed lint reruns only settings-dependent checker calls, jar entries inflated once: cold pilot 0.49 s, Exposed 0.76 s, komga 0.49 s (Rust 0.35 / 0.48 / 0.42); the header phases and the Exposed lint are now faster than Rust's, the gap is body resolution and checkers; 6/6 identical. Part 6: call resolution allocations (implicit receiver values, DFA variables and flows, pooled tower tasks, constraint grouping): objects -6-8%, cold pilot 0.47 s, Exposed 0.72 s, komga 0.49 s (Rust 0.35 / 0.49 / 0.42); 6/6 identical. Part 7: lock-free interner lookups and candidate tables, a batch GC policy (GOGC=400 with a half-RAM soft limit unless GOGC/GOMEMLIMIT is set): cold pilot 0.41 s, Exposed 0.65 s, komga 0.43-0.45 s (Rust 0.35 / 0.49 / 0.42), peak RSS +40-80%; 6/6 identical. Part 8: the GC policy honors cgroup limits; a DFA flow slab and an allocation-free cache hasher (objects -2-3%): cold pilot 0.41 s, Exposed 0.64 s, komga 0.42 s (Rust 0.36 / 0.49 / 0.42; komga at parity); hot-map slices, a subtype cache and a constraint-system bypass measured or shown inexact, not adopted; 6/6 identical. Part 9: the GC policy walks the cgroup hierarchy; complete allocation profiles (KTRS_MEMPROFILE ran before the last GC), member scope collectors without per-name closures, per-file slabs for checker nodes, candidates and constraint systems: objects -9-17%, cold pilot 0.40 s, Exposed 0.62 s, komga 0.42 s (Rust 0.35 / 0.49 / 0.42); bytes, not objects, are the rest of the gap; 6/6 identical. Part 10: cgroup lookup hardened (paths inside the mount, escapes, mount choice, fail-safe); shared empty base storage, pooled traversals, presized jar indexes, geometric slab chunks: allocated bytes -5-8%, cold pilot 0.40 s, Exposed 0.61 s, komga 0.42 s (Rust 0.35 / 0.49 / 0.43); the rest needs tower data, CFG node and live heap redesigns; 6/6 identical. Part 11: tower data elements and local scopes as immutable lists (no array copies), CFG node rare fields in side tables (240-byte nodes trimmed): Exposed -276 MB allocated, cold pilot 0.40 s, Exposed 0.60 s, komga 0.41 s (Rust 0.36 / 0.49 / 0.42); the id-based live heap is part 12; 6/6 identical. Part 12: GC marking measured with gctrace at about 2.5% of the CPU (the earlier 15% was an artifact of traced runs), so the live heap is not the gap; 32-byte intersection results (Exposed live heap 722 -> 693 MB, RSS -100 MB), HIR payload slabs measured neutral and reverted; cold pilot 0.40 s, Exposed 0.60 s, komga 0.41 s (Rust 0.35 / 0.49 / 0.43); 6/6 identical. Part 13: Go vs Rust timeline per phase (headers faster in Go, serial stages equal; the gap is body + checker CPU at 1.26x Rust); checker skipping, exact call memoization (bounded at 2% once the tower context is in the key), serial-section and inlining work measured, none reaches the target exactly; no code change. Part 14: the tower walk taken apart (10 levels per call, 1 with candidates, empty levels already cheap); an import-lookup cache and exact empty-level skipping measured within noise and not adopted; no code change. Part 15: calls by category (local accesses 0.6 us each, member hits 6.3 levels from kotlinc invoke tasks, the rest 17.6 levels); local fast path bounded at 0.9% CPU, pooled object lookups neutral; no code change. Part 16: pooled tower resolvers and scratch buffers, plain type checker hooks without dynamic calls: objects -4%, wall unchanged (pilot 1.14x, Exposed 1.20x, komga 0.95x Rust). **Baseline is upstream** (kotlinc 2.4.21, the metadata schema, zlib, javac): PSI test data 680/680 (the Rust ktrs: 229/680), inflater identical to libz on 200,050 streams, deviations R1-R109 listed. Against the Rust oracle, apart from them: tokens, trees, all 544 AST accessors and the navigation helpers on 14,832 corpus files and the mutants; every file of 10 jars, the JDK 21 image and the fixtures. Parser 1.22x Rust single thread, 1.02-1.10x on 12 threads; AST walk 1.07-1.11x with 0 allocations; full JVM decode 1.00x (JDK) to 1.06-1.10x (jars) with 1/3-1/5 of the bytes | 2026-12-01 | `go test ./...` with `ktrs-oracle` built; `ktrsdiff bench`, `ktrsdiff jvm-bench`, `ktrsdiff library-bench`, `ktrsdiff scope-bench`, `ktrsdiff header-bench` |
| Latest release | **v0.1.17 (2026-11-10)**. Tag v0.2.0 is pushed but has no release: its run did not start ("an Actions budget is preventing further use") | d7258c19, 2026-11-25 | `gh release list`, `gh run view` |

**Unverified / Drift Warnings (say so before relying on any row above):**
- **The released binary is two weeks behind main.** v0.1.17 lacks real false-error fixes made
  since (e.g. every override of a package-private Java method was CANNOT_CHANGE_ACCESS_PRIVILEGE,
  f2a3c095). Anyone trying ktrs from a release gets worse C1 than this table. M1 fixes it.
- The private reference project was last checked before 2026-11-16 and is not on the machine.
  Since then: the round-4 and later checker ports, detekt port fixes that change 2.x lint results
  (ClassNaming, ForbiddenClassName, SuspendFunWithFlowReturnType no longer visit nested
  declarations), 1.x emulation. C1 on that project is unverified for all of it; re-check before
  v0.2.0.
- Public corpus: only `ktrs diff` was re-run (on c0229c27); the fresh Gradle model / kotlinc /
  detekt steps were last run on 2026-11-17. Mutants not run since a93015be.
- Performance after the evening merges of 2026-11-24 is not measured (c1e85561 adds a cache
  entry per captured substitution scope); the week of ports before cost about 5% (2.04 s ->
  2.14 s). The instruction budget (`scripts/ci/instruction_count.sh`) was not run.
- Flaky test `java_meta_annotations::parallel_meta_annotation_headers` failed once; c5831e57
  claims to fix the race but its agent was cut off before showing how it knows. Loop the test.
- About 190 upstream tests are skipped by runner modes ktrs does not model (ContextSensitive-
  ResolutionUsingExpectedType, EagerLambdaAnalysis, ExplicitContextArguments, `tests/headerMode`,
  IDE_MODE, one binary-module test). The suite prints the reasons.
- Rows carry different dates and trees on purpose; none is a single-commit measurement except the
  three baseline recounts. Re-measure the whole table before a release and replace it.

**Go rewrite (owner, 2026-11-30: compatibility and performance first).** The Go port in `go/`
replaces the Rust crates phase by phase. The Rust ktrs is the oracle and the speed baseline.
The compatibility baseline is upstream (kotlinc, detekt, ktlint), not the Rust ktrs. Plan,
design rules and numbers: [GO_REWRITE.md](GO_REWRITE.md). Next: the cold speed of `ktrs check` (1.3-1.65x Rust); a pointer-free memory model is capped at about 5% (no GC at all, measured), and the idle header windows are filled (part 4); what is left is spread CPU work: body resolution 1.5x Rust single-threaded, first-time member scope and library class construction 1.2-2x, the implicit-types barrier and the typed lint re-check of settings-dependent files (GO_REWRITE.md "Faster than Rust" parts 3-4), the rest of the kotlinc backlog of the Go checker suite (`go/internal/conformance/testdata/checkers.txt`: FP 3, FN 2, all environment items; GO_REWRITE.md, Phase 11 part 10), and the sequential body resolution speed (bodies 1.64x Rust on one thread, mostly the part 2 tower resolver and GC; parallel 0.89x, the whole pipeline 0.75x); the raw builder's allocation profile (1.47x). The M1-M3 items below are on
hold unless the owner says otherwise.


## Archive: STATUS.md as it stood on 2026-11-25 (before the slimming)

docs/STATUS.md was cut from 1,240 lines to a single snapshot on 2026-11-25 (main 0dc9e733). This
section keeps everything the old file said about evidence, plans, merge logs, number tables and
the 2026-11-24 handover, verbatim, with each `##` heading demoted to `###` and the three sections
that moved elsewhere left out: the mission and contract (now in STATUS.md), "Operating rules" and
"Delegation" (now docs/DEVELOPMENT.md), "How to run" (now README.md and docs/DEVELOPMENT.md).
The complete previous file is also `git show 0dc9e733:docs/STATUS.md`.

Reading notes: where two tables disagree, the later date wins; the "Handover" block is the last
state written before the pivot to the pull-based strategy of STATUS.md. Branch names, worktree
paths and `docs/wip/` patches mentioned below no longer exist (the two patches of `docs/wip/`
were deleted on 2026-11-25: captured-receiver-scopes is in main as `LocalVariableScopeStorage`
and `IntermediateApproximationToSupertypeAfterCompletionInK2` in `calls/completion/results.rs`;
the partial Codex runner list is covered by `FACTORIES` in `conformance_checkers.rs` and
enforced by `tests/factory_inventory.rs`).

### Where it stands (evidence, 2026-11-10 to 2026-11-17, v0.1.17 + main)

| Property | State | Evidence |
|---|---|---|
| C1 | **Six public projects with kotlinc's diagnostics on main a0650866 (2026-11-17): detekt, square/moshi, spring-petclinic-kotlin (Spring Boot, JPA), gotson/komga (Spring Boot, kapt, jOOQ) and ktor-openapi-tools (Ktor server) identical in errors and warnings; JetBrains/Exposed 0 errors and 516/516 warnings at kotlinc's positions, 8 with 2.4.21 texts (project on Kotlin 2.3). Reference project last checked before 2026-11-16.** | Private reference project (~195 compilations, 15.4k Kotlin files, one KSP processor): 0 errors and warnings identical to kotlinc's in position and text, re-measured on its newest default-branch revision, which ktrs had never seen (1,513 source files changed since the previously validated revision): 1,297/1,297 warnings, none extra. Public corpus: `scripts/public_corpus/` (README lists projects and results). |
| C2 | **Close on the corpus. Everyday corpus (818 self-written cases, kotlinc 2.4.21 expectations, `crates/ktrs_resolve/tests/everyday/`) on main, 2026-11-17 after the merges of the day (20bf97c): verdict recall 615/616 = 99.8%, diagnostic recall 838/853 = 98.2%, 0 false alarms on 213 valid cases; mutants (7,382) verdict recall 99.8%, diagnostic recall 96.2%, 0 false alarms, 0 crashes. Earlier that day: 603/609 = 99.0%, 791/838 = 94.4% (2026-11-11 4b624d2: 88.0% / 85.3%; 2026-11-10: 77.3% / 72.2%). Round-4 declaration checkers (2026-11-16): class kinds, functions and parameters, annotation classes and annotation calls, inline/reified. Mutation measure (6,141 mutants, see P1): verdict recall 95.4% (87.6% before the day's merges), 0 false alarms on the 1,449 mutants kotlinc accepts, 0 crashes. Mutation measure 2026-11-17 (7,382 mutants of the now 209 valid cases; kotlinc rejects 5,654, accepts 1,728): verdict recall 5,631/5,654 = 99.6%, diagnostic recall 91.4%, 0 false alarms, 0 crashes, 0 extra warnings (2026-11-16: 7,291 mutants, 99.6%, 0 false alarms); most missed diagnostics in rejected mutants: VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE (149 mutants), CANNOT_INFER_PARAMETER_TYPE (68), FUNCTION_DECLARATION_WITH_NO_NAME (59). Open on the corpus, 6 rejected cases ktrs accepts: SUSPENSION_POINT_INSIDE_CRITICAL_SECTION, a Java multi-catch (SYNTAX at another offset), TYPE_PARAMETER_IS_NOT_AN_EXPRESSION, CONFLICTING_JVM_DECLARATIONS (getter vs. function), COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT, TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR; plus 47 missed diagnostics in rejected cases (VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE of lambdas without an expected type needs inference, not a checker).** History of the finding: | The reference project always compiles, so it only measures C1. Probes of everyday mistakes against kotlinc 2.4.21 (`scripts/probe.sh`): syntax errors were not reported at all until P0 (a file with 5 syntax errors passed `ktrs check`); of 31 errors kotlinc reports in a probe of control-flow and declaration mistakes (`val` reassignment, uninitialized variable, missing `return`, uninitialized property, `break` outside a loop, multiple varargs, ...) ktrs reports 2. Also missing: suspend calls from non-suspend code, default values of the wrong type, extending a final class, instantiating an abstract class, abstract/body mismatches of members, data class constructor rules. Type mismatches, unresolved references, argument errors, overrides, exhaustiveness and nullability are reported like kotlinc. Cause: of 355 checkers registered upstream, 18 have all their factories scored by a conformance runner (`scripts/checker_coverage.py`). |
| C3 | Good at rest on the reference project; detekt 1.x configs read as detekt 1.23.8 since 2026-11-17 (see "Third round"), per-rule behaviour differences 1.23.8 vs the 2.0 port open. | Untyped lint of the `detekt` task inputs: same pass/fail as `./gradlew detekt --auto-correct`. Typed lint against Gradle `detektMain` SARIF: 3,069/3,069 findings, 2 extra (in modules where detekt itself reports compiler errors). 134 syntax + 93/93 type-resolution detekt rules and 100/100 ktlint wrapper rules ported with upstream rule tests. The reference project's own detekt plugin rules are ported as script rules (482/490 baselined findings reproduced). |
| C4 | Core fast; end to end depends on Gradle. | 8-clone detekt workload (`scripts/perf/`, 552 sessions, 8,008 files), 2026-11-17: cold 2.16 -> 2.04 s, CPU 23.1 -> 21.9 s, 3.01 GB; unchanged 0.06 s; body edit 0.11 s. Reference project (older): `ktrs check` cold 8.2-9.0 s, ~6 GB; unchanged 0.3 s; body edit 0.7 s; widely used signature change ~8 s. Through Gradle: warm no-op 5.5 s (configuration); from a clean checkout without build cache **4 min 34 s** (386 tasks: KSP needs the compiled classes of upstream modules), of which ktrs is 9 s. The reference project's PR lint job runs the plain (untyped) detekt task with auto-correct, which needs neither KSP nor compilation: ktrs does that workload in 0.7 s. |
| C5 | Partly. | Internal errors are reported per file and exit 2; output is deterministic and byte-identical with and without the incremental cache. CI (`.github/workflows/ci.yml`, 2026-11-17): workspace tests incl. the everyday ratchet, the three conformance suites against per-line baselines (`scripts/ci/conformance_ratchet.py`), nightly public corpus. First runs on GitHub (ubuntu-24.04) green: 6,308 tests passed, conformance numbers identical to macOS line by line; public corpus 6/6 as expected (run 44056058681). |

**Handover (2026-11-24, main 3be0aa1a; numbers updated on c0229c27 the same evening, after three
parallel branches on checker FP, checker FN and stable-body FP were merged): read this first when taking over.** Nothing is running.
The week's log (what each merged branch did, in order) is in docs/HISTORY.md, last section.

Owner's direction: kotlinc compatibility first, edge cases included; kotlinc's warnings count;
detekt parity is low priority.

*Headline, measured on main 3be0aa1a (iter profile; release build for the corpus); suite rows,
workspace tests, everyday and public corpus re-measured on c0229c27 (the merged tree):*

| Measure | Result |
|---|---|
| Verdict per upstream test, checker suite (full pipeline, 9,161 tests run, 1,647 skipped with a reason) | kotlinc accepts 4,264: **ktrs false errors 0**; kotlinc rejects 4,657: **ktrs misses 4 (0.09%)**; 220 FRONTEND tests without error markup: ktrs errors 0 |
| Lines of the scored factories (746 of the 751 factories named in the sources) | checkers FP 29 / FN 211 (58 / 309 before the evening merges; 542 FN at the start of the day, 158 of them UNREACHABLE_CODE, now unscored), Java cases scored by every factory; body latest-LV 1,778 / 1,074 (1,799 / 1,127); body stable 2.4 47 / 358 (68 / 406); no CRASH line (one KOTLINC-CRASH: `lambdaInCallInAnnotation.kt`, kotlinc 2.4.21 throws the same internal error) |
| Workspace tests | 6,346 passed, 0 failed |
| Everyday corpus (kotlinc 2.4.21 expectations) | verdict recall 778/779, diagnostic recall 1,198/1,202, 0 false alarms on 384 valid cases, warnings in valid cases 86/86, 0 extra |
| Public corpus, six projects (`STEPS="ktrs diff"`, kotlinc logs of 2026-11-17 reused; re-run on every commit that adds diagnostics, last on c0229c27, release build, same results) | detekt, moshi, spring-petclinic-kotlin, komga, ktor-openapi-tools identical; Exposed same diagnostics, other messages (2.3 texts): as `projects.tsv` |

Start of the week for comparison (main 324a7114, before Java and LANGUAGE-directive tests were
measured and before the metric fix): false errors 66 of 4,042, misses 512 of 4,335.

*Not verified, say so before relying on it:*
- c0229c27 (the evening merges) is pushed; performance not re-measured after them (c1e85561
  adds one cache entry per captured substitution scope).
- **CI on main is red since 2026-11-24 05:15 (runs 45332019039 onwards) for a non-test reason**:
  "Upload conformance reports" fails with "Artifact storage quota has been hit". Build, tests and
  the three suites pass in those runs. The stored artifacts are about 1.3 GB: release binaries
  (`release.yml`, ~1.05 GB) and `ktrs-iter-linux` per push (~250 MB), both kept 90 days. Open:
  a shorter `retention-days` and deleting old artifacts (owner's call).
- Pushed 2026-11-24 (eef1dd79): CI run 45288052726 green on a hosted runner, including the new
  step `scripts/ci/fetch_kotlin_test_env.sh`.
- Mutants (`scripts/mutants.sh`) not run since a93015be. The private reference project not
  checked since before 2026-11-16 (not on the machine). Fresh Gradle model / kotlinc / detekt steps
  of the public corpus not run this week (only `ktrs diff` against the logs of 2026-11-17).
- Performance, 2026-11-24 (`scripts/perf/bench.sh` w8 cold, 5 interleaved runs, load 2-4):
  eef1dd79 2.14 s / CPU 23.21 s / 3.25 GB, 500cb385 (MISSING_DEPENDENCY_SUPERCLASS on every
  qualified access) 2.15 s / 23.39 s / 3.16 GB; against 2026-11-17 (2.04 s / 21.9 s) the week of
  ports costs about 5%. Instruction budget (`scripts/ci/instruction_count.sh`) not run.
- Before that, performance was not measured this week (perf workload, instruction budget, RSS): a week of checker
  and resolution ports, `ReturnTypeSlot` (+8 bytes per callable symbol), the approximation fast
  path removed from inference. Run `scripts/perf/bench.sh` and `scripts/ci/instruction_count.sh`
  before a release.
- The race behind `java_meta_annotations::parallel_meta_annotation_headers` (failed once in a
  workspace run): c5831e57 "a cached Java class is never returned with its header in progress on
  another thread" is merged, but its agent was cut off before reporting how it knows the race is
  gone. Loop the test before believing it.
- About 190 upstream tests are skipped by runner changes of this week instead of being scored
  (tests enabling ContextSensitiveResolutionUsingExpectedType, EagerLambdaAnalysis or
  ExplicitContextArguments; `tests/headerMode`; IDE_MODE; one binary-module test). The suite prints
  its skip reasons; they are modes ktrs does not model, not fixes.

*How the suites measure now (changed this week):* `tests/common/environment.rs` gives each test
upstream's classpath (minimal stdlib jar vendored in `third_party/kotlin_test_env/`, built by
`scripts/build_minimal_stdlib.sh`; mock JDK fetched by `scripts/ci/fetch_kotlin_test_env.sh`, run
it once per checkout); Java files and LANGUAGE directives are honoured; positions are scored with
the strategies of the test data's release (2.4.21); kotlinc "rejects" a test only when its markup
has an error-severity factory; `tests/factory_inventory.rs` (normal test) fails when a factory
named in the sources is scored nowhere and not allow-listed. Levers: `scripts/verdict_misses.py`
(missed-error tests with the errors kotlinc expects), `scripts/conformance_triage.py REPORT`,
`scripts/ci/conformance_ratchet.py`, `KTRS_CONFORMANCE_EXTRA_FACTORIES=A,B`.

*Interrupted work (three agents cut off by the API rate limit on 2026-11-23 about 14:05).
Taken over on 2026-11-24: 1 and 2 verified (workspace tests, three suites, probe against kotlinc)
and committed on main as 647d3c0b and 8a5ee275; 3 was done as dc798a34. All `t3/*` and agent worktrees
were removed on 2026-11-24 (the branch names below no longer exist):*
1. Thread "Last 32 missed errors, flaky test", branch `t3/fix-checker-missed-errors`
   (`~/.t3/worktrees/ktrs/t3-a1955208-15d26a90886b949c`): merged c5831e57 (the race) and 20497ce0
   (operator `equals` in enum entries / anonymous objects). Staged, uncommitted: a destructuring
   check (`checkers/declaration/operator_modifier.rs`, `expression/convention_calls.rs`, everyday
   cases `syntax/destructuring_entry_renamed_with_equals`, `syntax/valid/destructuring_positional_entries`).
2. Thread "Stable body suite: remaining lines", branch `t3/body-conformance-resolution-fixes`
   (`.../t3-65f9ade3-a9d5a3601306ee9b`): merged 4223f96e (Java override of one accessor of a Kotlin
   var), 012b1ef3 (annotation array literals resolved as `arrayOf` calls), 154e1802 (several
   candidates failing by nullability are NONE_APPLICABLE). Uncommitted: `body/expressions.rs`.
3. Thread "Java-case scoring, unreachable code, unported", branch `t3/java-cases-score-all-factories`
   (`.../t3-b3606808-63bb304f48b7b268`): no commit. Uncommitted: `tests/conformance_checkers.rs`,
   `tests/factory_inventory.rs` (the start of scoring every factory in Java cases).
The scheduled task "ktrs: resume rate-limited agents" in the coordinator thread is disabled.

*What is left, in the order to take it:*
1. **The 4 missed-error tests** (`python3 scripts/verdict_misses.py`). Three need binary
   dependencies (`LATEST_LV_DIFFERENCE`: ktrs reads dependencies from source like upstream's
   latest-LV run, whose expectations it matches): `j+k/missingTypeOfParameterInFakeOverride_2`,
   `j+k/kt79138.../differentModulesWithKind`, `delegatedProperty/inference/successfulProvideDelegateLeadsToRedGetValue`.
   Then `jvm/inline/wrongInlineTarget` (INLINE_FROM_HIGHER_PLATFORM: the JVM target of a
   dependency's class files per module).
   Done 2026-11-25: `j+k/samByProjectedType/javaSamTypeWithRecursionInBounds` (a star-projected
   SAM type parameter with a cycle in its upper bounds is `ErrorKind::CannotInferTypeParameterType`,
   upstream's `ConeCannotInferTypeParameterType` without `isUninferredParameter`, reported as
   CANNOT_INFER_PARAMETER_TYPE on lambda parameters; lambda parameter types are error type refs by
   their lower bound, as `toFirResolvedTypeRef`): body FN -10, stable FN -8, no new line.
   Done 2026-11-24: `receiverResolutionInDelegatedConstructor` (73da8271, FirReceiverAccessBeforeSuperCallChecker;
   its INSTANCE_ACCESS_BEFORE_SUPER_CALL is not scored yet: scoring adds one FN line,
   `instanceAccessBeforeSuperCallErrorOnRed.kt:95`, 125 of 126 matched, 0 false), ACCIDENTAL_OVERRIDE_CLASH_BY_JVM_SIGNATURE 4 (6fc22846, FirAccidentalOverrideClashChecker
   on the existing hidden-copy side tables of `java/special.rs`), `parensShortFormWithInitializerWithoutLf` (647d3c0b),
   FirJvmExposeBoxedChecker 2 (ae5b930a), `suppressExposedPropertyTypeInPrivateConstructor` (2f0a23bd:
   a `@Suppress` with use-site target applies to the element FIR attaches it to; ktrs had also dropped
   deprecation warnings under `@property:`/`@field:`/`@get:` targets that kotlinc prints),
   `dataClassInternalConstructorUsageWillBecomeInaccessible` (b7281da0: the suite applies
   `// PROGRESSIVE_MODE`), `JvmSerializableLambdaAnnotation` (ef3c41df), `OverloadingBySubType` (99bfa38d:
   context parameters compared in the state of the signature comparison; 25d59471 adds
   CONTEXTUAL_OVERLOAD_SHADOWED, a warning ktrs never reported), `missingDependencyInSupertype`
   (500cb385, MISSING_DEPENDENCY_SUPERCLASS; unit tests now get the JDK, c8de5737),
   `typealias/aliasToNotKnown*` (95f300d0, NOT_AN_ANNOTATION_CLASS; the MISSING_DEPENDENCY_CLASS
   of the Kotlin variant is still missed: the annotation's type has no type alias abbreviation),
   named Java modules 7 (471cdf6b: `module-info.java` parsed, a named module sees only the JDK
   modules of its module graph; 8809c735: non-exported JDK packages are checked from named
   modules too, a real miss; 5fc8e4ec: dependencies on the module path, their module graph and
   `exports`). The module path is filled by the test harness only: KGP passes no
   `-Xmodule-path`, so `ktrs check` keeps it empty (an explicit `-Xmodule-path` in the compiler
   arguments is not read yet). Automatic modules (jars without `module-info.class`) and
   `-Xjdk-release` (ct.sym) are not modeled. Also done: `explicitBackingFieldTypeVarianceProblem`
   (810e06d7, no smart cast to a private-to-this backing field on another receiver),
   `multimodule/inaccessibleAnnotationInInferredReturnType` (5e6e9168), `annotations/typeUse/kt46173`
   (cb67c66b: call errors of annotation calls inside bodies were dropped, body FN -14).
2. Done 2026-11-24 (05a38a95): **UNREACHABLE_CODE** is not printed by kotlinc 2.4.21 (its checker is in
   `ExtraDeclarationCheckers`; 0 of the 29 test files with the markup print it), so it is in
   `UNSCORED` of `factory_inventory.rs` with that reason. No other extra-checker factory is scored
   except REDUNDANT_OPEN_IN_INTERFACE, which the default member checkers report too.
3. Done 2026-11-24 (dc798a34): **Java cases are scored by every factory** (one scoring scope;
   their messages are still not compared). It exposed FP 41 -> 81, then fixed: a public setter of
   a Java property with a protected getter is assignable from a subclass (1931d1a2, 14 lines),
   `Visibilities.compare` with the Java visibilities' `compareTo` (f2a3c095: every override of a
   package-private Java method was CANNOT_CHANGE_ACCESS_PRIVILEGE, a false error on real code),
   Java protected members importable from any package (75fa53bb). Open from that set:
   `modifiers/const/kt57802` (a Java constant `MainKt.FOO + 1` referring to a Kotlin top-level const:
   the Java model does not find file facades), `inline/exposingPackagePrivateTypeInInternal`
   (another factory and position), cycles through Java supertypes (`cyclicHierarchy/*`: EXPOSED_*
   instead of the cycle error), `dynamicTypes/withInvisibleSynthesized`, `functionLiterals/return/kt66534`.
4. **False diagnostics still in the baselines**: checkers.txt FP 29 (58 before the evening of
   2026-11-24; fixed: inner type aliases capture outer type parameters, obsolete-way lambda
   coercion, captured-type substitution scopes cached by substitutor (also a false error on
   valid code), qualifier type-argument projections, EXPECT_AND_ACTUAL_IN_THE_SAME_MODULE,
   CONST_VAL_WITH_EBF, deprecation of several `@Deprecated`, Java visibility/package fixes; see
   HISTORY). Open: 7 the suite on JDK 21 where tests want 17/8 (`testsWithJava17/newListMethods`,
   `securityProvider`); 5 `deprecated/kt82555` (kotlinc prints no companion deprecation for a
   qualifier that receives an unresolved call; where upstream marks it unused is not found);
   4 `functionLiterals/return/kt66534` RETURN_TYPE_MISMATCH; 3 `cyclicHierarchy/*` (cycles through
   Java supertypes); 3 `dynamicTypes/withInvisibleSynthesized`; `when/whenAndLambdaWithExpectedType`
   (upstream re-postpones an analyzed lambda); `problems/invalidCode` SYNTAX; `cast/bare/AsNestedBare`;
   `cycleAnnotationOnPropertyFieldInsideLocalClass`, `modifiers/const/kt57802`,
   `inline/exposingPackagePrivateTypeInInternal`.
   stable.txt FP 47 (68 before; fixed: error candidates processed so their arguments resolve
   (`kt53910`, callable references to renamed overloads), qualified error access selectors,
   `super` type refs as `transformSuperReceiver`, implicit-invoke receiver smart casts, quoted
   packages with dots, supertype loops). Two deliberate deviations, commented in
   `build_reference_with_error_candidate`: error candidates inside PCLA lambdas are not processed,
   and ambiguities between successful candidates under EagerLambdaAnalysis are not (26 collateral
   CANNOT_INFER FP otherwise). Open: `arrayOf` in annotation contexts 12 (FirArrayOfCallTransformer),
   inner type alias constructors 5, PCLA and delegate inference (~11), `delegatedProperty/withInvokes`
   2, recovery of invalid code, `RawTypeInIs*`/`ea65206` 3 (kotlinc's CLI does report them; the
   test data omits it), `headerMode/anonymousObjects` (runner should skip it), `@ParameterName(CONST)`
   2, dynamic types 3, Java supertype cycles, `implicitInvokeLfDisabled`.
   Also the allow-list of `factory_inventory.rs` (OVERLOAD_RESOLUTION_AMBIGUITY 5 FP / 10 FN,
   UNRESOLVED_REFERENCE_WRONG_RECEIVER 7 / 75, UNSUPPORTED_FEATURE 5 / 47,
   INNER_CLASS_CONSTRUCTOR_NO_RECEIVER 1, JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY 1 / 1).
5. **Missed diagnostics**: checkers.txt FN 211 (309 before the evening merges), stable.txt FN 358.
   Fixed the evening of 2026-11-24 (see HISTORY): TYPEALIAS_AS_CALLABLE_QUALIFIER_IN_IMPORT through
   its deprecation factory, upper bounds of inferred call type arguments
   (UPPER_BOUND_VIOLATED_DEPRECATION_WARNING), annotations on qualifiers, augmented assignments,
   anonymous functions and supertype refs, interface properties without a body as abstract for
   targets, OVERRIDE_DEPRECATION of hidden JDK members, UNINITIALIZED_ENUM_COMPANION root cause
   (initializers using the companion re-resolved after IMPLICIT_TYPES), SYNCHRONIZED_ON_SUSPEND
   on suspend lambdas, OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN (new
   factory, scored), FirTrimMarginBlankPrefixChecker, member conflicts against the class scope,
   inline-visibility of companions and SAM constructors, deprecated Java setters in `x++`/`x += 1`,
   UNUSED_EXPRESSION of unbound callable references, FUNCTION_TYPE_OF_TOO_LARGE_ARITY,
   CANNOT_INFER_VISIBILITY. Open: RETURN_TYPE_MISMATCH 15 (anonymous function returned from a SAM
   lambda, `kt66534`: the lambda-return analysis gap of 2fd33158), REPEATED_ANNOTATION 9
   (`annotationAllRepeatable`: how `@all:` copies spread), UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL 7
   (`-ContextParameters`), UNINITIALIZED_ENUM_COMPANION 4 (delegated properties of an enum:
   delegates are never re-resolved), INCORRECT_LEFT_COMPONENT_OF_INTERSECTION 3 (nested intersection
   type refs carry no type), UPPER_BOUND_VIOLATED_DEPRECATION_WARNING 2 (binary dependencies;
   `pcla/kt51148` needs `updateSubstitutedMemberIfReceiverContainsTypeVariable` in the completion
   writer), then factories ktrs never reports (`scripts/checker_coverage.py`).
6. Known small gaps: local type aliases have no symbols; repeated type annotations of generic
   annotation classes; parameter types of anonymous function signatures not substituted after
   PCLA; GENERIC_QUALIFIER_ON_CONSTRUCTOR_CALL_ERROR; bound checks of implicit call type
   arguments; contract error messages print `<element>`; the header suite still uses the old
   classpath; kotlinc ignores `@NotNull`/`@Nullable` of Java sources when the annotations jar is
   absent, ktrs honours them by name.

*Operating notes learned this week:*
- On this machine cargo runs through the kache shim (`~/.cargo/config.toml`); the shim finds
  cargo only with `/opt/homebrew/opt/rustup/bin` on `PATH`. The probe and the suites need
  `JAVA_HOME` (e.g. `/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home`).
- `scripts/probe.sh` runs whatever `target/iter/examples/probe` is on disk: rebuild it
  (`cargo build --profile iter -p ktrs_resolve --example probe`) after a change, or the diff
  against kotlinc compares the old code.
- The API rate limit is account-wide (coordinator included): three concurrent agents ran about
  an hour, then everything stood still for hours to days. Agents must commit per cause; resuming
  is a message to the same thread (same worktree). A scheduled resume only helps once the limit
  has reset.
- Give agents disjoint areas by file, and make them read `git log main..<other branches>` before
  each cause: three fixes were made twice (suite positions, JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY,
  `@all:`).
- The checker registries (`checkers/common.rs`, `checkers/jvm.rs`) list one checker per line
  since 2026-11-24, so branches adding checkers no longer conflict there.
- After merging several branches, re-run the three suites on the merged tree before blessing:
  twice a merge produced false diagnostics neither branch had (`@all:` targets; a hand-merged
  `resolve_root_part_of_qualifier`).

### Plan (zero-based, 2026-11-10)

The earlier plan ranked work by test-data counts and by percent of the 9 s core. Measured
against the contract, the order is different: the tool is fast and quiet, but it cannot yet be
trusted to say "no", nobody uses it yet, and its end-to-end time is decided outside the core.

**P0. Make the gate honest. Done 2026-11-10.**
- Syntax errors are reported (`SYNTAX` on the parser's error elements, kotlinc 2.4.21 positions
  and texts; checker suite 628/634 expected, 2 FP: two errors at the end of a file one offset
  late; the 6 FN are error elements nested at one offset, where another `SYNTAX` is reported).
  Reference project output unchanged. Regression: `crates/ktrs_resolve/tests/syntax_errors.rs`.
- `ktrs check` type-checks a model without detekt tasks (lint skipped, said on stderr).
- This file states C2 as open.
- Found on the way, open: a diagnostic on a declaration that ends in a syntax error is dropped
  when its factory is positioned with `DEFAULT` although kotlinc positions it on the name
  (`val x = ` : VARIABLE_WITH_NO_TYPE_NO_INITIALIZER); `v in 1..9, v == 42 ->` in a `when`
  without subject is not reported (FirCommaInWhenConditionChecker).

**P1. Measure C2 before porting more (the steering instrument).**
- Everyday-error corpus: done 2026-11-10. `crates/ktrs_resolve/tests/everyday/` (README:
  how to add a case and regenerate expectations with `scripts/everyday_expectations.sh`), 532
  cases kotlinc 2.4.21 rejects and 176 it accepts, in 21 kinds; the ratchet test
  `tests/everyday_corpus.rs` runs in the normal test suite, fails on any false alarm or
  regression, and must be re-blessed (`KTRS_EVERYDAY_BLESS=1`) when a gap closes
  (`KTRS_EVERYDAY_REPORT=1` prints totals, the per-kind table and the missed factories ranked
  by cases). Numbers: at first measurement 72.9% verdict / 68.7% diagnostic recall and 2 false
  alarm families; after the suspend-call and jump checkers and the Java primitive overload
  fix 77.3% / 72.2% and 1 false alarm (the constructor of an inner class of a generic class
  called without an expected type: CANNOT_INFER_PARAMETER_TYPE; open). Top missed: VAL_REASSIGNMENT,
  NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY, INITIALIZER_TYPE_MISMATCH (position when the
  initializer is a call), MUST_BE_INITIALIZED*, UNINITIALIZED_VARIABLE, convention calls
  reported as UNRESOLVED_REFERENCE instead of NO_SET_METHOD / ITERATOR_MISSING /
  COMPONENT_FUNCTION_MISSING. The case distribution is an agent's estimate of everyday
  mistakes, not a measured frequency.
- Mutation harness: done 2026-11-11. `scripts/mutants.sh` (README of the corpus, "Mutants"):
  39 operators (rename a reference, drop an argument or a `return`, change a type, `var` to
  `val`, remove an import, modifier, initializer or `when` branch, unbalance a brace, ...) over
  the corpus's 165 valid single-file cases give 6,141 mutants; kotlinc 2.4.21 rejects 4,692 and
  accepts 1,449 (20 minutes of kotlinc; nothing of it is committed). ktrs on main (d54cfb5):
  verdict recall 4,111/4,692 = 87.6%, diagnostic recall 80.7%, 0 crashes, false alarms in 11
  accepted mutants, all of the one known family (inner class of a generic class), 62 of 283
  warnings on accepted mutants missed. The 581 mutants ktrs lets pass, by kotlinc's diagnostics:
  NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY 146, REDECLARATION 77 (local and member duplicates),
  ABSTRACT_FUNCTION_IN_NON_ABSTRACT_CLASS/_WITH_BODY 60, VAL_REASSIGNMENT 58,
  UNINITIALIZED_VARIABLE 29, MUST_BE_INITIALIZED* 40, ABSTRACT_PROPERTY_IN_NON_ABSTRACT_CLASS 23,
  ASSIGNMENT_IN_EXPRESSION_CONTEXT 30, FINAL_SUPERTYPE 17, CREATING_AN_INSTANCE_OF_ABSTRACT_CLASS 9,
  NULLABLE_SUPERTYPE 8, INITIALIZER_TYPE_MISMATCH 8, ARGUMENT_TYPE_MISMATCH 7 (annotation
  arguments), TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR 7, THROWABLE_TYPE_MISMATCH 6, then a long
  tail of 1-5. Operators with the lowest verdict recall: `var` to `val` 9%, dropped `return`
  10%, deleted statement 12%, removed initializer 21%, `==` to `=` 27%. The mutated code is
  the corpus's, so this ranks gaps; it is not a frequency of real mistakes either.
- Frequencies from reality: the kinds of compile errors in the reference project's failed CI
  runs (read locally; only aggregated factory counts are used). First sample, 2026-11-10: 56
  distinct compile failures. What reaches CI is almost entirely resolution errors after a
  signature changed elsewhere: NONE_APPLICABLE, NO_VALUE_FOR_PARAMETER, ARGUMENT_TYPE_MISMATCH,
  CANNOT_INFER_PARAMETER_TYPE, UNRESOLVED_REFERENCE, NAMED_PARAMETER_NOT_FOUND cover nearly all
  failed runs, and ktrs reports all of these factories. Seen and not reported by ktrs:
  MISSING_DEPENDENCY_SUPERCLASS, INVISIBLE_SETTER, NO_TYPE_ARGUMENTS_ON_RHS (a handful of runs).
  So the checker gaps found by the probes (control flow, declarations) matter for the inner
  loop, where every mistake is seen, far more than for CI. Next: replay a sample of the
  failing commits and count how many ktrs rejects at kotlinc's positions (supporting a factory
  is an upper bound, not a measurement).

**P2. Close C2 in the order P1 gives.** Known top items regardless of the ranking: control-flow
checkers (`VAL_REASSIGNMENT`, `UNINITIALIZED_VARIABLE`, `NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY`,
`MUST_BE_INITIALIZED*`), `FirSuspendCallChecker`, class/member/supertype declaration checks,
jumps and labels. Exit criterion: verdict recall >= 99% on corpus and mutants and every error
kind seen in real CI failures reported; C1 unchanged on every step. Not a goal: all 355
checkers (multiplatform, JS, experimental-feature and `-Wextra` checkers are out of scope
until a user needs them).

**P3. Public evidence and a regression gate.**
- Public corpus: a handful of open-source JVM Gradle projects with different stacks; for each,
  0 errors and warnings identical to kotlinc. Removes the dependence on one private project
  and on files kept in scratch directories; also the training input for PGO.
- CI for ktrs itself: unit tests, conformance without per-case regressions, the everyday-error
  corpus, the public corpus, and an instruction-count budget for the cold check.

Pilot 2026-11-10: open-source detekt (63 compilations, 991 Kotlin files, Kotlin 2.4.10), the
plugin applied by an init script. The first public project found five generality gaps the
private one could not show; four are fixed. Result now: all 63 sessions checked, 0 diagnostics
(kotlinc: 0 errors, 0 warnings); cold 0.79 s, unchanged 0.06 s, cold and warm output identical;
lint 3 findings (before: 5,703) where the project's own detekt task reports none.
- Fixed, false errors: every AssertJ `assertThat(<Boolean or Int>)` was
  OVERLOAD_RESOLUTION_AMBIGUITY: `JvmTypeSpecificityComparator` (Java `f(int)` beats
  `f(Integer)`) was not ported. Body suite +1 TP / -1 FP, no new line.
  Regression: `crates/ktrs_resolve/tests/java_primitive_overloads.rs`.
- Fixed, fail-open (C5): 58 of 63 sessions were "incomplete" (shadow jars of other projects on
  their classpath did not exist), their 3,473 diagnostics were dropped with a warning and the
  exit code did not reflect it. `ktrs check` now exits 2 and names the missing build outputs
  when a session or an unexported compilation is not checked.
- Fixed, stale cache: an unchecked session's report was cached, and stayed "unchecked" after
  the missing jar of its dependency was built (its own fingerprint did not change). Reports of
  unchecked sessions are no longer cached.
- Fixed, lint parity (C3): detekt's rule-level `ignoreAnnotated` / `ignoreFunction`
  (`dev.detekt.core.suppressors`) were not implemented: 5,700 false findings of
  FunctionNaming / ClassNaming / UnnecessaryInnerClass. Tests: `engine::suppressor_tests`.
- Fixed 2026-11-11: `ktrsCheck` builds the classpath artifacts that are not compilation
  outputs (`ClasspathArtifacts.groovy`: the producers of a compile classpath that are not
  source set tasks of an exported compilation, decided from Gradle's task model), and the
  model lists each compilation's `outputs` (ktrs maps exactly those to source sessions; a
  model without them, from an older plugin, is rejected). From a clean checkout of the pilot
  project: 63/63 compilations checked, 0 diagnostics, 18 s; no-op rerun 0.9 s. The private
  reference project with a re-exported model: cold check identical.
- Open: the 3 remaining lint findings (ClassNaming on two lower-case enum entries,
  UnnecessaryInheritance on `object : Any()`); the rule ports follow detekt 2.0.0-alpha.6
  sources, the project checks itself with an earlier release: not decided which side is right.
- Automated since 2026-11-17 (`scripts/public_corpus/ci.sh`, nightly CI job); before, the comparison with kotlinc was done by hand
  (`--rerun-tasks` compile of all 63 compilations).

**P4. Adoption on the reference project (needs the owner: it changes that repository's CI).**
1. Replace the PR lint job by ktrs in untyped mode (parity measured, minutes -> seconds, no
   KSP or compilation involved); keep Gradle detekt as a scheduled cross-check at first.
2. Shadow mode: a non-blocking typed `ktrsCheck` job; compare its verdict with the build job
   on every PR. This yields real C1/C2 data and the real C4 numbers for free.
3. Make it blocking; document the inner loop (`ktrs check` directly: 0.3-0.7 s) for people and
   coding agents, and what to do on a disagreement.

**P5. End-to-end time, decided by the shadow-mode numbers.** The prerequisites (KSP on compiled
upstream classes) cost 30x the check. Options in order of cost: run after the build job or
from the build cache; fix the consumer-side configuration-cache blockers; generate the output
of the project's single KSP processor natively (time-boxed spike first: fidelity, including
diagnostics kotlinc reports inside generated files). JVM header emission stays frozen.

**P6. Staying correct.** Runbook for a Kotlin upgrade of the consumer (regenerate the message
table, `compiler_before` cases, corpus against the new kotlinc); releases only from green CI.

**Stopped.** Optimizations worth < 3% of the 9 s core; chasing conformance percentages on
experimental-feature tests (PCLA corner cases, collection literals, context-sensitive
resolution); message-text parity beyond what the corpora show; JVM headers.

**Open decisions (owner).** (1) May P4 steps 1-2 be proposed as pull requests to the reference
project? (2) Which public projects form the corpus, and may ktrs's CI run on GitHub Actions
of the private repository? (3) Whether to spike native KSP output after P4 step 2.

**Merged 2026-11-10.** Suspend calls (`FirSuspendCallChecker`: ILLEGAL_SUSPEND_FUNCTION_CALL,
ILLEGAL_SUSPEND_PROPERTY_ACCESS, NON_LOCAL_SUSPENSION_POINT,
ILLEGAL_RESTRICTED_SUSPENDING_FUNCTION_CALL), jumps/labels/returns and implicit `Nothing`
types (`checkers/expression/jumps.rs`): checker suite +310 TP, 0 new FP (TP 7,079 of 7,625
expected, precision 96.6%, recall 92.8%), body suite +1 TP / -9 FP; reference project output
identical; `cargo test --release --workspace` 6,248 passed, 0 failed.

**Merged 2026-11-11.** Control-flow and property-initialization checkers (VAL_REASSIGNMENT,
UNINITIALIZED_VARIABLE, NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY, MUST_BE_INITIALIZED family,
INITIALIZATION_BEFORE_DECLARATION), expression checkers round 2 (convention calls, initializer
positions, throw/catch, instantiation and super calls, statements as values), local
REDECLARATION, supertype lists and constructor delegation (4b624d2: corpus 88.0%).

**Merged 2026-11-16 (round 4, declaration checkers; brief `~/.cache/ktrs/BRIEF-decl-round4.md`).**
- Class kinds (`declaration/class_kinds.rs`, `value_class.rs`): FirLocalEntityNotAllowedChecker,
  FirConstructorAllowedChecker, FirTypeParametersInObjectChecker, FirManyCompanionObjectsChecker,
  FirNestedClassChecker, FirThrowableSubclassChecker, FirEnumClassSimpleChecker,
  FirDataClassPrimaryConstructorChecker, FirNotImplementedOverrideSimpleEnumEntryChecker,
  FirEnumEntriesRedeclarationChecker, FirInlineClassDeclarationChecker,
  FirValueClassDeclarationChecker (not under FullValueClasses), FirJvmInlineApplicabilityChecker;
  duplicate enum entries are REDECLARATION (`conflicts.rs`).
- Functions and parameters (`declaration/functions.rs`, `expression/named_vararg.rs`):
  FirMemberFunctionsChecker, FirNonMemberFunctionsChecker, FirInfixFunctionDeclarationChecker,
  FirFunctionParameterChecker, FirNamedVarargChecker (function calls; annotation calls not yet);
  NAMED_ARGUMENTS_NOT_ALLOWED on `invoke` of function-typed values (`arguments_mapper.rs` unwraps
  substituted copies).
- Annotations and inline: annotation calls are resolved as calls (`resolve_annotation_call`,
  `ResolvedBody::annotation_call`: NO_VALUE_FOR_PARAMETER, ARGUMENT_TYPE_MISMATCH,
  NAMED_PARAMETER_NOT_FOUND, TOO_MANY_ARGUMENTS on annotations); FirAnnotationClassDeclarationChecker,
  REPEATED_ANNOTATION (without use-site targets), FirJvmFieldApplicabilityChecker,
  FirJvmStaticChecker, FirInlineDeclarationChecker, FirInlinePropertyChecker,
  FirReifiedTypeParameterChecker, FirInlineBodyVariableAssignmentChecker,
  FirInlineBodyResolvableExpressionChecker, FirReifiedChecker (errors), TYPE_PARAMETER_AS_REIFIED of
  class literals. Not ported: SUPER_CALL_FROM_PUBLIC_INLINE, NON_PUBLIC_DATA_COPY_CALL_FROM_PUBLIC_INLINE,
  CALLABLE_REFERENCE_TO_LESS_VISIBLE_DECLARATION_IN_INLINE, INFERRED_INVISIBLE_* warnings.
  Worked around, open: resolved modality of `override` members of local classes is Final;
  `CheckerContext::is_contract_body` is never set.
- Numbers: everyday corpus 88.0% -> 99.0% verdict recall, 85.3% -> 94.4% diagnostic recall,
  0 false alarms (6 valid look-alike cases added); checker conformance TP 8,133 -> 9,158, FP
  outside `tests/headerMode` 529 -> 528 (inside it 5 -> 37: that mode checks no bodies upstream
  and ktrs does not emulate it); body conformance TP 6,625 -> 6,736, FP 2,462 -> 2,510 (41 are
  UNRESOLVED_REFERENCE in tests of CollectionLiterals / ContextSensitiveResolutionUsingExpectedType,
  which the runner enables for every test); `cargo test --profile iter --workspace` 6,287 passed,
  0 failed. **The private reference project was not re-checked** (not available on the machine
  since its reset): C1 on real code is unverified for this round; re-check before the next release.
- Found after the merge, fixed 2026-11-16: an independent review of the annotation-call change
  found that every named argument of a Java annotation (`@Column(name = ...)`,
  `@SuppressWarnings(value = [...])`) was NAMED_ARGUMENTS_NOT_ALLOWED: the stable parameter names
  of Java annotation constructors were not honoured (`forbiddenNamedArgumentsTargetOrNull`). The
  corpus had no Java annotation, so it could not show it. Regression case:
  `annotations/valid/java_annotations_with_named_arguments/`.
- Public check 2026-11-16, detekt at bc658da (69 compilations, 1,001 files, Kotlin 2.4.21; plugin
  applied by an init script, kotlinc via `compileKotlin compileTestKotlin --rerun-tasks`: 0 errors,
  0 warnings): ktrs before round 4 6 errors, after the merge 96 (90 of the Java annotation bug),
  after the fix 6, **after the two fixes below 0, as kotlinc** (2026-11-17). Both were false errors
  before round 4 too (detekt code newer than the 2026-11-10 pilot):
  - RETURN_TYPE_MISMATCH `expected 'Unit?', actual 'Unit'` on a bare `return@label` in a lambda
    passed to a generic function whose `R` is inferred `Unit?`: the completion writer typed the
    lambda with the call's `R`; upstream (`transformAnonymousFunction` + `computeReturnType`)
    takes the lambda's own `returnTypeRef` when its body was analyzed with an expected return
    type, else Unit when it has a bare return (`ConeResolvedLambdaAtom::analyzed_return_type_ref`).
    Checker conformance -13 FP (RETURN_TYPE_MISMATCH), no new FP or FN.
  - NO_CONTEXT_ARGUMENT in getters/setters of a property with context parameters: the property's
    context parameters were not implicit values of its accessors (`withLabelAndReceiverType(
    property.name, property, ...)`).
  Regression cases: `lambdas/valid/bare_return_in_lambda_of_generic_call`,
  `properties/valid/context_parameters_in_property_accessors` (both fail without the fixes).
  `ktrs check` there exits 2 with "no detekt tasks with a classpath in the model" (lint not run): open.
- Crash found by the mutation measure 2026-11-17 (older than round 4): a lambda of an unresolved
  generic call (`withScope<Unit?> { if (c) return@withScope; x?.let { } }`) panicked in
  `intersect_types` ("Expected some types"): the body of such a lambda is resolved in the
  dependent mode and nothing completes the calls among its results, so the common supertype saw
  `R?` of `let`. Its return type is now an error type when a result still holds a type variable.
  Completing those calls as upstream does (with the error candidate's system) is open: resolving
  the bodies context-independently instead gave 14 body-suite FP (CANNOT_INFER_PARAMETER_TYPE).
  Case: `names_imports/unresolved_generic_call_with_lambda`.
- Mutation measure after these fixes (7,382 mutants; kotlinc rejects 5,654, accepts 1,728):
  verdict recall 99.6%, diagnostic recall 91.4%, 0 false alarms, 0 crashes.
- Review notes, open: in `calls_bridge.rs` an annotation whose candidate has no callable keeps an
  empty argument mapping (checkers and `@Suppress` then skip its arguments silently);
  `transform_file_annotations` skips a file whose annotation classes are not computed yet; an
  arguments body published by another path leaves `annotation_call` unset. Each should fail
  loudly or be proven unreachable.
- Next: the 6 corpus cases above; REPEATED_ANNOTATION with use-site targets; the annotation forms of
  FirNamedVarargChecker; then P1's replay of failing CI commits and P3 (public corpus, CI).

**Merged 2026-11-17 (syntax/declaration gaps, e037f18; performance, 3dbe237).** Combined main:
`cargo test --profile iter --workspace` 6,287 passed, 0 failed.
- Checkers: FirFunctionNameChecker (FUNCTION_DECLARATION_WITH_NO_NAME), FirOpenMemberChecker
  (NON_FINAL_MEMBER_IN_FINAL_CLASS / _IN_OBJECT warnings), FirCommaInWhenConditionChecker (4/5 in
  conformance: only the first of several commas is marked), FirTypeParameterInQualifiedAccessChecker
  (TYPE_PARAMETER_IS_NOT_AN_EXPRESSION, TYPE_PARAMETER_ON_LHS_OF_DOT, CALLABLE_REFERENCE_LHS_NOT_A_CLASS),
  ILLEGAL_SELECTOR / NO_RECEIVER_ALLOWED of raw error expressions (NO_RECEIVER_ALLOWED not scored:
  3 FP on `5.(::f)()` from call resolution).
- The kotlinc CLI never drops a diagnostic whose element ends in a syntax error (only upstream's
  diagnostic tests do): `DiagnosticSettings::range` (check, corpus) keeps them, `Diagnostic::range`
  (conformance) filters as before. Closes the P0 open item (VARIABLE_WITH_NO_TYPE_NO_INITIALIZER on
  `val x = `); NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY of a body without `}` placed like kotlinc.
- CLASSIFIER_REDECLARATION marks the name alone (conformance -25 FP). The parser no longer accepts
  union types (`A | B`; not in Kotlin 2.4), so `catch (e: A | B)` is a syntax error as in kotlinc.
- Numbers: everyday corpus verdict recall 606/609 = 99.5%, diagnostic recall 813/838 = 97.0%, 0
  false alarms (26 KNOWN_GAPS lines gone); checker conformance TP 9,161 -> 9,257, FP 552 -> 529.
  Mutation measure and the private project not re-run for this merge.
- Open on the corpus: CONFLICTING_JVM_DECLARATIONS (a kotlinc backend diagnostic, reported only
  without other errors; needs JVM signature mapping), the second UNRESOLVED_REFERENCE at `++` of
  `i++` (java_style_for_loop, local_declaration_without_val).
- Merged afterwards (lambda parameters and inference, fef4ea1): lambda parameters whose type
  cannot be inferred (VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE outside calls, CANNOT_INFER_VALUE_PARAMETER_TYPE,
  CANNOT_INFER_IT_PARAMETER_TYPE, `catch` parameter without type), unfixed type variables of a
  completed call become error types (was a false ARGUMENT_TYPE_MISMATCH against `_RP0` on
  `val f = { x -> x + 1 }; f(1)`), CANNOT_INFER_PARAMETER_TYPE on lambda parameters/receivers of an
  uninferred type parameter, EXPECTED_PARAMETER_TYPE_MISMATCH, Unit-typed statement lambdas,
  SUSPENSION_POINT_INSIDE_CRITICAL_SECTION, TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR (the annotation on
  library type parameters was never read). Both branches changed the syntax-error rule; merged
  rule (`TreeView`): the CLI (light tree) view drops a diagnostic only when its element *starts*
  with a syntax error (found on the mutants; the conformance view keeps upstream's test filter).
  Newly scored, imprecise in conformance: CANNOT_INFER_VALUE_PARAMETER_TYPE 83 TP / 16 FP (all in
  files with a false OVERLOAD_RESOLUTION_AMBIGUITY), EXPECTED_PARAMETER_TYPE_MISMATCH 15 / 22 (21 in
  collection-literal tests), TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR 60 / 46 (tests without stdlib;
  unconfirmed). Deliberately not reported (C1): lambda parameters of a still unfixed variable,
  lambdas of resolved calls. `KTRS_EVERYDAY_DIFFS=<file>` writes every difference of a run.
- Fixed, C1 (20bf97c, found by the lambda work): `class B : A<Int> by AImpl()` / `by bar()` was a
  false CANNOT_INFER_PARAMETER_TYPE (the `$$delegate_N` field of a top-level class has no symbol,
  so its initializer had no expected type; now the class's resolved super type at its index). The
  resolved root of a local field initializer is written back, so smart casts hold in
  `class L : D by d`. FirDelegateFieldTypeMismatchChecker ported (TYPE_MISMATCH of a delegate of
  another type; ktrs accepted it before). Checker conformance TP 9,293 -> 9,299 / FP 522 -> 522;
  body FP 2,560 -> 2,556. On main after it: checker TP 9,299 / FP 522 over 10,192 (94.7% / 91.2%),
  body TP 6,927 / FP 2,556 over 8,701 (73.0% / 79.6%); workspace 6,287 passed, 0 failed.
- Performance (workload: 8 APFS clones of the detekt pilot under one generated model, 552 sessions,
  8,008 files; release, medians, output byte-identical in text and checkstyle, cached = uncached):
  cold 2.78 -> 2.41 s (3.88 -> 3.66 GB), unchanged 0.23 -> 0.06 s, body edit 0.29 -> 0.11 s,
  signature edit (52 sessions) 0.59 -> 0.41 s. Changes: lint config layers share YAML documents
  instead of deep-copying subtrees and regexes/globs compile once per process (the unchanged path
  was ~200 ms of serial engine setup); `==` looks up `equals` by name instead of listing the member
  scope (also -9% RSS); UnnecessaryInnerClass and ForbiddenMethodCall resolve less (lint CPU 5.0 ->
  3.3 s); session fingerprints in parallel. Cold is CPU-bound (>11 of 12 cores busy): body
  resolution ~55% of CPU with a flat profile. Next perf: allocations in candidate/tower resolution,
  memoizing `FileSemantic::call`/`symbol_info`, linting all groups in one parallel pass, RSS per
  phase on a large real project.
- Fixed, C3/C5: detekt 2 tasks expose `libraries` instead of `classpath`, so the plugin exported
  every detekt 2 task with an empty classpath ("no detekt tasks with a classpath in the model",
  exit 2 on the pilot). Test `detektLibrariesAreExportedAsTheClasspath`. The pilot is now linted
  with type resolution: 4 findings detekt's build does not report (UnnecessaryInheritance
  `PropertiesAwareSpec.kt:23`, ClassNaming `AnalysisMode.kt:7,8`, `OutdatedDocumentation.kt:320`),
  so `ktrsCheck` there exits 1: open (C3, see the 2026-11-10 pilot note on detekt versions).

**Performance pass 2026-11-17 (c308b47, 4d0f059; on top of 476b417).** Same workload as above
(`make_multi.py`: 8 APFS clones of `~/repos/src/github.com/detekt/detekt-pilot` under one model,
552 sessions, 8,008 files; the scripts of the pass are not in the tree), release, medians of 5
interleaved runs:

| Scenario | main 476b417 | after |
|---|---|---|
| cold | 2.39 s, CPU 25.9 s, 3.57 GB | 2.13 s, CPU 23.1 s, 3.02 GB |
| unchanged | 0.06 s, 90 MB | 0.06 s, 92 MB |
| body edit (detekt-api `Rule.kt`) | 0.11 s, 259 MB | 0.11 s, 259 MB |
| pilot alone (69 sessions), cold | 0.37 s, 718 MB | 0.34 s, 645 MB |

- Sessions with the same binary classpath and language version share one library session
  (`resolver_with_binary_classpaths`): library symbols were deserialized once per session, 18% of
  cold CPU (the pilot has 30 distinct classpaths for 69 compilations). Library loading is now 12%.
- The supertype checker asked `compiler_before(2, 5)` before `is_typealias_to_any`, so with a 2.4
  compiler every file with a supertype was settings-dependent and the lint view re-ran all
  checkers on it; typed lint 302 -> 258 ms.
- Output byte-identical to main in text and checkstyle, cached and uncached, through signature and
  body edits and reverts, and on a mutated copy (738 files edited, 10,617 errors); workspace
  6,287 passed, 0 failed.
- Profile after (cold, 23.4 s of samples): body resolution 64% (tower 43%, of which candidate
  checks 26%, inference 17%), lint 13%, library loading 12%, member scopes 9.5%, checkers 7.8%,
  allocator 9.5%, `TypeId::data` 6.9% (memory stalls on the two-level slot lookup). Cold runs on
  ~11 of 12 cores; the serial parts (model load, lint setup, phase barriers) add up to ~0.1 s.
- Rejected (measured): interned values stored inline in the id blocks (one dependent load fewer
  per `TypeId::data`): CPU -1.3%, wall -1.4%, RSS +4.6%. Not attempted, each bounded below 3% of
  cold by the profile: `symbol_info` building strings for `Symbol::kind` (2.4% of CPU), one
  parallel pass over all lint groups (lint runs on ~10.5 of 12 cores), `Candidate` allocation and
  drop (~2.5%), lint setup in parallel with the model load (unchanged run of the pilot alone is
  10 ms; the 60 ms of the workload come from its 8 configurations).
- Next perf: Java library classes (12%: `find_java_class`, `build_members`, type conversion) are
  still built once per distinct classpath; sharing them across classpaths needs proof that a
  class's symbol depends only on its own root (enhancement and lookups go through the whole
  classpath). A body edit spends ~20 ms opening the largest jar's central directory on one core.

**Merged 2026-11-17 (checker-side corpus gaps).**
- Checkers: FirConfusingWhenBranchSyntaxChecker, FirDivisionByZeroChecker (the annotation
  argument checker reported DIVISION_BY_ZERO as a stand-in; upstream's does not, which removed a
  false warning on `@Ann(1 / a)` with `const val a = 0`), FirPrefixAndSuffixSyntaxChecker
  (`0.19d`), FirUnsupportedCollectionLiteralWithArrayLiteralResolutionChecker (`[1, 2]` outside
  annotations; not ported: `isInDefinitelyFailingPosition`, which only matters before 2.4),
  FirPropertyFromParameterChecker, FirWhenSubjectChecker (not for destructuring subjects), the
  full-form UNSUPPORTED_FEATURE of FirDestructuringDeclarationChecker. CONST_VAL_WITH_NON_CONST_INITIALIZER
  is reported when the initializer has a resolution error, as upstream (a ktrs-only guard skipped it).
  UNSUPPORTED_FEATURE names a feature's own compiler argument (`-Xcollection-literals`).
- Inference reporting: an empty intersection inferred at completion makes the reference an error
  reference (`hasAdditionalResolutionErrors`) and is reported at the callee of the call that owns
  the type variable (`sourceOfCallToSymbolWith`); not definitely empty intersections are
  INFERRED_TYPE_VARIABLE_INTO_POSSIBLE_EMPTY_INTERSECTION. Before, these warnings were never
  reported on successful calls (map delegates `val s: String by mapOfInts` included).
- Numbers (iter profile, before = main 476b417 on the same machine): everyday corpus verdict recall
  615/616 -> 617/618 (2 cases added), diagnostic recall 838/853 -> 847/856 (98.2% -> 98.9%), 0
  false alarms, warnings in valid cases 26/26 (was 25/26), 8 KNOWN_GAPS lines gone. Mutants
  (the 7,382 of 2026-11-17): verdict recall 5,640 -> 5,644 of 5,654 (99.8%), diagnostic recall
  12,798 -> 12,811 (96.3%), warnings in accepted mutants 299 -> 316 of 318, 0 extra, 0 false
  alarms, 0 crashes. Checker conformance TP 9,299 -> 9,454, FP 522 -> 522 (CONFUSING_BRANCH_CONDITION_ERROR,
  DIVISION_BY_ZERO, UNSUPPORTED, ABSTRACT_PROPERTY_IN_PRIMARY_CONSTRUCTOR_PARAMETERS,
  ILLEGAL_DECLARATION_IN_WHEN_SUBJECT newly scored, all at 100% precision). Body conformance with
  the three empty-intersection factories newly scored in both runs: TP 6,928 -> 6,981, FP 2,556 ->
  2,574; all 18 new FP are these warnings (12 in collection-literal / latestLV tests, the rest in
  callable-reference adaptation, `!!`/elvis special calls and a call already NONE_APPLICABLE),
  none in a previously scored factory; the ERROR factory is 4/4. `cargo test --profile iter -p
  ktrs_resolve` 395 passed, 0 failed.
- Open (C1): the 6 remaining false empty-intersection warnings in conformance (above).
- Skipped: CONFLICTING_JVM_DECLARATIONS (getter vs. function) is a JVM backend diagnostic,
  reported by kotlinc only when the frontend has no errors; its message needs JVM descriptors of
  arbitrary types, i.e. a JVM signature mapper for checking (the experimental header writer has one,
  not wired to checking). The extra UNRESOLVED_REFERENCE of `reader.readLine()` in
  `exceptions/java_try_with_resources` is resolution of a name-based destructuring entry whose
  initializer is unresolved (resolution side).
- Mutants ktrs still accepts (10): NO_TYPE_ARGUMENTS_ON_RHS (5, type resolution of `is List`),
  NON_INTERNAL_PUBLISHED_API (2), ARGUMENT_TYPE_MISMATCH (2), INCORRECT_LEFT_COMPONENT_OF_INTERSECTION (1).

**Merged 2026-11-17 (call-side pass).** Closed 8
KNOWN_GAPS families of the everyday corpus, each a port of upstream behaviour:
- NONE_APPLICABLE also reports the nested diagnostics all candidates share (`LocalDate.of(year)`:
  NO_VALUE_FOR_PARAMETER p1, p2); shared means equal factory, source, arguments and the symbol and
  type parameters (`CallFirDiagnostic::identity`).
- Constructors: the classifier of a scope is chosen by `FirTypeCandidateCollector`
  (`type_resolver::ClassCandidateCollector`); two imported `Date` classes offer no constructor
  (UNRESOLVED_REFERENCE). A type-ref OVERLOAD_RESOLUTION_AMBIGUITY lists its candidates.
- Root of a qualifier (`resolveRootPartOfQualifier`): a visible classifier wins over invisible
  ones of inner scopes; an invisible one only is INVISIBLE_REFERENCE on the qualifier
  (package-private Java class).
- A safe call on an unresolved receiver reports nothing more (`cannotBeResolved` through
  `CheckedSafeCallSubject`).
- A call whose single candidate is inapplicable is typed by that candidate before completion
  (`typeFromCallee`): `counts[word] += 1` on a map is UNSAFE_OPERATOR_CALL.
- A resolved qualifier has the source of the whole qualified access (`java.lang` as a value).
- Numbers (measured against main 16c663d with the same runner): everyday corpus diagnostic recall
  791 -> 796 / 838, extra errors 11 -> 7, 0 false alarms; body conformance TP 6,738 -> 6,760, FP
  2,510 -> 2,505; checker conformance TP 9,161 -> 9,166, FP 552 -> 545. One new body FP line
  (ARGUMENT_TYPE_MISMATCH in `samConversions/arrayAsVarargAfterSamArgumentProhibited.kt`) is a
  shared diagnostic at a call that already has a false NONE_APPLICABLE on main: ktrs maps call
  diagnostics when the call is stored, before its arguments are completed, and does not complete
  the arguments of an ambiguous call with error types as kotlinc does. INVISIBLE_REFERENCE is
  not scored by any runner; scored locally: +10 TP, 0 new FP.
- Open, needs a design change: ktrs error types do not carry the cone diagnostic that made them,
  so `cannotBeResolved` only sees receivers that are erroneous accesses themselves. kotlinc also
  stays silent on `val x = unknown(); x.foo()` and on `x >= 1` with a destructured `x` of a
  failed `componentN` (corpus: `lambdas/destructuring_of_plain_class`, extra
  OPERATOR_MODIFIER_REQUIRED); ktrs reports UNRESOLVED_REFERENCE / OPERATOR_MODIFIER_REQUIRED
  there. The second UNRESOLVED_REFERENCE at `++` of `total++` with `total` unresolved
  (`syntax/java_style_for_loop`, `syntax/local_declaration_without_val`; also
  `resolve/HiddenDeclarations.kt`) comes from the same family upstream (not located yet). The
  delegate messages (`properties/lazy_var`, `properties/delegate_without_get_value`) need the
  property reference of a delegate accessor typed `KPropertyN<*, *>` until
  `replacePropertyReferenceTypeInDelegateAccessors`, and `lazy { }` inferred before `setValue` fails.


**Combined main after the three passes of 2026-11-17 (perf c308b47/4d0f059, checker-side, call-side).**
- Everyday corpus: verdict recall 617/618 = 99.8%, diagnostic recall 852/856 = 99.5% (98.2% on
  476b417), 0 false alarms on 213 valid cases, warnings 26/26, 21 KNOWN_GAPS lines left.
- Checker conformance TP 9,459 / FP 515 over 10,421 (476b417: 9,299 / 522); body TP 7,003 / FP
  2,569 over 8,766 (the 18 FP of the newly scored empty-intersection warnings, minus 5 of the
  call-side pass). `cargo test --profile iter --workspace` 6,287 passed, 0 failed.
- Merge fix: the resolved qualifier's whole-access source (call-side pass) hid the class of its
  last name from the semantic API (`sem.reference(B)` of `a.B`; MaxChainedCallsOnSameLine
  counted class references as calls). `FileSemantic::new` maps the selector name to the qualifier.
- Perf, release, 8-clone detekt workload, 5 interleaved cold runs against 476b417 under load
  (load average ~8): wall 2.80 -> 2.36 s, CPU 27.1 -> 24.0 s, RSS 3.58 -> 3.07 GB; output
  byte-identical to 476b417.
- Not re-checked: the mutation measure on the combined tree, the private reference project.

**Merged 2026-11-17 (public corpus).** `scripts/public_corpus/run.sh <checkout>` (README there) applies the plugin of this checkout by an init script, exports the model, runs every compile task of the model with `--rerun-tasks --continue`, runs `ktrs check` and diffs the diagnostics (file:line:col, severity, first message line; message-only differences listed apart; a task that did not run, an unexported compilation or an unchecked session makes the run "untrustworthy"). Measured: detekt `bc658da` (Kotlin 2.4.21, 69 compilations, 1,001 files) identical, 0/0 as before; JetBrains/Exposed `51b78c1fa` (2.3.20, 52 / 708, needs a JDK 17 toolchain via `GRADLE_ARGS`; kotlinc 0 errors, 516 warnings): before 24 false errors, 150 missed warnings (most of them because a module with errors reports none), and one session not checked (exit 2) which once checked showed 87 more false errors; after 0 errors, 498 warnings identical, 8 at kotlinc's positions with 2.4.21 texts (USELESS_CAST, UPPER_BOUND_VIOLATED deprecation, a function type rendering), 10 missed; square/moshi `889013ec` (2.3.21, 17 / 161, KSP; 0 errors, 4 warnings): before 1 missed warning, after identical. Fixes: (1) smart casts of `c.p` with `c: C<*>` were lost: the data flow variable used the substitution override of `p`, which every access creates anew when the star projection is captured again (`unwrapFakeOverridesIfNecessary` in `callee_info`; under 2.4 hidden for locals by CacheLocalVariableScopes, still wrong for property receivers); (2) UPPER_BOUND_VIOLATED on `R<*, Record<*>>` for `T : Record<K>`: `FE10LikeConeSubstitutor` ported (star becomes `Any?` with its projection kept), checker conformance -13 FP; (3) lambdas never got the context parameters of their expected function type (`context(C) R.() -> Unit`, stdlib `context(x) { }`) as implicit values, nor anonymous functions their declared ones (87 false NO_CONTEXT_ARGUMENT and cascades); (4) C5: a build that moves `destinationDirectory` (Exposed's maven plugin) left KGP's default `build/classes/kotlin/main` on the test classpath, absent from the model's `outputs`, so the session was not checked: the plugin adds `KotlinCompilationOutput.classesDirs` to `outputs` (TestKit fixture `lib` covers it); (5) missing warnings: PLATFORM_CLASS_MAPPED_TO_KOTLIN on inferred type arguments (+8 TP), FirExtensionShadowedByMemberChecker ported (EXTENSION_SHADOWED_BY_MEMBER 33/33, ..._PROPERTY_WITH_INVOKE 4/4, both now scored), ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD under language versions 2.2-2.3 and `-Xannotation-default-target`. Regression cases: everyday `nullability/valid/smart_cast_on_property_of_star_projected_receiver`, `generics/valid/star_projection_in_bounded_type_argument`, `lambdas/valid/context_parameters_of_lambda_from_expected_type`, `java_interop/valid/platform_class_as_inferred_type_argument`, `overrides_modifiers/valid/extension_shadowed_by_member`; `tests/language_version_2_3.rs`. Numbers: `cargo test --profile iter -p ktrs_resolve` 397 passed (395 before, +2 tests), 0 failed; everyday corpus verdict recall 617/618, diagnostic recall 852/856, 0 false alarms on 218 valid cases, 35/35 warnings; checker conformance on the factories scored before TP 9,459 -> 9,467, FP 515 -> 502 (103 aborted on both), with the 3 newly scored factories 9,504 / 10,458, 0 FP among them; body TP 7,003 -> 7,006, FP 2,569 -> 2,542; gradle-plugin tests 19/19. Open: the 10 missed Exposed warnings (the inferred type argument of a Java generic method `<T> T get(int, Class<T>)` with `java.lang.String::class.java` is flexible in ktrs, plain `java.lang.String` in FIR); texts of other kotlinc releases are not modeled; the visibility of a shadowing member is decided for public and source-internal members only; the public corpus is not in CI.

**Merged 2026-11-17 (corpus gaps, round 2).** Before = d73e6be1 (combined main), same runner.
- C1: CheckIncompatibleTypeVariableUpperBounds makes a candidate inapplicable in every language
  version. `FixApplicabilityOfEmptyIntersection` (RESOLVED_WITH_LOW_PRIORITY from 2.5) is not in
  Kotlin 2.4.21 nor in the vendored LanguageVersionSettings (kotlinc 2.4.21 with
  `-language-version 2.5` agrees); it caused the 8 false empty-intersection warnings outside
  collection-literal / latest-LV delegate tests (callable-reference adaptation, `!!`/elvis,
  kt52393/kt52431). The other ktrs-only features of the table (e.g. `EliminateSecondKindIncorporation`)
  were not audited.
- `cannotBeResolved`: error types carry whether their diagnostic ends resolution of uses as a
  receiver (`ErrorKind::CannotBeResolved`); error candidates keep `ConeErrorType(diagnostic)` as
  the type of their error symbol. `val x = unknown(); x.foo()`, destructured values of a missing
  `componentN` and name-based destructuring entries are silent as in kotlinc (corpus: extra errors
  of `exceptions/java_try_with_resources`, `lambdas/destructuring_of_plain_class` gone; body FP -77).
- Delegates: error candidates of delegate operators start from the delegate session's storage
  (upstream `Candidate.system`), so `var x: String by lazy { }` infers `Lazy<String>` (extra
  DELEGATE_SPECIAL_FUNCTION_RETURN_TYPE_MISMATCH of `properties/lazy_var` gone); the reference to
  an error candidate keeps its diagnostic when written. Not for the PCLA session yet (the PCLA
  completion does not write error candidates back).
- PCLA: an assignment in a builder lambda adds `rValue <: lValue` to the common system
  (`addSubtypeConstraintIfCompatible`; ktrs had the method but never called it): a false
  ASSIGNMENT_TYPE_MISMATCH on `field { suggest("x"); current = 1 }` (new valid case).
- C2: bare types in `is`/`as` (`computeRepresentativeTypeForBareType` ported with `doUnify`;
  undetermined arguments were star projections) and NO_TYPE_ARGUMENTS_ON_RHS reported (was an
  unreported ConeUnsupported); FirPublishedApiChecker; FirDefinitelyNotNullableChecker (left part
  and `(T & Any)?`; INCORRECT_RIGHT_COMPONENT_OF_INTERSECTION not ported: the right part's type
  is not kept).
- Numbers: everyday corpus (6 cases added) verdict recall 617/618 -> 622/623, diagnostic recall
  852/856 -> 859/863, extra errors 3 -> 0, 0 false alarms on 214 valid cases, 19 KNOWN_GAPS lines.
  Body conformance TP 7,003 -> 7,044, FP 2,569 -> 2,460 over 8,793 (NO_TYPE_ARGUMENTS_ON_RHS newly
  scored, 23/27, 0 FP); checker TP 9,459 -> 9,485, FP 515 -> 512 over 10,448 (newly scored at 100%
  precision: NON_INTERNAL_PUBLISHED_API 14/14, INCORRECT_LEFT_COMPONENT_OF_INTERSECTION 9/12,
  NULLABLE_ON_DEFINITELY_NOT_NULLABLE 1/1). `cargo test --profile iter -p ktrs_resolve` 396
  passed, 0 failed. Mutants (the 7,382 of 2026-11-17, kotlinc's expectations reused, both trees
  measured): verdict recall 5,644 -> 5,652 of 5,654, diagnostic recall 12,856 -> 12,870 of 13,299,
  extra errors 182 -> 109, warnings 316/318, 0 false alarms, 0 crashes; 87 differences gone, none
  new. Still accepted: the two ARGUMENT_TYPE_MISMATCH mutants (annotation array literal, Java
  collection member; both under Open).
- Open: the second UNRESOLVED_REFERENCE at `++` of an unresolved `total++` (kotlinc reports the
  name again on the whole postfix expression, from the assignment's lvalue; not located);
  DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE missed with a false possible-empty-intersection warning
  on `val t: Int by materializeDelegate()` (`delegatedProperty/inference/successfulProvideDelegateLeadsToRedGetValue`,
  also at 2.4); an ambiguous call whose arguments get error types only after completion
  (`f(1, emptyList())`) is reported (OVERLOAD_RESOLUTION_AMBIGUITY, NONE_APPLICABLE at latest LV)
  where kotlinc suppresses it; annotation array literals are not checked against the parameter
  (`@A(["1", 2])` for an IntArray: kotlinc resolves them as `intArrayOf`/`arrayOf` calls); Java
  members overriding Kotlin collection members keep flexible parameters where kotlinc uses the
  Kotlin types (`HashMap.put`, `TreeMap.put`, `ConcurrentHashMap.put`, `ArrayList.add/set` take
  `String`, not `String!`; `AbstractMap.put` stays flexible in kotlinc too), so a nullable
  argument is accepted; messages with `KMutableProperty1<*, *>` of delegate accessors.

**Performance pass 2026-11-17, round 2.** The workload and tools are now in the tree
(`scripts/perf/`: `setup.sh` builds the 8-clone workload and a mutated copy, `bench.sh` runs
interleaved scenarios, `verify.sh` is the byte-identity gate, `profile.sh` + `xsum.py`/`xcat.py`/
`xtime.py` read xctrace profiles). Release, 7 interleaved runs per side, load average 8-14 (other
agents building), medians:

| Scenario | main d73e6be1 | after (dcc0c62) |
|---|---|---|
| cold | 2.16 s, CPU 23.1 s, 3.09 GB | 2.04 s, CPU 21.9 s, 3.01 GB |
| unchanged | 0.06 s, 92 MB | 0.06 s, 91 MB |
| body edit (detekt-api `Rule.kt`) | 0.11 s, 259 MB | 0.11 s, 260 MB |
| signature edit (`Rule.report`) | 0.38 s, CPU 3.21 s | 0.36 s, CPU 3.04 s |
| pilot alone (69 sessions), cold | 0.35 s, CPU 3.26 s | 0.33 s, CPU 3.09 s |

- Accepted: `isTypeMismatchDueToNullability` kept per session for types without type variables,
  stubs, captured or error types (asked 1.7M times per cold run for 83k distinct pairs; 3.4% of
  CPU -> 1.6%); the mismatch substitutor skipped when it is the identity; `Symbol::kind`/
  `fq_name`/`visibility` without building `SymbolInfo` (lint CPU summed over rules 2.96 -> 2.58 s);
  the call resolution session kept in `BodyResolver` (0.9%); `isTriviallyFlexible` without FQ
  name allocation (0.8%); `.kotlin_module` files read only on a per-root cache miss (101 -> 5 ms);
  the missing-build-output test checks the path before `exists()` (16k serial stats, ~25 ms of
  wall). Output byte-identical in text and checkstyle, cached and uncached, through edits and
  reverts, on the workload and its mutated copy (26,027 lines); workspace 6,288 passed, 0 failed.
- Rejected, measured: (1) sharing Java class symbols across classpaths. Upper bound: the workload
  with its 198 classpaths reduced to 30 (copy-local jars pointed at one copy) costs 21.0 instead of
  23.5 s of CPU; 56k Java class symbol builds are of 1,166 distinct classes. It cannot be keyed
  soundly short of the classpath: the facade's lookups (supertypes, raw-type erasure, enhancement,
  mutable-collection variance through the classpath's built-ins) go through the whole classpath
  and continue lazily after a symbol is published. A JDK-only prototype (one facade per language
  version for classes located in the JDK image; JDK class builds 23k -> 0.8k, output identical)
  gave CPU 23.35 -> 22.90 s and wall 2.17 -> 2.18 s, below the bar before adding the
  package-disjointness check and built-ins keying it would need. (2) Opening all roots and
  building every library session's package index and module map in parallel before the header
  phases: 2.16 vs 2.17 s (9 runs). The low-parallelism windows that motivated it were other
  agents' load; at low load the header phases run on 10-12 cores.
- Not attempted (bounded below 3% or workload artifacts): `Store::load` concurrent with the model
  load and per-group `prepare_lint` (4-8 ms of unchanged/body edit; `prepare_lint` is 15 ms only
  because the workload has 8 detekt configurations), a short-name prefilter in ForbiddenMethodCall
  (1.2%; inactive in detekt's default config), a persistent jar index for body edits (jar opening
  is ~13 ms of CPU of a 110 ms body edit and already parallel per classpath).
- Profile after (cold, 21.9 s of samples): call resolution 30%, inference 17%, Java library
  classes 12.7%, lint 10.7%, body transforms 10.5%, checkers 4.8%, Kotlin libraries 3.7%, parse
  3.3%, fingerprints 2.8%, member scopes 2.4%. Interned-id loads (`Values::slot`, `TypeId::data`,
  arenas) are ~10% of resolution samples, spread over every caller.

**Merged 2026-11-17 (body conformance).** Lever: `scripts/conformance_triage.py REPORT` buckets
the FP/FN lines of a conformance report by factory, directory and test, and classifies each test
(`optin:<F>` for LANGUAGE opt-ins of features not stable in 2.4, `optout:<F>`, `optinApi`
(ExperimentalExtendedContracts), `dir:<area>` (collection literals, context-sensitive resolution,
PCLA, ...), `latestLV`, `stable`); `--valid` keeps tests kotlinc accepts (their FP are false
errors), `--diff OLD NEW` compares two reports per factory. On d73e6be1 the body suite's 2,569 FP
were 1,842 opt-in (CollectionLiterals 948, ContextSensitiveResolution 691), 102 experimental
directories, 99 extended contracts, 10 latestLV and 513 stable (116 in valid code). The runner
enabling CollectionLiterals/ContextSensitiveResolution everywhere is upstream's latest-LV
configuration, not a runner bug; `KTRS_CONFORMANCE_LV=stable` now runs the 2.4 default
configuration against the base expectations (precision 84.1%, recall 85.3% at the end). Fixed, all
stable 2.4 behaviour checked against kotlinc 2.4.21: type alias constructors of inner classes
(`x.OI()`, outer type as extension receiver); explicit backing fields (smart cast to the field
type, field type and initializer scope, `publicApiInlineFunction`); `==` smart casts
(`computeEqualsOverrideContract`, captured types); nested classes of local classes in type refs,
a local class in its own supertypes and the resulting loop (was a stack overflow);
NO_TYPE_ARGUMENTS_ON_RHS for uninferable bare types (was never reported, a false cast warning
instead); no accessor bodies while an implicit property type is computed; imports of inherited
Java statics. Body TP 7,003 -> 7,005, FP 2,569 -> 2,444 (stable 513 -> 414, valid code 116 -> 84),
no factory up; checkers TP 9,459 -> 9,465, FP 515 -> 478, no FP up; everyday corpus unchanged
(0 false alarms, 852/856); `cargo test --profile iter -p ktrs_resolve` 402 passed. Open: 46
TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR FP in `tests/` are a runner artefact (upstream runs `tests/`
with a minimal stdlib, not kotlin-stdlib); synthetic properties of Kotlin overrides with implicit
return types (`fun foo() = text`); statics of a package-private Java superclass imported through a
public subclass (INVISIBLE_REFERENCE, imported copies not ported); the default
`LanguageVersionSettings` is 2.5 while kotlinc 2.4.21 defaults to 2.4.

**Merged 2026-11-17 (Java interop typing).** Before = 3d65ac0b. Root causes: (1) the Kotlin-typed
JDK collection members were already enhanced (`HashMap.put(K, V)` from the purely implemented
`MutableMap`), but `java.util.HashMap<String, String>()` had type `HashMap<String!, String!>`:
`prepareCustomReturnTypeSubstitutorForFunctionCall` (completion results writer) was not ported, so
the flexible explicit-argument constraints of Java constructor and SAM constructor calls leaked into
their type (`J<String>()` is `J<String>` in kotlinc); ported. (2) Members a Java class inherits from
both a Java class and its purely implemented Kotlin interface (`LinkedHashMap.put`,
`LinkedHashSet.add`) are intersection overrides, which kotlinc enhances when their key is a Java
member (`isEnhanceableIntersection`); ported, without predefined signatures and for non-generic
members only. `AbstractMap.put`, `Properties.put`, `Vector.add` and Java subclasses of `HashMap`
stay flexible, as in kotlinc. (3) Exposed's missed PLATFORM_CLASS_MAPPED_TO_KOTLIN: inference was
already right (`T := Integer!` for `<T> T get(int, Class<T>)` with `Integer::class.java`, in FIR
too); the implicit-type-argument checker skipped flexible arguments, but `ConeKotlinType.classId`
is that of the lower bound. Cases: everyday `java_interop/nullable_value_put_into_java_hash_map`,
`java_interop/nullable_element_added_to_linked_hash_set`, `java_interop/valid/nullable_values_in_java_collections`,
`java_interop/valid/platform_class_as_type_argument_of_java_generic_method`. Numbers: everyday
verdict recall 622/623 -> 624/625, diagnostic recall 859/863 -> 861/865, 0 false alarms on 221
valid cases, warnings 39/39; `cargo test --profile iter -p ktrs_resolve` 398 passed, 0 failed; checker
conformance TP 9,530 -> 9,538 (NULL_FOR_NONNULL_TYPE +5, PLATFORM_CLASS_MAPPED_TO_KOTLIN +3), FP
499 -> 507: the 8 new ones are INITIALIZER_TYPE_MISMATCH of `purelyImplementedCollection/{arrayList,sets}.kt`,
missed before, now reported on the initializer where the dev test data marks `=` (the factory's
known positioning gap at the default version; kotlinc 2.4.21 output on both files identical); body
TP 7,047 -> 7,055, FP 2,433 unchanged. Public corpus: Exposed 0 errors, 507 warnings identical
(498 before), 8 same position with 2.4.21 texts, 1 missed (was 10); moshi and detekt-pilot identical.
Open: the last Exposed warning is PLATFORM_CLASS_MAPPED_TO_KOTLIN on the type argument of a class
literal (`Array<Integer>::class.java`): HIR `ResolvedQualifier` keeps resolved type arguments only,
so their type refs are never visited by type-ref checkers; enhanced intersection overrides carry no
warning-level enhancement; `inheritedKtPrivateCls` (Java class extending a private Kotlin class)
is still not ported.

**Merged 2026-11-17 (language feature table).** Lever: `scripts/language_features/dump.sh 2.4.21` dumps from the released compiler every `LanguageFeature` (sinceVersion, sinceApiVersion, enabledInLatestLVTests, testOnly, progressive), LATEST_STABLE and the newest version, the features each boolean `-X` flag, `-progressive` and `-Xannotation-default-target=*` toggle, the `KtDiagnosticFactoryForDeprecation` entries and the compiler classes referencing each feature, into `crates/ktrs_project/data/kotlinc-2.4.21-language-features.tsv`. `tests/language_features.rs` (normal test) checks the vendored `LanguageVersionSettings.kt` against that dump and fails on any drift of ktrs's tables (`typesystem::LanguageFeature::EVERY`, `checkers::features::ALL`, deprecation features of the factory table, `JavaLanguageFeature`, `ScopeLanguageFeature`), on a feature no 2.4.21 class consults, a sinceApiVersion other than 1.0, other default/latest versions, and on features declared inline at a use site; `KTRS_ONLY` (allow-list with reasons) is empty. Drift found and fixed: (1) default language version 2.5 (`LanguageVersionSettings::default`, `JavaLanguageSettings::default`); kotlinc 2.4.21's LATEST_STABLE is 2.4. Gradle models export `compilerOptions.languageVersion` only when set; ktrs_project then uses the major.minor of the compiler found on the plugin classpath, so real projects got 2.4 unless that detection failed; the checker conformance runner and model-less runs used 2.5. Latest LV of the body runner is 2.6 (`entries.last()`, was 2.7). (2) `DiagnosticSettings` without a compiler version behaved as a 2.5 compiler (`compiler_before(2, 5)` false); it is now 2.4.21 (`PORTED_COMPILER`). (3) Features absent from 2.4.21, their gated code removed (2.4.21 behaviour = the disabled branch, checked against the 2.4.21 sources): EliminateSecondKindIncorporation (with the forced-inflexibility constraint flag, the fixation-time substitution and the self-type readiness criterion), AvoidStarProjectingSupertypeOfRecursiveCapturedTypes, ConsiderUseSiteRecursiveBoundsOnCapturedTypes, CallableReferencesWithBoundCompanionDontWinOverDefaultImports (with its tower group), DnnTypeForUnboundedReifiedTypeParameters, ConcurrentMapPurelyImplemented (one purely implemented supertype, annotation first, as `getPurelyImplementedSupertype`), ExplicitInlineValueClassesSyntax (`inline value` incompatible), StrictEqualsForStructuralClasses; CompanionBlocks/CompanionExtensions are CompanionBlocksAndExtensions (not in `ALL`: not modeled). (4) DontIgnoreUpperBoundViolatedOnImplicitArguments exists but 2.4.21 consults it only in a checker: the inference uses are gone and the self-type default is back in `findResultType`. (5) ExplicitContextArguments since 2.5 (was 2.6), IntrinsicConstEvaluation not by version (was 2.5). (6) Deprecation factories: IMPOSSIBLE_IS_CHECK(_RELYING_ON_NULL) is a deprecation pair (no `_DEPRECATION_` factories), ErrorAboutDataClassCopyVisibilityChange since 2.5, COMPILER_REQUIRED_ANNOTATION_ARGUMENT_MUST_BE_LITERAL / INLINE_VALUE_CLASS_WITHOUT_EXPLICIT_INLINE / JAVA_CLASS_PROPERTY_REFERENCE removed. (7) Every `-X` flag kotlinc maps to features, and `-progressive`, now toggles them (`flag_language_features`, applied before `-XXLanguage`); `-Xcontext-parameters` was parsed and ignored. Directive mapping: the body runner treats a `LANGUAGE` toggle as modeled by `LanguageFeature::ALL`, the checker runner skips language directives, API_VERSION skips (ktrs models no API version; the test enforces sinceApiVersion 1.0 for consulted features). Numbers (iter, main f4804c02 vs this branch merged with it, same runner): checker conformance TP 9,544 -> 9,750, FP 472 -> 368 over 10,485 (CONST_VAL_WITH_NON_CONST_INITIALIZER 58 -> 183 TP, NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION 35 -> 61 TP and 45 -> 0 FP, ANNOTATION_ARGUMENT_MUST_BE_CONST 85 -> 118 TP, RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_* 13 TP / -13 FP); one new FP line, CONST_VAL_WITH_NON_CONST_INITIALIZER on `1u + 2u` in `kt54220.kt`, a test without stdlib where kotlinc reports UNSIGNED_LITERAL_WITHOUT_DECLARATIONS_ON_CLASSPATH (the runner always puts the stdlib on the classpath; before, the 2.5 IntrinsicConstEvaluation hid it). Body conformance latest LV TP 7,061 -> 7,072, FP 2,308 -> 2,307, no new FP line; stable configuration unchanged (6,789 / 1,240). Everyday corpus 624/625, 861/865, 0 false alarms on 221 valid cases; `cargo test --profile iter -p ktrs_resolve -p ktrs_project -p ktrs_sema` 436 passed. Open: ktrs consults features at sites 2.4.21 does not always match (the `uses` rows list the 2.4.21 classes; audited by hand once, not enforced); `ApproximatorConfiguration::StubTypesAwareIncorporation` and the `run_for_equality` checker hook are now unused master leftovers; `ScopeLanguageFeature` ignores `-XXLanguage`; the Java session settings drop explicit features (`JavaLanguageSettings::new(language_version)` in session.rs).

**Combined main after the second round of 2026-11-17 (a93015be).** Six merges: public corpus,
corpus gaps round 2, performance round 2, body conformance, Java interop typing, language feature
table (each paragraph above). Two branches ported `computeRepresentativeTypeForBareType` /
NO_TYPE_ARGUMENTS_ON_RHS independently; the merge kept the corpus-gaps port of the function and one
`ConeDiagnostic::NoTypeArgumentsOnRhs` (count + STAR_PROJECTED_CLASS text) typed through `error_type`.
Measured on a93015be: `cargo test --profile iter --workspace` 6,304 passed, 0 failed; public corpus
(`scripts/public_corpus/run.sh`, release build) detekt-pilot 0 diagnostics as kotlinc (the 4 lint
findings of the 2026-11-10 pilot note remain, so `ktrs check` exits 1 there), moshi identical (0
errors, 4 warnings), Exposed 0 errors, 1 missed warning (`Array<Integer>::class.java`: the HIR
qualifier keeps no type refs of class-literal arguments), 8 message-only differences (2.3 texts).
Conformance and corpus numbers are those of the language-feature branch merged with f4804c02, a tree
identical in code to a93015be: checkers TP 9,750 / FP 368, body TP 7,072 / FP 2,307, everyday corpus
verdict recall 624/625, diagnostic recall 861/865, 0 false alarms on 221 valid cases.
Mutation measure on a93015be (`scripts/mutants.sh`, regenerated: 7,814 mutants of the 221 valid
cases; kotlinc 2.4.21 rejects 5,978, accepts 1,836): verdict recall 5,975/5,978 = 99.9%, diagnostic
recall 13,569/14,017 = 96.8% (98.3% of those with kotlinc's message), 110 extra errors in rejected
mutants, 0 false alarms on 1,836 accepted mutants, warnings 404/406 with 0 extra, 0 crashes. Lowest
operator: `==` to `=` (diagnostic recall 49.7%). Not re-run: the private reference project
(unavailable on the machine).

**Third round of 2026-11-17 (a0650866).**
- Class-literal type refs (b0cd50f3): `hir::ResolvedQualifier::type_argument_refs` keeps the type
  refs of the qualified access (`buildResolvedQualifierResult`), visited by type-ref checkers:
  `Array<Integer>::class` reports PLATFORM_CLASS_MAPPED_TO_KOTLIN. Exposed 516/516 warnings.
- CI for ktrs (P3): `.github/workflows/ci.yml` runs on push/PR the iter-profile workspace tests
  (everyday ratchet, language feature table) and the checker, body and stable-body conformance
  suites, each compared line by line with `crates/ktrs_resolve/tests/conformance_baseline/`
  (`scripts/ci/conformance_ratchet.py`: a new FP/FN line fails; `--bless` after an improvement or
  a deliberate trade, committed with the change); nightly and on dispatch the public corpus
  (`scripts/public_corpus/projects.tsv` + `ci.sh`, pinned revisions and expected results). Test jars
  come from Maven Central (`scripts/ci/test_jars.txt`, `fetch_test_jars.sh --check` fails on a
  missing one: suites skip silently without their jars). `scripts/heavy.sh` uses `flock` where
  `lockf` is missing. Missing from P3: the instruction-count budget of the cold check.
- Stable body FP, tests kotlinc accepts: 57 lines in 37 tests at the start; 44 fixed (local classes
  using their own type parameters, star imports through type aliases, header-block locals,
  `@Deprecated(HIDDEN)` nested objects vs companion properties and hidden-class shadowing before
  TYPES, Java getters overridden with implicit types, Java `Continuation` methods as suspend, Java
  `@()`; the `CollectTypeVariableUsagesInfo` stage, `RefinedTypeForDataFlowTypeAttribute`, source
  member copies in overload deduplication, smart casts to `Nothing?`, postponed callable-reference
  scopes, indexed `+=` alternatives, inherited defaults of imported object members, contracts on
  accessors, context parameters and `componentN`, explicit backing fields in substitution/intersection
  overrides; runner: text before the first `// FILE:`, kotlin-test and annotations 13.0 on the
  classpath as upstream). Open (13): `OptionalAnnotationClasses.kt` (3; needs
  OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE first), explicit backing fields through smart-cast
  intersections (4), in public inline code of enum entries / anonymous objects (3), function-typed
  backing fields as call targets (2), `suppress/singleError` (runner scores before `@Suppress`).
- Public corpus +3 (spring-petclinic-kotlin, komga, ktor-openapi-tools), all identical. Bugs found
  and fixed: kapt stub tasks were exported as compilations (2,664 false errors on komga), columns
  were bytes instead of UTF-16 units (also in `scripts/probe.sh`), `@param:` use-site target checks
  (REDUNDANT_ANNOTATION_TARGET, INAPPLICABLE_PARAM_TARGET).
- Numbers on a0650866: checkers TP 9,761 / FP 338 over 10,494 (96.7% / 93.0%); body latest TP 7,112
  / FP 2,150 (76.8% / 80.9%); stable TP 6,829 / FP 1,125 (85.9% / 86.0%); everyday corpus verdict
  recall 625/626, diagnostic recall 862/866, 0 false alarms on 239 valid cases, warnings 44/44;
  `cargo test --profile iter --workspace` 6,305 passed, 0 failed; public corpus 6/6 as expected.
- detekt 1.x configs (C3): the plugin exports `detektVersion` per detekt task (from the
  `detekt-cli-<v>.jar` on `detektClasspath`); for 1.x ktrs builds on the vendored 1.23.8 default
  and detekt-formatting configs (`crates/ktrs_lint/src/detekt1/`), runs the ported 2.0 rules under
  their 1.x ids and rule sets (`formatting:`, renames from the two default configs and the migration
  guide), converts thresholds (`>=` vs `>`), applies 1.x suppression aliases, `android`, and fails a
  task on `build.maxIssues`/`weights` instead of severity; three 1.x-only rules warn when active.
  `ktrs lint --detekt-version`. Also fixed: UnusedImport on imports used as a type alias or a nested
  type's qualifier. Against each project's own detekt 1.23.8 (`detektMain`/`detektTest` XML, by
  file:line:col:rule): Exposed detekt 594, ktrs 15,567 -> 2,111 (406 matched, 1,705 extra, 188
  missed); ktor-openapi-tools 20 vs 1,507 -> 69 (10 matched); petclinic 1 vs 2 (1 extra UseOrEmpty);
  same pass/fail on all three (all fail, detekt too). Formatting: 0 findings like detekt-formatting.
  Open, rule behaviour 1.23.8 vs the 2.0 port: NoNameShadowing of implicit `it` (1,528 extra on
  Exposed; 1.23's K1 binding context rarely resolves it on Kotlin 2.3 code), ClassNaming on enum
  entries (61 extra), typed rules UseOrEmpty / UnsafeCallOnNullableType /
  MapGetWithNotNullAssertionOperator / UnnecessaryApply / IgnoredReturnValue (extra), UnreachableCode
  (112) and RedundantSuspendModifier (66) missed (probably K1 failing on 2.3 code; one case checked);
  UnusedImports of a type-aliased annotation (`kotlin.test.Test`: the resolver drops the alias on
  annotation types). `isPrivateToThisInvisibleAccess` not ported.

**Fourth round of 2026-11-17 (lint parity and gates).**
- detekt 1.23.8 per rule: under a 1.x config (marker `ktrs-detekt1` in the effective config) rules
  emulate 1.23.8 where its logic is deterministic: NoNameShadowing (K1's shadowing check: locals
  only, no local-function/anonymous-function/catch/destructured parameters, implicit `it` only by
  direct reference), UnsafeCallOnNullableType (type before smart casts, bare `T` nullable),
  MapGetWithNotNullAssertionOperator (`Map.get` only), DoubleMutabilityForCollection position,
  UnnecessaryAbstractClass, untyped UnusedPrivateProperty, ReturnFromFinally on `Unit`,
  ForbiddenClassName substring match, formatting SpacingAroundColon/Parens (ktlint 0.50). Port bugs
  fixed for 2.x too: ClassNaming, ForbiddenClassName and SuspendFunWithFlowReturnType visited nested
  declarations although detekt's visitors do not call `super` (checked in the 2.0 source; this
  changes 2.x results: **re-check the private reference project before a release**); UnusedImport of
  type-aliased annotation types (`kotlin.test.Test`; the resolver now keeps the alias per file for
  `FileSemantic`). Most remaining differences are not rule logic: detekt 1.23.8 bundles Kotlin
  2.0.21 (K1), which cannot read Kotlin 2.2+ metadata, so on these projects it cannot resolve the
  stdlib or libraries and drops findings (UnreachableCode 111, RedundantSuspendModifier 66 missed by
  ktrs are 1.23 false positives there) or adds them; not emulated (evidence: the same reduced source
  under detekt-cli 1.23.8 with 2.0-metadata vs. 2.3-metadata jars, in the rule tests' comments).
  The plain `detekt` task of these projects reports nothing; all 1.23 findings come from
  `detektMain`/`detektTest`, which `ktrs check` matches.
- Public corpus compares lint too: run.sh's `detekt` step runs every detekt task of the model with
  checkstyle-format reports (`detekt-reports.gradle` records each report file; 1.x `xml`, 2.x
  `checkstyle`), `lint_diff.py` compares by file:line:col and rule, `ci.sh` fails above the budget of
  `projects.tsv` (extra / missed) and retries once when the detekt classpath did not resolve (a
  transient Maven Central "not found" seen on a hosted runner). Now: Exposed detekt 594, ktrs 2,048,
  matched 410, extra 1,638, missed 184; ktor-openapi-tools 20 / 43 / 11 / 32 / 9; petclinic 1 / 2 / 1 /
  1 / 0; detekt 1 / 1 / 0 / 1 / 1 (the missed UnusedImport is a detekt false positive: the import is
  used). Compiler diagnostics unchanged on all six projects.
- Instruction count of a cold `ktrs check` (cachegrind, one thread, detekt project) in the nightly
  corpus job: `scripts/ci/instruction_count.sh`, budget in `scripts/ci/instruction_budget.tsv`:
  33,618,149,374 (iter profile); a second run measured +0.02%, tolerance 3%. P3 is complete.
- Conformance crashes (C5): one shard child of the checker suite aborted (a stack overflow on a
  supertype loop through a substituted dependency class that `breakLoopFor` missed; overflows cannot
  unwind), so 100 cases were never scored. The runner now bisects a crashed chunk down to single
  cases, and every panicking / lost case / per-file internal error is a `CRASH <path>` line in the
  report that the ratchet counts (the checker suite used to drop per-file internal errors silently).
  Fixed: the overflow (supertypes looked up in the root's session first), local classes asking for a
  later sibling's supertypes (`session.rs:572`), released raw arenas of accessors/constructors with
  contracts. Open CRASH lines (checkers 4, body 3, stable 4): PCLA type variables left in declaration
  return types inside the lambda (`class_variance.rs:248`; needs FirTypeVariablesAfterPCLATransformer
  over declaration type refs, write-once return types in ktrs), `builder.rs:360` on
  `lambdaInCallInAnnotation` (kotlinc 2.4.21 fails on it too), `builder.rs:415` in collection-literal
  tests. Now: checkers TP 9,855 / FP 335 over 10,592; body TP 7,118 / FP 2,092; stable TP 6,835 /
  FP 1,067; 6,333 tests passed; public corpus unchanged.
- Stable conformance FP round 2 (51 lines): explicit backing fields (stable since 2.4) through
  smart-cast intersections (`FirOverrideService.compareTo` prefers the property with a field; the field
  lookup stops at intersection overrides), in anonymous objects / local classes / enum entry bodies
  (registered at symbol creation with the field's visibility), as function-typed call targets;
  `x++` in a lambda no longer kills an outer smart cast (increments still raw when the lazy
  assignment analysis is built record nothing: a real false error, `if (c != null) f { c++ }`);
  `where B : T` with an undeclared `B` adds no type parameter (FirTypeConstraintsChecker ported:
  NAME_IN_CONSTRAINT_IS_NOT_A_TYPE_PARAMETER); UNEXPECTED_TRAILING_LAMBDA_ON_A_NEW_LINE; names of
  function-type parameters kept (`(path: String) -> Unit`); smart casts kept on error-resolved
  accesses (INVISIBLE_REFERENCE alone). The body runner scores after `@Suppress`/severities
  (`finish_files`). Open: OptionalAnnotationClasses (needs OptionalAnnotationClassesProvider with the
  OPTIONAL_DECLARATION_USAGE checker), 46 TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR lines that are a
  runner artefact (upstream `tests/` run against `kotlin-stdlib-jvm-minimal-for-test`, not on Maven;
  kotlinc with the real stdlib reports what ktrs reports), `@ParameterName` on source types,
  UNDERSCORE_USAGE_WITHOUT_BACKTICKS; missed: INCONSISTENT_BACKING_FIELD_TYPE for function types.
- Numbers on main after both merges: checkers TP 9,766 / FP 335 over 10,494 (96.7% / 93.1%); body
  latest TP 7,112 / FP 2,099 (77.2% / 80.9%); stable TP 6,829 / FP 1,074 (86.4% / 86.0%); everyday
  corpus verdict recall 629/630, diagnostic recall 868/872, 0 false alarms on 241 valid cases;
  `cargo test --profile iter --workspace` 6,329 passed, 0 failed; public corpus compiler diagnostics
  unchanged on all six projects.

- Checkers batch A (expressions/types, merged 2026-11-18): FirPrivateToThisAccessChecker
  (INVISIBLE_REFERENCE scored as a whole: 313/1/24), SMARTCAST_IMPOSSIBLE scored (164/0/11),
  FirClassLiteralChecker, FirMissingDependencyClass*, FirStandaloneQualifier /
  PropertyAccessTypeArguments, FirCallableReferenceChecker, FirConventionFunctionCallChecker,
  TYPEALIAS_EXPANSION_DEPRECATION*, FirRecursiveProblemChecker (`val a = b; val b = a` was
  accepted), FirSuspendCallChecker remainders, FirTypeAnnotationChecker, FirAnnotationExpressionChecker,
  nullable spreads, lateinit intrinsics, contract placement; `DeprecatedObject()` with an error-level
  deprecation was a false error. Open: API_NOT_AVAILABLE (ktrs ignores the model's `apiVersion`),
  version-requirement deprecations, FirTypeInLhsOfCallableReferenceChecker remainders, NOT_A_CLASS
  (`@T`). The merge exposed a false error in the formerly lost chunk: `kotlin.Array<X>::class`
  (class literal type from the written `lhs.typeArguments`, fixed); also 10 missed
  INVISIBLE_REFERENCE on private companion objects (classObjects/*). Checker suite: expected
  11,516, TP 10,658 (92.5% recall, 96.9% precision); verdicts: false errors 39 of 3,338, misses
  520 -> 484 of 3,800. Everyday corpus 636/637, 876/880, 0 false alarms on 247 valid cases.

Next, in order: lint extras on code detekt 1.23 cannot
analyse are expected to stay (a 1.x project on Kotlin 2.2+ gets K2-correct findings from ktrs: say so
in the docs for users comparing with their detekt); the private reference project (ClassNaming change);
P4 needs the owner.

### Current numbers

Reference machine: 12-core Apple Silicon, 64 GB. "Real project" = a private 12k-file /
2M-line Gradle project (70 modules, 178 compilations). Its full model (all compilations with
classpaths) is exported with the private registry token obtained by Gradle itself through
`gcloud auth application-default`.

| Area | Result |
|---|---|
| Parser vs Kotlin PSI test data | 229/680 identical trees at v2.4.21 (vendored; 781/781 was against an older checkout: upstream now prints e.g. `FUN` where ktrs prints `FUNCTION`) |
| Parse real project (12,344 files) | 0.11 s, 0 syntax errors |
| lint of `detekt` task inputs (11,726 files, detekt+ktlint rules) | 0.7 s, same pass/fail as `./gradlew detekt --auto-correct` |
| `ktrs check --model` (full real project, 178 sessions, 12,498 files incl. KSP/generated sources) | ~8 s end to end, 5.8 GB max RSS (newer revision, 195 compilations / 15.4k files, 2026-11-10: cold 8.35 s, 5.97 GB); **0 errors** (kotlinc: 0); warnings identical to kotlinc's `--rerun-tasks` compile log (1166/1166 positions, none extra); deterministic |
| Real project, newer revision (2026-11-09, `ktrsCheck` from clean, main source sets compiled by kotlinc) | warnings: 879/879 of kotlinc's positions in main source sets; all source sets incl. tests 1265/1265, none extra (after Java enum entry deprecations, DANGEROUS_CHARACTERS, UNUSED_EXPRESSION and checkers over parameter default values). Test source sets: 15 false errors fixed (local functions in implicit-type bodies, class-header `this`) |
| lint of `detektMain` task inputs (type resolution, real project) | ~5-6 s, 4.9 GB (`./gradlew detektMain`: 378 s). All 67 modules against Gradle's SARIF reports (sources, not KSP output, whose order changes between runs): all 3069 findings matched; 2 extra, both in modules where detekt reports "compiler errors found during analysis" (it cannot resolve plugin-generated members such as `serializer()`): 1 UseOrEmpty and 1 UnreachableCode (`throw throw`, reported by kotlinc 2.3.21 `-Wextra` too). Auto-corrected findings are not in detekt's reports |
| Injected errors (4 leaf modules: type errors, warnings, then compilable lint violations) | kotlinc 20/20 diagnostics and detekt 20/20 findings at the same positions (after porting kotlinc's no-warnings-when-errors reporting, release-specific positioning and ambiguity suppression). Edit loop: `gradlew compileKotlin` of the 4 modules 28.5 s, their `detektMain` 45-55 s; `ktrs check` of the whole project 10 s (10.3 s with `--lint-task detektMain`) |
| Experimental JVM headers vs `kotlinc -Xheader-mode` 2.4.21 (public corpus, 34 cases) | 216/223 classes byte-for-byte in decoded ABI + exact `@Metadata`, 29/34 cases; explicit `ktrs headers` command only |
| Diagnostic messages vs kotlinc 2.4.21 | real project 1265/1265 warning texts identical; conformance cases 13,418/14,341 messages identical at kotlinc's positions (see "Diagnostic messages"; pass 7; not re-measured after pass 8) |
| Header-phase conformance (type/import diagnostics) | precision 97.9%, recall 94.3% |
| Body conformance (resolution/inference, latest-LV config, 10,150 tests, 0 aborted) | 2026-11-16 on the reset machine (Kotlin v2.4.21 sparse checkout, scores 8,495 expected): main 4b624d2 TP 6,625 / FP 2,462, after round 4 TP 6,736 / FP 2,510 (precision 72.9%, recall 79.3%); not comparable with the older numbers that follow. Earlier: TP 6,950 / FP 3,963; precision 63.7%, recall 78.6% (pass 6: +2 TP / -49 FP, see below; pass 5: +5 TP / -160 FP, see below; pass 4: +57 TP / -55 FP, see below; CANNOT_INFER_PARAMETER_TYPE reported since 2026-11-09: +734 TP / +386 FP; unstable smart cast scope 2026-11-10: -77 FP; second 2026-11-10 pass: +211 TP / -106 FP; pass 3 (all callable-reference errors, UNSAFE_CALLABLE_REFERENCE scored): +161 TP / +15 FP, see below; real project: 0 false errors) |
| Checker conformance (7,366 tests, 100 aborted as on baseline; upstream implicit language settings honored; positions matched as multisets since pass 6) | 2026-11-16 (reset machine, more factories scored): main 4b624d2 TP 8,133 / FP 534 over 9,020; after round 4 TP 9,158 / FP 565 over 10,112 (precision 94.2%, recall 90.6%; +31 FP all in `tests/headerMode`). Earlier: TP 6,141 / FP 248 over 6,677 expected; precision 96.1%, recall 92.0% (pass 8: +247 TP / -35 FP, 8 factories newly scored, see below; pass 7: +419 TP / -2 FP, 9 factories newly scored, see below; pass 6: +183 TP / +3 FP against 5,292 / 282 under multiset scoring, 17 factories newly scored, see below; pass 5: +4 TP / -6 FP against `444c90c`, which measures 5,289 / 287; pass 4: +16 TP; 2026-11-10 compatibility passes: +56 TP / +3 FP, then +241 TP / +3 FP, then pass 3: +185 TP / -38 FP, see below) |
| Conformance runners | sharded child processes, < 1.4 GB, 13-19 s per suite |
| detekt rules | 134 syntax rules + 93/93 type-resolution rules (all 43 default-active) |
| ktlint wrapper rules | 100/100 |
| Custom rules | YAML pattern rules (`ktrs-rules.yml`) and JS/TS script rules (embedded QuickJS); examples in `docs/examples/ktrs-rules.yml`; real-project typed lint with them: 5.2 s |
| detekt baselines | `Detekt.baseline` files are read (Current/ManuallySuppressedIssues); findings are matched by detekt's baseline id `<rule>:<file name>:<signature>` (port of `Signatures.kt`). On the real project 482/490 baselined findings of a ported plugin rule are filtered; the rest differ in the rule port, not the signature. Creating baselines is not supported |
| detekt plugins | `detektPlugins` jars cannot run; `ktrs check` warns about their active rules that are neither native nor ported as custom rules |

### End-to-end timing on the real project (2026-11-08, fresh clone, warm ~/.gradle caches)

| Step | Time |
|---|---|
| `gradle detekt` (cold daemon / warm `--rerun-tasks`) | 244 s / 261 s |
| `gradle compileKotlin compileTestKotlin compileTestFixturesKotlin` after KSP | 101 s (113 tasks executed) |
| ktrs prerequisites: KSP + generator tasks (deps' compileKotlin from build cache) / model export | 23 s / 6 s |
| `ktrs check` without cache (types + type-resolution `detekt` lint of all tasks) / model export | 6.6 s (64 s CPU on 12 cores, 44 s single-threaded: body resolution 3.85 s, checkers 0.35 s, lint 1.1 s) / 22 s (only when build files change) |
| `ktrs check` with the incremental cache (`build/ktrs/cache/`): cold / unchanged / new unused function in the most widely used module / signature change of a function used by a few compilations / revert | 6.6 s / 0.3 s / 0.56 s (1 of 178 sessions analyzed) / 0.7 s (3 sessions) / 0.7 s. Header-level edits (2026-11-10, 195 sessions): a new class or type alias in the most widely used module 0.7 s (1 session; before: 183 sessions, ~12 s), a new import used in a body 0.7 s (1), a constructor parameter of a data class used by 15 files ~8 s (34 sessions); top-level operator conventions, new packages and Java sources still re-check every dependent |

Project settings: `ktrs.yml` at the project root overrides the detekt configuration for ktrs
(same format) and can exclude files (`excludes`). ktrs lints every detekt task with type
resolution, so typed rules that a project's plain `detekt` task never ran can report existing
violations; on the real project a generated `ktrs.yml` (generated sources excluded, rules with
existing violations disabled) makes `ktrs check` pass like its CI. Rules of detekt plugin jars
(JVM) do not run; port them as custom rules (docs/CUSTOM_RULES.md).

Incremental cache: output and exit code are byte-identical to an uncached run (checked on the
real project: cold, warm, leaf edit, shared-module edit, revert; text and checkstyle). A session
is re-analyzed when its sources or the declarations of a compilation it depends on change
(transitively). `--fix` does not use the lint cache.
Dependents see the declaration-level text of their dependencies split by name (`abi.rs`):
top-level and member functions and properties are visible to a session only when its files
mention their name or a class whose supertypes include their class; members whose text keeps a
body (implicit types, `inline`, `const`, contracts) and annotation arguments of seen
declarations (deprecation messages) make the names they mention visible too. Top-level classes
(headers, constructors, enum entries, nested classes, operator convention and `fun interface`
members) and type aliases are units seen by name: a session sees one when any of its names is
mentioned by its own files or by anything it sees (seen member signatures, seen class headers,
Java sources, kept bodies; a dependency type reaches a dependent only through such text), plus
the subclasses of seen sealed classes (exhaustiveness). A file's package and file annotations,
star imports and imports of operator names are seen with any seen declaration of the file, a
named import only when a seen declaration mentions the imported name or alias. Always visible:
the set of dependency packages, top-level operator conventions and unnamed declarations, Java
sources. Bodies that cannot change declared types are not part of it (`drop_nodes`), so a body
edit re-checks only its own compilation. Per-file summaries are cached in `abi.bin` by content
hash (19.8 MB on the real project, was 10.7 MB). Known blind spot (accepted): a type of a
source compilation reaching a dependent only through a binary jar on its classpath.

KSP needs compiled dependencies: without a build cache hit the KSP step compiles the modules it
depends on. Model export only needs Gradle configuration. ktrs builds disable compilations, jars
and resource copies that already have an output, so generators rerun only when their own sources
change and read the classes on disk (an upstream API change reaches generated code at the next
real build). Through Gradle on the real project (`ktrsCheck`, warm daemon, 2026-11-10, plugin
after the warm-path pass): unchanged 5.5-5.8 s (before: 6.7-7.9 s), a body edit in a leaf module
6.0-6.3 s (before: 7.5-7.9 s); model export and findings identical. Of the unchanged run ~0.8 s
is the project's settings script, ~1.9 s configuring the ~195 projects and building the graph,
~1.2 s executing (ktrs 0.3 s), the rest Gradle start/finish and Develocity. Removed: the
`whenReady` file walks of skipCompiledOutputs (~1.1 s), `ktrsModel` re-parsing and
pretty-printing 23 MB of JSON (~0.8 s), and the per-build source walks of `ktrsModelPart`
(now up to date). Earlier (2026-11-08) numbers: a new `@Single` class in the largest KSP
module 25 s (its `kspKotlin` ~14 s, ktrs 6.4 s: the generated Koin classes change, 25 dependent
sessions are re-analyzed), its revert 11 s; `ktrs check <dir>` directly 0.3-1.5 s.

### Layers (crate → state)

- `ktrs_syntax`: lexer/parser port, done.
- `ktrs_hir_builder`: raw FIR equivalent, done.
- `ktrs_jvm`: jars, jimage (JDK), class files, Kotlin metadata readers; experimental class/metadata/module writers with roundtrip tests.
- `ktrs_java`: Java model from class files and Java sources, done.
- `ktrs_resolve`: sessions/providers, header phases, member scopes + STATUS, Java support,
  library deserialization, inference, calls (tower resolver, PCLA, SAM, ILT ops), body
  resolution, synthetic calls, DFA/CFG, contracts, annotation phases, compiler plugins
  (kotlinx.serialization, all-open, no-arg), checkers (many families). Works end to end;
  compatibility work ongoing.
- `ktrs_lint` + `ktrs_semantic`: engine, detekt/ktlint rules, semantic API, custom rules.
- `ktrs_project`: Gradle model (`dev.ktrs` Gradle plugin, `gradle-plugin/`) → sessions.
  Plugin publishing and three-platform CLI releases are configured in `.github/workflows/release.yml`;
  `ktrsCheck` downloads and SHA-256-verifies the matching private release at execution time.
- `ktrs`: CLI: `check [project-dir]` (type check + lint with type resolution of the exported model;
  `--fix`, `--checkstyle`), `lint <paths>` without a project; Gradle task `ktrsCheck` (plugin `dev.ktrs`).

### Work in progress (`docs/wip/`)

Unfinished changes are kept as patches with notes in `docs/wip/README.md`, never as broken
commits: captured receiver scopes and the partial
checkers runner. Both detekt type-rule patches have been consumed and removed. Apply remaining
patches with `git apply`, then build and test.
