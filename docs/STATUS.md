# ktrs status (handoff document)

Last updated: 2026-11-10 (keep this file current at every milestone; it is the entry point for
anyone taking over). Unfinished work: `docs/wip/`.

## Overview (start here)

**What ktrs is.** A Rust reimplementation of the Kotlin K2 compiler frontend (parser, FIR-style
resolution, inference, checkers; diagnostics only, no code generation) plus a detekt/ktlint
compatible linter with type resolution and custom rules (YAML patterns, JS/TS scripts, no Rust
build). It type-checks and lints whole Gradle projects, including Maven dependencies, JDK, Java
sources and KSP-generated code, far faster than `kotlinc` + Gradle `detekt`.

**Goal.** On a large real-world Gradle project, `./gradlew ktrsCheck` (or `ktrs check`) must give
the same result as kotlinc + detekt, quickly both cold and warm. Priorities, in order: speed
(redesign of upstream algorithms allowed), kotlinc/detekt-compatible results (a false error is
worse than a missed one), extensibility (custom rules). Faithful ports of FIR are preferred for
compatibility. Experimental JVM header emission (`ktrs headers`, to skip upstream compileKotlin
for KSP) is frozen behind an opt-in (2026-11-09): patching each compiler plugin was judged a dead end.

**State (2026-11-10, release v0.1.17).** The real-project goal is met.
- Private reference project: ~195 Gradle compilations, 15.4k Kotlin files, KSP.
  - `ktrs check` gives 0 errors, like kotlinc.
  - Its 1265 warnings are identical to kotlinc's in position and text.
  - detekt and custom-rule findings match Gradle detekt.
- Times on that project:
  - Cold `ktrs check` without cache: ~8.9 s, ~6.0 GB max RSS, on 12 cores.
  - Warm, nothing changed: ktrs 0.3 s; `./gradlew ktrsCheck` ~5.5 s, most of it Gradle configuration.
  - After an edit:
    - a body edit or a new class / type alias / import: ~0.7 s;
    - a widely used signature change: re-checks only the mentioning sessions (e.g. 34 of 195, ~8 s).
- General compatibility on the Kotlin compiler's own test data. Each pass is listed below; work continues here.
  - Header phase: precision 97.9% / recall 94.3%.
  - Body resolution: precision 63.7% / recall 78.6%. Most remaining FPs come from experimental
    language features and PCLA / delegate inference.
  - Checkers: precision 96.1% / recall 92.0%.
  - Messages: 93.6% identical to kotlinc 2.4.21.
- Distribution:
  - `dev.ktrs` Gradle plugin on GitHub Packages; tags `v*` build macOS ARM64 and Linux x86_64/ARM64 CLIs.
  - The plugin downloads and verifies the matching CLI.
  - It is configuration-cache compatible, skips compilations whose classes are on disk, and runs
    only the generators (KSP, ...) whose inputs changed.
- `cargo test --release --workspace` passes (0 failures). The Gradle plugin TestKit suite passes.

**Where to look.**
- docs/ARCHITECTURE.md: crates, phases, caches.
- docs/CUSTOM_RULES.md, docs/EXTENSIBILITY.md: rules.
- "Current numbers" below.
- "In progress / next": the prioritized backlog.
- The dated pass sections: what each pass changed and why, with numbers.
- "Operating rules" and "How to run" at the end.

**Most valuable next work.**
1. Compatibility: unported checkers with many FNs (counts in the checker test data).
   - CFA: VAL_REASSIGNMENT 215, UNINITIALIZED_VARIABLE 204, MUST_BE_INITIALIZED* ~180.
   - Inline declaration checks: NOTHING_TO_INLINE 66, NON_PUBLIC_CALL_FROM_PUBLIC_INLINE 59.
   - REPEATED_ANNOTATION 64, MULTIPLE_VARARG_PARAMETERS 45, NESTED_CLASS_NOT_ALLOWED 40, EXTENSION_SHADOWED_BY_MEMBER 34.
   - Then the PCLA / delegate inference FPs and inner-class type rendering in messages.
2. Warm path through Gradle: configuration (~2-3 s on ~195 projects) dominates.
   - Configuration-cache reuse is blocked only by the consumer's settings script: an external
     token command, and Develocity callbacks capturing script objects.
   - Fixing those on the consumer side should remove configuration from warm runs (not measured
     on the real project; the TestKit fixture reuses its cache).
3. Cold path: remaining candidates are each < 3% (see the performance pass sections).
   Bigger wins need structural changes, e.g. smaller `CallableData`, or lint memory overlapping with checkers.

