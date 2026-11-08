# Unfinished work (patches against main, not committed because they are not validated)

- `cannot-infer-parameter-type.patch` (body/errors.rs): reports CANNOT_INFER_PARAMETER_TYPE on uninferred type arguments (computeTypeArguments + error-node collector). Body conformance: +669 TP, +696 FP. Left: land only after DelegateSession is wired into body (`by Delegates.notNull()` otherwise gets a false positive); PCLA FPs in `inference/pcla/issues/kt67993.kt`.
- `captured-receiver-scopes.patch` (tower_data, calls/tower/levels.rs, calls/mod.rs, body/calls_bridge.rs, typesystem/env.rs, calls/completion/results.rs): ports LocalVariableScopeStorage (CacheLocalVariableScopes, KT-68606) and makes completed call types use IntermediateApproximationToSupertypeAfterCompletionInK2 (captured types kept, as upstream substituteType). Targets the `inference/capturedTypes/equalityOfStarProjection.kt` FPs. Left: build and run conformance_body plus body_smoke; check that `this.value` (explicit `this` with no implicit_value) still gets a fresh captured type, and look for regressions from keeping captured types in call result types.

## codex-detekt-type-rules-partial.patch
Partial Codex port of 10 of the 34 remaining detekt type-resolution rules (NestedScopeFunctions,
ReplaceSafeCallChainWithRun, SuspendFunInFinallySection, ElseCaseInsteadOfExhaustiveWhen,
ImplicitUnitReturnType, MissingSuperCall, DoubleNegativeExpression, MultilineLambdaItParameter,
RedundantExplicitType, UnnecessaryBracesAroundTrailingLambda). Cancelled mid-way: NOT built or
tested. Apply, build, port the detekt tests, then update TYPE_RESOLUTION_RULES.md.

## codex-checkers-runner-partial.patch
Partial Codex change to crates/ktrs_resolve/tests/conformance_checkers.rs from a cancelled job
(checker additions: const evaluation coverage, JVM checkers, use-site targets). Not built or
tested; review before applying.

## codex-detekt-type-rules-partial-2.patch
Second partial Codex attempt at the remaining detekt type rules (NamedArguments,
CoroutineLaunchedInTestWithoutRunTest, NullCheckOnMutableProperty, PropertyUsedBeforeDeclaration,
UnnamedParameterUse, Forbidden{Annotation,MethodCall,NamedParam,OptIn}, OptionalUnit,
UnnecessaryInnerClass, UnnecessaryLet, UnnecessaryReversed, UseDataClass, UseIfEmptyOrIfBlank, ...).
Overlaps with the first patch; stopped mid-way, NOT built or tested. Reconcile both, then build/test.
