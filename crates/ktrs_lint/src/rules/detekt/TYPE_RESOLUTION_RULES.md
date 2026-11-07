# detekt rules that require type resolution (not ported yet)

Rules of detekt 2.0.0-alpha.6 annotated with `@RequiresAnalysisApi` in the rule sets ported to
`crates/ktrs_lint/src/rules/detekt/`. They will be ported once the ktrs resolver API exists.
"Active" is the `active` value in detekt's default-detekt-config.yml.

| Rule | Rule set | Active by default |
|---|---|---|
| LongParameterList | complexity | yes |
| NestedScopeFunctions | complexity | no |
| ReplaceSafeCallChainWithRun | complexity | no |
| NamedArguments | complexity | no |
| CoroutineLaunchedInTestWithoutRunTest | coroutines | no |
| InjectDispatcher | coroutines | yes |
| RedundantSuspendModifier | coroutines | yes |
| SleepInsteadOfDelay | coroutines | yes |
| SuspendFunWithFlowReturnType | coroutines | yes |
| SuspendFunWithCoroutineScopeReceiver | coroutines | no |
| SuspendFunSwallowedCancellation | coroutines | no |
| SuspendFunInFinallySection | coroutines | no |
| InstanceOfCheckForException | exceptions | yes |
| ReturnFromFinally | exceptions | yes |
| ObjectExtendsThrowable | exceptions | no |
| ErrorUsageWithThrowable | exceptions | no |
| MemberNameEqualsClassName | naming | yes |
| NoNameShadowing | naming | yes |
| BooleanPropertyNaming | naming | no |
| NonBooleanPropertyPrefixedWithIs | naming | no |
| SpreadOperator | performance | yes |
| ArrayPrimitive | performance | yes |
| CouldBeSequence | performance | no |
| AvoidReferentialEquality | potential-bugs | yes |
| Deprecation | potential-bugs | no |
| DontDowncastCollectionTypes | potential-bugs | no |
| DoubleMutabilityForCollection | potential-bugs | yes |
| ElseCaseInsteadOfExhaustiveWhen | potential-bugs | no |
| ExitOutsideMain | potential-bugs | no |
| HasPlatformType | potential-bugs | yes |
| ImplicitDefaultLocale | potential-bugs | yes |
| MapGetWithNotNullAssertionOperator | potential-bugs | yes |
| MissingUseCall | potential-bugs | no |
| NullCheckOnMutableProperty | potential-bugs | no |
| UnnamedParameterUse | potential-bugs | no |
| UnnecessaryNotNullOperator | potential-bugs | yes |
| UnnecessaryNotNullCheck | potential-bugs | no |
| UnnecessarySafeCall | potential-bugs | yes |
| UnreachableCode | potential-bugs | yes |
| UnsafeCallOnNullableType | potential-bugs | yes |
| UnsafeCast | potential-bugs | yes |
| IgnoredReturnValue | potential-bugs | yes |
| ImplicitUnitReturnType | potential-bugs | no |
| NullableToStringCall | potential-bugs | no |
| UnreachableCatchBlock | potential-bugs | yes |
| CastToNullableType | potential-bugs | no |
| CastNullableToNonNullableType | potential-bugs | no |
| UnusedUnaryOperator | potential-bugs | yes |
| PropertyUsedBeforeDeclaration | potential-bugs | no |
| CharArrayToStringCall | potential-bugs | no |
| MissingSuperCall | potential-bugs | no |
| CanBeNonNullable | style | no |
| ForbiddenAnnotation | style | no |
| ForbiddenMethodCall | style | no |
| ForbiddenNamedParam | style | no |
| ForbiddenOptIn | style | no |
| AbstractClassCanBeConcreteClass | style | yes |
| AbstractClassCanBeInterface | style | yes |
| UnnecessaryInnerClass | style | no |
| ObjectLiteralToLambda | style | yes |
| OptionalUnit | style | no |
| UseDataClass | style | no |
| UnusedImport | style | no |
| UnusedPrivateFunction | style | yes |
| UnusedPrivateProperty | style | yes |
| UnusedVariable | style | yes |
| UnnecessaryApply | style | yes |
| UnnecessaryAny | style | no |
| UnnecessaryBracesAroundTrailingLambda | style | no |
| UnnecessaryFilter | style | yes |
| UnnecessaryLet | style | no |
| NullableBooleanCheck | style | no |
| VarCouldBeVal | style | yes |
| ForbiddenVoid | style | yes |
| ExplicitCollectionElementAccessMethod | style | no |
| UselessCallOnNotNull | style | yes |
| UseRequire | style | yes |
| UseCheckOrError | style | yes |
| RedundantExplicitType | style | no |
| UseEmptyCounterpart | style | no |
| UseCheckNotNull | style | yes |
| UseRequireNotNull | style | yes |
| RedundantHigherOrderMapUsage | style | yes |
| UseIfEmptyOrIfBlank | style | no |
| MultilineLambdaItParameter | style | no |
| UseIsNullOrEmpty | style | yes |
| UseOrEmpty | style | yes |
| UseAnyOrNoneInsteadOfFind | style | yes |
| MaxChainedCallsOnSameLine | style | no |
| UseSumOfInsteadOfFlatMapSize | style | no |
| DoubleNegativeExpression | style | no |
| UnnecessaryReversed | style | no |
| UnnecessaryFullyQualifiedName | style | no |

Total: 93 rules.
