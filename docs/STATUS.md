# ktrs status (handoff document)

Last updated: 2026-11-08 (keep this file current at every milestone; it is the entry point for
anyone taking over). The full real-project model is now exported and every session is analyzed;
the remaining work is the list of false positives under item 0. Unfinished work: `docs/wip/`.

## Goal

Rust reimplementation of the Kotlin K2 frontend + detekt/ktlint-compatible linter, so CI can
type-check and lint large Gradle projects (incl. Maven dependencies) at a fraction of
kotlinc/detekt cost, with type-aware custom rules that need no Rust build. Priorities: speed
(redesign allowed), kotlinc-compatible results, extensibility. See docs/ARCHITECTURE.md,
docs/CUSTOM_RULES.md, docs/EXTENSIBILITY.md.

## Current numbers

Reference machine: 12-core Apple Silicon, 64 GB. "Real project" = a private 12k-file /
2M-line Gradle project (70 modules, 178 compilations). Its full model (all compilations with
classpaths) is exported with the private registry token obtained by Gradle itself through
`gcloud auth application-default`.

| Area | Result |
|---|---|
| Parser vs Kotlin PSI test data | 781/781 identical trees |
| Parse real project (12,344 files) | 0.11 s, 0 syntax errors |
| `ktrs lint --model` (detekt task inputs, 11,726 files, detekt+ktlint rules) | 0.7 s, same pass/fail as `./gradlew detekt --auto-correct` |
| `ktrs check --model` (full real project, 178 sessions, 12,498 files incl. KSP/generated sources) | ~8 s end to end, 8.6 GB max RSS; 57 errors + 522 warnings, all false (kotlinc: 0 errors); 0 internal errors; one diagnostic is nondeterministic (see item 0) |
| `ktrs lint --model --task detektMain` (type resolution, real project) | 4.3 s, 4.6 GB; on 3 modules compared with `./gradlew detektMain`: 197/197 Gradle findings matched, 0 extra after the UnusedPrivateProperty fix |
| Header-phase conformance (type/import diagnostics) | precision 97.9%, recall 94.3% |
| Body conformance (resolution/inference, latest-LV config, ~10,050 tests, 0 aborted) | precision 58.0%, recall 64.3% (~69% of FPs are in experimental-feature tests) |
| Checker conformance | precision 84.0%, recall 81.6% (scored factories) |
| Conformance runners | sharded child processes, < 1.4 GB, 13-19 s per suite |
| detekt rules | 134 syntax rules + 70/93 type-resolution rules (all 43 default-active) |
| ktlint wrapper rules | 100/100 |
| Custom rules | YAML pattern rules (`ktrs-rules.yml`) and JS/TS script rules (embedded QuickJS) |

## Layers (crate → state)

- `ktrs_syntax`: lexer/parser port, done.
- `ktrs_hir_builder`: raw FIR equivalent, done.
- `ktrs_jvm`: jars, jimage (JDK), class files, Kotlin metadata, done.
- `ktrs_java`: Java model from class files and Java sources, done.
- `ktrs_resolve`: sessions/providers, header phases, member scopes + STATUS, Java support,
  library deserialization, inference, calls (tower resolver, PCLA, SAM, ILT ops), body
  resolution, synthetic calls, DFA/CFG, contracts, annotation phases, compiler plugins
  (kotlinx.serialization, all-open, no-arg), checkers (many families). Works end to end;
  compatibility work ongoing.
- `ktrs_lint` + `ktrs_semantic`: engine, detekt/ktlint rules, semantic API, custom rules.
- `ktrs_project`: Gradle model (`gradle/ktrs-model.init.gradle`) → sessions.
- `ktrs`: CLI (`parse`, `lint`, `lint --model [--task detektMain]`, `check --model`).

## In progress / next (priority order)

