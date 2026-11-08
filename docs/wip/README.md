# Unfinished work (patches against main, not committed because they are not validated)

- `captured-receiver-scopes.patch` (tower_data, calls/tower/levels.rs, calls/mod.rs, body/calls_bridge.rs, typesystem/env.rs, calls/completion/results.rs): ports LocalVariableScopeStorage (CacheLocalVariableScopes, KT-68606) and makes completed call types use IntermediateApproximationToSupertypeAfterCompletionInK2 (captured types kept, as upstream substituteType). Targets the `inference/capturedTypes/equalityOfStarProjection.kt` FPs. Left: build and run conformance_body plus body_smoke; check that `this.value` (explicit `this` with no implicit_value) still gets a fresh captured type, and look for regressions from keeping captured types in call result types.


## codex-checkers-runner-partial.patch
Partial Codex change to crates/ktrs_resolve/tests/conformance_checkers.rs from a cancelled job
(checker additions: const evaluation coverage, JVM checkers, use-site targets). Not built or
tested; review before applying.
