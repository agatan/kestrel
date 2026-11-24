# ktrs architecture

ktrs is a Rust reimplementation of the Kotlin K2 compiler frontend (parse → resolve →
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
default, and `KOTLIN_REPO` points them at another checkout. Scripts that read upstream compiler
sources (e.g. `scripts/checker_coverage.py`) still need a full checkout at
`~/repos/src/github.com/JetBrains/kotlin` or `KOTLIN_REPO`.

The diagnostic suites (`crates/ktrs_resolve/tests/conformance_{header,body,checkers}.rs`) run
their cases in child processes (`ktrs_conformance::shard`: `KTRS_CONFORMANCE_CHUNK` cases per
child, `KTRS_CONFORMANCE_JOBS` children at once), because resolved projects are leaked by
design; the in-memory harness shares one library session per (classpath, language version)
across the projects of a process, so binary dependencies are deserialized once per child.

## Crates

- `ktrs_syntax` — lexer (port of Kotlin.flex), PsiBuilder emulation and parser (port of
  KotlinParsing/KotlinExpressionParsing). Output: lossless flat CST (`SyntaxTree`) whose node
  kinds and shapes are identical to Kotlin PSI.
- `ktrs_jvm` — classpath (mmap'd jars, directories), class file parser, Java generic
  signatures, `@kotlin.Metadata` / `.kotlin_module` / `.kotlin_builtins` decoding.
- `ktrs_sema` — semantic model: interned `Name`/`FqName`/`ClassId`, hash-consed types
  (`TypeId`, mirroring `ConeKotlinType`), global symbol arenas, HIR (raw FIR equivalent).
- `ktrs_hir_builder` — CST → HIR (port of PsiRawFirBuilder), with all raw FIR desugarings.
- `ktrs_java` — Java structure model (port of `load.java.structure`): from class files
  (BinaryJavaClass port) and from Java sources (own JLS parser + java-direct port).
- `ktrs_resolve` — sessions, symbol providers (sources, Kotlin binaries via metadata, Java,
  built-ins), scopes, header phases, inference, body resolution (ports of compiler/fir/*,
  compiler/resolution.common). `driver.rs` runs the pipeline.
- `ktrs_project` — Gradle model (`dev.ktrs` Gradle plugin export: Kotlin compile
  tasks and detekt tasks) → sessions.
- `ktrs_lint` — lint engine (detekt config/suppression/reporting semantics) and rule ports of
  detekt rule sets and the ktlint wrapper.
- `ktrs_conformance` — reader for upstream diagnostic test data; sharded conformance runs.
- `ktrs` — CLI: `check [project-dir]` (type check + lint of the exported model), `lint <paths>`
  (no project), `headers` (experimental). The model comes from the Gradle task `ktrsCheck`/`ktrsModel`.

## Lint configuration (detekt 2 and detekt 1.x)

The rules are ports of detekt 2.0.0-alpha.6 and of its ktlint wrapper (ktlint 1.8). A detekt
task's configuration is read in the dialect of the detekt version the task runs: the Gradle plugin
exports `detektVersion` (the version of the `detekt-cli` jar on the task's `detektClasspath`;
absent in older models, which keep the detekt 2 reading).

- detekt 2 (`default_config.rs`): the 2.0.0-alpha.6 default config below the user config with
  `buildUponDefaultConfig`, the ktlint wrapper as rule set `ktlint`; the build fails on findings of
  severity `error`.
- detekt 1.x (`detekt1.rs`): the default config of 1.23.8 (`detekt1/default_config.yml`), plus the
  `formatting` rule set of `detekt1/formatting_config.yml` when `detekt-formatting` is on the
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
  `formatting:DiscouragedCommentLocation`) are not implemented: when active, `ktrs check` warns
  once and does not check them. Where a 1.23.8 rule (or ktlint 0.50 under `formatting`) behaves
  differently from the ported 2.0 rule and is deterministic about it, the port emulates 1.23.8
  under a 1.x config: `detekt1::effective_config` puts the marker `ktrs-detekt1` in the config,
  rules ask `detekt1::emulates_1x(config)` (NoNameShadowing with K1's NAME_SHADOWING,
  UnsafeCallOnNullableType, MapGetWithNotNullAssertionOperator, DoubleMutabilityForCollection,
  UnnecessaryAbstractClass, the untyped UnusedPrivateProperty, ReturnFromFinally,
  ForbiddenClassName, formatting SpacingAroundColon / SpacingAroundParens). Not emulated: what
  1.23.8 misses or adds because its Kotlin 2.0.21 compiler (K1) cannot read the classpath
  (libraries and stdlib of Kotlin 2.2+, metadata > 2.1), does not apply compiler plugins
  (all-open) or treats JSpecify annotations as warnings.

`ktrs lint --detekt-version 1.23.8` reads `--config` the same way (with detekt-formatting).

What a user of detekt 1.x sees: on a project compiled with Kotlin 2.2 or newer, detekt 1.23.8 cannot
resolve the stdlib or any library, so its type-resolution rules (`detektMain`/`detektTest`) skip
findings that need those types and report some wrong ones (UnreachableCode and
RedundantSuspendModifier after calls it cannot resolve); its plain `detekt` task runs no
type-resolution rule at all. `ktrs check` resolves everything and therefore reports more
type-resolution findings than the project's detekt (on the public corpus: Exposed 1,638 extra and 184
missed of 594, ktor-openapi-tools 32 / 9 of 20; `scripts/public_corpus/projects.tsv`). Those
differences are detekt 1.23's analysis gaps, not configuration differences; a project that wants
its current pass/fail disables those rules for ktrs in `ktrs.yml` (a detekt baseline does not help:
detekt 1.23 never reported these findings, and ktrs reads baselines but does not create them).

## Global data model

- Everything interned or allocated in global arenas lives for the whole process (batch tool);
  handles are `u32` ids and data is reachable as `&'static`. This removes lifetime plumbing
  from ported algorithms (FIR shares immutable objects the same way).
- Types are hash-consed (`TypeId` equality is structural equality incl. attributes, except
  error/captured types which carry a unique id, as FIR uses identity for them).
- Classifiers inside types are `ClassId`s (FIR lookup tags), so constructing types never
  loads symbols.
- Raw HIR is immutable and shared. Each non-local executable body is a separate arena;
  resolution produces resolved copies/side tables per body. This allows any thread to
  resolve any body (e.g. to compute an implicit return type) without locking the file.
  When a file's BODY_RESOLVE task ends, the raw arenas of its published bodies are released
  (`RawBodies`), except those raw HIR is still read from on demand (annotation arguments,
  `const val` initializers, parameter defaults, functions with contracts); the copies would
  otherwise be the largest duplicate in memory (~8% of a cold check's peak RSS).

## Pipeline (mirrors FirResolvePhase)

1. Load project model (Gradle plugin `dev.ktrs` in `gradle-plugin/`; cached by hash of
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

Parallelism uses rayon at file granularity. Results are deterministic: diagnostics are sorted
by (file, offset, id) before output.

`ktrs check` is incremental (`crates/ktrs/src/check.rs`, `cache.rs`; cache in
`<project>/build/ktrs/cache/`): each session has a fingerprint (ktrs executable, JDK image,
compilation settings, source contents, binary classpath metadata, and what it can see of the declarations of its dependencies and
friends, transitively: members, classes, type aliases and imports by the names it mentions,
`abi.rs`), and each linted file a key (task group settings incl.
config and custom-rule file contents, file content, and in type-resolution groups the
fingerprints of the sessions containing it). Only sessions without a cached report, or
containing files without a cached lint result, are analyzed: the project is restricted to them
and their dependencies, STATUS/IMPLICIT_TYPES run over all of it and BODY_RESOLVE + checkers
only over the analyzed sessions (`body::pipeline::run_for`). Fresh and cached results are
merged in a full run's order, so the output is byte-identical to an uncached run. Source
content hashes are reused while a file's metadata (inode, size, mtime, ctime) is unchanged and
was older than 2 s when the file was read.

## Compiler plugins and generated sources

Compiler plugins that change declarations at the FIR level are emulated in
`ktrs_resolve::plugins` (a port of the FIR extension points they use: declaration generation,
status transformers, annotation predicates). A session registers them from the plugins found on
its compilation's plugin classpath and their `plugin:<id>:<option>=<value>` options:
kotlinx.serialization (generated companions, `serializer()`, `$serializer`), all-open with its
presets (kotlin-spring, kotlin-jpa, ...). Generated declarations are produced between IMPORTS
and SUPERTYPES and are visible through the declared/nested scopes and the session provider.
no-arg's frontend constructor is `@Deprecated(HIDDEN)` and therefore not generated.

KSP-generated sources (e.g. the `module` extensions of Koin annotations) are not emulated: ktrs
reads them from disk. KSP adds `build/generated/ksp/<sourceSet>/{kotlin,java}` to the compile
task's sources, but the task's file list contains them only after `ksp<SourceSet>Kotlin` ran.
The model export therefore records these directories (`kspOutputDirs`) for projects applying
`com.google.devtools.ksp`, and ktrs lists their files every time it loads the model.

The `ktrs` CLI never starts Gradle or KSP itself, and `ktrs check` has no option to generate
sources. Generation is the job of the Gradle task: `./gradlew ktrsCheck` runs the source
generators (the build dependencies of the compile tasks' sources, KSP included) before it exports
the model and calls `ktrs check`; `-Pktrs.skipGenerators` skips them. After an edit that changes
what KSP generates, re-run `ktrsCheck` (or the `ksp<SourceSet>Kotlin` task); `ktrs check` alone
reads whatever generated files are on disk, and references to declarations that were never
generated are reported as unresolved, as kotlinc would without KSP.

## Experimental JVM declaration headers

`ktrs headers --compilation <input> [--task :module:compileKotlin] --out <dir>` is an explicit,
experimental opt-in; `check` does not use it, and the Gradle plugin only with
`experimentalHeaders` (`KtrsHeaders.groovy`: per-compilation `ktrsHeaders<compileTask>` tasks;
KSP2 `libraries` are rewired to header directories, replacing the compile/jar task
dependencies, so upstream compilations stay out of the task graph). `<input>` is an exported
model plus a full task path, a single JSON `Compilation` (sources, libraries/classpath,
friend paths, module name, language/API version, JVM target, opt-ins, free args), or a kotlinc
argument file. Inputs are explicit (a per-compilation Gradle task passes upstream header
directories on the classpath); unsupported compiler options and plugins fail before any output.

Pipeline: parse, header phases, STATUS and implicit-type resolution (bodies only where they
determine declaration types or delegates), then `ktrs_resolve::headers` converts symbols to
class files (`headers.rs`; `headers_signature.rs` for generic signatures and wildcard modes,
`headers_annotations.rs` for annotation routing/retention, `headers_bridges.rs` for bridges,
inherited interface defaults and return-value status, `headers_value.rs` for value classes,
`headers_inline.rs` for inline-class unboxing and `-<hash>` name mangling,
`headers_enum_entries.rs` for `Enum$ENTRY` classes). Compiler plugins: all-open via the STATUS
phase, no-arg as the emitted hidden constructor; any other plugin is rejected by the CLI.
Concrete methods get throwing stubs. Byte-level writers live in `ktrs_jvm` beside the readers
(`classfile::writer`, `metadata::writer`, the `.kotlin_module` writer). Metadata d2 order is
kotlinc's: `metadata::intern_order` rebuilds the string table from the finished protobuf in
FirElementSerializer's interning order, using the declaration order the emitter records
(header mode serializes private members and Any fake overrides after declared ones).

Output is staged and replaces the directory only on success; `.ktrs-headers.json` records
ownership so stale classes are removed and unrelated files are never overwritten.

`crates/ktrs/tests/headers_conformance.rs` is the ignored oracle against Kotlin 2.4.21
`-Xheader-mode` (numbers and gaps: the headers sections of [HISTORY.md](HISTORY.md)).
