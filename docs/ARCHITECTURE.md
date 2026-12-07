# kestrel architecture

kestrel is a Go reimplementation of the Kotlin K2 compiler frontend (parse → resolve →
diagnose) plus a lint engine, built to type-check and lint large Gradle projects in CI at a
fraction of kotlinc's cost. Code generation stays with the real kotlinc.

Priorities: **performance, compatibility, extensibility**. Compatibility means: same syntax
tree as Kotlin PSI, same resolution/inference results as FIR, same diagnostics as kotlinc
(errors and the warnings a project promotes to errors via `-Xwarning-level=X:error` /
`-Werror`), and detekt/ktlint-compatible lint results.

## Strategy

**Speed is the top priority.** Results must be compatible with kotlinc (same diagnostics on
the same code), but the implementation is free to diverge from upstream wherever a different
design is faster: data layouts, caching, laziness, skipping work whose result cannot change a
diagnostic, specialized fast paths for common shapes, parallel scheduling. Upstream code is
the *specification* of behavior, not a template for structure. Every performance change is
validated against the conformance suites below (no new false positives/negatives) and
profiled on a large real project.

Initial bring-up ported upstream function by function (it is the fastest route to correct
semantics); from here on, profile-driven redesign of hot paths is encouraged.

Compatibility is measured continuously against upstream test data:

| Layer | Upstream source | Conformance suite |
|---|---|---|
| Lexer/parser | compiler/psi/parser | compiler/psi/psi-impl/testData/psi (PSI dumps) |
| Raw HIR | compiler/fir/raw-fir | compiler/fir/raw-fir testData (FIR dumps) |
| Resolution/inference | compiler/fir/resolve, compiler/resolution.common | compiler/testData/diagnostics (`<!DIAG!>` markup) |
| Checkers | compiler/fir/checkers | compiler/testData/diagnostics, tests-spec |
| Binary deps | core/metadata(.jvm), compiler/fir/fir-deserialization, compiler/fir/fir-jvm, java | real jars from Maven |

The test data is vendored, unmodified, in `third_party/kotlin` (upstream paths, pinned commit in
`third_party/kotlin/COMMIT`, refreshed by `scripts/sync_kotlin_testdata.sh`); the tests read it by
default, and `KOTLIN_REPO` points them at another checkout.

The checker suite (`internal/conformance`, `TestCheckersConformance`) runs every case in-process
(`KESTREL_CONFORMANCE_JOBS` cases at once) and compares the result line by line with the committed
report `internal/conformance/testdata/checkers.txt`; the scored diagnostic factories are listed
in `testdata/scored_factories.txt`. The harness shares one library session per (classpath,
language version) across the cases, so binary dependencies are deserialized once.

## Packages

One Go module, `github.com/agatan/kestrel`; `cmd/kestrel` is the executable, everything else is under
`internal/`. (Until 2026-12 this was a Rust workspace; [GO_REWRITE.md](GO_REWRITE.md) maps the
former crates to these packages.)

- `internal/syntax` — lexer (port of Kotlin.flex), PsiBuilder emulation and parser (port of
  KotlinParsing/KotlinExpressionParsing). Output: lossless flat CST whose node kinds
  (`kinds.def`) and shapes are identical to Kotlin PSI; `syntax/ast` adds typed accessors.
- `internal/jvm/...` — classpath (`classpath`, `zip`, `jimage`: jars, directories, the JDK image),
  class file parser (`classfile`), `@kotlin.Metadata` / `.kotlin_module` / `.kotlin_builtins`
  decoding (`metadata`).
- `internal/sema` — semantic model: interned `Name`/`FqName`/`ClassId`, hash-consed types
  (`TypeId`, mirroring `ConeKotlinType`), global symbol tables; `internal/hir` is the HIR (raw
  FIR equivalent).
- `internal/hir/rawbuilder` — CST → HIR (port of PsiRawFirBuilder), with all raw FIR desugarings.
- `internal/java` — Java structure model (port of `load.java.structure`): from class files
  (BinaryJavaClass port) and from Java sources (own JLS parser + java-direct port).
