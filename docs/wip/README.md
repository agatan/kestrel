# Unfinished work (patches against main, not committed because they are not validated)

- `cannot-infer-parameter-type.patch` (body/errors.rs): reports CANNOT_INFER_PARAMETER_TYPE on uninferred call type arguments. Evaluation on top of member/top-level delegate sessions is in progress; see below.
- `captured-receiver-scopes.patch` (tower_data, calls/tower/levels.rs, calls/mod.rs, body/calls_bridge.rs, typesystem/env.rs, calls/completion/results.rs): ports LocalVariableScopeStorage (CacheLocalVariableScopes, KT-68606) and makes completed call types use IntermediateApproximationToSupertypeAfterCompletionInK2 (captured types kept, as upstream substituteType). Targets the `inference/capturedTypes/equalityOfStarProjection.kt` FPs. Left: build and run conformance_body plus body_smoke; check that `this.value` (explicit `this` with no implicit_value) still gets a fresh captured type, and look for regressions from keeping captured types in call result types.


## codex-checkers-runner-partial.patch
Partial Codex change to crates/ktrs_resolve/tests/conformance_checkers.rs from a cancelled job
(checker additions: const evaluation coverage, JVM checkers, use-site targets). Not built or
tested; review before applying.


## cannot-infer-parameter-type.patch (2026-11-08)
CANNOT_INFER_PARAMETER_TYPE reporting (`body/errors.rs`): reports uninferred type arguments at the explicit type argument or callee source.
Local, member and top-level delegated properties now share a `FirDelegatedPropertyInferenceSession`.
Accessor arenas remain private until inference finishes. Reporting is being remeasured on top
of this port, with focused inject/notNull/provideDelegate tests; see `docs/STATUS.md`.