0. Real-project false positives of `ktrs check` (full model; generated sources must exist: run
   the project's KSP/generator tasks once, then export the model). Remaining (57 errors):
   ABSTRACT_MEMBER_NOT_IMPLEMENTED 16 (Kotlin classes extending Java collections: Java accessors
   of inherited Kotlin properties, `docs/wip/java-inherited-synthetic-property-overrides.patch`),
   RETURN_TYPE_MISMATCH 8, NO_ELSE_IN_WHEN 6 (data-flow-based exhaustiveness after a merge:
   `val a = when (t) { A -> 1; B -> 2; else -> throw X() }; when (t) { A -> ..; B -> .. }` must be
   exhaustive (common excluded values of the joined branch flows), plus protobuf `UNRECOGNIZED`),
   UNRESOLVED_REFERENCE 5, OVERLOAD_RESOLUTION_AMBIGUITY 4, promoted warnings (USELESS_ELVIS 3,
   UNNECESSARY_NOT_NULL_ASSERTION 3, UNNECESSARY_SAFE_CALL 2, IMPOSSIBLE_IS_CHECK 2, USELESS_CAST,
   SENSELESS_COMPARISON), NOTHING_TO_OVERRIDE 2, ARGUMENT_TYPE_MISMATCH 2, OPT_IN_USAGE_ERROR,
   INVISIBLE_REFERENCE. Nondeterminism: one OVERLOAD_RESOLUTION_AMBIGUITY on `x.toProto()` with
   `x` a delegated entity property (`val x by T.column`) appears in some runs only.
   Method that works: copy one failing file to a scratch dir, point the file's compilation at the
   copy in a copy of the full model (keep all compilations, or dependencies become unresolved),
   reduce it, then write a synthetic regression test. Note: harness `project.diagnostics` has no
   checker diagnostics; use `checkers::tests::check_resolved` for checker-reported factories.
   Fixed so far: project jars map to source sessions (149/178 sessions were silently skipped),
   Java meta-annotation header deadlock, lambdas with non-local-return last statements, lambdas in
   delegated constructor calls, error-call lambdas in augmented assignments, implicit invoke
   receivers, isCallWithExplicitReceiver, main functions in different files, companion-nested
   classifiers in body type refs, SAM constructors of type aliases, designated resolution with
   primary constructor parameters (was thread-order dependent), bare-return Unit coercion,
   `super<Generic>`, data-flow exhaustiveness for enum/Boolean subjects, local data class copy().

1. Body/calls compatibility. Done: synthetic calls (when/try/?:/!!/==, ACCEPT_SPECIFIC_TYPE for
   callable references and 2.3 top-level lambdas), delegated locals/provideDelegate, contract
   recursion guard, initialTypeOfCandidate, CFG levels for annotations/collection literals/
   augmented assignments. Remaining conformance internal errors: "Type variable F/T2 should
   not be fixed" (`inference/capturedTypes/kt52782.kt`,
   `recursiveGenericsNullableInferenceBefore.kt`: fixed variables inside captured types) and
   "anonymous function entered before its expression" in `inference/pcla/
   forceLambdaCompletionFromReturnStatement/{multiLambdas,noPostponedAtomForNestedLambda}.kt`
   (only on the conformance latest-LV config; nested lambda returned from a top-level-style
   lambda). Not done: DelegateSession (delegates completed on their own), PCLA+delegate FPs in
   `pcla/issues/kt67993.kt`, RefinedTypeForDataFlow attribute.
2. Recall: CANNOT_INFER_PARAMETER_TYPE (0/1081; reporting ready in
   `docs/wip/cannot-infer-parameter-type.patch` (+669 TP, +696 FP) but blocked on DelegateSession:
   `var x: String by Delegates.notNull()` would get a false CANNOT_INFER), inference/pcla and
   capturedTypes FPs (`docs/wip/captured-receiver-scopes.patch`), root-package quirk (KT-72170),
   inner classes of anonymous objects as supertypes.
3. Checkers: CFA checkers (need CFG kept with resolved bodies), const evaluation coverage,
   JVM checkers, inline/suspend, use-site annotation targets, REDUNDANT_MODALITY_MODIFIER.
4. Resolver facts needed by lint rules: UNREACHABLE_CODE, extension `invoke`, `"".isEmpty()`
   resolving to kotlin.text, `this.x =` in object literals, delegated local types, sources
   of for-loop/delegate calls, suspend conversion of callable references, `suspend {}`.
5. Remaining 23 detekt type rules (none default-active): 14 partial ports were removed for
   incompatibility or missing validation, and 9 had no implementation. Eleven additional
   rules landed with 176 upstream cases; see
   `crates/ktrs_lint/src/rules/detekt/TYPE_RESOLUTION_RULES.md` for the rule list and exclusion
   reasons. Lint debug/release tests: 4,768 passed, 0 failed, 115 existing ignored; no new
   ignored cases. Script-rule cost (~1.5x parse): add Rust-side selectors such as ESLint-style
   callee filters before calling JS.
6. Performance: profile the full real project once the complete model is available.

## Work in progress (`docs/wip/`)

Unfinished changes are kept as patches with notes in `docs/wip/README.md`, never as broken
commits: CANNOT_INFER_PARAMETER_TYPE reporting, captured receiver scopes, and the partial
checkers runner. Both detekt type-rule patches have been consumed and removed. Apply remaining
patches with `git apply`, then build and test.

## Delegation

Codex is installed and logged in; delegating self-contained tasks via the `codex:codex-rescue`
agent type worked well for non-overlapping areas. Give every agent: read CLAUDE.md + this file,
use `scripts/heavy.sh`, commit with explicit paths, update this file at milestones.

## Operating rules

- Heavy commands only via `scripts/heavy.sh` (a full conformance run once took 31 GB and
  concurrent runs crashed the machine). ≤3 concurrent agents.
- Never commit anything from the private sample project (code, names, rule semantics).
- Codex jobs cannot write the shared checkout's `.git`; they commit and push from a `/tmp` clone. Sync the shared checkout afterwards (`git stash -u` + `git rebase origin/main`).
- Commit with explicit paths; push via SSH remote `origin` (private GitHub repo) on request.
- Upstream checkouts: Kotlin (sparse) `~/repos/src/github.com/JetBrains/kotlin`, detekt
  `~/repos/src/github.com/detekt/detekt` (v2.0.0-alpha.6), ktlint
  `~/repos/src/github.com/pinterest/ktlint` (1.8.0).

## How to run

```
cargo build --release -p ktrs
./target/release/ktrs parse <dir>
./target/release/ktrs lint --model model.json --no-write          # detekt task inputs
./target/release/ktrs lint --model model.json --task detektMain   # with type resolution
./target/release/ktrs check --model model.json                    # type check
# export a model: ./gradlew -I gradle/ktrs-model.init.gradle ktrsModel --no-configuration-cache -Pktrs.out=/abs/model.json
scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored --nocapture
```
