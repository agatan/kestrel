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
| CoroutineLaunchedInTestWithoutRunTest | coroutines | no | ported |
| InjectDispatcher | coroutines | yes | ported |
| RedundantSuspendModifier | coroutines | yes | ported |
| SleepInsteadOfDelay | coroutines | yes | ported |
| SuspendFunWithFlowReturnType | coroutines | yes | ported |
| SuspendFunWithCoroutineScopeReceiver | coroutines | no | ported |
| SuspendFunSwallowedCancellation | coroutines | no | ported |
| SuspendFunInFinallySection | coroutines | no | ported |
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
| CanBeNonNullable | style | no | ported |
| ForbiddenNamedParam | style | no | ported |
| AbstractClassCanBeConcreteClass | style | yes | ported |
| AbstractClassCanBeInterface | style | yes | ported |
| ObjectLiteralToLambda | style | yes | ported |
| UseDataClass | style | no | ported |
| UnusedImport | style | no | ported |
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
| UnnecessaryReversed | style | no | ported |
| UnnecessaryFullyQualifiedName | style | no | ported |

Total: 93 rules; 93 ported (all 43 active by default).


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
| ForbiddenAnnotation | Missing semantic annotation/type facts cause missed Java annotations, aliases and nested annotation constructors (12 failing upstream cases). |
| ForbiddenMethodCall | Operator calls, default-parameter signatures and property accessor calls differ from detekt (15 failing upstream cases). |
| ForbiddenOptIn | Cannot identify the OptIn annotation through the current semantic type lookup (4 failing upstream cases). |
| OptionalUnit | No validated test port; implementation does not handle the explicit-API-mode contract exercised by OptionalUnitSpec. Not registered or shipped. |
| RedundantExplicitType | All 10 upstream cases pass, but a typealias regression fails: `typealias Name = String; fun f() { val name: Name = "hello" }` must retain its explicit type. Expanded types alone cannot identify abbreviations reliably. |
| UnnecessaryBracesAroundTrailingLambda | Misses function-value and suspending function-value invocations (3 failing upstream cases). |
| UnnecessaryInnerClass | Incorrectly reports an inner class that invokes an outer function-valued member (1 failing upstream case). |
| UnnecessaryLet | Parameter-reference counting and invoke handling differ from detekt (4 failing upstream cases). |

### Ported later (2026-11-08, started by Codex, verified here)

All upstream spec cases ported as tests: CouldBeSequence, NullCheckOnMutableProperty,
UnnamedParameterUse pass completely; MissingUseCall passes all but one case, ignored with its
reason (it reports `it.lines()`, a `java.util.stream.Stream`, inside a `use` lambda). New
semantic facts: `for_loop_calls`, `top_level_callables`, `inspect_declaration` (declarations
of other source files), `has_stable_parameter_names`. CoroutineLaunchedInTestWithoutRunTest, SuspendFunInFinallySection and
SuspendFunSwallowedCancellation followed once two resolver gaps were fixed: lambdas whose last
statement is an assignment or a loop return `Unit` (`lastStatement as? FirExpression ?:
Unit`, `FirBlock.lastExpression`), and object qualifiers used as values (`withContext(NonCancellable)`)
have their object type in the semantic view. One SuspendFunSwallowedCancellation case is ignored
with its reason (the implicit invoke of a suspend function value).

Style rules landed the same way, each with at least its upstream cases:
ExplicitCollectionElementAccessMethod, ForbiddenOptIn, OptionalUnit (explicit API mode is a
language setting from the model), RedundantExplicitType (with the typealias regression case),
UnnecessaryAny, UnnecessaryBracesAroundTrailingLambda, UnnecessaryInnerClass, UnnecessaryLet.
ForbiddenAnnotation, ForbiddenMethodCall and MaxChainedCallsOnSameLine followed (lambda
annotations, annotations of implicitly typed functions, `==` resolving to `equals`, package
qualifiers). UseIfEmptyOrIfBlank followed once members of JVM-mapped classes hidden by Kotlin
(`CharSequence.isEmpty()` of JDK 15+, `List.reversed()` of JDK 21) are hidden at call sites,
and UnnecessaryReversed with it. UnusedImport landed with all its upstream cases (infix operation references, constructor references matched by text, alias-aware imported names); an
untested CanBeNonNullable draft was kept in a patch (since consumed, see below).

### Last two rules (2026-11-08)

Remaining: **0** rules.

- CanBeNonNullable: all 130 upstream cases ported; 125 pass, the 5 that detekt itself marks
  `@Disabled` (delegate body types, KT-66039, and the Kotlin 2.3 `if` typing change) are ignored
  with that reason and fail here just as in detekt. New semantic fact:
  `property_delegate_calls` (the `provideDelegate`/`getValue`/`setValue` calls of a property
  delegate, `KtPropertyDelegate.mainReference.resolveToSymbols()`).
- UnnecessaryFullyQualifiedName: all 94 upstream cases (78 tests plus 16 parameterized rows)
  pass, none ignored. Qualified types are resolved by name (`class_type`, longest package
  prefix), class literals through their `KClass<T>` type, calls through `call()`. The
  name-collision scope (`scopeContext(...).compositeScope` without default imports) is
  rebuilt from explicit and star imports, the file's package, enclosing classes (own and
  inherited callables, nested classifiers of the class, its supertypes and companion),
  preceding local declarations and enclosing parameters.
