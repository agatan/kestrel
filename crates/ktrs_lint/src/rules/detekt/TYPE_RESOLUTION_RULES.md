# detekt rules that require type resolution

Rules of detekt 2.0.0-alpha.6 annotated with `@RequiresAnalysisApi`. Ported rules use the
semantic model (`ktrs_semantic`, `FileContext::semantic()`) and run only with type resolution
(`ktrs check --lint-task detektMain`), like detekt's `--analysis-mode full`. Their tests
are ported from detekt; cases the resolver cannot pass yet are `#[ignore]`d with the missing fact
as the reason (`cargo test -p ktrs_lint -- --ignored --list`). "Active" is the `active` value in
detekt's default-detekt-config.yml.

| Rule | Rule set | Active by default | Status |
|---|---|---|---|
| LongParameterList | complexity | yes | ported |
| NestedScopeFunctions | complexity | no | ported |
| ReplaceSafeCallChainWithRun | complexity | no | ported |
| NamedArguments | complexity | no | ported |
| CoroutineLaunchedInTestWithoutRunTest | coroutines | no | not yet |
| InjectDispatcher | coroutines | yes | ported |
| RedundantSuspendModifier | coroutines | yes | ported |
| SleepInsteadOfDelay | coroutines | yes | ported |
| SuspendFunWithFlowReturnType | coroutines | yes | ported |
| SuspendFunWithCoroutineScopeReceiver | coroutines | no | ported |
| SuspendFunSwallowedCancellation | coroutines | no | not yet |
| SuspendFunInFinallySection | coroutines | no | not yet |
| InstanceOfCheckForException | exceptions | yes | ported |
| ReturnFromFinally | exceptions | yes | ported |
| ObjectExtendsThrowable | exceptions | no | ported |
| ErrorUsageWithThrowable | exceptions | no | ported |
| MemberNameEqualsClassName | naming | yes | ported |
| NoNameShadowing | naming | yes | ported |
| BooleanPropertyNaming | naming | no | ported |
| NonBooleanPropertyPrefixedWithIs | naming | no | ported |
| SpreadOperator | performance | yes | ported |
| ArrayPrimitive | performance | yes | ported |
| CouldBeSequence | performance | no | ported |
| AvoidReferentialEquality | potential-bugs | yes | ported |
| Deprecation | potential-bugs | no | ported |
| DontDowncastCollectionTypes | potential-bugs | no | ported |
| DoubleMutabilityForCollection | potential-bugs | yes | ported |
| ElseCaseInsteadOfExhaustiveWhen | potential-bugs | no | ported |
| ExitOutsideMain | potential-bugs | no | ported |
| HasPlatformType | potential-bugs | yes | ported |
| ImplicitDefaultLocale | potential-bugs | yes | ported |
| MapGetWithNotNullAssertionOperator | potential-bugs | yes | ported |
| MissingUseCall | potential-bugs | no | ported |
| NullCheckOnMutableProperty | potential-bugs | no | ported |
| UnnamedParameterUse | potential-bugs | no | ported |
| UnnecessaryNotNullOperator | potential-bugs | yes | ported |
| UnnecessaryNotNullCheck | potential-bugs | no | ported |
| UnnecessarySafeCall | potential-bugs | yes | ported |
| UnreachableCode | potential-bugs | yes | ported |
| UnsafeCallOnNullableType | potential-bugs | yes | ported |
| UnsafeCast | potential-bugs | yes | ported |
| IgnoredReturnValue | potential-bugs | yes | ported |
| ImplicitUnitReturnType | potential-bugs | no | ported |
| NullableToStringCall | potential-bugs | no | ported |
| UnreachableCatchBlock | potential-bugs | yes | ported |
| CastToNullableType | potential-bugs | no | ported |
| CastNullableToNonNullableType | potential-bugs | no | ported |
| UnusedUnaryOperator | potential-bugs | yes | ported |
| PropertyUsedBeforeDeclaration | potential-bugs | no | ported |
| CharArrayToStringCall | potential-bugs | no | ported |
| MissingSuperCall | potential-bugs | no | ported |
| CanBeNonNullable | style | no | not yet |
| ForbiddenNamedParam | style | no | ported |
| AbstractClassCanBeConcreteClass | style | yes | ported |
| AbstractClassCanBeInterface | style | yes | ported |
| ObjectLiteralToLambda | style | yes | ported |
| UseDataClass | style | no | ported |
| UnusedImport | style | no | not yet |
| UnusedPrivateFunction | style | yes | ported |
| UnusedPrivateProperty | style | yes | ported |
| UnusedVariable | style | yes | ported |
| UnnecessaryApply | style | yes | ported |
| UnnecessaryAny | style | no | ported |
| UnnecessaryFilter | style | yes | ported |
| NullableBooleanCheck | style | no | ported |
| VarCouldBeVal | style | yes | ported |
| ForbiddenVoid | style | yes | ported |
| ExplicitCollectionElementAccessMethod | style | no | ported |
| UselessCallOnNotNull | style | yes | ported |
| UseRequire | style | yes | ported |
| UseCheckOrError | style | yes | ported |
| UseEmptyCounterpart | style | no | ported |
| UseCheckNotNull | style | yes | ported |
| UseRequireNotNull | style | yes | ported |
| RedundantHigherOrderMapUsage | style | yes | ported |
| UseIfEmptyOrIfBlank | style | no | ported |
| MultilineLambdaItParameter | style | no | ported |
| UseIsNullOrEmpty | style | yes | ported |
| UseOrEmpty | style | yes | ported |
| UseAnyOrNoneInsteadOfFind | style | yes | ported |
| MaxChainedCallsOnSameLine | style | no | ported |
| UseSumOfInsteadOfFlatMapSize | style | no | ported |
| DoubleNegativeExpression | style | no | ported |
| UnnecessaryReversed | style | no | not yet |
| UnnecessaryFullyQualifiedName | style | no | not yet |

