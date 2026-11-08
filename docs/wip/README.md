# Unfinished work (patches against main, not committed because they are not validated)

- (see the section below) `cannot-infer-parameter-type.patch` (body/errors.rs): reports CANNOT_INFER_PARAMETER_TYPE on uninferred type arguments (computeTypeArguments + error-node collector). Body conformance: +669 TP, +696 FP. Left: land only after DelegateSession is wired into body (`by Delegates.notNull()` otherwise gets a false positive); PCLA FPs in `inference/pcla/issues/kt67993.kt`.
- `captured-receiver-scopes.patch` (tower_data, calls/tower/levels.rs, calls/mod.rs, body/calls_bridge.rs, typesystem/env.rs, calls/completion/results.rs): ports LocalVariableScopeStorage (CacheLocalVariableScopes, KT-68606) and makes completed call types use IntermediateApproximationToSupertypeAfterCompletionInK2 (captured types kept, as upstream substituteType). Targets the `inference/capturedTypes/equalityOfStarProjection.kt` FPs. Left: build and run conformance_body plus body_smoke; check that `this.value` (explicit `this` with no implicit_value) still gets a fresh captured type, and look for regressions from keeping captured types in call result types.


## codex-checkers-runner-partial.patch
Partial Codex change to crates/ktrs_resolve/tests/conformance_checkers.rs from a cancelled job
(checker additions: const evaluation coverage, JVM checkers, use-site targets). Not built or
tested; review before applying.


## cannot-infer-parameter-type.patch (2026-11-08)
CANNOT_INFER_PARAMETER_TYPE reporting (`body/errors.rs`): body conformance recall 64.7% -> 73.0%.
Local delegated variables now run in a `FirDelegatedPropertyInferenceSession` (landed), so
`val x: T by inject()` infers inside functions; on the real project the patch still reports 213
false errors, all member/top-level delegated properties (`private val x: T by inject()` in
classes), which complete the delegate on their own: their getter bodies are separate published
arenas, so the session needs the getter resolved without publishing (`with_private_body`) and
the completion writes applied before publication.

## member-delegate-session.patch (2026-11-08)
First attempt at the delegate inference session for member/top-level delegated properties
(`transform_file_delegated_property`): accessor bodies resolved without publication
(`deferred_publication` in `resolve_code`), session writes applied per arena
(`with_resolved_body_as_current`, `CompletionWrite::expr`). Broken: body_smoke
`delegated_properties` fails and the real project gets internal errors in 429 files; debug
before landing.
