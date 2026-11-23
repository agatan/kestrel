# ktrs status (handoff document)

Last updated: 2026-11-18, after merging checkers batches A and B; **work in progress, see "In flight (2026-11-18)" right below the evidence table** (plan of 2026-11-10, replanned from zero that day; keep this file current at every
milestone). This file holds the contract, the evidence, the gaps and the plan. Dated logs of
past passes (what changed, why, numbers) are in docs/HISTORY.md; design in docs/ARCHITECTURE.md;
rules in docs/CUSTOM_RULES.md and docs/EXTENSIBILITY.md; unfinished patches in `docs/wip/`.

## What ktrs is and what "done" means

A Rust reimplementation of the Kotlin K2 frontend (diagnostics only, no code generation) plus a
detekt/ktlint-compatible linter with type resolution and custom rules (YAML patterns, JS/TS
scripts, no Rust build). kotlinc still builds the artifacts; ktrs is the fast answer to "does
this change compile and lint cleanly?" for the inner loop (humans and coding agents) and for CI.

**Contract.** On a large real Gradle project, the verdict of `ktrs check` equals the verdict of
`compileKotlin` + `detekt`, in both directions, and it arrives fast end to end:

| # | Property | Meaning | Headline metric |
|---|---|---|---|
| C1 | No false alarms | code kotlinc/detekt accept is accepted | false errors and extra/missing warnings on real code bases |
| C2 | No missed failures | code kotlinc/detekt reject is rejected | verdict recall: share of rejected files/changes that ktrs rejects |
| C3 | Lint parity | same findings as detekt/ktlint and the project's own rules | findings diff against Gradle detekt |
| C4 | End-to-end speed | wall time of the whole command a user or CI job runs, prerequisites included | per scenario: inner loop, CI lint job, CI typed check |
| C5 | Robustness | a ktrs failure is never a silent pass | internal errors exit 2, deterministic output |

