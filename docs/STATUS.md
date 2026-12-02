# ktrs status (single snapshot)

Last updated: 2026-12-02 (Go rewrite: Phase 13 parts 1-16 and Phase 12 parts 1-3, performance; Phase 11 parts 1-3, the kotlinc 2.4.21 checker suite run by the Go port, FP 28 -> 7 and FN 201 -> 92 (parts 1-3); Phase 10 part 2c, typed rules, detekt 1.x, baselines, custom rules and the lint of `ktrs check`, so the Go port does everything the Rust ktrs does except `headers`; part 2b, the 100 ktlint rules; part 2a, the untyped detekt rules; part 1 `ktrs lint`; `ktrs_resolve` part 2a-3, Java facade, member scopes, header phases, STATUS, checker framework, inference, calls, DFA, body resolution, control-flow analyses and positioning, all checkers; numbers otherwise as of main 0dc9e733). This file is the one current picture: contract,
strategy, measured health, plan, known gaps. At most 200 lines (see "Maintenance Rules").
Dated logs, old number tables and the 2026-11-24 handover are in [HISTORY.md](HISTORY.md)
(last section: the previous 1,240-line STATUS.md, verbatim). Usage: [../README.md](../README.md).
Design: [ARCHITECTURE.md](ARCHITECTURE.md). Working rules: [DEVELOPMENT.md](DEVELOPMENT.md).
Rules: [CUSTOM_RULES.md](CUSTOM_RULES.md), [EXTENSIBILITY.md](EXTENSIBILITY.md).

## 1. Mission & Contract

A Rust reimplementation of the Kotlin K2 frontend (diagnostics only, no code generation) plus a
detekt/ktlint-compatible linter with type resolution and custom rules (YAML patterns, JS/TS
scripts, no Rust build). kotlinc still builds the artifacts; ktrs is the fast answer to "does
this change compile and lint cleanly?" for the inner loop (people and coding agents) and CI.

**Contract.** On a large real Gradle project the verdict of `ktrs check` equals the verdict of
`compileKotlin` + `detekt`, in both directions, and arrives fast end to end.

| # | Property | Meaning | Headline metric |
|---|---|---|---|
| C1 | No false alarms | code kotlinc/detekt accept is accepted | false errors, extra/missing warnings on real code bases |
| C2 | No missed failures | code kotlinc/detekt reject is rejected | verdict recall on rejected files/changes |
| C3 | Lint parity | same findings as detekt/ktlint and the project's own rules | findings diff against Gradle detekt |
| C4 | End-to-end speed | wall time of the whole command a user or CI job runs, prerequisites included | inner loop, CI lint job, CI typed check |
| C5 | Robustness | a ktrs failure is never a silent pass | internal errors exit 2, deterministic output |