- `internal/resolve/...` — sessions, symbol providers (sources, Kotlin binaries via metadata,
  Java, built-ins), scopes, header phases (`resolver`), call resolution (`calls`), inference
  (`inference`), body resolution and its pipeline (`body`), data flow (`dfa`), checkers
  (`checkers`), compiler plugins (`resolver/plugins*.go`); ports of compiler/fir/* and
  compiler/resolution.common.
- `internal/project` — Gradle model (`dev.kestrel` Gradle plugin export: Kotlin compile
  tasks and detekt tasks) → sessions; the language feature table (`project/data`).
- `internal/lint` — lint engine (detekt config/suppression/reporting semantics), rule ports of
  detekt rule sets and the ktlint wrapper, custom YAML/JS rules.
- `internal/gitbase` — reads files of a git revision (`--base-ref`) for custom rules that
  compare declarations with the base (`lint/base.go`: declaration keys, `new:`/`changed:`).
- `internal/conformance` — reader for upstream diagnostic test data and the conformance runner.
- `internal/check`, `internal/cli` — `check [project-dir]` (type check + lint of the exported
  model, incremental cache) and `lint <paths>` (no project). The model comes from the Gradle task
  `kestrelCheck`/`kestrelModel`.
- `internal/harness` — shared test harness (library jars, project setup) and the
  integration tests, including the everyday-error corpus (`testdata/everyday`).

## Lint configuration (detekt 2 and detekt 1.x)

The rules are ports of detekt 2.0.0-alpha.6 and of its ktlint wrapper (ktlint 1.8). A detekt
task's configuration is read in the dialect of the detekt version the task runs: the Gradle plugin
exports `detektVersion` (the version of the `detekt-cli` jar on the task's `detektClasspath`;
absent in older models, which keep the detekt 2 reading).

- detekt 2 (`internal/lint/default_config.yml`): the 2.0.0-alpha.6 default config below the user config with
  `buildUponDefaultConfig`, the ktlint wrapper as rule set `ktlint`; the build fails on findings of
  severity `error`.
- detekt 2.0.0-alpha.7 and later 2.x (`detekt2alpha7.go`): the alpha.7 default configs
  (`detekt2_alpha7_default_config.yml`, `detekt2_alpha7_ktlint_wrapper_config.yml`) over the same
  ported rules. alpha.7 moved rules of style, performance and potential-bugs into the new rule set
  `standard-library` (they run, are configured and reported there), switched rules on
  (`UnusedImport`, `ErrorUsageWithThrowable`, ...) and `ktlint:NoUnusedImports` off, raised
  `maxDestructuringEntries` to 5, made `UnusedParameter` a type-resolution rule (the plain
  `detekt` task skips it), renamed `ContextReceiverListWrapping` to `ContextParameterListWrapping`,
  dropped `ConditionWrapping`, and dropped the per-rule `autoCorrect` setting (ktlint rules always
  correct under auto-correction). Its shaded ktlint is unchanged. Its new rules are not ported:
  when active, `kestrel check` and `kestrel lint` warn and do not check them.
- detekt 1.x (`detekt1.go`): the default config of 1.23.8 (`detekt1_default_config.yml`), plus the
  `formatting` rule set of `detekt1_formatting_config.yml` when `detekt-formatting` is on the
  task's plugin classpath (without it no formatting rule runs, as in detekt 1.x). The ported rules
  run under their 1.x ids and rule sets (`formatting:ArgumentListWrapping`,
  `style:UnusedPrivateMember`, `style:UnnecessaryAbstractClass` for the two rules 2.0 split it
  into, ...), so findings, `@Suppress`, baselines and config keys keep the 1.x names; the 1.x
  threshold parameters (`threshold`, `functionThreshold`, `thresholdInFiles`, ..., reported at
  `>=`) are translated to the 2.0 `allowed...` ones (reported at `>`); `android: true` of
  `formatting` selects the `android_studio` code style; the 1.x rule classes' default aliases
  apply. The build fails when the weighted number of findings of a task exceeds `build.maxIssues`
  (`build.weights`, `build.excludeCorrectable`). 1.x rules that detekt 2 removed
  (`PreferToOverPairSyntax`, `UnnecessaryAnnotationUseSiteTarget`,
  `formatting:DiscouragedCommentLocation`) are not implemented: when active, `kestrel check` warns
  once and does not check them. Where a 1.23.8 rule (or ktlint 0.50 under `formatting`) behaves
  differently from the ported 2.0 rule and is deterministic about it, the port emulates 1.23.8
  under a 1.x config: `Detekt1EffectiveConfig` puts the marker `kestrel-detekt1` in the config,
  rules ask `emulatesDetekt1(config)` (NoNameShadowing with K1's NAME_SHADOWING,
  UnsafeCallOnNullableType, MapGetWithNotNullAssertionOperator, DoubleMutabilityForCollection,
  UnnecessaryAbstractClass, the untyped UnusedPrivateProperty, ReturnFromFinally,
  ForbiddenClassName, formatting SpacingAroundColon / SpacingAroundParens). Not emulated: what
  1.23.8 misses or adds because its Kotlin 2.0.21 compiler (K1) cannot read the classpath
  (libraries and stdlib of Kotlin 2.2+, metadata > 2.1), does not apply compiler plugins
  (all-open) or treats JSpecify annotations as warnings.

`kestrel lint` with `builtinRules: [detekt-1.x]` reads the rule configuration the same way (with
detekt-formatting); `detekt-2.0-alpha.7` selects the alpha.7 defaults (the default is alpha.6).
The legacy `--detekt-version` flag and `detektVersion` key select the same dialects.

What a user of detekt 1.x sees: on a project compiled with Kotlin 2.2 or newer, detekt 1.23.8 cannot
resolve the stdlib or any library, so its type-resolution rules (`detektMain`/`detektTest`) skip
findings that need those types and report some wrong ones (UnreachableCode and
RedundantSuspendModifier after calls it cannot resolve); its plain `detekt` task runs no
type-resolution rule at all. `kestrel check` resolves everything and therefore reports more
type-resolution findings than the project's detekt (on the public corpus: Exposed 1,638 extra and 184
missed of 594, ktor-openapi-tools 32 / 9 of 20; `scripts/public_corpus/projects.tsv`). Those
differences are detekt 1.23's analysis gaps, not configuration differences; a project that wants
its current pass/fail disables those rules for kestrel in `.kestrel/config.yml` (a detekt baseline does not help:
detekt 1.23 never reported these findings, and kestrel reads baselines but does not create them).

## Global data model

- Everything interned or allocated in global tables lives for the whole process (batch tool);
  handles are `uint32` ids. This removes lifetime plumbing
  from ported algorithms (FIR shares immutable objects the same way).
- Types are hash-consed (`TypeId` equality is structural equality incl. attributes, except
  error/captured types which carry a unique id, as FIR uses identity for them). Type variable
  and stub types without attributes are encoded in the id itself (tags 0x1 and 0x2 of the
  upper four bits, `internal/sema/typeid.go`) and never take a slot of the table; `Intern`
  encodes whatever can be encoded, so equality stays id equality. Read them through the
  accessors (`Kind`, `TypeVar`, `Stub`, `Attrs`): `Data` of an encoded id is a heap copy.
- Classifiers inside types are `ClassId`s (FIR lookup tags), so constructing types never
  loads symbols.
- Raw HIR is immutable and shared. Each non-local executable body is a separate arena;
  resolution produces resolved copies/side tables per body. This allows any thread to
  resolve any body (e.g. to compute an implicit return type) without locking the file.
  Each resolution clones the raw arena (`WithPrivateBody`) and the published copy is kept in
  the body phase (`FileBodies`) as long as the phase lives, which is until the typed lint of
  `kestrel check` is done. In the pipelined check a file's function, constructor and anonymous
  initializer bodies, raw and resolved, are released once its checkers and typed lint ran;
  the bodies other files read later stay, readers hold a lease (`AcquireBody`), and a
  released body read again panics (`internal/resolve/body/evict.go`).
- The calls, constraint systems and flows a transformer makes come from slabs it takes from
  a free list and resets after each top-level declaration and when it is done
  (`internal/resolve/body/arenas.go`): nothing may keep a pointer to them past that
  (`KESTREL_ARENA_POISON=1` checks it).

## Pipeline (mirrors FirResolvePhase)

1. Load project model (Gradle plugin `dev.kestrel` in `gradle-plugin/`; cached by hash of
   build files). One *module session* per Kotlin compilation (main, test, testFixtures...)
   with its sources, classpath, friend paths, language settings, plugins. Classpath entries
   that are outputs of another compilation are replaced by that compilation's source session
   (we analyze the whole project from source). The model lists them per compilation
   (`outputs`: the files its source set's compile, resources and jar tasks produce, taken from
   Gradle's task model, never guessed from file names); they need not exist. Every other
   classpath entry is read as a binary, so the Gradle plugin builds those that tasks of the
   build produce (shadow or repackaged jars, jars of generated classes, plain Java projects:
   `ClasspathArtifacts.groovy`) before the check; nothing else is compiled for the check.
2. Parse + raw HIR build: parallel per file.
3. Symbol index: package → top-level classifiers/callables per session.
4. SUPERTYPES / TYPES / STATUS: header resolution, parallel per file; classifier lookups only.
5. IMPLICIT_TYPES_BODY_RESOLVE: implicit return/property types computed on demand with
   recursion detection.
6. BODY_RESOLVE: parallel per file; tower resolution, inference, DFA/smart casts.
7. Checkers + lint rules: parallel per file over resolved bodies.

Parallelism uses goroutines at file granularity. Results are deterministic: diagnostics are sorted
by (file, offset, id) before output.

`kestrel check` is incremental (`internal/check`: `check.go`, `cache.go`; cache in
`<project>/build/kestrel/cache/`): each session has a fingerprint (kestrel executable, JDK image,
compilation settings, source contents, binary classpath contents, and what it can see of the declarations of its dependencies and
friends, transitively: members, classes, type aliases and imports by the names it mentions,
`abi.go`), and each linted file a key (task group settings incl.
config and custom-rule file contents, file content, and in type-resolution groups the
fingerprints of the sessions containing it). Only sessions without a cached report, or
containing files without a cached lint result, are analyzed: the project is restricted to them
and their dependencies, STATUS/IMPLICIT_TYPES run over all of it and BODY_RESOLVE + checkers
only over the analyzed sessions (`body.RunFor`). Fresh and cached results are
merged in a full run's order, so the output is byte-identical to an uncached run. Every key is
of contents, never of file metadata or of the JDK's or executable's location, so a cache restored
on another machine (CI with `actions/cache`) hits when the contents are the same. Jars are keyed
by their entries' names and uncompressed contents (a jar repacked with new entry times keeps its
key), class directories by their files' relative paths and contents. `files.json` memoizes
content keys: a source's while its metadata (inode, size, mtime, ctime) is unchanged, a jar's,
class directory's, executable's or JDK image's while the size and mtime of its files are
unchanged, in both cases only when the metadata was older than 2 s when the path was hashed.
The memo also records the previous content of every path, which `--explain-cache` compares with
to name the changed files; `types.json` keeps each session's inputs (environment, settings,
classpath, sources, exports, upstream) as separate keys for the same purpose.

## Compiler plugins and generated sources

Compiler plugins that change declarations at the FIR level are emulated in
`internal/resolve/resolver` (`plugins*.go`, a port of the FIR extension points they use: declaration generation,
status transformers, annotation predicates). A session registers them from the plugins found on
its compilation's plugin classpath and their `plugin:<id>:<option>=<value>` options:
kotlinx.serialization (generated companions, `serializer()`, `$serializer`), all-open with its
presets (kotlin-spring, kotlin-jpa, ...). Generated declarations are produced between IMPORTS
and SUPERTYPES and are visible through the declared/nested scopes and the session provider.
no-arg's frontend constructor is `@Deprecated(HIDDEN)` and therefore not generated.

KSP-generated sources (e.g. the `module` extensions of Koin annotations) are not emulated: kestrel
reads them from disk. KSP adds `build/generated/ksp/<sourceSet>/{kotlin,java}` to the compile
task's sources, but the task's file list contains them only after `ksp<SourceSet>Kotlin` ran.
The model export therefore records these directories (`kspOutputDirs`) for projects applying
`com.google.devtools.ksp`, and kestrel lists their files every time it loads the model.

The same holds for the hand-written sources: a compilation's and a detekt task's `sources` are
the files at export time, so a file added, removed or renamed afterwards would make a cached model
stale. The export also records `sourceRoots` (a directory and the extensions listed there:
`.kt` for Kotlin compilations, `.java` for their Java sources, `.kt`/`.kts` for detekt tasks),
only for a source directory of the project's Java or Kotlin source sets whose patterns and the
task's kestrel can replay (includes that select extensions; excludes of whole directory names,
`**/NAME/**`, exported as `excludeDirs`), so that a filter matching no file today still applies
to later files, and only when its listing at export time gives exactly the task's files there.
Any other pattern keeps the static list. When it loads the model, kestrel replaces the files under
those roots by a fresh listing (Gradle's default excludes such as `.git` and `.#*` skipped; links
followed, every alias of a directory listed, a link back into the current path not) and keeps
the other files of `sources`.
Models without `sourceRoots` (older plugins) use `sources` as they are.

The `kestrel` CLI never starts Gradle or KSP itself, and `kestrel check` has no option to generate
sources. Generation is the job of the Gradle task: `./gradlew kestrelCheck` runs the source
generators (the build dependencies of the compile tasks' sources, KSP included) before it exports
the model and calls `kestrel check`; `-Pkestrel.skipGenerators` skips them. After an edit that changes
what KSP generates, re-run `kestrelCheck` (or the `ksp<SourceSet>Kotlin` task); `kestrel check` alone
reads whatever generated files are on disk, and references to declarations that were never
generated are reported as unresolved, as kotlinc would without KSP.

## Experimental JVM declaration headers (removed)

The former Rust implementation had an experimental `kestrel headers` command that wrote JVM
declaration headers (class files as kotlinc `-Xheader-mode` writes them) for the Gradle plugin's
`experimentalHeaders` mode. The Go implementation does not have it: `kestrel headers` fails with an
error. Its design and conformance numbers are in [HISTORY.md](HISTORY.md) and in git history
before the cutover.

