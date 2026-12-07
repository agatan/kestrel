# kestrel status (single snapshot)

Last updated: 2026-12-07 (v0.3.2: check cache keys are content hashes (format 2): jars by entry contents, class directories, the executable and the JDK image by content, memoized in `files.json` by size and mtime, so a cache restored on a CI runner hits; `kestrel check --explain-cache`; HISTORY.md "Content-hash check cache". Before: v0.3.1: the check cache is `build/kestrel/cache`; release `.sha256` files in `sha256sum` format; the typed-lint timing line names the window it measures. Before: renamed ktrs -> kestrel: module `github.com/agatan/kestrel`, `cmd/kestrel`, `kestrel.yml`/`kestrel-rules.yml`, `build/kestrel/`, `kestrel:std`, `KESTREL_*`, Gradle plugin `dev.kestrel` (`kestrelModel`/`kestrelCheck`, `-Pkestrel.*`); agent skill `skills/kestrel-rules/`; GitHub repository rename and the first `kestrel-*` release archives pending; HISTORY.md "Rename to kestrel". Before: built-in detekt/ktlint rules opt-in (`builtinRules` of kestrel.yml, `--builtin-rules`, `--custom-only`; custom rules alone by default, typed ones on compilations without detekt tasks), `--write-baseline` (kestrel's line-independent JSON format, detekt XML for `.xml`), `--fail-on-stale-baseline`; HISTORY.md "Custom rules by default, baselines". Before: CLI polish: `kestrel lint` rejects unknown options and missing paths, `kestrel check` exits 2 without a JDK (`--jdk-home`), script rules take `aliases`, `kestrel lint` two-phase `entry.module` is the nearest build directory; custom-rule extensions merged: auto-fixes `fix:`/`ctx.fix`, script modules and `kestrel:std`, comments/KDoc/`ctx.file`/`extends:`, declaration and literal predicates, typed API (receiver kinds, class shape, `whenInfo`), two-phase cross-file rules, `--base-ref` with `new:`/`changed:`/`ctx.base`; CUSTOM_RULES.md, HISTORY.md "2026-12-07"). 2026-12-06: CI readiness (HISTORY.md). Cutover 2026-12-02: the Go implementation is the only one (HISTORY.md, "2026-12-02: cutover").
strategy, measured health, plan, known gaps. At most 200 lines (see "Maintenance Rules").
Dated logs, old number tables and the 2026-11-24 handover are in [HISTORY.md](HISTORY.md)
(last section: the previous 1,240-line STATUS.md, verbatim). Usage: [../README.md](../README.md).
Design: [ARCHITECTURE.md](ARCHITECTURE.md). Working rules: [DEVELOPMENT.md](DEVELOPMENT.md).
Rules: [CUSTOM_RULES.md](CUSTOM_RULES.md), [EXTENSIBILITY.md](EXTENSIBILITY.md).

## 1. Mission & Contract

A Go reimplementation of the Kotlin K2 frontend (diagnostics only, no code generation) plus a
detekt/ktlint-compatible linter with type resolution and custom rules (YAML patterns, JS/TS
scripts with shared modules, `kestrel:std` and two-phase cross-file rules, no build). Until 2026-12-02 it was a Rust workspace; the Go port replaced it. kotlinc still builds the artifacts; kestrel is the fast answer to "does
this change compile and lint cleanly?" for the inner loop (people and coding agents) and CI.

**Contract.** On a large real Gradle project the verdict of `kestrel check` equals the verdict of
`compileKotlin` + `detekt`, in both directions, and arrives fast end to end.

| # | Property | Meaning | Headline metric |
|---|---|---|---|
| C1 | No false alarms | code kotlinc/detekt accept is accepted | false errors, extra/missing warnings on real code bases |
| C2 | No missed failures | code kotlinc/detekt reject is rejected | verdict recall on rejected files/changes |
| C3 | Lint parity | same findings as detekt/ktlint and the project's own rules | findings diff against Gradle detekt |
| C4 | End-to-end speed | wall time of the whole command a user or CI job runs, prerequisites included | inner loop, CI lint job, CI typed check |
| C5 | Robustness | a kestrel failure is never a silent pass | internal errors exit 2, deterministic output |

Priority when they conflict: C1 (a false error blocks people) > C2 > C4. Owner's direction
(2026-11-17): kotlinc compatibility (C1, C2, kotlinc's warnings) first; detekt parity (C3) is low
priority and lint differences in CI are reported, not blocking.

## 2. Current Strategy & Non-Goals (plan A: field use and soundness)

The upstream checker suite is at FP 3 / FN 2 lines, all environment items (see section 3); what
remains is frozen as a goal. Work is pulled by
real projects: **fix what a real project hits, nothing else.** A conformance line is worked on
only when a real project (public corpus, shadow run, user report) reproduces it, and the fix
comes with a case in `testdata/everyday/` or a corpus entry.

Non-Goals (until this section says otherwise):
- Clearing the remaining upstream-test lines (missed errors, FP/FN baselines) for their own sake.
- Kotlin 2.5+ and other experimental-feature behaviour (collection literals, context-sensitive
  resolution, PCLA corner cases, EagerLambdaAnalysis): kestrel follows kotlinc 2.4.21.
- Porting new detekt rules (134 syntax + 93 typed + 100 ktlint wrapper rules are ported; add a
  rule only when a project needs it, as a custom rule where possible).
- A resident daemon or an LSP server.
- Experimental JVM headers (`kestrel headers`): removed with the Rust implementation; not planned
  before shadow-run numbers show the end-to-end time needs them.
- Message-text parity beyond what the corpora show; micro-optimizations under 3% of cold time.

## 3. Verified Health Snapshot

One table, latest value per measure. "Verified" means counted or run on the stated tree.

| Measure | Value | Tree / date | How |
|---|---|---|---|
| Checker suite (kotlinc 2.4.21 test data, 9,145 cases) | FP 3, FN 2, CRASH 0, VERDICT 0: the JDK 8 DEPRECATION FP and the kotlinc CLI SYNTAX pair (environment items, GO_REWRITE.md Phase 11 part 10) | cutover tree, 2026-12-02 | `KESTREL_CONFORMANCE=1 go test ./internal/conformance` (**verified**) |
| Tests | `go test ./...`, `-race` on the parallel checks: all pass without a Rust toolchain | cutover tree, 2026-12-02 | `KESTREL_REQUIRE_ENV=1 go test ./...` (**verified**) |
| Everyday corpus (kotlinc 2.4.21 expectations) | verdict recall 776/779; diagnostic recall 1,194/1,202; **0 false alarms on 384 valid cases**; warnings in valid cases 86/86, 0 extra; the 3 misses are `module-info.java` cases (Java modules unsupported) | cutover tree, 2026-12-02 | `TestEverydayCorpus` (**verified**) |
| Lint goldens | 6,818 rule-test snippets (reports, checkstyle, `--auto-correct`), 4,522 typed snippets, the corpora under 12 configurations, the `kestrel check` lint project: identical to the Rust kestrel at the cutover apart from logged deviations, pinned since | cutover tree, 2026-12-02 | `internal/harness` `TestLint*`, `internal/check` `TestCheckLint` |
| Public corpus, 6 projects | full `kestrel check` (type check + lint) identical to the Rust kestrel on 6/6 (text, JSON, checkstyle, cached, `--fix`), whose compiler diagnostics matched kotlinc (Exposed: 0 errors, 516/516 warnings at kotlinc's positions) | Phase 13 part 16, 2026-12-02 | `scripts/public_corpus/`, GO_REWRITE.md |
| Private reference project (~195 compilations, 15.4k files, one KSP processor) | 0 errors; 1,297/1,297 warnings identical to kotlinc, none extra (Rust kestrel) | before 2026-11-16 | not re-run since (see warnings) |
| C3 lint (private project, typed, vs Gradle `detektMain`) | 3,069/3,069 findings, 2 extra (Rust kestrel); public projects differ in rule behaviour (most differences are detekt 1.23's K1 failing on Kotlin 2.2+ code) | 2026-11-10 / 2026-11-17 | `scripts/public_corpus/` lint step |
| C4 speed, cold `kestrel check` (release build, 12 threads) | pilot 0.40 s, Exposed 0.60 s, komga 0.41 s (the Rust kestrel: 0.35 / 0.49 / 0.42 s); unchanged and body edit at the Rust kestrel's numbers (pilot 0.01 s, 0.07 s) | Phase 13 parts 12-16, 2026-12-02 | `scripts/perf/`, GO_REWRITE.md |
| C4 speed, end to end (private project through Gradle) | `kestrel check` cold 8-9 s; unchanged 0.3 s; body edit 0.7 s; `kestrelCheck` clean checkout without build cache 4 min 34 s, of which kestrel is 9 s (Rust kestrel) | 2026-11-10 | by hand |
| CI (`.github/workflows/`) | No automatic trigger: `ci.yml` (Go: vet, build, tests, race, Gradle plugin, checker conformance, optional public corpus) runs by hand or as the release gate; `release.yml` runs by hand on a tag | 2026-12-02 | the workflows' `on:` |
| Latest release | **v0.3.0 (2026-12-07)**, the first Go release; v0.3.1 (cache directory `build/kestrel/cache`, `sha256sum -c` checksum files); v0.3.2 prepared (content-hash check cache, `--explain-cache`), tag not yet pushed | 2026-12-07 | `gh release list` |

**Unverified / Drift Warnings (say so before relying on any row above):**
- The private reference project was last checked before 2026-11-16, with the Rust kestrel, and is
  not on the machine. C1 and C3 on that project are unverified for the Go implementation.
- The public corpus rows compare with the Rust kestrel (identical) and with the kotlinc logs of
  2026-11-17; the fresh Gradle model / kotlinc / detekt steps were not re-run with the Go kestrel.
- Gone with the Rust implementation (no Go counterpart): the header and body conformance suites
  and their baselines, the mutants harness, `kestrel headers`. The instruction budget
  (`scripts/ci/instruction_budget.tsv`) has no Go budgets yet: set them from a first CI run.
- About 190 upstream tests are skipped by runner modes kestrel does not model (ContextSensitive-
  ResolutionUsingExpectedType, EagerLambdaAnalysis, ExplicitContextArguments, `tests/headerMode`,
  IDE_MODE). The suite prints the reasons.

## 4. Active Plan & Next Tasks

**Go implementation (owner, 2026-11-30: compatibility and performance first; cutover
2026-12-02).** The Go port replaced the Rust crates; the compatibility baseline is upstream
(kotlinc, detekt, ktlint). Its log, design rules and the deviations R1-R109 from the former Rust
kestrel: [GO_REWRITE.md](GO_REWRITE.md). Open performance work: the cold `kestrel check` is 0.95-1.2x
the former Rust kestrel; the gap is body resolution and checker CPU (GO_REWRITE.md, Phase 13).
The zero-base plan (GO_REWRITE.md, "Zero-base plan"; phases P0-P7, each byte-identical through
`scripts/perf/oracle.sh`) is done (P0-P7): P0 added counters (`KESTREL_PERF_COUNTERS=1`) and fixed the store chunk race (-5%
allocation), and dropped the direct call path (P6b) by its gate; P1 deduplicated the racing
Java class builds and library lookups (komga CPU -15%, allocation -21%, RSS -28%), while lazy
Java members measured no gain and were not adopted. P2 passed the members of
single-supertype names through as one slice per name (Exposed CPU -2%, member scope live heap
-39%); the inheritance summary of the not-implemented check measured no gain and was not
adopted. P3 lints each file's type-resolution groups in the body pipeline (wall and CPU
unchanged, allocation -2%; it orders the cross-file reads for P4) and keeps results of files
that changed during a run out of the cache. P4 part 1 releases a file's function bodies once its checkers and typed lint
ran (live heap -12 to -22%, peak RSS unchanged until P7's memory limit); replacing
`Body.Clone` by overlays (PR-4b) was measured at 2% of the allocation and not adopted. P5
part 1 encodes type variable and stub types in the TypeId (the global type table -25 to -37%)
and resets and reuses the transformers' call, inference and flow arenas per declaration
(allocation -8 to -15%, peak RSS -5 to -15%, CPU -3 to +2%; checked with poisoned arenas).
What is left for an inference-local type table (PR-5c) is the types containing a type
variable, 35-47% of the table but 6-10 MiB (not pursued). P6a (inference storage and call
objects in arenas) measured no wall or CPU gain and is parked on a branch. P7 sets GOGC 800
and a memory limit of 3x the live heap (at least 1 GiB), the Pareto choice of a 39-point
sweep (peak RSS -11 to -27% at +1-2% wall). The plan ends there: against 5a1d93c5, allocation
-22 to -32%, live heap -19 to -29%, peak RSS -29 to -33%, CPU -9 to +3%, wall unchanged
(GO_REWRITE.md, "Zero-base plan, P6a and P7"). Wave 2 (wall time) has measured its gates
(W0: the body phase is CPU-bound at 97.5-99% utilization; Go for W1b, W2a-c, W3, W4a-c, W5a;
No-Go for the header-only CheckImports, W6 and W7) and restored the inlining of
`TypeId.Data` (W1a: wall -2.2 to -4.5%, 1-thread instructions -1.6 to -3.8%) (GO_REWRITE.md,
"Wave 2, W0 and W1a"). Batch 1 (W1b alias bits, dense class memo, type id tags; W2 call
state slice, isHidden prefilter, invoke receiver probe) took 1-thread instructions down
another 4.9-8.4% and wall 1.3-2.7% (GO_REWRITE.md, "Wave 2, batch 1"). Batch 2 (W3 lock-free
supertypes cache with a class hierarchy index; W4a direct expression checker dispatch; W4c
upper bound summary; W3c and W4b measured and parked) took 1-thread instructions down 1.1-1.9%,
and Exposed's wall down 2.8% (GO_REWRITE.md, "Wave 2, batch 2"). W5a runs the import checks that
read only library state in the body pipeline (the ones reaching source declarations stay before
STATUS; wall pilot -3.0%, komga unchanged). Wave 2 is complete: against 5a1d93c5, cold wall
-4.2 to -6.4%, CPU -4.4 to -15.8%, 1-thread instructions -2.1 to
-7.7%, allocation -23 to -33%, live heap -18 to -32%, peak RSS -29 to -35%, warm runs unchanged
(GO_REWRITE.md, "Wave 2, final"). Wave 3 P0 measured the peak (body end, `KESTREL_MEMPROFILE_AT`):
595 MiB live on Exposed, the rest of `gctrace`'s 738 MB being floating garbage; syntax trees and
slab chunks pinned by kept bodies are the largest body-end holders; gates and order in
GO_REWRITE.md, "Wave 3, W3-P0". Batch 1 (E3 override name pruning, B4 library member imports off
the barrier; E1 and E2 parked): wall -3.1 / -2.0 / -4.3%. Batch 2 (A2 kept arenas off the shared slabs, B1 keyless interner; B3 and D not adopted): body-end live -11 to -15%, RSS -1 to -4%; against 5a1d93c5 wall -4 to -11%, RSS -26 to -35% (GO_REWRITE.md, "Wave 3, batch 1/2").

**M1: soundness and v0.2.0 (now).** Exit: a release a stranger can install and trust.
1. Re-check the numbers that drifted, with the Go kestrel: private reference project (C1, C3),
   public corpus with fresh kotlinc/detekt steps, perf bench and instruction budget.
2. Product surface: `kestrel check --types-only` (skip lint; type check only), `--format json`
   (machine-readable diagnostics for agents and CI annotations), and a warning when a
   compilation uses a compiler plugin or detekt plugin kestrel does not emulate (today silent).
3. Release v0.2.0 from green CI; README and this file point at it.

**M2: shadow run on real projects.** Run `kestrelCheck` as a non-blocking job next to the build job
of 2-3 real projects (the private reference project plus public ones); record verdict agreement
with `compileKotlin`/`detekt` per PR (C1/C2) and the real C4 numbers. Every disagreement becomes
a case in the everyday corpus or the public corpus, then a fix.

**M3: PR gate and end-to-end time.** If M2 shows no unexplained disagreement for a stretch of
PRs: make the typed check blocking and the untyped lint a replacement for the PR detekt job
(parity measured, minutes to seconds). Decide the end-to-end work from M2 data: run after the
build job or from the build cache, fix consumer-side configuration-cache blockers (an access-token
fetch and Develocity callbacks in the private project's settings), or a time-boxed spike on
native KSP output. Decisions that need the owner: may M2/M3 be proposed as pull requests to the
reference project; which public projects join the corpus.

**Top 3 next tasks (in order):**
1. M1.1: re-measure the drifted rows (needs the private reference project on the machine).
2. M1.2: `--types-only`, `--format json`, unsupported-plugin warning, each with tests.
3. M1.3: tag v0.2.0 after green CI, update README/STATUS.

## 5. Known Product Gaps (real-project impact only)

- **C1 risk is untested on projects outside the corpus.** Six public projects plus one private
  project match kotlinc; every new stack (Android, multiplatform, Compose, Lombok, other
  annotation processors) is unmeasured. Compiler plugins kestrel does not recognise are ignored
  without a warning, which can turn into false errors.
- **KSP-generated code is read from disk.** Generators run through Gradle before the
  check (`kestrelCheck`); with `kestrel check` alone after an edit that changes generated code, stale
  generated sources are used. No native generation.
- **End-to-end time is dominated by Gradle, not kestrel.** From a clean checkout the prerequisites
  (KSP needing compiled upstream classes) are ~30x the check; warm runs are 5.5 s of mostly
  configuration. The untyped lint workload is the exception (0.7 s).
- **Lint parity is opt-in and partial.** Built-in rules run only when selected (`builtinRules:
  all` in kestrel.yml for C3). detekt plugin jars (JVM) do not run (active ones are warned about;
  port them as custom rules); 1.x configs are emulated for 1.23.8 where its logic is
  deterministic; K1-specific false positives of detekt 1.23 on Kotlin 2.2+ code are not
  reproduced; detekt 2.0.0-alpha.7's new rules (off by default, warned about when on) are not ported.
- **Binary-only dependencies in a few shapes.** Binary dependency edge cases (a dependency's JVM
  target per module, `-Xmodule-path` passed explicitly, automatic modules, `-Xjdk-release`) are
  not modeled.
- **Library gaps that kotlinc handles:** local type aliases have no symbols; contract error
  messages print `<element>`; bound checks of implicit call type arguments; PCLA/builder
  inference edge cases can produce a false error or a missed one (all in baselines).
- **No JVM header mode.** The former Rust implementation's experimental `kestrel headers` is not in
  the Go implementation; the Gradle plugin's `experimentalHeaders` mode needs it.
- **Java modules** (`module-info.java` in a compilation's sources) are not supported.
- **Model export** needs a Gradle plugin run: no Maven, Bazel or plain-kotlinc front end.
- **Gaps that only show as upstream-test lines are listed in the baselines**, not here.

## 6. Maintenance Rules

1. This file is at most **200 lines**. Over the limit: move text to HISTORY.md, do not squeeze.
2. **One metrics table.** A new measurement replaces its row (value, tree, date, how); never
   keep old and new tables side by side, never append "was X before" chains. History of a
   number is `git log -p docs/STATUS.md` and HISTORY.md.
3. A row that was not re-measured on the stated tree says so in "Unverified / Drift Warnings".
   Remove a warning only after the re-measurement.
4. Milestone landed: update sections 3 and 4 in the same commit (CLAUDE.md rule). Dated logs of a
   pass (what changed, why, numbers at the time) go to HISTORY.md as a new section.
5. No branch names, worktree paths or agent logs anywhere; section 5 lists product gaps a user
   or project can hit, in plain words, with no individual test names.
6. Strategy changes (section 2) are made by the owner; agents do not extend the Non-Goals list
   or unfreeze a goal on their own.
7. Links in docs are relative and checked (every doc link must resolve) before commit.