**Ground rules.**
- Never commit or name anything from the private reference project.
- Heavy commands only via `scripts/heavy.sh`.
- Commit with explicit paths.
- Output-preserving optimizations must keep byte-identical output.
- Experimental work goes behind an option.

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
| lint of `detekt` task inputs (11,726 files, detekt+ktlint rules) | 0.7 s, same pass/fail as `./gradlew detekt --auto-correct` |
| `ktrs check --model` (full real project, 178 sessions, 12,498 files incl. KSP/generated sources) | ~8 s end to end, 5.8 GB max RSS (newer revision, 195 compilations / 15.4k files, 2026-11-10: cold 8.35 s, 5.97 GB); **0 errors** (kotlinc: 0); warnings identical to kotlinc's `--rerun-tasks` compile log (1166/1166 positions, none extra); deterministic |
| Real project, newer revision (2026-11-09, `ktrsCheck` from clean, main source sets compiled by kotlinc) | warnings: 879/879 of kotlinc's positions in main source sets; all source sets incl. tests 1265/1265, none extra (after Java enum entry deprecations, DANGEROUS_CHARACTERS, UNUSED_EXPRESSION and checkers over parameter default values). Test source sets: 15 false errors fixed (local functions in implicit-type bodies, class-header `this`) |
| lint of `detektMain` task inputs (type resolution, real project) | ~5-6 s, 4.9 GB (`./gradlew detektMain`: 378 s). All 67 modules against Gradle's SARIF reports (sources, not KSP output, whose order changes between runs): all 3069 findings matched; 2 extra, both in modules where detekt reports "compiler errors found during analysis" (it cannot resolve plugin-generated members such as `serializer()`): 1 UseOrEmpty and 1 UnreachableCode (`throw throw`, reported by kotlinc 2.3.21 `-Wextra` too). Auto-corrected findings are not in detekt's reports |
| Injected errors (4 leaf modules: type errors, warnings, then compilable lint violations) | kotlinc 20/20 diagnostics and detekt 20/20 findings at the same positions (after porting kotlinc's no-warnings-when-errors reporting, release-specific positioning and ambiguity suppression). Edit loop: `gradlew compileKotlin` of the 4 modules 28.5 s, their `detektMain` 45-55 s; `ktrs check` of the whole project 10 s (10.3 s with `--lint-task detektMain`) |
| Experimental JVM headers vs `kotlinc -Xheader-mode` 2.4.21 (public corpus, 34 cases) | 216/223 classes byte-for-byte in decoded ABI + exact `@Metadata`, 29/34 cases; explicit `ktrs headers` command only |
| Diagnostic messages vs kotlinc 2.4.21 | real project 1265/1265 warning texts identical; conformance cases 13,418/14,341 messages identical at kotlinc's positions (see "Diagnostic messages"; pass 7; not re-measured after pass 8) |
| Header-phase conformance (type/import diagnostics) | precision 97.9%, recall 94.3% |
| Body conformance (resolution/inference, latest-LV config, 10,150 tests, 0 aborted) | TP 6,950 / FP 3,963; precision 63.7%, recall 78.6% (pass 6: +2 TP / -49 FP, see below; pass 5: +5 TP / -160 FP, see below; pass 4: +57 TP / -55 FP, see below; CANNOT_INFER_PARAMETER_TYPE reported since 2026-11-09: +734 TP / +386 FP; unstable smart cast scope 2026-11-10: -77 FP; second 2026-11-10 pass: +211 TP / -106 FP; pass 3 (all callable-reference errors, UNSAFE_CALLABLE_REFERENCE scored): +161 TP / +15 FP, see below; real project: 0 false errors) |
| Checker conformance (7,366 tests, 100 aborted as on baseline; upstream implicit language settings honored; positions matched as multisets since pass 6) | TP 6,141 / FP 248 over 6,677 expected; precision 96.1%, recall 92.0% (pass 8: +247 TP / -35 FP, 8 factories newly scored, see below; pass 7: +419 TP / -2 FP, 9 factories newly scored, see below; pass 6: +183 TP / +3 FP against 5,292 / 282 under multiset scoring, 17 factories newly scored, see below; pass 5: +4 TP / -6 FP against `444c90c`, which measures 5,289 / 287; pass 4: +16 TP; 2026-11-10 compatibility passes: +56 TP / +3 FP, then +241 TP / +3 FP, then pass 3: +185 TP / -38 FP, see below) |
| Conformance runners | sharded child processes, < 1.4 GB, 13-19 s per suite |
| detekt rules | 134 syntax rules + 93/93 type-resolution rules (all 43 default-active) |
| ktlint wrapper rules | 100/100 |
| Custom rules | YAML pattern rules (`ktrs-rules.yml`) and JS/TS script rules (embedded QuickJS); examples in `docs/examples/ktrs-rules.yml`; real-project typed lint with them: 5.2 s |
| detekt baselines | `Detekt.baseline` files are read (Current/ManuallySuppressedIssues); findings are matched by detekt's baseline id `<rule>:<file name>:<signature>` (port of `Signatures.kt`). On the real project 482/490 baselined findings of a ported plugin rule are filtered; the rest differ in the rule port, not the signature. Creating baselines is not supported |
| detekt plugins | `detektPlugins` jars cannot run; `ktrs check` warns about their active rules that are neither native nor ported as custom rules |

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
`/Users/agatan/repos/src/github.com/agatan/ktrs/scripts/heavy.sh`.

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
commands used `/Users/agatan/repos/src/github.com/agatan/ktrs/scripts/heavy.sh`.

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

## End-to-end timing on the real project (2026-11-08, fresh clone, warm ~/.gradle caches)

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

## Layers (crate → state)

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

## Work in progress (`docs/wip/`)

Unfinished changes are kept as patches with notes in `docs/wip/README.md`, never as broken
commits: captured receiver scopes and the partial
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

Tags `v*` trigger `.github/workflows/release.yml`: native release builds for macOS ARM64,
Linux x86_64 and Linux ARM64, a GitHub Release containing `ktrs-<target>.tar.gz` (only the
`ktrs` executable) and `.tar.gz.sha256` (hex digest only), then the Gradle plugin published
with the tag's version without `v` to GitHub Packages. Latest release: v0.1.1 (2026-11-08),
verified end to end on the real project: plugin resolved from GitHub Packages, binary downloaded
and checksum-verified, `./gradlew ktrsCheck` rc=0. (v0.1.0 has no release: its macOS job failed.)

For a consumer, add the repository to **settings.gradle.kts** (keep `pluginManagement` first):

```kotlin
pluginManagement {
    repositories {
        maven {
            url = uri("https://maven.pkg.github.com/agatan/ktrs")
            credentials {
                username = providers.gradleProperty("gpr.user").orNull ?: System.getenv("GITHUB_ACTOR")
                password = providers.gradleProperty("gpr.key").orNull ?: System.getenv("GITHUB_TOKEN")
            }
        }
        gradlePluginPortal()
    }
}
```

In the root **build.gradle.kts**:

```kotlin
plugins { id("dev.ktrs") version "0.1.1" } // use a published tag's version

// Optional: binary version defaults to the plugin version; repository defaults to agatan/ktrs.
ktrs {
    version = "0.1.1"
    repository = "agatan/ktrs"
}
```

Set `gpr.user=<GitHub username>` and `gpr.key=<PAT>` in `~/.gradle/gradle.properties`, or set
`GITHUB_ACTOR` and `GITHUB_TOKEN`. For private GitHub Packages, the PAT needs `read:packages`
and access to this repository. For downloading private release assets, it needs repo read
access (classic PAT: `repo`; fine-grained PAT: repository Contents read). Authorize organization
SSO if required. Do not commit tokens to the project. The binary downloader uses Gradle
property `ktrs.githubToken`, then `gpr.key`, then environment `GITHUB_TOKEN`; use
`ktrs.githubToken` when release access needs a different token from Maven package access.

`./gradlew ktrsCheck` downloads through the GitHub REST API at task execution time, verifies the
SHA-256 asset, then atomically installs the executable in
`<gradleUserHome>/caches/ktrs/<version>/<target>/ktrs`. An existing executable is reused.
The cache is keyed by version and target; clear that entry when switching repositories for the
same version.
Configuration and `ktrsModel` never download. Supported platforms are macOS ARM64 and Linux
x86_64/ARM64 (GNU); unsupported platforms get an error with instructions for supplying a binary.
The first download needs `tar` on PATH. To use a local build or a custom binary, set
`ktrs { binary = "/path/to/ktrs" }` or pass `-Pktrs.bin=/path/to/ktrs` (highest priority).
An explicit override bypasses platform detection and downloading; use `binary = "ktrs"`
explicitly to search PATH.

For local plugin development:

```sh
scripts/heavy.sh cargo build --release -p ktrs
# With Gradle on PATH (no wrapper is included):
gradle -p gradle-plugin build
gradle -p gradle-plugin publishToMavenLocal  # default version 0.1.0; override with -Pversion=...
# In the consumer settings' pluginManagement repositories, add mavenLocal().
# Set ktrs { binary = "/path/to/ktrs/target/release/ktrs" } for the local CLI.
```

```sh
./gradlew ktrsCheck   # [-Pktrs.fix] [-Pktrs.skipGenerators]; ./gradlew ktrsModel only exports
# Runs source generators (KSP, ...: build dependencies of compile tasks' sources),
# writes build/ktrs/model.json and runs ktrs check.
# Generators run when their inputs changed, reading classes already on disk:
# compilations/jars with an existing output are disabled in ktrs builds.
scripts/heavy.sh ./target/release/ktrs check <project-dir> # re-check with the exported model
# <project>/ktrs.yml: ktrs-only settings in detekt config format, overriding detekt config
# (rules on/off, parameters) plus excludes (globs relative to the root, files not linted).
./target/release/ktrs lint <paths...>       # lint files without a project
scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored --nocapture
```

Gradle configuration cache: `ktrsModelPart`, `ktrsModel`, `ktrsCheck` and the skipping of
compiled outputs are compatible (no Project access at execution; the skip decision is an
`onlyIf` taken when each compile/jar/resources task is about to run, with a build service
recording which producers ran, so a reused entry still compiles an edited upstream module).
Opt in from the consumer: `org.gradle.configuration-cache=true` in its gradle.properties or
`--configuration-cache`. Without it the behaviour is the same as before. With a reused entry
Gradle skips settings, project configuration and graph building (TestKit:
`KtrsConfigurationCacheTest`, store then reuse, same findings as without the cache, an
upstream edit is compiled and seen by KSP, a source edit is checked). The consumer's own
build logic must be compatible too: on the real project the entry is never reused because its
settings script runs an external command fetching an access token at configuration time (a
new token each build invalidates the entry) and its Develocity `buildScan` callbacks capture
the settings script object (problems that fail the store unless `org.gradle.configuration-cache.problems=warn`).
Until those are fixed there, enabling the cache costs ~1-2 s per build (stored every time).
`ktrsModelPart` is up to date unless sources (fingerprinted by Gradle) or the resolved
classpaths and options change; with `-Pktrs.skipGenerators` it always runs. Behaviour change
of skipCompiledOutputs: the timestamps are read when the task is about to run, so a
compilation whose KSP output changed in the same build is compiled in that build (before, at
the next one). Headers mode is not cache-compatible (its tasks opt out; Gradle then runs
without the cache).

Experimental headers (off by default; without the flag the build is unchanged):

```sh
./gradlew ktrsCheck -Pktrs.experimentalHeaders=true   # or ktrs { experimentalHeaders = true }
# Needs a ktrs binary with the `headers` command (ktrs { binary = ... } until a release has it).
# Kotlin JVM compilations of source sets without handwritten Java get ktrsHeaders<compileTask>
# (build/ktrs/headers/<compileTask>/, its input JSON beside it); KSP2 tasks (KspAATask) read
# those directories instead of compiled classes or jars, so upstream compileKotlin does not run.
```

Each project registers its header tasks and rewires its own KSP tasks in its own context after
it is evaluated; an upstream task is mapped to its header task when Gradle computes the
dependencies (through the upstream project's `ktrsHeaderTargets`), so configure-on-demand and
parallel builds work and no task is created from another project's context.

Limits: only `ktrsCheck` requested by its full name on the command line enables it (the task
graph cannot gain tasks once ready; an abbreviation logs that headers were not used). Rewired
consumers are KSP2 tasks and the header tasks; any other task consuming a compilation's classes
keeps that compilation in the graph (logged, skipping compiled outputs applies as before), e.g. a KSP
processor module in the same build is compiled and jarred normally. Source sets with handwritten
Java sources are compiled by kotlinc/javac; KSP-generated Java sources fail the header task
explicitly. Unsupported compiler options/plugins and value-class signatures fail the header task
with the `ktrs headers` error (see Experimental JVM headers). Header classes carry no resources.
KSP1 (`KspTaskJvm`) and Android are not handled.
Plugin tests: `gradle -p gradle-plugin test` (`KtrsHeadersTest` uses `target/release/ktrs`, or
`-Pktrs.testBinary=...`, and downloads the Kotlin 2.4.21 / KSP 2.3.12 / detekt Gradle plugins;
it is skipped when the binary is missing).

On Linux, set `JAVA_HOME` to a JDK, or have `java` on PATH; the CLI discovers `java.home`.
