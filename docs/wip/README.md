# Unfinished work (patches against main, not committed because they are not validated)

- `cannot-infer-parameter-type.patch` (body/errors.rs): reports CANNOT_INFER_PARAMETER_TYPE on uninferred type arguments (computeTypeArguments + error-node collector). Body conformance: +669 TP, +696 FP. Left: land only after DelegateSession is wired into body (`by Delegates.notNull()` otherwise gets a false positive); PCLA FPs in `inference/pcla/issues/kt67993.kt`.
- `captured-receiver-scopes.patch` (tower_data, calls/tower/levels.rs, calls/mod.rs, body/calls_bridge.rs, typesystem/env.rs, calls/completion/results.rs): ports LocalVariableScopeStorage (CacheLocalVariableScopes, KT-68606) and makes completed call types use IntermediateApproximationToSupertypeAfterCompletionInK2 (captured types kept, as upstream substituteType). Targets the `inference/capturedTypes/equalityOfStarProjection.kt` FPs. Left: build and run conformance_body plus body_smoke; check that `this.value` (explicit `this` with no implicit_value) still gets a fresh captured type, and look for regressions from keeping captured types in call result types.


## codex-checkers-runner-partial.patch
Partial Codex change to crates/ktrs_resolve/tests/conformance_checkers.rs from a cancelled job
(checker additions: const evaluation coverage, JVM checkers, use-site targets). Not built or
tested; review before applying.

## detekt-coroutine-typed-rules.patch (updated 2026-11-08)
CoroutineLaunchedInTestWithoutRunTest, SuspendFunInFinallySection, SuspendFunSwallowedCancellation
plus two resolver changes: `semantic.rs` gives object qualifiers whose source is the callee
reference (`ReferenceInAtomicQualifiedAccess`, e.g. `withContext(NonCancellable)`) their object
type (SuspendFunInFinallySection then passes 5/5), and a first attempt in `dfa_host.rs` at a real
inference bug: a lambda whose last statement is a loop or an assignment
(`runCatching { for (...) {} }`, `run { x = 2 }`) gets an uninferred return type
(`Result<ERROR: Uninferred>`) where kotlinc infers Unit (checked with scripts/kotlinc.sh 2.3.21:
`val u: Int = run { for (i in 1..2) {} }` is INITIALIZER_TYPE_MISMATCH 'Unit'). Marking those
statements `NonExpression` is not enough: the Unit return info does not reach the constraint
system. The 7 SuspendFunSwallowedCancellation failures and the CoroutineLaunchedInTest ones are
mostly this bug. Fix it in the resolver first, then re-check the real project (0 errors,
warnings identical).
