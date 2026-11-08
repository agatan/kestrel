# detekt rules that require type resolution

Rules of detekt 2.0.0-alpha.6 annotated with `@RequiresAnalysisApi`. Ported rules use the
semantic model (`ktrs_semantic`, `FileContext::semantic()`) and run only with type resolution
(`ktrs lint --model ... --task detektMain`), like detekt's `--analysis-mode full`. Their tests
are ported from detekt; cases the resolver cannot pass yet are `#[ignore]`d with the missing fact
as the reason (`cargo test -p ktrs_lint -- --ignored --list`). "Active" is the `active` value in
detekt's default-detekt-config.yml.

| Rule | Rule set | Active by default | Status |
|---|---|---|---|
| LongParameterList | complexity | yes | ported |
| NestedScopeFunctions | complexity | no | not yet |
| ReplaceSafeCallChainWithRun | complexity | no | not yet |
| NamedArguments | complexity | no | not yet |
| CoroutineLaunchedInTestWithoutRunTest | coroutines | no | not yet |
| InjectDispatcher | coroutines | yes | ported |
| RedundantSuspendModifier | coroutines | yes | ported |
| SleepInsteadOfDelay | coroutines | yes | ported |
| SuspendFunWithFlowReturnType | coroutines | yes | ported |
| SuspendFunWithCoroutineScopeReceiver | coroutines | no | not yet |
| SuspendFunSwallowedCancellation | coroutines | no | not yet |
| SuspendFunInFinallySection | coroutines | no | not yet |
| InstanceOfCheckForException | exceptions | yes | ported |
| ReturnFromFinally | exceptions | yes | ported |
| ObjectExtendsThrowable | exceptions | no | not yet |
| ErrorUsageWithThrowable | exceptions | no | not yet |
| MemberNameEqualsClassName | naming | yes | ported |
| NoNameShadowing | naming | yes | ported |
| BooleanPropertyNaming | naming | no | not yet |
| NonBooleanPropertyPrefixedWithIs | naming | no | not yet |
| SpreadOperator | performance | yes | ported |
| ArrayPrimitive | performance | yes | ported |
| CouldBeSequence | performance | no | not yet |
| AvoidReferentialEquality | potential-bugs | yes | ported |
| Deprecation | potential-bugs | no | ported |
| DontDowncastCollectionTypes | potential-bugs | no | not yet |
| DoubleMutabilityForCollection | potential-bugs | yes | ported |
| ElseCaseInsteadOfExhaustiveWhen | potential-bugs | no | not yet |
| ExitOutsideMain | potential-bugs | no | not yet |
| HasPlatformType | potential-bugs | yes | ported |
| ImplicitDefaultLocale | potential-bugs | yes | ported |
| MapGetWithNotNullAssertionOperator | potential-bugs | yes | ported |
| MissingUseCall | potential-bugs | no | not yet |
| NullCheckOnMutableProperty | potential-bugs | no | not yet |
| UnnamedParameterUse | potential-bugs | no | not yet |
| UnnecessaryNotNullOperator | potential-bugs | yes | ported |
| UnnecessaryNotNullCheck | potential-bugs | no | not yet |
| UnnecessarySafeCall | potential-bugs | yes | ported |
| UnreachableCode | potential-bugs | yes | ported |
| UnsafeCallOnNullableType | potential-bugs | yes | ported |
| UnsafeCast | potential-bugs | yes | ported |
| IgnoredReturnValue | potential-bugs | yes | ported |
| ImplicitUnitReturnType | potential-bugs | no | not yet |
| NullableToStringCall | potential-bugs | no | not yet |
| UnreachableCatchBlock | potential-bugs | yes | ported |
| CastToNullableType | potential-bugs | no | not yet |
| CastNullableToNonNullableType | potential-bugs | no | not yet |
| UnusedUnaryOperator | potential-bugs | yes | ported |
| PropertyUsedBeforeDeclaration | potential-bugs | no | not yet |
| CharArrayToStringCall | potential-bugs | no | not yet |
| MissingSuperCall | potential-bugs | no | not yet |
| CanBeNonNullable | style | no | not yet |
| ForbiddenAnnotation | style | no | not yet |
| ForbiddenMethodCall | style | no | not yet |
| ForbiddenNamedParam | style | no | not yet |
| ForbiddenOptIn | style | no | not yet |
| AbstractClassCanBeConcreteClass | style | yes | ported |
| AbstractClassCanBeInterface | style | yes | ported |
| UnnecessaryInnerClass | style | no | not yet |
| ObjectLiteralToLambda | style | yes | ported |
| OptionalUnit | style | no | not yet |
| UseDataClass | style | no | not yet |
| UnusedImport | style | no | not yet |
| UnusedPrivateFunction | style | yes | ported |
| UnusedPrivateProperty | style | yes | ported |
| UnusedVariable | style | yes | ported |
| UnnecessaryApply | style | yes | ported |
| UnnecessaryAny | style | no | not yet |
| UnnecessaryBracesAroundTrailingLambda | style | no | not yet |
| UnnecessaryFilter | style | yes | ported |
| UnnecessaryLet | style | no | not yet |
| NullableBooleanCheck | style | no | not yet |
| VarCouldBeVal | style | yes | ported |
| ForbiddenVoid | style | yes | ported |
| ExplicitCollectionElementAccessMethod | style | no | not yet |
| UselessCallOnNotNull | style | yes | ported |
| UseRequire | style | yes | ported |
| UseCheckOrError | style | yes | ported |
| RedundantExplicitType | style | no | not yet |
| UseEmptyCounterpart | style | no | not yet |
| UseCheckNotNull | style | yes | ported |
| UseRequireNotNull | style | yes | ported |
| RedundantHigherOrderMapUsage | style | yes | ported |
| UseIfEmptyOrIfBlank | style | no | not yet |
| MultilineLambdaItParameter | style | no | not yet |
| UseIsNullOrEmpty | style | yes | ported |
| UseOrEmpty | style | yes | ported |
| UseAnyOrNoneInsteadOfFind | style | yes | ported |
| MaxChainedCallsOnSameLine | style | no | not yet |
| UseSumOfInsteadOfFlatMapSize | style | no | not yet |
| DoubleNegativeExpression | style | no | not yet |
| UnnecessaryReversed | style | no | not yet |
| UnnecessaryFullyQualifiedName | style | no | not yet |

Total: 93 rules; 44 ported (all 43 active by default, plus Deprecation).