Priorities among these when they conflict: C1 (a false error blocks people) > C2 > C4; speed of
the checker core itself is no longer the bottleneck (see C4 evidence). **Owner's direction
(2026-11-17): kotlinc compatibility (C1, C2, kotlinc's warnings) comes first; detekt parity (C3) is
low priority — lint rules can be added when needed. Lint differences in CI are reported, not
blocking.**

## Where it stands (evidence, 2026-11-10 to 2026-11-17, v0.1.17 + main)

| Property | State | Evidence |
|---|---|---|
| C1 | **Six public projects with kotlinc's diagnostics on main a0650866 (2026-11-17): detekt, square/moshi, spring-petclinic-kotlin (Spring Boot, JPA), gotson/komga (Spring Boot, kapt, jOOQ) and ktor-openapi-tools (Ktor server) identical in errors and warnings; JetBrains/Exposed 0 errors and 516/516 warnings at kotlinc's positions, 8 with 2.4.21 texts (project on Kotlin 2.3). Reference project last checked before 2026-11-16.** | Private reference project (~195 compilations, 15.4k Kotlin files, one KSP processor): 0 errors and warnings identical to kotlinc's in position and text, re-measured on its newest default-branch revision, which ktrs had never seen (1,513 source files changed since the previously validated revision): 1,297/1,297 warnings, none extra. Public corpus: `scripts/public_corpus/` (README lists projects and results). |
| C2 | **Close on the corpus. Everyday corpus (818 self-written cases, kotlinc 2.4.21 expectations, `crates/ktrs_resolve/tests/everyday/`) on main, 2026-11-17 after the merges of the day (20bf97c): verdict recall 615/616 = 99.8%, diagnostic recall 838/853 = 98.2%, 0 false alarms on 213 valid cases; mutants (7,382) verdict recall 99.8%, diagnostic recall 96.2%, 0 false alarms, 0 crashes. Earlier that day: 603/609 = 99.0%, 791/838 = 94.4% (2026-11-11 4b624d2: 88.0% / 85.3%; 2026-11-10: 77.3% / 72.2%). Round-4 declaration checkers (2026-11-16): class kinds, functions and parameters, annotation classes and annotation calls, inline/reified. Mutation measure (6,141 mutants, see P1): verdict recall 95.4% (87.6% before the day's merges), 0 false alarms on the 1,449 mutants kotlinc accepts, 0 crashes. Mutation measure 2026-11-17 (7,382 mutants of the now 209 valid cases; kotlinc rejects 5,654, accepts 1,728): verdict recall 5,631/5,654 = 99.6%, diagnostic recall 91.4%, 0 false alarms, 0 crashes, 0 extra warnings (2026-11-16: 7,291 mutants, 99.6%, 0 false alarms); most missed diagnostics in rejected mutants: VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE (149 mutants), CANNOT_INFER_PARAMETER_TYPE (68), FUNCTION_DECLARATION_WITH_NO_NAME (59). Open on the corpus, 6 rejected cases ktrs accepts: SUSPENSION_POINT_INSIDE_CRITICAL_SECTION, a Java multi-catch (SYNTAX at another offset), TYPE_PARAMETER_IS_NOT_AN_EXPRESSION, CONFLICTING_JVM_DECLARATIONS (getter vs. function), COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT, TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR; plus 47 missed diagnostics in rejected cases (VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE of lambdas without an expected type needs inference, not a checker).** History of the finding: | The reference project always compiles, so it only measures C1. Probes of everyday mistakes against kotlinc 2.4.21 (`scripts/probe.sh`): syntax errors were not reported at all until P0 (a file with 5 syntax errors passed `ktrs check`); of 31 errors kotlinc reports in a probe of control-flow and declaration mistakes (`val` reassignment, uninitialized variable, missing `return`, uninitialized property, `break` outside a loop, multiple varargs, ...) ktrs reports 2. Also missing: suspend calls from non-suspend code, default values of the wrong type, extending a final class, instantiating an abstract class, abstract/body mismatches of members, data class constructor rules. Type mismatches, unresolved references, argument errors, overrides, exhaustiveness and nullability are reported like kotlinc. Cause: of 355 checkers registered upstream, 18 have all their factories scored by a conformance runner (`scripts/checker_coverage.py`). |
| C3 | Good at rest on the reference project; detekt 1.x configs read as detekt 1.23.8 since 2026-11-17 (see "Third round"), per-rule behaviour differences 1.23.8 vs the 2.0 port open. | Untyped lint of the `detekt` task inputs: same pass/fail as `./gradlew detekt --auto-correct`. Typed lint against Gradle `detektMain` SARIF: 3,069/3,069 findings, 2 extra (in modules where detekt itself reports compiler errors). 134 syntax + 93/93 type-resolution detekt rules and 100/100 ktlint wrapper rules ported with upstream rule tests. The reference project's own detekt plugin rules are ported as script rules (482/490 baselined findings reproduced). |
| C4 | Core fast; end to end depends on Gradle. | 8-clone detekt workload (`scripts/perf/`, 552 sessions, 8,008 files), 2026-11-17: cold 2.16 -> 2.04 s, CPU 23.1 -> 21.9 s, 3.01 GB; unchanged 0.06 s; body edit 0.11 s. Reference project (older): `ktrs check` cold 8.2-9.0 s, ~6 GB; unchanged 0.3 s; body edit 0.7 s; widely used signature change ~8 s. Through Gradle: warm no-op 5.5 s (configuration); from a clean checkout without build cache **4 min 34 s** (386 tasks: KSP needs the compiled classes of upstream modules), of which ktrs is 9 s. The reference project's PR lint job runs the plain (untyped) detekt task with auto-correct, which needs neither KSP nor compilation: ktrs does that workload in 0.7 s. |
| C5 | Partly. | Internal errors are reported per file and exit 2; output is deterministic and byte-identical with and without the incremental cache. CI (`.github/workflows/ci.yml`, 2026-11-17): workspace tests incl. the everyday ratchet, the three conformance suites against per-line baselines (`scripts/ci/conformance_ratchet.py`), nightly public corpus. First runs on GitHub (ubuntu-24.04) green: 6,308 tests passed, conformance numbers identical to macOS line by line; public corpus 6/6 as expected (run 44056058681). |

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
  `/private/tmp/claude-501/ktrs-plan/union_registry.py` (union per `vec![...]` field; not in the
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
  1. `t3/declaration-checker-verdicts`: the 202 tests of `/private/tmp/claude-501/ktrs-plan/declarations.txt`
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

## Plan (zero-based, 2026-11-10)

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

## Current numbers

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

- Iterate with the `iter` cargo profile (no LTO, incremental: clean build 38 s, a change in
  ktrs_resolve a few seconds; `scripts/probe.sh` uses its probe): `cargo test --profile iter ...`.
  `release` (fat LTO, 2.5 minutes per link) is for measurements and the private-project check.
- The reference machine was reset before 2026-11-16 (worktrees, `~/.cache/ktrs`, Gradle caches,
  upstream checkouts and the private reference project are gone). Setup used since:
  `brew install rustup openjdk@21`; in every shell
  `export PATH=/opt/homebrew/opt/rustup/bin:/opt/homebrew/opt/openjdk@21/bin:$PATH JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home`;
  the jars the tests and `scripts/kotlinc.sh` read, downloaded from Maven Central into the Gradle
  cache layout (`~/.gradle/caches/modules-2/files-2.1/<group>/<artifact>/<version>/<sha1>/`):
  kotlin-stdlib 2.4.21 and 2.3.21, kotlin-compiler-embeddable, kotlin-script-runtime,
  kotlin-reflect, kotlin-daemon-embeddable 2.4.21, kotlinx-coroutines-core-jvm and -test-jvm
  1.10.2, org.jetbrains:annotations 26.0.2. The upstream test data the tests read is vendored in
  `third_party/kotlin` (Kotlin `v2.4.21`, `scripts/sync_kotlin_testdata.sh`); a Kotlin checkout
  (blobless sparse clone with `compiler/fir/checkers`, `compiler/frontend.common`) is only needed
  by the scripts that read upstream sources. Disk: ~350 GB free; still never
  build the debug profile, and remove worktrees and `target` directories of merged work.
- Never point `CARGO_TARGET_DIR` of a worktree at the main checkout's `target`: workspace
  members are hashed by their path relative to the workspace root, so the worktree's artifacts
  replace the main tree's and mtimes keep them (a stale parser silently passed a syntax case).
- Heavy commands only via `scripts/heavy.sh` (a full conformance run once took 31 GB and
  concurrent runs crashed the machine). ≤3 concurrent agents.
- Never commit anything from the private sample project (code, names, rule semantics).
- Codex jobs cannot write the shared checkout's `.git` nor anything under `~/.cache`: give them a clone under the temporary directory and fetch their branch from it (`git fetch <clone> <branch>:<branch>`); they cannot run `cold.sh` (it writes into the reference worktree).
- The reference worktree's build pins a released plugin; to export its model with the plugin of this checkout run `./gradlew --include-build <ktrs>/gradle-plugin ktrsCheck -Pktrs.bin=<binary>` there (the model must list `outputs`).
- Commit with explicit paths; push via SSH remote `origin` (private GitHub repo) on request.
- Upstream checkouts: Kotlin (sparse) `~/repos/src/github.com/JetBrains/kotlin`, detekt
  `~/repos/src/github.com/detekt/detekt` (v2.0.0-alpha.6), ktlint
  `~/repos/src/github.com/pinterest/ktlint` (1.8.0).

## How to run

Tags `v*` trigger `.github/workflows/release.yml`: native release builds for macOS ARM64,
Linux x86_64 and Linux ARM64, a GitHub Release containing `ktrs-<target>.tar.gz` (only the
`ktrs` executable) and `.tar.gz.sha256` (hex digest only), then the Gradle plugin published
with the tag's version without `v` to GitHub Packages. Latest release: v0.1.17 (2026-11-10); v0.1.1 (2026-11-08) was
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
