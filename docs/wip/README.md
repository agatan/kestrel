# Unfinished work (patches against main, not committed because they are not validated)

- (superseded by `delegate-session-and-cannot-infer.patch`) `cannot-infer-parameter-type.patch` (body/errors.rs): reports CANNOT_INFER_PARAMETER_TYPE on uninferred type arguments (computeTypeArguments + error-node collector). Body conformance: +669 TP, +696 FP. Left: land only after DelegateSession is wired into body (`by Delegates.notNull()` otherwise gets a false positive); PCLA FPs in `inference/pcla/issues/kt67993.kt`.
- `captured-receiver-scopes.patch` (tower_data, calls/tower/levels.rs, calls/mod.rs, body/calls_bridge.rs, typesystem/env.rs, calls/completion/results.rs): ports LocalVariableScopeStorage (CacheLocalVariableScopes, KT-68606) and makes completed call types use IntermediateApproximationToSupertypeAfterCompletionInK2 (captured types kept, as upstream substituteType). Targets the `inference/capturedTypes/equalityOfStarProjection.kt` FPs. Left: build and run conformance_body plus body_smoke; check that `this.value` (explicit `this` with no implicit_value) still gets a fresh captured type, and look for regressions from keeping captured types in call result types.


## codex-checkers-runner-partial.patch
Partial Codex change to crates/ktrs_resolve/tests/conformance_checkers.rs from a cancelled job
(checker additions: const evaluation coverage, JVM checkers, use-site targets). Not built or
tested; review before applying.


## delegate-session-and-cannot-infer.patch (2026-11-08)
CANNOT_INFER_PARAMETER_TYPE reporting (`body/errors.rs`, from the former patch: body conformance
recall 64.7% -> 73.0%, precision 58.8% -> 58.2%) plus a first wiring of
`FirDelegatedPropertyInferenceSession` for local delegated variables
(`transform_local_delegated_variable` in `body/declarations.rs`): the delegate expression is
resolved in `ResolutionMode::Delegate` without completion, `provideDelegate` and the accessors run
with `InferenceSession::Delegate`, the session is completed and its writes applied, and an implicit
variable type is the getter type before completion substituted with the final substitutor.
Status: `val x: String by box()` (member `getValue`) works; `val z by lazy { "a" }` panics in
incorporation ("Type variable T should not be fixed": the `getValue` extension's receiver
constraint `Lazy<Tv_lazy> <: Lazy<Tv_getValue>` during the partial completion inside the session;
check how outer variables of the session base are kept unfixed, `custom_completion_mode`,
`process_partially_resolved_call` / `replace_content_with`). Without the session, the real
project gets ~4,950 false CANNOT_INFER_PARAMETER_TYPE errors on `val x: T by inject()` (Koin):
the delegate's `T` is only inferable from `getValue` with the variable type. Member/top-level
delegated properties still complete the delegate on its own (their getter bodies are separate
published arenas: completion writes would cross arenas).
Finding (later): at session creation the base storage has the delegate's type variable but no
not-fixed variables: the delegate call (`lazy { }`) is already completed before the session
exists, so `getValue`'s receiver constraint mentions a fixed variable. Check what completes the
delegate in `ResolutionMode::Delegate` (lambda analysis / `analyze_remaining_lambda_arguments`).

Progress (later the same day): fixed in the patch: the unsuccessful `provideDelegate` (an
`ErrorFunction` candidate counted as successful) no longer replaces the session's system; the
remaining-lambda analysis skips `provideDelegate` calls (it analyzed the delegate's lambdas);
an explicit variable type is the getter's return type before its body is resolved. Local
`val x: T by inject()` and `by lazy { }` now infer (test in the patch). On the real project the
session alone leaves the output identical; with CANNOT_INFER reporting 213 false errors remain,
all member/top-level delegated properties (`private val x: T by inject()` in classes), which
still complete the delegate on their own: their getter bodies are separate published arenas, so
the session needs the getter resolved without publishing (`with_private_body`) and the writes
applied before publication. Open regressions of the patch: body_smoke `delegated_properties`
(`val w by P("s")` with a member `provideDelegate`: UNRESOLVED_REFERENCE P/length) and body
conformance precision 58.8% -> 57.8%.