Priority when they conflict: C1 (a false error blocks people) > C2 > C4. Owner's direction
(2026-11-17): kotlinc compatibility (C1, C2, kotlinc's warnings) first; detekt parity (C3) is low
priority and lint differences in CI are reported, not blocking.

## 2. Current Strategy & Non-Goals (plan A: field use and soundness)

The upstream conformance suites are at 99.9% (see section 3). The remaining 0.1% (4 missed-error
tests, checker FP 29 / FN 211, stable FP 47 / FN 358) is frozen as a goal. Work is pulled by
real projects: **fix what a real project hits, nothing else.** A conformance line is worked on
only when a real project (public corpus, shadow run, user report) reproduces it, and the fix
comes with a case in `crates/ktrs_resolve/tests/everyday/` or a corpus entry.

Non-Goals (until this section says otherwise):
- Clearing the remaining upstream-test lines (missed errors, FP/FN baselines) for their own sake.
- Kotlin 2.5+ and other experimental-feature behaviour (collection literals, context-sensitive
  resolution, PCLA corner cases, EagerLambdaAnalysis): ktrs follows kotlinc 2.4.21.
- Porting new detekt rules (134 syntax + 93 typed + 100 ktlint wrapper rules are ported; add a
  rule only when a project needs it, as a custom rule where possible).
- A resident daemon or an LSP server.
- More investment in experimental JVM headers before shadow-run numbers show the end-to-end
  time needs them (code stays, off by default).
- Message-text parity beyond what the corpora show; micro-optimizations under 3% of cold time.

## 3. Verified Health Snapshot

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

## 4. Active Plan & Next Tasks

**Go rewrite (owner, 2026-11-30: compatibility and performance first).** The Go port in `go/`
replaces the Rust crates phase by phase. The Rust ktrs is the oracle and the speed baseline.
The compatibility baseline is upstream (kotlinc, detekt, ktlint), not the Rust ktrs. Plan,
design rules and numbers: [GO_REWRITE.md](GO_REWRITE.md). Next: the cold speed of `ktrs check` (1.3-1.65x Rust); a pointer-free memory model is capped at about 5% (no GC at all, measured), and the idle header windows are filled (part 4); what is left is spread CPU work: body resolution 1.5x Rust single-threaded, first-time member scope and library class construction 1.2-2x, the implicit-types barrier and the typed lint re-check of settings-dependent files (GO_REWRITE.md "Faster than Rust" parts 3-4), the rest of the kotlinc backlog of the Go checker suite (`go/internal/conformance/testdata/checkers.txt`: FP 3, FN 2, all environment items; GO_REWRITE.md, Phase 11 part 10), and the sequential body resolution speed (bodies 1.64x Rust on one thread, mostly the part 2 tower resolver and GC; parallel 0.89x, the whole pipeline 0.75x); the raw builder's allocation profile (1.47x). The M1-M3 items below are on
hold unless the owner says otherwise.

**M1: soundness and v0.2.0 (now).** Exit: a release a stranger can install and trust.
1. Re-check the numbers that drifted: private reference project (C1), public corpus with fresh
   kotlinc/detekt steps, mutants, perf bench and instruction budget, flaky-test loop.
2. Product surface: `ktrs check --types-only` (skip lint; type check only), `--format json`
   (machine-readable diagnostics for agents and CI annotations), and a warning when a
   compilation uses a compiler plugin or detekt plugin ktrs does not emulate (today silent).
3. Release v0.2.0 from green CI; README and this file point at it.

**M2: shadow run on real projects.** Run `ktrsCheck` as a non-blocking job next to the build job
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
  annotation processors) is unmeasured. Compiler plugins ktrs does not recognise are ignored
  without a warning, which can turn into false errors.
- **KSP-generated code is read from disk.** Generators run through Gradle before the
  check (`ktrsCheck`); with `ktrs check` alone after an edit that changes generated code, stale
  generated sources are used. No native generation.
- **End-to-end time is dominated by Gradle, not ktrs.** From a clean checkout the prerequisites
  (KSP needing compiled upstream classes) are ~30x the check; warm runs are 5.5 s of mostly
  configuration. The untyped lint workload is the exception (0.7 s).
- **Lint parity is partial.** detekt plugin jars (JVM) do not run (the active rules are warned
  about; port them as custom rules); 1.x configs are emulated for 1.23.8 where its logic is
  deterministic; K1-specific false positives of detekt 1.23 on Kotlin 2.2+ code are not
  reproduced; creating detekt baselines is not supported.
- **Binary-only dependencies in a few shapes.** Binary dependency edge cases (a dependency's JVM
  target per module, `-Xmodule-path` passed explicitly, automatic modules, `-Xjdk-release`) are
  not modeled.
- **Library gaps that kotlinc handles:** local type aliases have no symbols; contract error
  messages print `<element>`; bound checks of implicit call type arguments; PCLA/builder
  inference edge cases can produce a false error or a missed one (all in baselines).
- **Header mode is experimental** (216/223 classes byte-identical to `-Xheader-mode` on 34
  public cases); the Gradle integration handles KSP2 and plain Kotlin only.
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