Total: 93 rules; 86 ported (all 43 active by default).


## Validation of the remaining-rule ports (2026-11-08)

Upstream checkout: detekt **v2.0.0-alpha.6**. Eleven additional rules are registered only for
full analysis. Their 176 upstream test cases all pass, with no newly ignored cases:

| Rule | Upstream cases |
|---|---:|
| NamedArguments | 24 |
| NestedScopeFunctions | 6 |
| ReplaceSafeCallChainWithRun | 5 |
| ElseCaseInsteadOfExhaustiveWhen | 17 |
| ImplicitUnitReturnType | 10 |
| MissingSuperCall | 9 |
| PropertyUsedBeforeDeclaration | 13 |
| DoubleNegativeExpression | 9 |
| MultilineLambdaItParameter | 18 |
| ForbiddenNamedParam | 26 |
| UseDataClass | 39 |

`cargo test -p ktrs_lint --lib -- --test-threads=4` and
`scripts/heavy.sh cargo test --release -p ktrs_lint` both pass: **4,768 passed, 0 failed,
115 existing ignored tests**. Release doc tests contain no cases. These checks use the
available stdlib/JDK/coroutines classpath; they are not a real-project lint run.

### Removed partial ports

The following fourteen files and their registrations were removed rather than retaining
incorrect behavior. The consumed patch files are deleted; the upstream specs remain the
source for retrying these rules. Observations below describe the rejected implementations,
not a guarantee that every failure requires a resolver change.

| Rule | Reason for exclusion |
|---|---|
| CoroutineLaunchedInTestWithoutRunTest | Misses GlobalScope launches and flow collection, including calls through helper functions (4 failing upstream cases). |
| SuspendFunInFinallySection | Treats NonCancellable and its type alias as unprotected; also miscounts nested suspend calls (2 failing upstream cases). |
| ForbiddenAnnotation | Missing semantic annotation/type facts cause missed Java annotations, aliases and nested annotation constructors (12 failing upstream cases). |
| ForbiddenMethodCall | Operator calls, default-parameter signatures and property accessor calls differ from detekt (15 failing upstream cases). |
| ForbiddenOptIn | Cannot identify the OptIn annotation through the current semantic type lookup (4 failing upstream cases). |
| OptionalUnit | No validated test port; implementation does not handle the explicit-API-mode contract exercised by OptionalUnitSpec. Not registered or shipped. |
| RedundantExplicitType | All 10 upstream cases pass, but a typealias regression fails: `typealias Name = String; fun f() { val name: Name = "hello" }` must retain its explicit type. Expanded types alone cannot identify abbreviations reliably. |
| UnnecessaryBracesAroundTrailingLambda | Misses function-value and suspending function-value invocations (3 failing upstream cases). |
| UnnecessaryInnerClass | Incorrectly reports an inner class that invokes an outer function-valued member (1 failing upstream case). |
| UnnecessaryLet | Parameter-reference counting and invoke handling differ from detekt (4 failing upstream cases). |
| UnnecessaryReversed | Current test classpath resolves `reversed()` to `kotlin.collections.List.reversed`, while detekt's matcher targets the collections extension; 5 upstream cases fail. |
| UseIfEmptyOrIfBlank | The upstream String.isEmpty case does not produce the required finding. Negated-condition expectations must remain one finding, not zero. |

### Other unported rules

The nine rules below had no implementation in either consumed patch and remain unported.
Their upstream analysis requirements still need a complete implementation and test port:

- SuspendFunSwallowedCancellation: catch/rethrow and cancellation propagation.
- CanBeNonNullable: assignments, writes, delegates and nullability across all references.
- UnusedImport: import aliases, KDoc references, implicit calls and companion imports.
- UnnecessaryFullyQualifiedName: scope-sensitive accessibility, imports and shadowing.

Remaining: **7** rules, all disabled by default.

### Ported later (2026-11-08, started by Codex, verified here)

All upstream spec cases ported as tests: CouldBeSequence, NullCheckOnMutableProperty,
UnnamedParameterUse pass completely; MissingUseCall passes all but one case, ignored with its
reason (it reports `it.lines()`, a `java.util.stream.Stream`, inside a `use` lambda). New
semantic facts: `for_loop_calls`, `top_level_callables`, `inspect_declaration` (declarations
of other source files), `has_stable_parameter_names`. Partial ports of
CoroutineLaunchedInTestWithoutRunTest, SuspendFunInFinallySection and
SuspendFunSwallowedCancellation (14 failing upstream cases between them) are kept in
`docs/wip/detekt-coroutine-typed-rules.patch`.

Style rules landed the same way, each with at least its upstream cases:
ExplicitCollectionElementAccessMethod, ForbiddenOptIn, OptionalUnit (explicit API mode is a
language setting from the model), RedundantExplicitType (with the typealias regression case),
UnnecessaryAny, UnnecessaryBracesAroundTrailingLambda, UnnecessaryInnerClass, UnnecessaryLet.
ForbiddenAnnotation, ForbiddenMethodCall and MaxChainedCallsOnSameLine followed (lambda
annotations, annotations of implicitly typed functions, `==` resolving to `equals`, package
qualifiers). UseIfEmptyOrIfBlank followed once members of JVM-mapped classes hidden by Kotlin
(`CharSequence.isEmpty()` of JDK 15+) are hidden at call sites. Partial ports of
UnnecessaryReversed, UnusedImport and an
untested CanBeNonNullable are in `docs/wip/detekt-style-typed-rules.patch`.
