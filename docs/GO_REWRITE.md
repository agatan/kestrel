# Go rewrite of kestrel

> **Cutover (2026-12-02): the port is complete and the Rust implementation is removed.** The Go
> module moved from `go/` to the repository root (`go/internal/...` below is now `internal/...`,
> `go/cmd/kestrel` is `cmd/kestrel`, the module path is `github.com/agatan/kestrel`). `crates/`,
> `Cargo.toml`, the Rust oracle (`kestrel-oracle`) and the differential tests against it are gone;
> the test fixtures they shared moved to `testdata/` (`testdata/everyday`, `testdata/jvm`), the
> package `go/internal/oracle` became `internal/harness`. Everything below that mentions `crates/`,
> the oracle or Rust-vs-Go parity is the historical record of the port.

Owner's direction (2026-11-30): "Turn CI off once and start the port. Compatibility and performance
are everything." Later the same day: "Aim to match upstream rather than the Rust version." This
file is the plan, the design rules and the current state of the Go port.

## Compatibility baseline

**The source of truth is upstream, not the Rust kestrel.** That means kotlinc 2.4.21, its PSI test
data (`third_party/kotlin`, pinned), the JVM specification and its reference implementations
(java.util.zip's zlib, the jimage format of the JDK), the Kotlin metadata schema
(`third_party/kotlin/core/metadata*`, read with protobuf-java lite semantics), and the upstream
detekt and ktlint rules. The Rust kestrel
stays in the tree, unchanged, for two jobs:
- the **regression scaffold**: a byte-for-byte differential oracle on large corpora;
- the **speed baseline**.

Where the Rust kestrel differs from upstream, the Go port follows upstream. Each such difference is
listed here. The differential tests set `syntax.Parser.RustOracleCompat` (and normalize debug
names), so they reproduce exactly these listed differences and still compare everything else
byte for byte. Without the flag, the Go port behaves like kotlinc.

| # | Difference of the Rust kestrel from kotlinc 2.4.21 | Go | Evidence |
|---|---|---|---|
| R1 | PSI debug name of `FUN` nodes is `FUNCTION` (kind.rs) | `FUN`, as KtNodeTypes (kindgen `upstreamDebugNames`) | 333 PSI test dumps; the oracle's tree dump maps it back |
| R2 | No accessor parsing after a member destructuring declaration | Parses them ("Property getter or setter expected") | `destructuring/ktij23263.txt`, `functionReceivers/PropertiesWithFunctionReceiversRecovery.txt` |
| R3 | KDoc is one token, not the KDoc subtree of KDocLexer | **Open**: same as Rust for now; the PSI test collapses expected KDoc subtrees | KDoc nodes in the PSI test dumps |
| R4 | The metadata proto decodes fields and one enum value that are not in the 2.4.21 schema: Function/Property `companion_extension_receiver_type(_id)`, Type `rich_error(_id)` and `union_type_annotation`, ValueParameter `equality_bound_type(_id)`, EffectType `RETURNS_PARAMETER` | Decodes exactly the vendored schema (`protogen.py` generates the Go messages from it and fails on any other difference). The oracle dump prints those fields empty. The library deserializer follows: no `IS_RICH_ERROR` class flag (2.4.21's `Flags.java` has none), no companion extension receivers, no `RETURNS_PARAMETER` effects, no rich error union types | `metadata.proto` and `Flags.java` at the pinned commit; `RUST_ONLY` in `protogen.py` |
| R5 | `MetadataVersion::INSTANCE` is 2.5.0 | 2.4.0, as kotlinc 2.4.21 (`metadata.Kotlinc2421`, the default); `metadata.RustOracle` (2.5.0) exists for the differential tests only. Likewise the library deserializer defaults to language version 2.4 (`LanguageVersion.LATEST_STABLE` of 2.4.21; Rust: 2.5); `library.RustOracleOptions` reproduces Rust | upstream `MetadataVersion.kt`, `LanguageVersion.kt` |
| R6 | `.kotlin_module` files always load | `loadModuleMapping`: an incompatible version yields an empty mapping unless `SkipMetadataVersionCheck`; `IsJvmPackageNameSupported` as upstream | upstream `ModuleMapping.kt` |
| R7 | A singular message field that occurs twice is replaced, and required fields are checked at each message's end | Merged (protobuf semantics, at any depth: presence bits live in the message), and required fields are checked on the final message after the whole parse, like protobuf-java's `isInitialized`; a malformed stream is reported before a missing field | `TestMergeAndRequired`, `TestNestedMergeKeepsPresence` |
| R8 | The jimage lookup hash runs over the UTF-8 bytes of the name | Over the modified UTF-8 of each UTF-16 char (NUL as C0 80, supplementary characters as two surrogates), as `ImageStringsReader.unmaskedHash` | `TestHashModifiedUTF8` |
| R9 | Java `float` literals (and hex float literals) are parsed as `double`, then rounded to `float` (double rounding: `1.00000005960464477550f` becomes `1.0f`) | Rounded once to the literal's type, like javac (`Float.parseFloat`); hex floats through the same correctly rounded parser | `TestConstantFolding` (that literal); no literal of the JDK sources differs |
| R10 | `\u+041` is a Unicode escape (`u16::from_str_radix` takes a leading `+`); the Java parser's nesting counter is not restored after a "nesting too deep" error | Exactly four hex digits, as JLS 3.3 and javac; the counter is restored | lexer and parser unit tests; the mutant differential shows no other effect |
| R11 | A `\` produced by a Unicode escape resets the backslash count, so `\u005c\\u0041` reads as `\\\u0041` (javac: `\\A`); malformed escapes (`\uZZZZ`, also in comments) are silently kept | javac's `UnicodeReader` state machine (the escaped backslash counts in the run but does not end it; `\u005c\u005a` stays `\Z`); a malformed escape is a parse error | `TestUnicodeEscapes` (cases checked by compiling each with javac 21) |
| R12 | Floating-point literals out of range fold to infinity or zero (`1e100f`, `1e-400`) | Not constants: javac rejects them ("floating-point number too large/small", JLS 3.10.2); a literal whose digits are all zero stays `0` | `TestConstantFolding`; checked with javac 21 |
| R13 | The error type of a type reference with the wrong number of type arguments (and the outer-class argument errors) renders as `??? (WrongNumberOfTypeArguments { desired: 0, symbol: ClassSymbol(15295), source: ... }: B)` in diagnostic arguments: a Debug dump of the internal diagnostic with symbol and node ids | `??? (Wrong number of type arguments)`, `ConeDiagnostic.readableDescriptionAsTypeConstructor` (the reason) as kotlinc renders it | upstream `ConeDiagnostics.kt`, `ConeTypeRendererForReadability.renderDiagnostic` |
| R14 | A compact canonical record constructor (`R { ... }`) of a Java source has no parameters, is not primary, and an implicit public canonical constructor is generated next to it; an explicit canonical constructor is recognized by parameter names | kotlinc's PSI model: the compact constructor has the record components as parameters (`LightCompactConstructorParameter`), keeps its declared visibility and is the primary constructor; canonical constructors are recognized by erased parameter types (`JavaPsiRecordUtil.isCanonicalConstructor`) | upstream `FirJavaFacade.convertJavaConstructorToFir`, IntelliJ `JavaPsiRecordUtil` |
| R15 | The import segment index of `UNRESOLVED_IMPORT` / `INVISIBLE_REFERENCE` positions is a `u8`: imports with more than 255 unresolved outer classes point at a wrong segment | an unbounded index (`getSourceForImportSegment(Int)`) | upstream `FirImportsChecker` |
| R16 | Constraint system fork points are resolved one by one with the first successful branch of each (`(T = Int \| T = String)` with `(T = String \| T = Boolean)` takes Int, then contradicts); forks found while incorporating a fork branch are dropped; registering or rolling back a type variable leaves the proper-type caches stale; a committed inner transaction forgets its registered variables, so an outer rollback keeps them | The branches of all forks are searched together (T = String), branch forks join the system and are resolved with it, the caches are cleared on registration and rollback, an outer rollback removes the variables of committed inner transactions (`NewConstraintSystemImpl` fork resolution and transactions, as found by the Phase 7 review; upstream source not vendored) | `inference/review_test.go` (each test fails without the fix); the 360,000-query inference oracle has no case that tells them apart |
| R17 | `TYPE_PARAMETER_OWNER_SYMBOL` of a type parameter of an anonymous object (`object<T> { }`, e.g. in `UNRESOLVED_REFERENCE ... on receiver of type`) panics ("symbol rendering with modifiers needs the resolver"), so body resolution of the file fails | Renders `object : <supertypes>` from the resolved supertypes of the object, as `FirRenderer.visitAnonymousObject` | `classObjects/typeParametersInAnnonymousObject.kt` (Rust: internal error); `TestRenderTypeParameterOwnerOfAnonymousObject` |
| R18 | Annotation calls with an annotation class (kotlinc 2.4.21 too, `transformAnnotationCallPreCollectionLiterals`) resolve their arguments in a fake graph without a call level and complete after leaving it: a lambda of an incomplete nested call (`@Anno(listOf({ it }))`) is exited before completion analyzes it, and resolution crashes ("control flow graph for anonymous function must be present"; kotlinc: `lambdaInCallInAnnotation.fail`); lambdas and anonymous functions of such arguments stay unanalyzed otherwise | The graph of kotlinc's collection-literal path (`transformAnnotationCall`: `enterAnnotationCall`, `enterCallArguments` with the lambdas resolved in dependent mode, completion, the remaining lambdas, `exitAnnotationCall`); the lambdas are analyzed as in kotlinc's latest-LV run of the test (ARGUMENT_TYPE_MISMATCH, CANNOT_INFER_PARAMETER_TYPE, UNRESOLVED_REFERENCE) | `lambdaInCallInAnnotation.{fail,latestLV.kt}`; `TestLambdasInAnnotationArguments`; two corpus files differ from Rust (`deviationBodyDiffs`) |
| R19 | Local type parameters with cyclic bounds (`fun <T : U, U : T> g(x: T)` in a body) keep the cycle; a smart cast on `x` recurses until the stack overflows (kotlinc 2.4.0: StackOverflowError too) | The bounds are unbound like those of non-local declarations (`unboundCyclesInTypeParametersSupertypes`: an error type), and `collectSymbolsForType` visits each type parameter once | `TestCyclicLocalTypeParameterBounds` (fails with a stack overflow without the fix) |
| R20 | The type annotations of a local variable are transformed twice (with the type ref and with the declaration's annotations); the arguments of an unresolved one are resolved again, and an anonymous object among them (`var x: (@Foo(object {}) () -> Unit) = {}`) joins the flows of two fake graphs: "no common ancestor of flows" (kotlinc compiles the file) | Once, with the declaration's annotations (`psi/annotation/functionalTypes/withParentheses/withParameter.kt`) | `TestAnonymousObjectInUnresolvedLocalTypeAnnotation`, `TestLambdasInUnresolvedTypeAnnotations` |
| R21 | The delegated constructor call of a class with a `dynamic` supertype looks up the constructors of the dynamic type and reports INVISIBLE_REFERENCE (of `Nothing`'s constructor) | `superTypeRef.coneTypeSafe<ConeClassLikeType>()` is null for `dynamic`, so the call is erroneous without a diagnostic (`transformDelegatedConstructorCall`; kotlinc 2.4.0 CLI on `psi/DynamicSoftKeyword.kt` reports nothing for the super call) | `TestDynamicSupertypeConstructorCall` |
| R22 | Bare types (`x as G` for `G<*>`) are allowed for the first user type nested in a function type of a cast: in `tr as G.(G) -> G` the receiver `G` is a bare type, so WRONG_NUMBER_OF_TYPE_ARGUMENTS is missing on it and UNCHECKED_CAST is reported (the statically known `Function2<P1, P2, R>` is not a subtype of `Function2<G, ?, ?>`) | Bare types only for the cast type itself: the types of a function type resolve without the flag; all three `G` are errors and the cast is not erased, as kotlinc's expectations (`cast/bare/AsNestedBare.kt`; Rust's conformance baseline lists the FN and the FP) | `TestNoBareTypesInFunctionTypeOfCast` (fails without the fix) |
| R23 | The checkers skip the non-expression element of an error expression: the assignment of `val a = m["k"] = v` (ASSIGNMENT_IN_EXPRESSION_CONTEXT) and a declaration with forbidden labels (`a@ b@ fun f() {}`) are resolved but never checked, so NO_SET_METHOD and the other diagnostics inside them are missing | `FirErrorExpression.acceptChildren` visits `nonExpressionElement`: the checkers visit the wrapped assignment or declaration (`assigningAssignments.kt`: NO_SET_METHOD at 208, an FN of Rust's baseline). The differing lines are pinned (`oracle/testdata/pinned_check_diffs.txt`): MISSING_DEPENDENCY_* of the JDK-less test classpath, range-less NO_ELSE_IN_WHEN / VARIABLE_EXPECTED in Java text read as Kotlin (`@Nonnull(when = When.MAYBE)`), and the checks of declarations in PSI recovery tests | `TestChecksVisitAssignmentInExpressionContext`, `TestChecksVisitDeclarationInErrorExpression` (each fails without the fix) |
| R24 | Call resolution renders its candidates when the diagnostic is made: a candidate callable whose implicit return type is not computed yet renders without it (`val a:`, `fun foo():`), and which candidates have their type depends on the resolution order (in a parallel run, on the goroutines) | kotlinc renders arguments when the diagnostic is reported, after every phase: a candidate without a published return type is rendered as a token (`resolver.DeferredCallableRendering`), expanded with the final type when the diagnostics are collected (`body.CollectDiagnostics`, `checkers.FinishFile`). Found by the parallel/sequential test on the everyday corpus as one module (`val MAX_FILE_SIZE:` vs `val MAX_FILE_SIZE: ??? (error expression)`); 11 test data/corpus files differ from Rust, pinned in `pinned_body_diffs.txt` / `pinned_check_diffs.txt` | `TestCheckFilesParallelMatchesSequential` (with `-race`) |
| R25 | `-Xwarning-level=NAME:disabled` (or `warning`) changes the severity of an error factory too: `UNSAFE_CALL:disabled` hides UNSAFE_CALL | ERROR_SEVERITY_CHANGED is reported and the error keeps its severity (`getEffectiveSeverity` only applies to warnings) | `TestWarningLevels` |
| R26 | `@Suppress` on a non-local declaration is recognized by resolving the annotation name in the file scopes only: an `annotation class Suppress` nested in an enclosing class is taken for `kotlin.Suppress` and suppresses diagnostics | The annotation class resolved by the TYPES phase (with the containing classes' scopes, `Resolver.AnnotationClassOf`) decides; the file-scope lookup remains for calls that phase did not resolve | `TestNestedSuppressAnnotationIsNotKotlinSuppress` (fails without the fix) |
| R27 | A correction that `--fix`/`--auto-correct` does not apply (its edit overlaps one applied before it in the same pass) is still reported as auto-corrected, so it neither fails the build nor shows as a finding to fix | detekt marks a finding auto-corrected only when its correction was made; Go clears the mark of every finding with a discarded edit (`unmarkDiscardedCorrections`, same edit order as `ApplyEdits`), the files written are the same | `TestDiscardedCorrectionsAreNotAutoCorrected`; `TestCheckLintMatchesRust` compares `--fix` reports without the marker |
| R28 | Under JDK 17 a Kotlin `List` implementation that declares `getFirst()`/`getLast()` is reported VIRTUAL_MEMBER_HIDDEN (and its uses DEPRECATION): the JDK's HIDDEN_FAKE members are treated as real overrides | A HIDDEN_FAKE member (`List.getFirst` of a JDK before 21) can be implicitly overridden (`canBeImplicitlyOverridden`); the conformance harness runs `testsWithJava17` on a real JDK 17 (KESTREL_JDK17_HOME) | `TestFixedConformanceLines` (`newListMethods.kt`) |
| R29 | A deprecated-hidden companion object, or a typealias to a hidden object, is still taken as the qualifier: DEPRECATION_ERROR / TYPEALIAS_EXPANSION_DEPRECATION_ERROR where kotlinc resolves the name elsewhere | `SkipHiddenObjectsInResolution`: a typealias whose expansion is a hidden singleton is hidden too (`isAliasOfHiddenObject`), and an unresolved access on a qualifier resolved to a companion marks the qualifier as not used as an expression (KT-82555) | `TestFixedConformanceLines` (`kt82555/`); pinned in `pinned_check_diffs.txt` |
| R30 | A lambda whose expected return type is a flexible `Unit!` (`Unit..Unit?`) is not coerced to Unit, so its last expression is a RETURN_TYPE_MISMATCH | Coercion to Unit and the return type checks test the lower bound only (`isUnit(lowerBoundIfFlexible)`), so a flexible Unit coerces like Unit (KT-66534) | `TestFixedConformanceLines` (`kt66534.kt`) |
| R31 | A Kotlin class extending a Java source class that extends it back is not a supertype loop; the cycle is reported as EXPOSED_SUPER_CLASS/INTERFACE instead of CYCLIC_INHERITANCE_HIERARCHY | The loop check follows the unenhanced supertypes of Java source classes (from the root or from Java classes only, not their containing class) | `TestFixedConformanceLines` (`cyclicHierarchy/`) |
| R32 | A Java constant initialized from a Kotlin top-level `const val` (through its file facade `FooKt`) is not a constant: CONST_VAL_WITH_NON_CONST_INITIALIZER | The Java model sees the Kotlin file facades (`@file:JvmName` or `<File>Kt`) of the session and its dependencies, with their public static members (`FileFacadeClassId`) | `TestFixedConformanceLines` (`kt57802.kt`) |
| R33 | `Outer::staticMember` of a Java class in an internal inline function is taken for an unbound reference qualifier: LESS_VISIBLE_TYPE_ACCESS_IN_INLINE_ERROR instead of LESS_VISIBLE_TYPE_IN_INLINE_ACCESSED_SIGNATURE_ERROR | A reference to a static callable is not an unbound reference qualifier (`isUnboundReferenceQualifier`) | `TestFixedConformanceLines` (`exposingPackagePrivateTypeInInternal.kt`) |
| R34 | In a local class, `@A(p) var p = ...` resolves its annotation before the implicit type of `p` (TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM), and the annotations of a local setter's parameter are never resolved | The annotations of a local class member with an implicit type are resolved after its initializer; those of a local setter parameter in the setter's scope (as local functions, KT-78002) | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R35 | `@all:` annotations stay where the raw builder put them, and the property of a `val` parameter is not checked for repeated annotations: REPEATED_ANNOTATION is missed on the field, getter, setter parameter and property | The repeated-annotation check sees the annotations where `moveOrDeleteIrrelevantAnnotations` moves them: `@all:` copies on the backing field, getter and setter parameter, and the param-property default target (`annotationall.go`) | `TestConformanceFixCases`, `TestFixedConformanceLines` (`annotationAllRepeatable.kt`) |
| R36 | `foo<@A _>()` and a `_` type argument past the callee's type parameters are accepted | FirUnderscoredTypeArgumentSyntaxChecker (UNSUPPORTED on each annotation; registered by hand, the Rust registry lacks it) and the "Unmapped placeholder type argument" error type ref (OTHER_ERROR) | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R37 | An anonymous function returned from a lambda whose expected return type becomes a non-function type (`runLike { fun(): String {...} }` into a `String`) is accepted: the constraint error of the lambda's return argument is dropped unless its type holds an error | Every constraint error of a lambda's return argument maps to RETURN_TYPE_MISMATCH unless the expected type is a SAM type, once per error (kotlinc reports both copies: `resolver.Diagnostic.Repeat` keeps them through the deduplication) | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R38 | A lambda expected to return a flexible `Unit!` (a Java `Function0<Unit>`) keeps `Unit!` as its return type, so `return@l null` and `return@l nullableUnit()` pass | `computeReturnType`: a lambda expected to return Unit or a flexible Unit returns `Unit` (KT-66909), and its return statements are checked against it | `TestConformanceFixCases`, `TestFixedConformanceLines` (`kt66534.kt`) |
| R39 | `inline fun() {}`, `tailrec fun() {}` and `external fun() {}` in statement position are accepted | The function checkers apply to anonymous functions: NOT_YET_SUPPORTED_LOCAL_INLINE_FUNCTION, NO_TAIL_CALLS_FOUND, EXTERNAL_DECLARATION_CANNOT_HAVE_BODY | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R40 | Without context parameters, a call of a declaration with a context function type in its signature is accepted | FirContextParameterInCalledSignatureChecker (registered by hand: the Rust registry lacks it) | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R41 | A nested intersection (`List<String & Any> & Any`, `F & Any & String`) is not checked: its INCORRECT_LEFT_COMPONENT_OF_INTERSECTION is missing | The nested intersection type ref is checked: its left component is invalid unless it names a type parameter in scope | `TestConformanceFixCases`; pinned in `pinned_check_diffs.txt` (`SimpleIntersections.kt`) |
| R42 | Assigning a property with a protected setter through an unsafe call (`x?` receiver, UNSAFE_CALL) does not report INVISIBLE_SETTER | Only a reference with a visibility error is skipped; the invisible setter recorded for an inapplicable candidate survives completion | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R43 | A backing field whose type differs from the property's only in attributes (`(Int) -> Unit` vs `Int.() -> Unit`) is not redundant | REDUNDANT_EXPLICIT_BACKING_FIELD compares types as `ConeKotlinType.equals` (class, nullability and arguments, not attributes) | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R44 | A sealed Java class that is not abstract is exhaustively covered by its permitted subclasses, and constructing an abstract sealed Java class is accepted | The class itself is a case of its own (NO_ELSE_IN_WHEN; MISSING_BRANCH_FOR_NON_ABSTRACT_SEALED_CLASS without ProperExhaustivenessCheckForJavaOpenSealedClass); SEALED_CLASS_CONSTRUCTOR_CALL for Java sealed classes except non-abstract ones under AllowCallingJavaOpenSealedClassConstructor | `TestConformanceFixCases`, `TestFixedConformanceLines` (`sealedJavaClass*.kt`) |
| R45 | `@JvmStatic` on an accessor (`@JvmStatic get`, `@get:JvmStatic` moved to the getter, a constructor property's getter) is not checked | FirJvmStaticChecker checks the getter's and setter's own annotations (with the accessor's visibility and external modifier in interface companions) and properties from constructor parameters | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R46 | ERROR_SUPPRESSION of an untargeted `@Suppress` on a val/var constructor parameter is reported once | The annotation is on the parameter and, in the param-property mode, on the property: FirAnnotationExpressionChecker reports it for both | `TestConformanceFixCases` |
| R47 | A function referenced without a call whose candidate is also inapplicable (`f.bar` for `fun bar(x: Int)`) loses FUNCTION_CALL_EXPECTED | A FirErrorReferenceWithCandidate keeps its ConeFunctionCallExpectedError through completion, around the completed candidate's diagnostic | `TestConformanceFixCases`; pinned in `pinned_check_diffs.txt` / `pinned_body_diffs.txt` |
| R48 | `F : D()` with `interface D : C()` resolves to D's error constructor | FirClass.scopeForConstructors is null for interfaces: NO_CONSTRUCTOR | `TestConformanceFixCases`, `TestFixedConformanceLines` (fails without the fix) |
| R49 | `when (val (a) = x)` is not reported | FirWhenSubjectChecker has no PROPERTY-only guard: ILLEGAL_DECLARATION_IN_WHEN_SUBJECT on a destructuring subject | `TestConformanceFixCases` |
| R50 | `part1<Int>.part2.C` is accepted | TypeArgumentsInPackagesTypeRefChecker (registered by hand; warning until ForbidUselessTypeArgumentsIn25, error on the last package part) | `TestConformanceFixCases` |
| R51 | `val _` is accepted without UnnamedLocalVariables, and `val _: Int` needs no initializer | FirUnnamedPropertyChecker (UNSUPPORTED_FEATURE, MUST_BE_INITIALIZED, UNNAMED_VAR/DELEGATED_PROPERTY, UNNAMED_PROPERTY_WITH_IMPLICIT_IGNORABLE_TYPE). As in kotlinc 2.4.21's CommonCompilerArgumentsConfigurator, `-Xreturn-value-checker=check|full` enables UnnamedLocalVariables (detekt uses `val _ =` with it), and the crv suites run with it | `TestConformanceFixCases`, `TestReturnValueCheckerEnablesUnnamedLocalVariables` |
| R52 | Clashing context parameters of a property without a setter are not REDECLARATION | getDestructuredParameters: a property's context parameters always, plus a non-default setter's parameter | `TestConformanceFixCases` |
| R53 | The first-statement `contract {}` call of a user-defined `contract` function is skipped by the inline checks | Only a call resolved to kotlin.contracts.contract stays a FirContractCallBlock; a dropped or error contract is an ordinary statement | `TestConformanceFixCases`, `TestFixedConformanceLines` |
| R54 | A Kotlin class's override of a hidden JDK member (`override fun sort` of `MutableList`) is callable | isHiddenForThisCallSite applies to members of source classes (the check read DispatchReceiverType, which only callable copies have): the stdlib extension is chosen, with its DEPRECATION_ERROR | `TestConformanceFixCases` (fails without the fix) |
| R55 | An intersection override of suspend and non-suspend members is not reported | checkMember (checkSuspend) runs on the class's own intersection overrides: CONFLICTING_INHERITED_MEMBERS on the class | `TestConformanceFixCases`; pinned (`mixedFunctionalTypesInSupertypes.kt`) |
| R56 | A public nested class of a private class of another file is visible | FirVisibilityChecker.isVisible checks every outer class (parentDeclarationSequence): INVISIBLE_REFERENCE | `TestConformanceFixCases` |
| R57 | The receiver class of an implicit or explicit `this` is not checked for opt-in | FirOptInUsageAccessChecker on FirThisReceiverExpression: the class of the receiver parameter's type (contract DSL calls get a second OPT_IN_USAGE_ERROR without the opt-in, as in `noOptIn.kt`) | `TestConformanceFixCases`; pinned |
| R58 | Opt-in markers of the substituted signature are missed (`Iterator<C>.next()` returns C) | loadCallableSpecificExperimentalities reads the types of the substitution override the reference resolved to; annotations stay those of the original | `TestConformanceFixCases` |
| R59 | Opt-in is not checked on error references | toResolvedBaseSymbol includes the candidate of a FirResolvedErrorReference (inapplicable calls, wrong receivers) | `TestConformanceFixCases`; pinned |
| R60 | The opt-in markers of an explicit backing field are ignored, and the field symbol has no annotations | loadExperimentalitiesFromExplicitField (tryAccessExplicitFieldSymbol); the annotation phase stores the backing field's annotations (`@field:` ones included, where the raw builder put them) | `TestConformanceFixCases` |
| R61 | `fun <T> f(x: Inv<T>)` and `fun <T> f(x: Inv<out T>)` do not conflict | The overloadability helper's simple constraint system captures the specific type from its arguments (captureFromArgument) | `TestConformanceFixCases` |
| R62 | A top-level function does not conflict with the constructor of a Java class of the module | The package member scope sees the module's Java sources; their constructors come from the Java member scope (an alias to a type parameter expands to no class) | `TestConformanceFixCases` |
| R63 | A call without a callee (`1 op >(1) {}`) has no SYNTAX on the call | visitErrorNamedReference reports a ConeSyntaxDiagnostic of an error reference on its call (only error expressions skip them) | `TestConformanceFixCases`; pinned |
| R64 | A lambda typed by a broken function type (`(,) -> Unit = { }`) has no SYNTAX | The raw builder's syntax error survives into the error type (ErrSyntax); the implicit type refs of the lambda's value and context parameters report it (visitErrorTypeRef) | `TestConformanceFixCases`; pinned |
| R65 | A lambda in a `when`/`if` branch with an expected type is a typed argument of the branch call | The lambda resolved through ACCEPT_SPECIFIC_TYPE is a postponed lambda argument of the enclosing synthetic call again (createRawAtom), with its resolved return type (FirAnonymousFunction.returnType); a lambda analyzed with an expected return type gives leaf return atoms (PCLAEnhancementsIn21). ARGUMENT_TYPE_MISMATCH on the lambda instead of INITIALIZER_TYPE_MISMATCH | `TestConformanceFixCases`; pinned (`kt4434.kt`) |
| R66 | `setValue` of `var x by A()` is not reported when its call diagnostics are unreported | FirDelegatedPropertyChecker reads the reference's diagnostic itself: the delegate error is kept on a call cone without diagnostics of its own | `TestConformanceFixCases`; pinned (body dumps) |
| R67 | The delegate of a member property published by IMPLICIT_TYPES has no nodes in the class graph | Replayed like initializers (the delegate expression only; the KProperty references of provideDelegate are no recursion): UNINITIALIZED_ENUM_COMPANION, UNINITIALIZED_ENUM_ENTRY, CAPTURED_(MEMBER_)VAL_INITIALIZATION, UNINITIALIZED_VARIABLE through delegates | `TestConformanceFixCases` |
| R68 | Implicitly typed members read in a contract get their computed types | ReturnTypeCalculatorForFullBodyResolve.Contract: an InferenceError type (CONTRACTS runs before implicit types); INFERENCE_ERROR from FirExpressionWithErrorTypeChecker on the unresolved effect | `TestConformanceFixCases` |
| R69 | Modifiers of call type arguments are not checked | FirIncompatibleProjectionsOnTypeArgumentChecker (registered by hand) | `TestConformanceFixCases` |
| R70 | `T = ""` with an error callee has no VARIABLE_EXPECTED | isConflictingError: only VariableExpected, unresolved names and errors with property candidates suppress it | `TestConformanceFixCases` |
| R71 | `@ArrayList<Int>(1)` on a declaration is not resolved | File annotation calls with type arguments are resolved (ConeIllegalAnnotationError for non-annotation classes) | `TestConformanceFixCases` |
| R72 | Cyclic bounds of local type parameters are not reported | The declared bounds of unbound cyclic local type parameters are recorded for FirCyclicTypeBoundsChecker | `TestConformanceFixCases` |
| R73 | Type parameters of local variables are not resolved | transformOtherChildren: symbols and bounds (enclosing scope) | `TestConformanceFixCases`; pinned (semantic dumps) |
| R74 | A `vararg` of an anonymous function is not checked | checkVarargParameters with the parameter's own type for anonymous functions | `TestConformanceFixCases` |
| R75 | An anonymous function's expression body returned into Unit is skipped | Only ImplicitReturn.FromLastStatement is skipped by FirFunctionReturnTypeMismatchChecker | `TestConformanceFixCases` |
| R76 | Tests with a `.fail` file (an expected kotlinc exception upstream) are compared | The conformance runner skips them as kotlinc internal errors (`classLiteral/typealiases.kt` crashes kotlinc 2.4.21: "Expected some types") | `TestFailFileSkipsTest` |
| R77 | Value parameters and return types of Java methods see the unenhanced bounds of the method's own type parameters | enhanceTypeParameterBounds replaces them before the signature is enhanced: a use of `T extends @NotNull Object` (or of a `@NullMarked` method's T) is `T & Any` | `TestConformanceFixCases`; pinned (Java symbol and member scope dumps) |
| R78 | ENABLE_FOREIGN_ANNOTATIONS uses jspecify/jsr305 jars from Maven | JvmForeignAnnotationsConfigurator: upstream's third-party/java8-annotations (TYPE_USE jetbrains annotations) compiled against its jsr305, before the mock JDK annotations (fetched and built by `scripts/ci/fetch_kotlin_test_env.sh`) | `TestConformanceFixCases` |
| R79 | The type ref of a file annotation naming a type alias loses the alias | The collector passes the aliased annotation type: MISSING_DEPENDENCY_CLASS through aliases | `TestConformanceFixCases` |
| R80 | Local data classes have no copy-visibility diagnostics | The primary constructor and copy of a local class are found in its resolved body | `TestConformanceFixCases` |
| R81 | An `iterator()` call with a contradiction is not reported | FirForLoopChecker: ITERATOR_MISSING for ConeConstraintSystemHasContradiction of `iterator` | `TestConformanceFixCases` |
| R82 | Repeated type annotations of an anonymous function's return type are not checked | FirAnnotationChecker on anonymous functions too | `TestConformanceFixCases` |
| R83 | The arguments of a file annotation with an invisible or unresolved class are not checked | The checkers visit the original argument list when no arguments were mapped; an unresolved annotation keeps its transformed arguments | `TestConformanceFixCases`; pinned (`javaAnnotationAndJavaClassWithIt.kt`) |
| R84 | A protected nested class is visible in the supertypes of any class | SupertypeComputationSession.supertypesSupplier: a class whose supertypes are not computed yet has none, so it is no subclass (INVISIBLE_REFERENCE) | `TestConformanceFixCases` |
| R85 | `this` bound to a receiver whose type is an error type has no diagnostic; a lambda's receiver type ref is checked with the type of the final function type | transformQualifiedAccessExpression copies the error type's diagnostic to the this reference (CANNOT_INFER_RECEIVER_PARAMETER_TYPE / CANNOT_INFER_PARAMETER_TYPE on `this`); the receiver type ref keeps the type the lambda was analyzed with (only substituted by the results writer), so a PCLA lambda reports CANNOT_INFER_RECEIVER_PARAMETER_TYPE, not the later uninferred type parameter | `TestConformanceFixCases`, `TestThisOfUninferredLambdaReceiver`, `TestPclaTypeVariableReceiver`, `TestFixedConformanceLines` |
| R86 | A candidate's constraint system is created with the candidate, so a PCLA candidate yields at argument mapping on the errors of the shared system | Candidate.system is lazy: the inference session current at first use (not at candidate creation; also for error candidates, delegate only) is asked for its base storage, and isSuccessful ignores the system until then (a type-variable receiver reaches TypeVariablesInExplicitReceivers: UNRESOLVED_REFERENCE_WRONG_RECEIVER, NO_SET_METHOD) | `TestPclaTypeVariableReceiver`, `TestCandidateSessionBaseReadsCurrentSession`, `TestFixedConformanceLines` |
| R87 | Type refs shared with the class's super type ref, and the resolved type refs of lambda receivers and untyped lambda parameters, are not checked | The type-ref checkers also visit a delegate field's returnTypeRef and an implicit super call's constructedTypeRef (both the super type ref) and the LambdaReceiver / ImplicitReturnTypeOfLambdaValueParameter type refs resolution creates | `TestConformanceFixCases`, `TestFixedConformanceLines`; pinned (`it_in_lambda_with_receiver.kt`) |
| R88 | A named function in expression position (the nonExpressionElement of an error expression) is not walked for body diagnostics | Walk visits the declaration of an error expression like FirErrorExpression.acceptChildren | `TestConformanceFixCases`; pinned (`FunctionExpressions.kt` and 4 more) |
| R89 | FirDeprecationChecker skips references resolved with an error | `calleeReference.resolved` includes FirResolvedErrorReference: DEPRECATION on FUNCTION_CALL_EXPECTED, INVISIBLE_REFERENCE, ... references | `TestConformanceFixCases`; pinned (`specializedMap.kt`, `deprecatedError.kt`) |
| R90 | `@field:JvmField` and `@delegate:JvmField` are not checked by FirJvmFieldApplicabilityChecker | The checker reads the backing field's annotations, which hold the `@field:` and `@delegate:` ones | `TestConformanceFixCases` |
| R91 | The call upper bound check skips a call with fewer type arguments than type parameters | computeTypeArguments: the parameters past the written arguments get the inferred types (implicit, on the callee) | `TestFixedConformanceLines` (`kt51148.kt`) |
| R92 | The annotations of a local type alias are not resolved | transformTypeAlias resolves the annotations of a local type alias, its type parameters and expanded type | `TestConformanceFixCases` |
| R93 | The checkers skip the arguments of an error call that are mapped to no parameter | FirResolvedArgumentListForErrorCall keeps them in `arguments` (CAST_NEVER_SUCCEEDS in a TOO_MANY_ARGUMENTS argument) | `TestConformanceFixCases`; pinned (`nestedStdlibOverloads.kt`) |
| R94 | The result type of a successful provideDelegate fixes its inner variable allowing semi-fixation to other type variables, so the getValue candidate after it stays applicable (KT-61077) | findResultTypeForInnerVariableIfNeeded uses withTypeVariablesThatAreCountedAsProperTypes with kotlinc's default allowSemiFixationToOtherTypeVariables = false: DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE and UPPER_BOUND_VIOLATED_DEPRECATION_WARNING | `TestConformanceFixCases` (`provideDelegateInnerVariable.kt`), `TestFixedConformanceLines` |
| R95 | Members of a `dynamic` receiver are resolved in the scope of its upper bound | FirDynamicScope: Any's members first, else a pseudo `name(vararg args: dynamic): dynamic` function (infix, operator) or `var name: dynamic` property; dynamic calls map named arguments positionally (ARGUMENT_PASSED_TWICE), accept any number of type arguments, get lower priority than real members, type untyped lambda parameters as `dynamic`; DYNAMIC_RECEIVER_NOT_ALLOWED and UNSUPPORTED on implicit dynamic type refs | `TestConformanceFixCases` (`dynamicScope.kt`), `TestFixedConformanceLines` |
| R96 | The `invoke` of a delegate operator found as a property is not completed in the delegate inference session | The completed call expression is passed to the delegate session's processPartiallyResolvedCall and isAnyOfDelegateOperators reads the call's callee name (the getValue property's NOT_FUNCTION_AS_OPERATOR under a provideDelegate) | `TestFixedConformanceLines` (`withInvokes.kt`) |
| R97 | Implicit type arguments inferred as `dynamic` are not reported | FirDynamicUnsupportedChecker also checks the implicit type arguments of calls (UNSUPPORTED on `if` with a `dynamic` and a Nothing branch) | `TestConformanceFixCases` (`dynamicTypeArgument.kt`); pinned (`extensionVars.kt`) |
| R98 | COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT has one range | The COMMAS positioning strategy yields every comma after the first one as its own range | `TestConformanceFixCases` (`commaRanges.kt`) |
| R99 | The implicit return type ref of a lambda is not checked | The checkers visit the resolved return type ref of an anonymous function whose return type was not given by the expected type (ImplicitFunctionReturnType source on the lambda): UNSUPPORTED, MISSING_DEPENDENCY_CLASS | `TestConformanceFixCases` (`lambdaReturnTypeRef.kt`); pinned (`withoutCallsInPlace.kt`, `extensionVars.kt`) |
| R100 | A completed call is written to its candidate's call site, so the receiver access of an implicit invoke completed in a PCLA or non-root delegate session overwrites the invoke call (the Rust port leaves its candidate reference) | The results writer writes each candidate to the expression it was completed as (the atom's expression; for a root delegate session the partially resolved call), like FirCallCompletionResultsWriterTransformer transforming that expression | `TestConformanceFixCases` (`nonRootDelegateInvoke.kt`); pinned (`GenericCallableReference.kt`) |
| R101 | A provideDelegate resolved to `receiver.invoke(...)` is the completed invoke call (its receiver access of a `provideDelegate` property gets NOT_FUNCTION_AS_OPERATOR) | resolveCallAndSelectCandidate completes a copy of the call (copyAsImplicitInvokeCall) and getResolvedProvideDelegateIfSuccessful keeps the original: the delegate session completes a detached copy, the kept call has the delegate as explicit receiver, its candidate reference and no receivers | `TestConformanceFixCases` (`provideDelegateInvoke.kt`), `TestFixedConformanceLines` (`withInvokes.kt`) |
| R102 | The returns of a lambda include every `return@outer` in its nested lambdas | returnExpressionsOfAnonymousFunction reads the jumps of the lambda's graph: a nested lambda still postponed at collection (the last statement, resolved in dependent mode) adds none (RETURN_TYPE_MISMATCH on `return@suspend` in a statement-level `suspend {}`) | `TestConformanceFixCases` (`postponedNestedLambdaReturn.kt`), `TestFixedConformanceLines` |
| R103 | A nullable explicit type argument made flexible for a Java type parameter before 2.4 loses the written type | ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute (relevantFeature DontMakeExplicitNullableJavaTypeArgumentsFlexible) set by getTypePreservingFlexibilityWrtTypeVariable, removed by withNullability, kept by inference; EnhancedForWarningConeSubstitutor replaces it in the Java nullability warning checkers (TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS, NULLABILITY_MISMATCH_BASED_ON_EXPLICIT_TYPE_ARGUMENTS_FOR_JAVA) | `TestConformanceFixCases` (`explicitTypeArgumentMadeFlexible.kt`), `TestFixedConformanceLines` (`wrongNullability.kt`) |
| R104 | POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION reads a mapping recomputed from the parameters, skipping the named ones | transformAnnotationCallPreCollectionLiterals keys the candidate's argument mapping (mapper order) by position in the argument list, so a positional argument after named ones takes a later parameter; the resolved copy of a file-arena annotation call holds the mapping | `TestConformanceFixCases` (`javaAnnotationPositionalAfterNamed.kt`), `TestFixedConformanceLines` (`valueArrayAndOtherDefault.kt`) |
| R105 | The diagnostics of the property copy of a val/var parameter annotation merge with those of the parameter's | buildAnnotationCallCopy gives the property its own annotation calls; moveOrDeleteIrrelevantAnnotations keeps both copies of an annotation without use-site target applicable to constructor parameters and to the property (or field) in the property-param mode, and kotlinc reports their call diagnostics twice: the argument arena of the property copy gets its own Repeat (NOT_AN_ANNOTATION_CLASS x2) | `TestConformanceFixCases` (`parameterPropertyAnnotationCopy.kt`), `TestFixedConformanceLines` (`RecursivelyIncorrectlyAnnotatedParameter.kt`) |
| R106 | A Java member overriding a Kotlin member whose implicit return type is not computed yet is enhanced without it (stays flexible) | FirSignatureEnhancement defers the return type (DeferredCallableCopyReturnType, ReturnPossiblyDeferred): computed from the overridden return types through the CallableCopyTypeCalculator when needed (calls, override checks via tryCalculateReturnType, the synthetic property of a deferred getter); the return type enhanced for warnings of such a member is not recorded | `TestConformanceFixCases` (`javaOverrideOfImplicitType.kt`), `TestFixedConformanceLines` (`kjkImplicitReturnType.kt`) |
| R107 | A call with arguments whose system already had a contradiction from CreateFreshTypeVariableSubstitutorStage stays applicable (the Rust port's `contradiction_is_already_reported`) | CheckArguments yields InapplicableCandidate whenever the system has a contradiction and the call has arguments: an explicit type argument against a declared bound (`Collections.max<Any>(l)`) is INAPPLICABLE_CANDIDATE with UPPER_BOUND_VIOLATED | `TestExplicitTypeArgumentBoundContradiction`, `TestConformanceFixCases` (`explicitTypeArgumentBoundContradiction.kt`) |
| R108 | A redeclared nested class is found by its ClassId, so names and types resolve to the first declaration | FirNestedClassifierScopeImpl.classIndex keeps the last declaration of a name (ClassMembers.ClassifierSymbols), and the type resolver binds the resolved class to the type's lookup tag (bindSymbolToLookupTag; the BoundClass attribute, outside type equality) where it is not the provider's class of the ClassId: toSymbol of such a type (supertype checks, the delegating constructor call and its outer type) gives the redeclared class | `TestConformanceFixCases` (`redeclaredNestedClass.kt`), `TestRedeclaredNestedClassSuperCall`, `TestFixedConformanceLines` (`innerInsideNestedSealed.kt`) |
| R109 | The dependency modules of multi-module tests are source dependencies | kotlinc's runner (DependencyKind.Binary) compiles them through the JVM backend: the harness compiles them with kotlinc 2.4.21 and javac (scripts/ci/build_kotlin_test_modules.sh, a cache keyed by sources, arguments and classpath) and gives each module its direct dependencies' classes (MemoryModule.Classpath; per-module JVM_TARGET). Binary dependencies need: INLINE_FROM_HIGHER_PLATFORM (FirJvmInlineTargetQualifiedAccessChecker; class file versions, the module's JVM target, also from the Gradle model), isDataClassCopy/primaryConstructorIfAny of deserialized classes, and the supertype loop check through classes of other sessions | `TestConformanceFixCases` (`binaryDataClassCopy.kt`, `binarySupertypeLoop.kt`, `binaryInlineTarget.kt`), `TestJvmTargetOfProject`, `TestFixedConformanceLines` (`wrongInlineTarget.kt`, `differentModulesWithKind.kt`, `missingTypeOfParameterInFakeOverride_2.kt`) |

Upstream check: `TestPSITestData` compares the Go tree with kotlinc's dumps for every file of
`compiler/psi/psi-impl/testData/psi`. Go matches **680/680** (R3 normalized). The Rust kestrel
matches 229/680 on the same test (`psi_testdata.rs`). For the binary layer, `TestInflateMatchesZlib`
runs 20,050 deflate streams (valid, and mutants of them) through the Go inflater and through the
system libz, and requires the same outcome, output and error message (200,050 streams in a
longer run: no difference). A Go module replaces a Rust crate only when
it matches upstream at least as well as the crate does, is identical to it apart from the listed
differences, and is at least as fast.

## Layout

| Path | Role |
|---|---|
| `crates/`, `Cargo.toml` | the Rust kestrel. Not modified by the port, except for the oracle crate and the oracle drivers it calls (`kestrel_resolve::calls::script`) |
| `crates/kestrel_oracle` | `kestrel-oracle`: Rust reference dumps (tokens, PSI tree, AST, navigation, raw HIR, `jvm`/`digest-jvm` for classpath roots, `sema` scripts, `calls` scripts (`kestrel_resolve::calls::script`), `java` models of listed classes) and in-process timings (`bench lex/parse/ast/hir`, `bench jvm`, `bench sema`, `bench java`) |
| `go/go.mod` | module `github.com/agatan/kestrel/go`, Go 1.27 (`go/mise.toml`) |
| `go/cmd/kestrel` | the Go `kestrel` binary |
| `go/cmd/kestreldiff` | compares Go with Rust: `tokens`, `trees`, `ast`, `nav`, `mutants [-n N] [-seed S]`, `bench [-iters N]` (optional dirs), `jvm-bench [-iters N] [-only rust\|go] <root>...`, `sema-bench`, `java-bench [-iters N] [-sources list] <root>...`, `library-bench [-iters N] [<jar>...]`, `dump <file>` |
| `go/internal/cli` | the port of `crates/kestrel/src/lib.rs`: commands, flags, exit codes, the `--format json` document |
| `go/internal/syntax/ast` | the port of `kestrel_syntax/src/ast`: typed PSI node views and accessors. `nodes_gen.go` and `accessors_gen.go` are generated by `astgen` (`go generate ./internal/syntax/ast`), the other files are written by hand |
| `go/internal/syntax/ast/astgen` | the generator. It reads the Rust accessors, translates those whose body matches a known pattern (about 80%) and emits the AST oracle dumps for both sides (`crates/kestrel_oracle/src/ast_dump.rs`, `go/internal/oracle/astdump_gen.go`) |
| `go/internal/syntax` | the port of `kestrel_syntax`: lexer, builder, flat tree, parser, navigation (`nav.go`, `nav_ktlint.go`). `kind_gen.go` is generated from `kind.rs` (`go generate`), `tokensets.go` was extracted from `parsing/*.rs` by a script |
| `go/cmd/*/default.pgo` | CPU profiles used by `go build` for profile-guided optimization: `kestrel` from cold checks of detekt-pilot, Exposed and komga (Phase 12), `kestreldiff` from the lexer and parser benchmarks |
| `go/internal/jvm/zip` | jars: central directory (zip64, prepended data, multi-release), name index, and a whole-buffer inflater (`inflate.go`) with zlib's validation and messages |
| `go/internal/jvm/jimage` | the JDK `lib/modules` image: locations, resources, module descriptors and exports |
| `go/internal/jvm/classfile` | class files: constant pool, attributes, annotations, signatures and descriptors (`SignatureParser` reuses its node slabs) |
| `go/internal/jvm/metadata` | Kotlin metadata: `@kotlin.Metadata` headers, BitEncoding, name resolvers, type tables, versions, `.kotlin_module`, `.kotlin_builtins` |
| `go/internal/jvm/metadata/proto` | the metadata protobuf runtime (`protobuf.go`) and the messages generated from the vendored schema (`proto_gen.go`, by `protogen/protogen.py`; `TestGeneratedCodeIsCurrent`) |
| `go/internal/jvm/classpath` | classpath roots (jar, directory, jimage), shared root cache, package index, lookups |
| `go/internal/jvm/scan` | decodes every file of a root completely: the conformance and throughput check of the layer |
| `go/internal/sema` | the port of `kestrel_sema`'s semantic model: interners (sharded open-addressing tables over key arenas), names, FQ names, class ids, types (pointer-free `TypeData` with noscan argument slabs; `TypeSpec` to build), symbols, standard class ids, rendering, the HIR enums the model uses |
| `go/internal/sema/typesystem` | the cone type system: type context, subtype checker with hooks, strict equality, substitution, capturing, intersector, integer literal types, corresponding supertypes cache, common supertype, approximator, empty intersections, inference helpers; `MapEnv` for tests and scripts |
| `go/internal/java` | the port of `kestrel_java`: the Java structure model (`model.go`), its class file producer (`signature.go`, `context.go`, `binary.go`: upstream `impl/classFiles`), the source producer (`source.go`, `resolve.go`, `srctypes.go`, `constant.go`: java-direct over our own syntax tree), the session (lazy lookup, process-wide headers and binary models shared per resolution), the stable render and the binary/source parity comparison |
| `go/internal/java/syntax` | the Java 21 lexer and declaration-level parser (bodies skipped, constant expressions kept) |
| `go/internal/hir` | the HIR data model (`kestrel_sema::hir`): flat arenas per executable body with id references; node payloads are typed structs behind `ExprKind` / `DeclKind` / `TypeRefKind` interfaces (raw and resolved kinds) |
| `go/internal/hir/rawbuilder` | the raw builder (`kestrel_hir_builder`, port of `PsiRawFirBuilder`) and the HIR dump; payloads of the frequent kinds come from per-builder slabs, bodies are built in a reused scratch arena and copied out at their exact size |
| `go/internal/resolve/providers` | `FirSymbolProvider` (`kestrel_resolve/src/providers.rs`): class id and top-level callable lookup, the composite provider |
| `go/internal/resolve/contract` | the resolved contract model (`KtEffectDeclaration` over cone types, `EventOccurrencesRange`), the data half of `dfa/contracts.rs` |
| `go/internal/resolve/library` | the symbols of binary libraries (`kestrel_resolve/src/library`: fir-deserialization and the JVM parts of fir-jvm): type, member and class deserializers, contracts, JVM binary annotations and constants, the class-file provider with package parts and `.kotlin_module`s, the built-ins and optional annotation classes providers, process-wide caches per classpath root, the render and extras dump |
| `go/internal/resolve/firjava` | the Java facade (`kestrel_resolve/src/java` minus scopes): `JavaClassFinder`, Java class and member symbols (`facade.go`), type conversion, the JSR-305/JSpecify/Android/... annotation qualifiers and signature enhancement (`FirSignatureEnhancement`), predefined JDK enhancements, the library and Java source sessions and providers, the raw-type scope substitutor, JVM descriptors and the `JvmBuiltInsSignatures` tables |
| `go/internal/resolve/memberscope` | member scopes (`kestrel_resolve/src/scopes/member` and the scope half of `kestrel_resolve/src/java`): declared, use-site, substitution, intersection, delegated and synthesized-`Any` scopes, fake/intersection override copies, the override checkers, the scope provider (`scope(type)`), the Java use-site scope with renamed/erased built-ins, enhancement, annotation and static scopes, JVM-mapped scopes and synthetic properties |
| `go/internal/resolve/resolver` | the session runtime and header phases (`kestrel_resolve`: `session.rs`, `source_provider.rs`, `type_resolver.rs`, `scopes/{mod,importing}.rs`, `visibility.rs`, `diagnostics.rs`, `phases/{imports,supertypes,sealed,types,annotations}.rs`, `harness.rs`, and of the checkers the factory table, symbol and type renderers): composite providers, `typesystem.Env` over symbols, importing/nested/type-parameter scopes, the type resolver, SUPERTYPES with loop breaking, the constant evaluator, import checks, diagnostics with positioning |
| `go/internal/resolve/inference` | the constraint system and its completion (`kestrel_resolve/src/inference`) |
| `go/internal/resolve/towerdata` | tower data (`kestrel_resolve/src/tower_data`): implicit values, local scopes, tower data elements and contexts |
| `go/internal/resolve/calls` | call resolution (`kestrel_resolve/src/calls`): call infos, atoms, candidates and their factory, the resolution stages (argument mapping and checking, callable references, DSL markers, type variable usages), the tower resolver and its levels, overload conflict resolution (by lambda return type included), the call resolver and qualifiers, completion (PCLA and delegate sessions, the results writer), SAM constructors |
| `go/internal/resolve/dfa` | data flow analysis (`kestrel_resolve/src/dfa`): persistent flows (HAMT maps), variables and stability, statements, the logic system, contracts, the local variable assignment analyzer, the control flow graph, its builder and `.dot` renderer, `FirDataFlowAnalyzer` behind the `Host` interface of body resolution |
| `go/internal/resolve/body` | body resolution (`kestrel_resolve/src/body` and `src/contracts`): the expressions, declarations and control flow transformers, IMPLICIT_TYPES on demand (shared with member scopes through `Resolver.InstallImplicitReturnTypes`), local declarations and classes, synthetic calls, the calls bridge (`calls.Host`) and the DFA host (`dfa.Host`), exhaustiveness, source and library contracts, the FirErrors of resolved bodies, the pipeline (STATUS, IMPLICIT_TYPES, BODY_RESOLVE in parallel per file); the control-flow analyses of `body/cfa` are hooks only (part 3c) |
| `go/internal/rsdebug` | prints Go values like Rust's `{:?}` (and floats like `{}`), for the oracle dumps |
| `go/internal/oracle` | the differential harness: corpus listing, Rust digests, per-file comparison, benchmarks |

## Roadmap

Each phase ends when the oracle diff of the phase is empty on the corpora and its benchmark
against Rust is recorded below. Line counts are of the Rust source.

| Phase | Go package | Rust source | Oracle check |
|---|---|---|---|
| 1 CLI skeleton, lexer | `internal/cli`, `internal/syntax` | `kestrel` CLI parsing, `kestrel_syntax/lexer.rs` | token streams; CLI exit codes and output (**done**) |
| 2 Parser | `internal/syntax` | `builder.rs`, `tree.rs`, `parsing/` (~6.2k) | `kestrel-oracle tree` dumps on the corpus, on mutants and on fuzz inputs (**done**) |
| 3 AST and navigation | `internal/syntax/ast`, `internal/syntax` | `ast/`, `nav*.rs` (~3.8k) | every no-argument accessor and the navigation helpers on every node (**done**) |
| 4 Binary dependencies | `internal/jvm` | `kestrel_jvm` (~11k) | every file of real jars, the JDK image and the fixture directories: class structure, signatures, Kotlin metadata with all names resolved, module and builtins files (**done**; `metadata/flags.rs` and the writers wait for their users) |
| 5 Java model, name resolution, type checker | `internal/java`, `internal/hir`, `internal/sema`, `internal/resolve` | `kestrel_java` (it builds on `kestrel_sema` types), `kestrel_hir_builder`, `kestrel_sema`, `kestrel_resolve`, `kestrel_semantic` (~145k) | diagnostics: everyday corpus, conformance baselines, public corpus (part 1 **done**: `kestrel_sema`'s model and type system, checked on random type system scripts; part 2 **done**: `kestrel_java`, checked on the JDK image and the JDK sources, and the HIR with the raw builder, checked on the corpus and the mutants; `kestrel_resolve` part 1 **done**: the library symbols, checked on kotlin-stdlib and 12 Kotlin library jars) |
| 6 IR / lowering: JVM declaration headers | `internal/headers` | `kestrel headers` (experimental) | header class files byte for byte |
| 7 Lint | `internal/lint` | `kestrel_lint` (~122k) | lint findings on the corpora (Phase 10 part 1 **done**: configuration, engine, suppression, reports, `kestrel lint`, the empty-blocks rule set; part 2a **done**: every detekt rule without type resolution, 134 rules; part 2b **done**: the 100 ktlint rules) |
| 8 CLI and Gradle plugin | `internal/cli`, `internal/project`, `internal/check` | `kestrel` (~4.2k), `kestrel_project` | `kestrel check` JSON on real projects; the plugin calls the Go binary |

kestrel generates no bytecode: kotlinc builds the artifacts (docs/STATUS.md section 1). The only
JVM output is the experimental declaration headers (phase 6). Bytecode generation would be a new
contract, and the owner has not decided on it.

## Performance design

- **Flat arrays and indices, not pointer graphs.** Tokens are `[]Kind` + `[]uint32` start offsets.
  The tree uses the same layout (kinds, starts, subtree ends in parallel slices, `NodeID uint32`),
  as `tree.rs` does. The GC then scans a few large pointer-free slices instead of millions of
  objects.
- **Zero allocations in steady state.** Each worker keeps its buffers: `syntax.Lexer` reuses its
  token arrays and state stack, `syntax.Parser.ParseInto` reuses the lexer, the builder's
  production and marker arenas and the output `Tree`. `testing.AllocsPerRun` tests assert it.
  Strings are byte ranges into the source, never copies; error messages are constants.
- **Shapes that stay on the stack.** No interfaces or closures on hot paths. For example, the
  token stream patterns are one concrete struct, and the grammar callbacks are method values
  such as `(*Parser).parseExpression`.
- **Inlinable fast paths.** `at`, `_at` and `atSet` compare the cached token inline and call a
  slow path only for `EOL_OR_SEMICOLON` and soft keywords. `IsTrivia` and `IsComment` are one
  range check (a test pins the kind order).
- **Table-driven hot loops.** The first byte of a token dispatches through a 256-entry class table
  (a jump table, not a comparison chain). Identifiers use an ASCII fast path. A
  (first letter, length) bit table rules out most keyword lookups.
- **File-level parallelism.** Lexing, parsing and per-file checks run on a worker pool of
  `GOMAXPROCS` goroutines, with one buffer set per worker. Phases synchronize between files, not
  inside them. No global mutable state.
- **Measure continuously.** Run `go test -bench . -cpuprofile` and read the result with
  `go tool pprof`. Run `kestreldiff bench` against Rust after every change to a hot path. Try PGO
  (`default.pgo`) from phase 2, when there is a profile of a full pipeline.
- **Zero copy over mapped files.** Jars and the JDK image are mmapped. Stored entries and jimage
  resources are slices of the mapping; class strings alias the class bytes (modified UTF-8 is
  transcoded only when it differs from UTF-8, in one allocation); Kotlin metadata strings alias
  the decoded protobuf buffer. Deflated entries inflate straight into the caller's buffer.
- **Per-object costs go to slabs.** The constant pool is one `uint32` offset per entry (entries
  decode from the class bytes on access); the raw attributes of a class share one array;
  signature trees come from slabs (none per call with a reused `SignatureParser`); metadata
  `Type` messages come from a per-parse slab; protobuf submessages decode in place, with no
  interface call or copy. Rarely present attributes are pointers, so `MethodInfo` is 160 bytes
  (it was 408).
- **Unicode parity.** Identifier classes are Rust's `char::is_alphabetic` / `is_alphanumeric`
  (Alphabetic = L + Nl + Other_Alphabetic; alphanumeric adds N). Go's and Rust's Unicode versions
  can differ: the corpus diff is the check.

## Limits and robustness

The Go port fails with an error where the Rust kestrel would overflow or crash. It never produces
a different tree for an input that Rust parses.

- `syntax.MaxSourceLen` (2 GiB - 1): `Tokenize` and `ParseInto` return `ErrSourceTooLarge` for a
  longer source. Token offsets are uint32, and so are token and node indices. The builder also
  checks its production, marker and node arenas before an index could wrap.
- `syntax.MaxNesting` (50,000): each recursion choke point of the grammar counts one level.
  The choke points are prefix expressions (every expression passes through them), type
  references, statement lists, member declarations and annotated block-level expressions.
  Beyond the limit, `ParseInto` returns `ErrNestingTooDeep`. The Rust kestrel parses on 64 MiB
  stacks, about 32,000 levels. `TestNestingLimit` checks each recursive shape at the limit.
- Linear time where Rust is quadratic, with identical output:
  - `$` runs outside strings: the lexer remembers the end of the run.
  - Nested unclosed blocks and lambdas: `skipBalancedBlock` jumps to EOF once brace matching
    proves the block cannot close.
  - The PSI dump: it is iterative and walks the error messages in order.
  - `TestParserMatchesRustOnPathologicalInputs` compares these shapes with Rust.
- Binary inputs: corrupt jars, images, class files and metadata return errors and never panic
  (`FuzzInflate`, `FuzzClass`, `FuzzImage`, every-byte corruption of a jar). The inflater
  refuses a declared size above 1100 times the compressed size plus 1 KiB (deflate cannot
  exceed about 1032:1). Error texts for corrupt class files follow the Rust port where that is
  free, but they are not compared.
- Resource limits on binary input: an entry or jimage resource larger than `zip.MaxEntrySize`
  (2 GiB - 1, kotlinc's `ByteArray` limit) is an error before any allocation; a name index
  holds at most 4 GiB of names; jimage strings are decoded once per offset and a name is at most
  64 KiB; list capacities in class files are bounded by the bytes left; one metadata walk
  expands at most 2^22 types (shared type-table entries could otherwise be exponential).
- The end of central directory is searched like `ZipFile.findEND`: a record whose comment does
  not end the file counts only if its directory and first local header are where it says.
  CRCs are not checked, as neither `ZipFile`'s inflater stream nor kotlinc's jar reader does.
- CLI: `check` treats a model path whose metadata cannot be read (for example
  `check /dev/null`) as missing, like Rust's `Path::exists()`.

## Differential testing

`go test ./...` runs the differential tests when the Rust binaries are built. Without them the
tests are skipped with the build command; `KESTREL_REQUIRE_ORACLE=1` makes a missing binary fail
the test instead.

```sh
scripts/heavy.sh cargo build --release -p kestrel_oracle -p kestrel   # the oracle and the Rust CLI
cd go && go test ./... && go vet ./...
go run ./cmd/kestreldiff tokens                  # per-file token diff on the vendored corpora
go run ./cmd/kestreldiff trees                   # per-file tree diff
go run ./cmd/kestreldiff ast                     # every AST accessor on every node
go run ./cmd/kestreldiff nav                     # the navigation helpers on every node
go test ./internal/syntax -run PSITestData -v # the upstream check: kotlinc's PSI dumps
go run ./cmd/kestreldiff mutants -n 50000 -seed 2  # error recovery on token-level mutants
go run ./cmd/kestreldiff bench -iters 10         # Rust vs Go lexer and parser (uses default.pgo)
go test ./internal/syntax -fuzz FuzzParse -fuzztime 60s   # then go test ./internal/oracle replays the finds against Rust
go test ./internal/oracle -run '^$' -bench . -benchmem
KESTREL_JVM_ROOTS=a.jar:dir:lib/modules go test ./internal/oracle -run JVMMatchesRust -v  # the JVM layer on any roots
go run ./cmd/kestreldiff jvm-bench -iters 10 <root>...   # Rust vs Go: full decode of every class file
KESTREL_SEMA_SCRIPTS=5000 go test ./internal/oracle -run SemaMatchesRust -v   # the type system on random scripts
go run ./cmd/kestreldiff sema-bench -iters 5 -n 500      # Rust vs Go: the type system scripts
KESTREL_CALL_SCRIPTS=60 go test ./internal/oracle -run CallsMatchRust -v   # call resolution on generated expressions
KESTREL_CALL_SCRIPT=f.calls go test ./internal/oracle -run CallScriptFile -v  # one call script, line by line
go test ./internal/oracle -run '^$' -bench Calls      # Go side; Rust: kestrel-oracle bench calls 200 f.calls <classpath>...
go test ./internal/jvm/zip -run MatchesZlib -v        # the inflater against the system libz
go test ./internal/jvm/scan -fuzz FuzzClass -fuzztime 60s   # also FuzzInflate (zip), FuzzImage (jimage)
```

- Corpus: `third_party/kotlin` (upstream test data) and `crates/kestrel_resolve/tests/everyday`,
  14,832 files and 15.0 MB. Set `KESTREL_DIFF_CORPUS=dir1:dir2` to use other directories.
- Files are compared by FNV-1a digest of the dump (`kestrel-oracle digest`). For a file that
  differs, the harness reports the first differing dump line.
- `TestCLIMatchesRust` runs both binaries with 17 argument lists. It compares exit code, stdout
  (including the `--format json` document) and stderr byte for byte.
- `TestParserMatchesRustOnMutants` writes token-level mutants of corpus files and compares tokens
  and trees. A mutant has one to three edits: a token deleted, duplicated or swapped, or a
  grammar-breaking fragment inserted. It uses 3,000 mutants by default (`KESTREL_MUTANTS`,
  `KESTREL_MUTANT_SEED`). About 90% of the mutants have syntax errors, so this tests error recovery.
- `TestASTMatchesRust` calls all 544 no-argument AST accessors on every node that casts to
  their type, on the corpus and on the mutants. The values compared are node ids, text, kinds,
  enums and sequences. `TestNavMatchesRust` compares 38 navigation helpers per node. Their dump
  is quadratic in line length, so the corpus run uses every 8th file by default and all of them
  with `KESTREL_ORACLE_FULL=1`.
- `FuzzTokenize` and `FuzzParse` check invariants. Tokens cover the input in order. Every node is
  inside its parent. The leaves rebuild the text.
- `TestParserMatchesRustOnFuzzCorpus` replays the inputs these fuzzers found (Go's fuzz cache)
  through the Rust oracle, so the fuzzing is differential too.
- `TestSemaMatchesRust` runs random type system scripts on both sides (`kestrel-oracle sema`,
  `semascript.go`; generator `semagen.go`): the fixture hierarchy of the Rust type system tests
  plus random classes (variance, bounds including self types, generic supertypes), free type
  parameters, and random queries (subtyping, equality, strict equality, common supertypes,
  intersection, capturing from expressions and for subtyping, approximation to super- and
  subtypes under all 12 configurations, nullability, definitely-not-null). 200 scripts by
  default (`KESTREL_SEMA_SCRIPTS`, `KESTREL_SEMA_SEED`). Only well-formed declarations are generated
  (no projections or non-denotable types in supertypes, as kotlinc requires): the Rust port
  overflows its stack on such hierarchies.
- `TestJVMMatchesRust` dumps every file of each classpath root on both sides
  (`kestrel-oracle digest-jvm`, `jvmdump.go`): the class structure with attribute sizes, every
  signature and descriptor, the decoded `@kotlin.Metadata` with every name and type the
  deserializer would resolve, `.kotlin_module` and `.kotlin_builtins`. The dump prints Go values
  in Rust's `{:?}` format (`rsdebug`). Default roots: the compiled fixtures of
  `crates/kestrel_jvm/tests/fixtures` (directory roots), the Kotlin stdlib jar of the Gradle
  distribution and the JDK image; `KESTREL_JVM_ROOTS` replaces them.
- `TestCallsMatchRust` runs generated call scripts on both sides (`kestrel-oracle calls`,
  `callscript.go`; generator `callgen.go`): 3 scripts of 200 expressions per language version
  by default (`KESTREL_CALL_SCRIPTS`, `KESTREL_CALL_SEED`); allocation ids of type variables, stubs
  and type parameters are normalized. Expressions the Rust driver cannot handle (it panics)
  are skipped and counted.

## Measured (2026-11-30, Apple M6, 12 cores, 32 GB; single thread unless noted)

Rust release build (`lto = "fat"`, mimalloc), Go 1.27.4. One "pass" lexes or parses all 14,832
corpus files from memory.

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Lexer, time per pass | 22.3-24.1 ms (620-670 MB/s) | reused `Lexer`: 25.0-25.2 ms (~600 MB/s, 6.4 ns/token) | 1.05-1.10x |
| Lexer, fresh token arrays per file | 22.3-24.1 ms | 26.7-26.9 ms | 1.11-1.18x |
| Lexer, allocated per pass | 39.0 MB, 38,037 allocs | reused: 0 B, 0 allocs; fresh: 39.5 MB, 38,449 allocs | |
| Token streams identical | | 14,832/14,832 files | |
| Parser, time per pass (`kestreldiff bench`, PGO) | 128.6-129.2 ms (117 MB/s) | reused `Parser`/`Tree`: 157.8-158.0 ms (95 MB/s); fresh per file: 224 ms | 1.22x (reused) |
| Parser, time per pass (`go test -bench`, no PGO) | | reused: 168-172 ms; fresh: 233-235 ms | 1.31-1.34x |
| Parser, allocated per pass | 1.59 GB, 406,349 allocs | reused: 2 KB, 258 allocs; fresh: 1.61 GB, 897,000 allocs | reused: 1/770 of the bytes |
| Parser, 12 threads (one parser per worker) | 23.7-24.0 ms, 1.59 GB allocated | 24.4-26.0 ms, 42 MB allocated | 1.02-1.10x |
| Trees identical | | 14,832/14,832 corpus files; 203,000 mutants on the final code (seed 1: 3,000; seeds 2, 3, 4, 7: 50,000 each; 90.5% with syntax errors); 1,111 fuzz inputs | |
| AST accessor walk (`ASTWalk`: names, parameters, bodies, call arguments, binary operands, visibility, code leaves/siblings on every node; pre-parsed trees) | 30.0-30.4 ms, 1.83 MB, 107,510 allocs | 32.6-33.4 ms, **0 allocs** (29.9-30.0 ms with a profile that includes the walk, at +4 ms of parse time) | 1.07-1.11x |
| AST accessors identical | | all 544 accessors: 14,832/14,832 corpus files, 63,000 mutants; navigation: 14,832 files (full run), 63,000 mutants | |
| PSI test data identical to kotlinc | 229/680 | **680/680** | |
| `kestrel-oracle bench parse` (one pass + load), whole process | 0.44 s, 51 MB max RSS | | |
| `kestrel lint` on the corpus, end to end (161 default rules, all cores) | 0.27-0.30 s wall, 1.3 s user, 370-394 MB max RSS | ported (Phase 10; numbers in its sections) | |

JVM layer (`kestreldiff jvm-bench`): each pass opens the roots, reads every `.class` file
(inflating jar entries) and decodes it completely: structure, every signature and descriptor,
and the Kotlin metadata with every name and type resolved. Go uses one `scan.Scanner` per
worker; both sides use metadata version 2.5.0 here (R5), so the counts match.

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Kotlin stdlib 2.4.21 jar (996 classes, 4.6 MB inflated, 951 Kotlin classes) | 19.8-20.6 ms, 143.9 MB, 261,536 allocs | 21.7-22.1 ms, 37.2 MB, 123,849 allocs | 1.05-1.10x time, 1/3.9 of the bytes |
| JDK 21 `lib/modules` (28,124 classes, 134 MB) | 102.2-102.9 ms, 362.6 MB, 1,172,533 allocs | 101.9-102.5 ms, 134.9 MB, 359,893 allocs | 1.00x time, 1/2.7 of the bytes |
| 8 library jars (coroutines, serialization, ktor, jackson, guava, kotlin-reflect, kotlin-compiler-embeddable 2.4.21, stdlib 1.9.21: 33,654 classes, 179 MB) | 509-510 ms, 3.25 GB, 4,414,360 allocs | 542-554 ms, 605 MB, 1,938,980 allocs | 1.06-1.09x time, 1/5.4 of the bytes |
| Same, 12 workers | (no parallel bench) | stdlib 13.8 ms, JDK 57.4 ms, 8 jars 178 ms | |
| Peak RSS, 3 timed passes | stdlib 26.0 MB, JDK 147.7 MB | stdlib 25.3 MB, JDK 159.8 MB (both Go runs in one process) | |
| Inflate only (stdlib jar, 1,059 entries, 4.66 MB) | system libz via Python: 6.4 ms with call overhead | 7.9 ms (580 MB/s), 0 allocs; `compress/flate` took 11.6 ms | |
| Files identical | | stdlib 2.4.21 and 1.9.21, kotlin-reflect, kotlin-compiler-embeddable (26,243 files), coroutines, serialization, ktor, jackson, guava, JDK 21 (28,737 files), the fixture directories: every file | |

Type system (`kestreldiff sema-bench`, 500 generated scripts, 16,888 queries per pass, each pass
building its environment and types from scratch):

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Time per pass | 24.3-26.5 ms (1.44-1.57 µs/query) | 31.9-32.2 ms (1.89 µs/query) | 1.21-1.31x |
| Allocated per pass | 16.5 MB, 276,063 allocs | 24.8 MB, 338,305 allocs | |
| Interning (Go only) | | lookup 23-25 ns, 0 allocs; insert ~200 ns, 0 allocs (its own data aside) | |
| Results identical | | 10,000 scripts, 338,091 queries (seeds 1 and 7), 0 differences | |

Raw HIR (`kestreldiff bench`, the same pre-parsed corpus; each pass builds the raw HIR of every
file):

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Time per pass | 95.3 ms (158 MB/s) | 138-141 ms | 1.47x |
| Allocated per pass | 605 MB, 2.03M allocs | 443 MB, 2.22M allocs | 0.73x the bytes |
| Dumps identical (with the CST source of every node) | | 14,832/14,832 corpus files; 3,000/3,000 parser mutants | |

The scripts allocate fresh type parameters, so almost every type they build is new: the
measure is dominated by inserts, which the resolver's workload (mostly hits) is not.

Java model (`kestreldiff java-bench`): each pass opens a fresh session (new classpath roots, so
nothing is shared with the previous pass) and builds the model of every listed class.

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Binary: every class of the stdlib 2.4.21 jar and the JDK 21 image (38,332 ids, 25,462 classes) | 531 ms (cold 565 ms), 1.61 GB, 11.7M allocs | 591 ms (cold 587 ms), 750 MB, 5.8M allocs | 1.11x (cold 1.04x), 1/2 of the allocs |
| Source: every class of the JDK's `java.base` sources (3,485 files, 6,644 classes) over the JDK image | 432-440 ms, 1.14 GB, 4.9M allocs | 481-492 ms, 452 MB, 1.9M allocs | 1.11x, 1/2.5 of the allocs |
| Models identical | | binary: 38,357 classes; source: the whole JDK `src.zip` (15,860 files, 25,036 classes, one session per module); 3,000 mutants (2,307 with syntax errors) on parse errors and recovered declarations | |

Library symbols (`kestreldiff library-bench`): each pass opens a fresh classpath (new roots, so the
process-wide caches miss) and loads, through new providers, every class file of the jars as a
class id, the built-ins, and the top-level callables of every `.kotlin_module` package
(kotlin-stdlib and kotlin-reflect 2.4.21, kotlinx-coroutines, kotlinx-serialization core and
json, kotlinx-datetime, kotlinx-io, okio, arrow-core, ktor-utils, ktor-http, koin, kotlin-result:
6,383 queries, 11,272 symbols).

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Cold (first) pass, one thread | 149-179 ms | 162-164 ms | 0.91-1.09x |
| Later passes, one thread | 132-133 ms, 661 MB, 1.64M allocs | 159-165 ms, 224 MB, 1.44M allocs | 1.20-1.25x time, 1/2.9 of the bytes |
| Later passes, 12 threads sharing the providers | 66 ms, 667 MB | 80 ms, 248 MB | 1.20x |
| Dumps identical (render, extras, contracts, parameter and accessor annotations) | | 10,436/10,436 blocks | |

On macOS the Go profile of the later passes is dominated by `madvise` (`sysUsedOS`, 20-30% of
the samples): every pass retains ~80 MB of new symbols (as Rust does), and each fresh span the
heap takes costs a `madvise(MADV_FREE_REUSE)` call. With the collector off the time is the same,
so it is not collection; fewer allocations (`Once.SetPointer`: one block per callable, -17%
allocs) and slab-allocated symbol data did not move it. Linux has no such call.

The end-to-end `kestrel check` baseline is the C4 row of docs/STATUS.md (8-clone detekt workload:
cold 2.14 s, 3.25 GB). That workload is not on this machine. Measure it again before phase 5 ends.

`go test -bench` reports B/op including the first pass's buffer growth (6.8 MB/op over 10 ops);
the steady state is the `kestreldiff bench` column (2 KB per pass).

## Phase 2 result: parser

- `builder.go` (markers, rollback, whitespace binders, lazy reparse), `tree.go` (flat tree,
  PSI dump), `parser.go` (AbstractKotlinParsing), `kotlin_parsing.go` and
  `expression_parsing.go` are line-by-line ports. They keep the Rust function names in
  camelCase.
- The tree stores four pointer-free columns (kind, start, parent, subtree end), 14 bytes per
  node. Rust stores 10 bytes per node (16-bit relative parent and size, with side tables).
  `buildTree` writes into pre-sized columns. It walks the production list once and fuses
  `balanceWhiteSpaces` into that walk.
- Profile of the reused single-thread parse (pprof, focus `ParseInto`):

  | Share | Function |
  |---|---|
  | 15% | `buildTree` with the fused whitespace balancing |
  | 13% | lexer |
  | 9% | `mark`, `pushBack`, `newMarker`, `drop`: the production arena |
  | 8% | `at`/`atSlow`: soft-keyword remapping |
  | 7% | `refreshTT`, `joined`, `skipWS` |

  The rest is spread over the grammar functions. A macOS `sample` of the Rust oracle has the
  same shape (`mark` 10%, lexer 17%). The single-thread gap is code generation: fat-LTO inlining
  in Rust against Go's call overhead in a recursive-descent parser. Measured: PGO 5%, forced
  inlining (`-l=4`) 5%, bounds checks 3%.
- With one parser per worker on all cores, Go is within 2-10% of Rust and allocates 1/38 of the
  bytes. That parallel shape is the one `kestrel check` uses.

## Phase 3 result: AST and navigation

- **Types.** Every PSI class is a named `NodeID`, cast with `AsKtX(t, n)`. Accessors keep the
  Rust/PSI names in PascalCase. `Option<T>` becomes `(T, bool)`, and text is a `string` view of
  the source (`Tree.Str`, no copy).
- **Collections.** Iterators and `Vec`s of children become `ast.Seq[T]`. A `Seq` is a plain value
  holding the tree, a child range, a kind or cast filter, an optional predicate, and an optional
  one-level descent (for example into `ANNOTATION` for annotation entries, `ERROR_ELEMENT` for
  destructuring entries, `VALUE_ARGUMENT_LIST` for a call's arguments). Building, chaining and
  ranging over one allocates nothing (`TestAccessorsAllocateNothing`). Five accessors whose
  result is not a child range return slices: package names, type-constraint annotations,
  `TypeArgumentsAsTypes`, the string-concatenation flattening and the FQ-name segments.
- **Generator.** `astgen` parses the Rust accessors (415 functions, 95 node types, 2 traits).
  About 80% of the Go accessors come from patterns (`child(..).map(T)`, `children(..)`,
  `has_modifier`, option chains, ...). The rest are written by hand in `declarations.go`,
  `expressions.go`, `misc.go` and `types.go`. The generator fails when an accessor is neither
  generated nor written. `TestGeneratedFilesAreUpToDate` fails when kind.rs or the Rust AST
  changed without a regeneration.
- **Navigation.** `nav.rs` and `nav_ktlint.rs` are `Tree` methods in the `syntax` package.
  Predicates are non-escaping `func` parameters. Leaf iteration takes a yield callback, so
  nothing allocates.
- **Upstream fixes found by the new upstream check** (`TestPSITestData`): R1 and R2 above. The
  Go port now matches all 680 PSI test dumps of kotlinc 2.4.21. The Rust kestrel matches 229.

## Phase 4 result: binary dependencies

- **Scope.** `kestrel_jvm` is ported: zip/jar (zip64, prepended data, trailing data, multi-release
  overlays, duplicate names), the jimage reader (byte order from the magic, compressed
  resources, module descriptors, exports), class files, signatures and descriptors, the Kotlin
  metadata (header, BitEncoding, both name resolvers, type tables, versions, `.kotlin_module`,
  `.kotlin_builtins`) and the classpath (jar, directory and jimage roots, a shared root cache,
  a package index built on all cores, named-module views). `metadata/flags.rs` and the writers
  wait for phases 5 and 6, which use them. `kestrel_java` moves to phase 5: it builds on the
  `kestrel_sema` type model.
- **Upstream first.** The metadata messages are generated from the vendored kotlinc 2.4.21
  schema, not from the Rust structs; the generator lists every difference from the Rust port and
  fails on an unlisted one (R4). R5-R7 follow kotlinc and protobuf-java where the Rust port does
  not. The inflater is checked against libz, which also backs `java.util.zip`.
- **Speed.** Removed, in order of effect: `compress/flate` (it reads its input one byte at a time
  through an interface), the per-message escape of protobuf submessages (an interface
  parameter), the per-node allocations of signature trees, the per-member attribute slices and
  readers, the 16-byte constant pool entries, and the UTF-16 detour of modified UTF-8. Together
  they cut the stdlib pass from 35.4 ms to 21.8 ms and its allocations from 487,000 to 124,000.
  On 12 cores the Go pass was GC-bound (16 ms at the default GOGC, 5.7 ms with GC off) before
  the allocation work; it is 13.8 ms now.
- **Not done.** The single-thread stdlib gap (5-10%) is the inflater: about 1.4 times the time of
  C zlib per byte. Its loop is bound by literal/match branch mispredictions. libdeflate-style
  multi-symbol tables would be the next step.

## Phase 5, part 1 result: semantic model and type system

- **Scope.** `kestrel_sema` except the HIR: names, FQ names and class ids, types, symbols (all
  arenas and set-once slots), standard class ids and function type kinds, rendering, and the
  whole type system (`typesystem/`: context, checker with the constraint-system hooks, strict
  equality, substitution, capturing, intersection, integer literal types, corresponding
  supertypes cache, common supertype, approximator with all FIR configurations, empty
  intersection, inference helpers). The HIR data model (`hir.rs`) comes with the raw builder,
  which is its only producer; only the enums the model uses are ported.
- **Baseline.** The Rust type system is a line-by-line port of the upstream files it names
  (ConeTypeContext.kt, AbstractTypeChecker.kt, NewCommonSuperTypeCalculator.kt,
  AbstractTypeApproximator.kt, ...); the Go code follows the same upstream structure and names.
  No deviation from upstream was found while porting; the upstream check is kotlinc's
  diagnostics test data once the resolver exists.
- **Checks.** The Rust type system tests are ported (13 groups, every assertion), and the
  random script differential agrees on 10,000 scripts (338,091 queries) with 0 differences; a
  deliberately broken variance rule makes it fail (23 differences on 200 scripts).
- **Design.** Interning is sharded (64 shards, RWMutex) with one hash per lookup, open
  addressing over 20-byte slots and an append-only, chunked key arena: nothing is allocated per
  lookup or insert. Stored types hold no pointers (arguments and intersection components in
  noscan slabs, attributes in their own interner, error causes in an arena), so the garbage
  collector never scans the type table. Ids start at 1: 0 is "none" for every handle.
- **Not done.** Go is 1.21-1.31x Rust on the insert-heavy script workload; the next lever is
  the per-insert cost of the value store. `kestrel_java`, the HIR and the raw builder are next.

## Phase 5, part 2 result: Java model

- **Scope.** All of `kestrel_java`: model, render, class file producer (signatures, resolution
  context, `BinaryJavaClass` with ASM's visiting order and pseudo flags, the
  `InnerClasses`-less `$` heuristic), the session (lookup order sources, Kotlin, classpath;
  headers and binary models shared process-wide per resolution), the Java 21 lexer and parser,
  the java-direct source model (scopes, the JLS 6.4.1 ladder, inherited member types, implicit
  and recovered outer type arguments, annotations, enum values, constant evaluation) and the
  binary/source parity comparison.
- **Baseline.** Upstream for class files is `impl/classFiles`; for sources, java-direct with the
  documented javac/PSI corrections the Rust port already has (supertype scope, accessible
  on-demand imports, inherited static member types, hiding by inaccessible member types). The
  upstream check is javac itself: `TestParity*` compile snippets with javac and require the
  class file model and the source model to agree modulo the producers' designed differences
  (all three pass). Deviations found: R9, R10.
- **Checks.** `TestJavaBinaryMatchesRust` (38,357 classes), `TestJavaSourceMatchesRust` (the
  repository's Java files; with `KESTREL_JAVA_SOURCE_ROOTS` the whole JDK `src.zip`: 25,036
  classes), `TestJavaMutantsMatchRust` (parse errors and recovery), the Rust unit tests of the
  crate (signatures, context, lexer, parser, constants, source model rules, model sharing).
- **Design.** Cycle guards are an explicit per-query resolver instead of thread-locals (Go has
  no goroutine-local state); the index scan's text is kept for the parse (each file is read
  once), token buffers are pooled, source class lookups and shapes are memoized per session.
  Model types are plain structs with slices (a class model is built once and shared read-only);
  class file strings that outlive the parse are copied (they alias reused read buffers), which
  also fixed `sema.NewName` keeping an aliased string as its interner key.
- **Not done.** The HIR data model and the raw builder (next). Go is 1.11x Rust on both
  benchmarks; most of the binary pass is class file parsing of headers and models.

## Phase 5, part 2 result: HIR and raw builder

- **Scope.** The HIR data model (all raw and resolved node kinds of `hir.rs`, the full
  `KtFakeSourceElementKind` set, arenas per executable body) and the whole raw builder
  (`kestrel_hir_builder`: declarations, expressions, types, literals, the desugarings, data class
  and enum members, delegated accessors, contracts, labels and jump targets) with its dump.
- **Baseline.** The Rust builder is a function-by-function port of `PsiRawFirBuilder` and
  raw-fir.common; the Go code keeps the upstream names. No deviation found. Open question
  (not changed): the accessors `generateAccessorsByDelegate` builds read the property's
  modifiers before they are set, so they never inherit `inline`; upstream reads the property
  status. The vendored Kotlin subset has no raw-fir sources to check it against; no corpus
  file has an `inline` delegated property.
- **Checks.** `TestHIRMatchesRust` (every corpus file, the dump with the CST source of every
  node), the HIR row of `TestParserMatchesRustOnMutants`, the Rust shape tests
  (`rawbuilder_test.go`). Rust prints a float that lies exactly between two shortest
  candidates with the larger digit; `rsdebug` now does the same.
- **Not done.** Go is 1.47x Rust. The remaining cost is allocation: the node payloads and the
  slices of lists (statements, arguments, qualifier parts), and closure-based context
  helpers. The next lever is a pointer-free payload layout (kind-indexed side tables of ids)
  for the frequent kinds, which would also make HIR arenas noscan for the collector.

## kestrel_resolve, part 1 result: library symbols

- **Scope.** `providers.rs`, the whole `library` module (`kestrel_resolve/src/library`: context,
  types, members, classes, annotations, constants, contracts, JVM names, JVM binary
  annotations, the class-file provider with package parts and module mappings, built-ins,
  optional annotation classes, render) and the data half of `dfa/contracts.rs`; `Flags.java`
  as `jvm/metadata/flags.go` (the deferred `metadata/flags.rs`).
- **Baseline.** kotlinc 2.4.21's fir-deserialization and fir-jvm sources (FirTypeDeserializer,
  FirMemberDeserializer, ClassDeserialization, the annotation deserializers, FirContractDeserializer,
  JvmClassFileBasedSymbolProvider). Deviations found: the R4 extras the Rust deserializer reads
  (rich error flag and union types, companion extension receivers, `RETURNS_PARAMETER`) and the
  R5 language version. `@ParameterName` keeps its name (`Attrs.ParameterName`; Rust keeps only
  the flag), as `ParameterNameTypeAttribute`.
- **Checks.** `TestLibraryMatchesRust` (`kestrel-oracle library`: every class, the built-ins and
  every package's callables of 13 jars, with the extras dump), `library_test.go` (provider
  order, generated enum/array members, contracts, value classes, suspend function types,
  unreadable roots), `TestFlagLayout`, `TestEventOccurrencesRange`.
- **Design.** Symbols are complete when published (every `Once` set at allocation, one storage
  block per callable through `Once.SetPointer`); class-file bytes are read into pooled buffers
  (everything kept is interned or cloned), package parts keep theirs for the lazy per-name
  deserialization. Caches: `onceMap` (exactly-once per key, sharded) for class files, package
  parts, module mappings and built-in fragments; `memoMap` per provider.
- **Not done.** Done in part 2 (below).

## kestrel_resolve, part 2a/2b result: Java facade and member scopes

- **Scope.** `kestrel_resolve/src/java` (facade, type conversion, annotation qualifiers and
  enhancement, predefined enhancements, sessions and providers, raw scope substitutor, JVM
  signatures, Java scopes, special and renamed built-ins, JVM-mapped scopes, synthetic property
  symbols and naming) and `kestrel_resolve/src/scopes/member` (declared, use-site, substitution,
  intersection, delegated, synthesized scopes, fake overrides, override checkers, scope
  provider). Not yet: `sam.rs`, the `SyntheticPropertiesScope` of `synthetic.rs` and
  `unstable_smartcast.rs` (call resolution, with bodies), `resolver_env.rs` (with the sessions).
- **Baseline.** kotlinc 2.4.21 fir-jvm (`JavaClassUseSiteMemberScope`, `JavaOverrideChecker`,
  `JvmMappedScope`, `FirSignatureEnhancement`, `JavaScopeUtils`) and semantics.api
  (`FirClassUseSiteMemberScope`, `FirClassSubstitutionScope`, `FirTypeIntersectionScope`,
  `FirFakeOverrideGenerator`). No new deviation from upstream found in the Rust port.
- **Checks.** `TestJavaSymbolsMatchRust` (`kestrel-oracle java-symbols`: Java class headers,
  declared members, every member enhanced): 4,116/4,116 classes of stdlib, guava, JetBrains
  annotations, JSpecify, jackson-databind and okhttp, 29,117/29,117 with the JDK 21 image;
  `TestJavaSourceSymbolsMatchRust` on the fixtures and on `java.base`, `java.sql`,
  `java.desktop`, `jdk.compiler` of the JDK `src.zip` (13,404 classes, identical).
  `TestMemberScopesMatchRust` (`kestrel-oracle member-scopes`: every member of the use-site scope
  by name with origin, dispatch receiver, hidden/JDK status and direct overridden members with
  their base scopes, constructors, Java static scopes): 4,134/4,134 classes of the jars and
  built-ins, 29,135/29,135 with the JDK image.
- **Design.** Scopes are interned per scope session (`shardedMap` insert-if-absent: racing
  builders drop the loser before anybody sees it); per-name caches per scope (`smallMap`);
  substitutors are interned chains compared by pointer; Java members and callable copies back
  their creation-time `Once`s with one `sema.CallableStorage`.
- **Speed** (`kestreldiff scope-bench`, stdlib + JDK image, 29,117 classes, fresh sessions,
  single thread): Java symbols 1.35-1.40 s vs Rust 0.92 s (1.47x) with 0.57 of the bytes;
  member scopes (801,436 members) 2.24-2.27 s vs 1.35-1.37 s (1.65x) with 0.72 of the bytes.
  Neither GC (GOGC 100 vs 400: same) nor allocation count (one storage per callable: -27% Java
  allocations, same time) limits it; the profile shows class-file reading, first-touch of the
  symbol arenas and the runtime's `madvise` on heap growth. Not tuned further yet.

## kestrel_resolve, part 2c result: sessions, type resolver, header phases

- **Scope.** `session.rs` (composite provider in kotlinc's order, `TypeEnv`, alias expansion,
  provisional statuses, synthetic `FunctionN`), `source_provider.rs`, `type_resolver.rs`,
  `scopes/mod.rs` and `scopes/importing.rs`, `visibility.rs`, `diagnostics.rs` (positioning
  strategies of the header factories; `ImportLastButOneName` of the checker strategies), the
  generated factory table (`scripts/gen_go_factory_table.py`), the symbol and type renderers of
  the checkers, `phases/{imports,supertypes,sealed,types,annotations}.rs` (with the constant
  evaluator and early `@Deprecated`) and `harness.rs` without Java module paths. Not yet: the
  STATUS phase (`status_phase`), the compiler plugin emulations (`plugins/`; a session with
  plugins panics with a "not ported" message), the header checkers (`headers*.rs`), the other
  checker positioning strategies (they panic as not ported), `resolver_env.rs`.
- **Baseline.** kotlinc 2.4.21 (`FirTypeResolverImpl`, `FirSupertypeResolverTransformer`,
  `SupertypeComputationSession`, `FirImportResolveTransformer`, `FirImportsChecker`,
  `FirExpressionEvaluator`). One deviation found and fixed: R13 (error types render kotlinc's
  reason, not a Debug dump of the internal diagnostic).
- **Checks.** `TestHeaderDiagnosticsMatchRust` (`kestrel-oracle header-diagnostics`: the header
  diagnostics with ranges, severities and arguments of each file as a single-file module over
  kotlin-stdlib and the JDK image): 11,737/11,737 files of the compiler's diagnostics test data
  (`KESTREL_HEADER_FULL=1`; every 25th by default), `TestHeaderDiagnosticsCorpusMatchRust`
  14,832/14,832 corpus files.
- **Design.** Lazily computed declarations publish through `Once`s (first publication wins);
  re-entrance guards are goroutine-local (`progressSet[T]`, keyed by goroutine id, as the
  thread-local stacks of Rust); scopes are values with a kind (no interface dispatch).
- **Speed** (`kestreldiff header-bench`, 12,289 test data files, one process each, parse + HIR +
  header phases): Go 0.95-0.96 s vs Rust 0.58-0.59 s (1.63x; 2.05x before the review fixes:
  pooled parsers, one goroutine-id read per supertypes computation instead of two, no scope-list
  copies in TYPES). Not GC-bound (GOGC 100/400/off: same). Left: symbol allocation (first touch
  of the callable arena, 12%), the default importing scopes rebuilt per session (one session per
  file here), parsing. A 2,000-class inheritance chain takes 0.7 s (quadratic as upstream: each
  class's tower holds its superclasses' nested classifier scopes; it was cubic).

## kestrel_resolve, part 3 result: STATUS, SAM and synthetic properties, checker framework

- **Scope.** `resolver/status.go` (STATUS phase, `phases/status.rs`: raw flags, visibility and
  modality resolution with overridden members through a `memberscope.ScopeSession` per
  session, `resolver/scopeenv.go`); `memberscope/sam.go` (FirSamResolver, `java/sam.rs`);
  `memberscope/syntheticscope.go` (FirSyntheticPropertiesScope, `java/synthetic.rs`);
  `resolve/checkers` (checker framework of `checkers/`: context, reporter, registries,
  collector over declarations, header type refs and file-arena annotation calls, BodyResults
  with NoBodies) with the first declaration checkers (tailrec, open member, lateinit) and the
  modifier positioning strategies. Compiler plugin status transformers are not ported (STATUS
  panics when plugins are enabled, like the generation phase).
- **Oracle.** `kestrel-oracle statuses` (every non-local declaration's status after STATUS):
  `TestStatusesMatchRust` 11,737/11,737 test data files (markup stripped) and
  `TestStatusesCorpusMatchRust` 14,832/14,832 corpus files identical. The member-scopes dump
  adds each class's SAM info and synthetic properties: 4,134/4,134 classes identical.
  `kestrel-oracle header-checkers` (raw checker output, no resolved bodies, after STATUS):
  `TestHeaderCheckersMatchRust` 11,500/11,500 and `TestHeaderCheckersCorpusMatchRust`
  14,581/14,581 files identical on the ported factories (81 diagnostics in the test data);
  237 / 251 files are skipped because the Rust header-only checkers panic there (checkers that
  need IMPLICIT_TYPES, e.g. operator checks). No new upstream deviation was found in part 3.
- **Design.** The STATUS Computing guard is a per-file walker set, not a goroutine-id keyed
  set: the recursion of a file's resolution never leaves its goroutine, and `goid()`
  (`runtime.Stack`) was half of the phase's time.
- **Speed** (`kestreldiff header-bench [-status]`, 12,289 test data files): header phases Go
  0.95 s vs Rust 0.57 s (1.63-1.68x); header + STATUS Go 1.02 s vs Rust 0.66-0.68 s
  (1.50-1.54x; 1.94-1.98x with the goroutine-id guard). STATUS alone adds 70 ms in Go and
  85-90 ms in Rust.
- **Left.** The other ~120 declaration, expression and type checkers of `checkers/` (32k Rust
  lines; most need resolved bodies), the remaining positioning strategies, `@Suppress` and
  `-Xwarning-level` (finish_file), compiler plugin status transformers.

## Phase 7, part 1 result: the inference constraint system and its completion

- **Scope.** `resolve/inference` ports `kestrel_resolve/src/inference` (6.9k Rust lines): the
  constraint model and storage (ConstraintStorage, MutableConstraintStorage,
  NewConstraintSystemImpl with transactions, fork points, other systems), the injector as
  hooks of the type checker state (ConstraintInjector, TypeCheckerStateForConstraintSystem),
  the incorporator, the trivial oracle, the result type resolver, the dependency provider,
  the variable fixation finder (legacy and lexicographic readiness), postponed atoms and
  their input types (PostponedArgumentInputTypesResolver) and the completer
  (ConstraintSystemCompleter, the host interface for body resolution).
- **Oracle.** Type system scripts get an `infer` query (fresh type-parameter-based variables
  with their declared bounds, argument / receiver / equality / expected type constraints,
  resolved lambdas and lambdas with a type variable as expected type, FULL completion: fixed
  types, errors, contradiction and the lambda analysis log) and a `language <version>` line.
  `TestInferenceMatchesRust` runs generated call-like systems (half of them satisfiable by
  construction) with the default features of 2.4, 2.3 and 2.2 and with all features: 360,000
  queries over six seeds identical (allocation ids of type variables, stubs and type
  parameters normalized), lambdas analyzed in 62% of them and expected types revised in 26%.
  `inference_test.go` ports the Rust inference tests the scripts do not reach (lambda
  analysis order, fork bookkeeping, DNN forks before/after 2.1, transaction rollback) and adds
  `id { x -> "" }` with an expected function type (stages 2 and 4).
- **Found, shared with Rust (type system, not inference; kotlinc not yet checked).** (1) With
  the pre-2.2 captured type approximation (`language 2.1`), captured types of some star
  projections approximate without bound (stack overflow; 2.2+ ends in the
  "Captured types loop" error type). (2) On some hierarchies `IntersectTypes` and the
  same-constructor-with-intersected-arguments subtyping recurse into each other without bound.
  The generator avoids variance-invalid supertypes; the remaining overflowing scripts (about 1
  in 2,000) are skipped and counted. Both are to be checked against kotlinc before an R entry.
- **Design.** Constraints, initial constraints and errors are pointers (identity as upstream);
  positions are flat values; insertion ordered maps search linearly up to 8 entries and index
  past that; dependency graphs are slices; injectors (with their type checker states) are
  pooled per system. goroutine.Key reads the g pointer instead of parsing runtime.Stack for
  the recursion guards (resolver and firjava).
- **Speed** (`kestreldiff sema-bench -infer`, 500 scripts, 15,000 queries, Kotlin 2.4 features):
  Go 0.50 s vs Rust 0.41-0.43 s per pass (1.17-1.22x), 360 MB vs 363 MB, 6.34 M vs 5.55 M
  allocations (before the allocation work: 1.28x, 494 MB, 7.97 M). Most of the remaining time
  is type interning of the sema package. The guard change also moved the header pipeline from
  1.63x to 1.21-1.35x Rust (header + STATUS 1.30x) and the scope benches (java-symbols 1.42 s
  -> 1.12 s, member scopes 2.33 s -> 1.94 s).
- **Left (Phase 7).** Calls (done in part 2), body resolution and IMPLICIT_TYPES (`body/`,
  15k), DFA (10k), then the body checkers.

## Phase 7, part 2 result: calls and overload resolution

- **Scope.** `resolve/calls` ports `kestrel_resolve/src/calls` (14.3k Rust lines, 12.6k Go):
  `FirCallResolver`, the tower resolver (tasks as step queues ordered like
  `TowerResolveManager`'s priority queue), tower levels and constructor processing, the
  candidate factory and the resolution stages (`ResolutionStages.kt`,
  `FirArgumentsToParametersMapper`, `ArgumentCheckingProcessor`, callable reference adaptation,
  DSL scope and shadowed implicits, type variable usages), the conflict resolvers (equivalent
  calls, JVM fields, integer operators, `ConeOverloadConflictResolver` with flat signatures and
  `@OverloadResolutionByLambdaReturnType`), qualifiers, `FirCallCompleter` with
  `PostponedArgumentsAnalyzer`, the PCLA and delegated-property inference sessions and the
  completion results writer, SAM constructors. `resolve/towerdata` ports the tower data
  context; `memberscope` gains `FirUnstableSmartcastTypeScope`. The conversion of call
  diagnostics to FirErrors (`calls/diagnostics.rs`, `coneDiagnosticToFirDiagnostic`) needs the
  checker renderers and positioning of body resolution and comes with it; the
  `ConeCallDiagnostic` model is here.
- **Oracle.** `kestrel-oracle calls <script> <classpath>...` runs call scripts (Kotlin
  declarations, then expressions in an s-expression syntax) through the driver of the Rust
  calls tests (`crates/kestrel_resolve/src/calls/script.rs`, a body resolution stand-in); the Go
  driver is `oracle/callscript.go`. Per expression the root type, callee and error diagnostics
  and every nested resolved node are compared. `TestCallsMatchRust` generates expressions over
  kotlin-stdlib 2.4.21 and a fixed set of declarations (overloads, generics, extension and
  member functions, lambdas with and without parameters, trailing lambdas, callable references,
  qualifiers, objects and companions, SAM conversions and constructors, type aliases, DSL
  markers, visibility, builders with PCLA) with Kotlin 2.2, 2.3 and 2.4 defaults: 36,000
  expressions (62,438 output lines) identical; a third resolve, the others exercise the error
  paths (unresolved, ambiguity, inapplicable candidates, wrong receivers, visibility). The
  driver's own limits (an access without a type, constants with implicit types that need body
  resolution) make 17% of the expressions panic in Rust; those are skipped and Go panics on
  none of the others. `TestCallScriptExpectations` checks the cases of the Rust calls unit
  tests (`testdata/calls/basic.calls`) without the Rust binary.
- **Deviations from upstream.** None found in this layer: every disagreement during the port
  was a porting error on the Go side. The review of parts 1 and 2 found R16 in the inference
  layer (fork resolution and transactions), fixed in Go; also fixed after it: a data race on
  the local variable scope caches shared by tower data snapshots (now locked), rendering of
  the zero `ClassId` / `FqName` (recursed without bound), `purego` selects the portable
  goroutine key.
- **Design.** Rust enums with data are flat structs with a kind; candidates, atoms and
  postponed atoms are pointers (identity as upstream); the completer sees postponed atoms
  through kind-specific wrappers. Tower steps are generated lazily for expression receivers as
  for no receiver (most calls stop at an early level) and live in a stack. Measured
  allocation and time savings: the type checker states of context-level checks are pooled
  (`EqualTypesCtx`, `IsSubtypeOfCtx`, `IsSubtypeOfTypes`; 12.8 M allocations per bench run);
  candidate fresh-variable substitutors are not interned (Rust does not intern them either);
  the not-null type of a type variable is interned once; argument order comparison of
  equivalent calls allocates nothing; signature specificity comparisons create no constraint
  system without type parameters and reuse one comparison variable per type parameter (their
  systems are throwaway, so the result is the same and the substituted types hit the
  interner); the override checks of `areEquivalentTopLevelCallables`, which compare
  declarations only, are cached per session (19% of the time: overloads of the same id like
  `listOf` are compared on every call); constraint systems create their caches on first use.
- **Speed** (`BenchmarkCalls` / `kestrel-oracle bench calls 200`, three generated scripts, the
  488 expressions the drivers resolve, declarations built once): Go 23.1-23.6 ms vs Rust
  20.1-20.3 ms per pass (1.15x), 37.7 MB and 422 k allocations per pass (before the allocation
  work: 37 ms, 1.84x, 60.5 MB, 776 k). GOGC=off changes the Go time by 1 ms: the rest is CPU,
  spread over the constraint system, subtyping and type interning (10%).
- **Left (Phase 7).** Body resolution and IMPLICIT_TYPES (`body/`, 15k), with the FirErrors of
  call diagnostics; DFA (10k); then the body checkers.

## Phase 7, part 3a result: data flow analysis

- **Scope.** `resolve/dfa` ports `kestrel_resolve/src/dfa` (8.5k Rust lines and 1.5k of tests;
  9.2k Go lines and 1.4k of tests): `PersistentFlow` / `MutableFlow` over persistent hash array mapped
  tries, real and synthetic variables with their stability, type and operation statements
  and implications, the logic system (joins visit only what differs from the common
  ancestor), conditional contracts, `FirLocalVariableAssignmentAnalyzer` with its mini CFG over
  the HIR, the control flow graph (`CFGNode` kinds, edges, dead code propagation), the graph
  builder (`ControlFlowGraphBuilder`), the `.dot` renderer of `DUMP_CFG` tests and
  `FirDataFlowAnalyzer` (smart cast queries, all enter/exit hooks of the transformers). Body
  resolution reaches it through `dfa.Host`, the same interface the Rust port has; no Go body
  resolver calls it yet (part 3b).
- **Checks.** `dfa_test.go` ports the hand-driven Rust tests (they emulate the transformer
  calls for a snippet; 24 tests). Four of them render the graph of a kotlinc diagnostics test
  (`elvisReturnSimple`, `cfg/postponedLambdas`, `cfg/tryCatch`,
  `cfg/variableInitializedInTryBlock`) and compare it with kotlinc's own `.dot` file: identical.
  Against Rust, the flows of every node of 23 of the scenarios (type statements, aliases,
  implications; per node in sorted order, so the hash order of the maps does not matter) are
  identical to the dumps the Rust tests write with `KESTREL_DFA_FLOW_DUMP_DIR`
  (`testdata/flows`; regenerate with
  `KESTREL_DFA_FLOW_DUMP_DIR=$PWD/go/internal/resolve/dfa/testdata/flows cargo test --release -p kestrel_resolve --lib dfa::tests`).
  The full test data runs come with body resolution.
- **Deviations from upstream.** None found: the four CFG dumps match kotlinc exactly, as they
  do in Rust.
- **Design.** Maps are immutable HAMTs; a join is an edit batch (an edit token marks the nodes
  the join copied, later updates of the same join change them in place, the counterpart of the
  Rust port's `Arc::make_mut`), so merging N flows copies each node once. Diffs of maps forked
  from a common ancestor skip shared subtrees and visit leaves without collecting them. The
  key hash is our own (FxHash order is not reproduced; nothing depends on it, the renderers
  sort). Rust enums with data are flat structs with a kind (`Node`, `ExprShape`,
  `JumpTarget`, `FlowPath`); flows are pointers (identity as upstream).
- **Speed** (`BenchmarkLongFunction` / `bench_long_function`: a function with 2,000 nullable
  parameters, each smart cast in an `if`/`else` and by an early `return`, the function exit
  joining the 2,000 return flows): Go 196 ms vs Rust 233 ms per function (0.84x), 323 MB and
  689 k allocations. Before the work: 790 ms (3.4x) and 5.4 GB. The steps: a hash set instead
  of a linear dedupe of changed variables (13 s to 0.8 s in the test), edit batches in joins
  (470 ms), no leaf lists in diffs (370 ms), and the common ancestor of many flows remembering
  the flows already walked (196 ms; the Rust port walks every flow up to the ancestor, which
  is where it spends its time on this function).
- **Left (Phase 7).** Part 3b (done, below): body resolution and IMPLICIT_TYPES as the
  `dfa.Host`; then the body checkers.

## Phase 7, part 3b result: body resolution

- **Scope.** `resolve/body` ports `kestrel_resolve/src/body` without the analyses of `body/cfa`
  (12.6k Rust lines) and `src/contracts` (1.0k): 16.0k Go lines. With it: the FirErrors
  conversion of call diagnostics (`calls/firdiagnostics.go`, 1.0k), the message table of the
  checkers (`resolver/messages.go` and the generated `message_table_gen.go`, from
  `scripts/gen_go_message_table.py`), a generated deep copy of HIR body arenas
  (`hir/clonegen`, `Body.Clone`), the implicit return type hook of the scope sessions, and the
  `bodies` oracle (`crates/kestrel_oracle/src/body_dump.rs`, `go/internal/oracle/bodies.go`).
- **Oracle.** `kestrel-oracle bodies` dumps, per file as a single-file module after STATUS,
  IMPLICIT_TYPES and BODY_RESOLVE: the return types of the file's callables (implicit types
  included), every expression reachable from the root of every resolved body arena (kind,
  source node, type, callee with its error), the types of the local declarations, and the body
  diagnostics (`collect_diagnostics`: factory, source node, positioning, severity, arguments;
  not ranges, which need the checkers' positioning strategies, not ported to Go yet). The Go
  dump is the same; the comparison parses with `RustOracleCompat` (R2), rewrites R13 in Rust
  arguments, and masks the free texts of `ErrorKind::Other` error types (debug aids with arena
  ids, never reported). `TestBodiesMatchRust` (the diagnostics test data, 470 files) and
  `TestBodiesCorpusMatchRust` (the everyday corpus, 14,832 files with `KESTREL_BODIES_FULL=1`;
  sampled every 25th by default): 470/470 and 14,830/14,832 identical.
- **Open.** Two differences (`openBodyDiffs` in `bodies_test.go`, logged): a delegating
  constructor call to a `dynamic` supertype (`psi/DynamicSoftKeyword.kt`: Rust
  INVISIBLE_REFERENCE of `Nothing`'s constructor, Go UNRESOLVED_REFERENCE `<init>`), and
  `baz.qux` with low-priority properties `baz` and an object `baz` in the same package
  (`lowPriorityTopLevelValAndObject.kt` as one file: Rust resolves the object as kotlinc does
  for the multi-file test, Go the member property). Two inputs of the test data crash both
  ports alike in the graph builder (lambdas in annotation arguments:
  `psi/annotation/functionalTypes/withParentheses/withParameter.kt` "no common ancestor of
  flows", `lambdaInCallInAnnotation.kt` "control flow graph for anonymous function must be
  present"); each is an internal error of its file. The control-flow analyses (variable
  initialization, function return, tailrec, enum initialization, property initialization)
  are hooks without analyses: `CfaDiagnostics` and `PropertyInitialization` report nothing,
  which the checkers read as unknown.
- **Deviations from upstream.** R17 (a Rust panic). Found while comparing: the local variable
  scope cache (`CacheLocalVariableScopes`, KT-68606) keys captured receiver scopes by data flow
  variable; Rust compares real variables by structure, the Go key compared pointers, so the
  captured type of a stable receiver was not found again (`a.set(0, a.get(0))` on `Array<*>`
  reported MEMBER_PROJECTED_OUT): the calls host now interns real variables.
- **Design.** `Transformer` (the Rust `BodyResolver`) with two adapters, `callHost`
  (`calls.Host`) and `dfaHost` (`dfa.Host`), whose methods share names with different
  signatures. Body arenas are cloned per resolution (`Body.Clone`, generated: payloads are
  pointers) and published with an atomic compare-and-swap (the first resolution wins, as the
  Rust `OnceLock`). Goroutine-local state (implicit types being computed, contracts being
  resolved, local supertypes being resolved) lives in maps keyed by `goroutine.Key()`. Ids that
  Rust keeps as `Option` are 0-based-plus-one (`ConeDiagnosticId`, `CandidateId`, `ExprRef`).
- **Speed** (`TestBodiesBench`: the everyday corpus, 1,186 files and 25,885 expressions, as one
  module; STATUS, IMPLICIT_TYPES and BODY_RESOLVE, header phases not timed; 5 iterations):
  sequential Go 177 ms vs Rust 105 ms (1.69x), parallel Go 114 ms vs Rust 51 ms (2.2x). The
  corpus oracle runs at the same speed on both sides (79 s vs 77 s for 14,832 single-file
  projects: building the projects dominates). In the profile the body transformers themselves are
  thin; the tower resolver of part 2 (`collectCandidates`, scope lookups through the resolver's
  memo) and the garbage collector take most of the time. Sharing the backing arrays of tower data
  stacks was tried and reverted (scope cleanup makes every next push copy anyway).
- **Left (Phase 7).** Part 3c: the analyses of `body/cfa` and the body checkers with the
  positioning strategies; the two open differences and the two crashes above.

## Phase 7, part 3c result: control-flow analyses, positioning strategies, parallel speed

- **Scope.** The analyses of `body/cfa` (`body/cfa.go`, `cfainfo.go`, `cfainitialization.go`,
  `cfachecks.go`: local variable and member/top-level property initialization with the
  initialization facts for MUST_BE_INITIALIZED, function return, tailrec, enum companion and
  enum entry initialization, opaque initializers replayed for their owner's graph) replace the
  part 3b hooks; the language features `ProperUninitializedEnumEntryAccessAnalysis` (2.1) and
  `FixedUninitializedEnumCompanionCheck` (2.4) join `LanguageFeature`. The positioning
  strategies of `checkers/positioning.rs` are ported in full (`resolver/positioning.go`, every
  `SourceElementPositioningStrategies` entry of the factory table): diagnostics of every factory
  now have a range.
- **Oracle.** The `bodies` dump gains the range of every diagnostic (`@start-end`, `@-` when the
  strategy hides it) and a `cfa` section: the control-flow diagnostics with their ranges, sorted,
  and the initialization facts of the file and of its non-local classes. Test data 470/470 and
  corpus 14,832/14,832 identical (the three deviations below logged), 0 Go panics; 80 test data
  files chosen for their control-flow diagnostics (UNINITIALIZED_VARIABLE, VAL_REASSIGNMENT,
  NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY, tailrec, enum entries) identical too.
  `TestCfaDiagnostics` covers each analysis, `TestEveryStrategyMarksEveryNode` every strategy on
  every node kind of a sample file.
- **The two open differences.** `baz.qux` with a `@LowPriorityInOverloadResolution` property
  `baz` and an object `baz` (`lowPriorityTopLevelValAndObject.kt`): `TowerLevelHandler` looks up
  the objects of a level unless the best candidate stops the resolution; the Go port wrote
  `ProcessResult.plus` as `r = r || processObjectsByName(...)`, which skipped the objects once a
  property was found. A Go bug: Rust and kotlinc resolve the object. `psi/DynamicSoftKeyword.kt`
  (a class with a `dynamic` supertype): kotlinc's `transformDelegatedConstructorCall` takes the
  constructed type only from a class-like, non-error super type ref, so the super call is
  erroneous without a diagnostic (the kotlinc 2.4.0 CLI reports nothing for it); Go follows
  kotlinc (R21; Rust reports INVISIBLE_REFERENCE of `Nothing`'s constructor). `openBodyDiffs` is
  empty; `deviationBodyDiffs` lists R18 (two files) and R21.
- **Speed.** The mutex profile of the parallel `TestBodiesBench` showed 14 s of waiting over 21
  runs on one lock: the class lookup memo of a session (`Resolver.ClassLike`, ~900k calls per body
  phase, behind an `RWMutex`). Class and package lookups now probe a lock-free open-addressing
  table (`resolver/memo.go`: packed `(key+1)<<32 | value` slots, inserts under a mutex that
  replaces the table when half full; `TestIdMemo` with `-race`), the callable memo is a
  `sync.Map` (a `sync.Map` for the class memo too cost 5% sequentially). Waiting fell to 0.49 s;
  the rest is the interners and member scope caches. Everyday corpus, 10 iterations, with the
  control-flow analyses: parallel Go 55 ms vs Rust 51 ms (1.08x; before: 111-114 ms, 2.2x),
  sequential Go 179-181 ms vs Rust 107 ms (1.68x; the analyses add ~5 ms). The sequential gap is
  the tower resolver and the garbage collector (part 3b).
- **Left (Phase 7).** The body checkers that read these results (MUST_BE_INITIALIZED and the
  expression/declaration checkers of `checkers/`), and the sequential speed.

## Phase 8, part 1 result: the checker stage over resolved bodies, @Suppress, -Xwarning-level

- **Scope.** The checker infrastructure of `checkers/` now runs over the BODY_RESOLVE results:
  `PhaseBodies` (resolved arenas, local symbols, cone diagnostics, initialization facts), the
  collector over body arenas (all expression checker lists of the registry, legacy contract
  calls, annotation argument arenas, the checker `acceptChildren` order), `DiagnosticSettings`
  (`-Xwarning-level`, `-Werror`, `-nowarn`, the compiler-release positioning overrides,
  `CheckSettings`), `@Suppress` with use-site targets and ERROR_SUPPRESSION
  (`suppression.go`, the generated FIR_NON_SUPPRESSIBLE_ERROR_NAMES), `FinishFile` and the
  parallel `CheckFiles`/`FinishFiles` of `kestrel check`, and the checker feature table
  (`features_gen.go`, generated from `checkers/features.rs`). Checkers ported in this part (60
  factories): the missing-dependency checkers (class, supertypes, type alias, lambda parameter
  and receiver, inferred type annotations), the type mismatch checkers (initializer, field
  initializer, default value, return, assignment, SETTER_PROJECTED_OUT, SMARTCAST_IMPOSSIBLE),
  throw/catch, the member and top-level property initialization checks on the part 3c facts
  (MUST_BE_INITIALIZED and its variants, initializer/delegate/backing field placement),
  exhaustive `when` and `if` (NO_ELSE_IN_WHEN, INVALID_IF_AS_EXPRESSION, ...), reassignment and
  invisible setters, besides the header checkers of Phase 5.
- **Oracle.** `kestrel-oracle checks` runs the whole pipeline of `kestrel check` on a file (header
  phases, bodies, the JVM checkers, finishing) and tags each final diagnostic with its origin
  (`c` checker, `p` other phases); the Go dump is the same. The comparison keeps every `p` line
  (header, body, control-flow and syntax diagnostics after `@Suppress` and severities) and the
  `c` lines of the ported factories (`checkers.PortedFactories`; TYPE_MISMATCH stays out until
  the supertypes checker that also reports it is ported). Test data 470/470, the everyday corpus
  with 80 control-flow test files 1,266/1,266, the corpus 14,832/14,832 identical (R18 logged),
  0 Go panics.
- **Speed** (`TestChecksBench`, everyday corpus as one module, 10 iterations, GC run before each
  timed section): finishing all files (`@Suppress`, severities, sorting) Go 0.75-0.77 ms vs Rust
  0.44-0.46 ms; the checker stage with the ported checkers 2.7 ms (Rust with all of its checkers:
  12.9 ms, not comparable yet).
- **Left (Phase 8 part 2).** The other checkers of `checkers/` (deprecation, opt-in, modifiers,
  conflicts, overrides, exposed visibility, annotations, inline functions, ...), and `kestrel check`
  end to end: the Gradle model and compilation loading of `kestrel_project`, the sessions of a
  project, the text/JSON output with messages, the check cache.

## Phase 8, part 2a result: the small checkers, a generated registry

- **Scope.** 36 more Rust checker files (46 of 119 in all, 62 registered Go checkers, 134
  compared factories): the small declaration, expression and type checkers (published API,
  type constraints and `where` annotations, annotation class inheritance, accidental override
  clashes by JVM signature, fun interfaces, object constructors, explicit backing fields,
  delegated properties, outer class arguments, callable references, named varargs, redundant
  conversions, safe calls, `!!`, elvis, `when` subjects and confusing branches, `lateinit`
  intrinsics, literal prefixes and suffixes, optional expectations, redundant nullability,
  definitely-not-null types, function type parameters, type parameters in qualified accesses,
  initialization before declaration, receiver access before the super call, large arities, ...).
- **Generated registry.** `scripts/gen_go_checker_registry.py` writes `checkers/registry_gen.go`:
  the checker lists in the order of `checkers/{common,jvm}.rs`, restricted to the checkers
  defined in Go, and `PortedFactories`, the factories reported only by the Rust files listed in
  `checkers/ported_rust_files.txt` (`scripts/go_ported_checker_factories.py`; a factory that an
  unported checker also reports, like TYPE_MISMATCH, stays out). A listed file whose registered
  checker is missing in Go fails the generation, so the oracle never compares a factory half of
  whose reporters are absent.
- **Oracle.** Test data 470/470, the everyday corpus with the 80 control-flow files 1,266/1,266,
  the corpus 14,832/14,832 identical (R18 logged), 0 Go panics. No deviation of the Rust port
  from kotlinc was found in these checkers.
- **Speed** (`TestChecksBench`, everyday corpus, 10 iterations): the checker stage with the 62
  ported checkers 3.5 ms (2.7 ms with the 26 of part 1); Rust with all of its checkers 12.9 ms;
  finishing alone Go 0.73-0.77 ms vs Rust 0.45-0.46 ms.
- **Left (part 2b).** 73 Rust checker files (17.9k lines), the large ones being
  `inline_functions`, `conflicts`, `opt_in`, `annotation_target` (with `targets`), `overrides`,
  `modifier`, `jvm_declarations`, `convention_calls`, `deprecation`, `supertypes`,
  `exposed_visibility`, `value_class`, `class_kinds`, `functions`, `contracts`, `upper_bound`,
  plus the constant evaluator for `const_property`; then the fair checker-stage benchmark against
  Rust's 12.9 ms with every checker in place.

## Phase 8, part 2b-1 result: jumps, conditions, constructors, reification, unused expressions

- **Scope.** 12 more Rust checker files (58 of 119, 85 Go checkers, 175 compared factories):
  JVM name characters, reflection API calls, cyclic type bounds (the resolver now exposes the
  recorded declared bounds), loop jumps and return syntax with implicit `Nothing` types,
  ambiguous anonymous types, constructor delegation cycles, loop/logic/`when` conditions with
  duplicate branches, `Array<Nothing>`, reified type arguments, identity-sensitive value types,
  suspension points in critical sections, unused expressions and lambdas.
- **Oracle.** Test data 470/470, everyday + control-flow files 1,266/1,266, corpus
  14,832/14,832 identical (R18 logged), 0 Go panics; no Rust deviation from kotlinc found.
- **Speed.** Checker stage with the 85 ported checkers 4.1 ms (Rust, all checkers: 13.1 ms);
  finishing Go 0.77 ms vs Rust 0.45 ms.
- **Left (part 2b-2).** 61 files (16.3k lines): inline functions, conflicts, opt-in, annotation
  targets (`targets`), overrides, modifiers, JVM declarations and annotations, convention calls,
  deprecation, supertypes, exposed visibility, value classes, class kinds, functions, contracts,
  upper bounds, the constant evaluator and the remaining Java interop checkers; then the fair
  all-checker benchmark.

## Phase 8, part 2b-2 result: deprecation, the evaluator, visibility, casts, Java interop

- **Scope.** 28 more Rust checker files (86 of 119, 137 Go checkers, 293 compared factories)
  and the shared modules they need: the checker-stage constant evaluator
  (`FirExpressionEvaluator`), effective visibility, type compatibility (`toTypeInfo`,
  `isCastErased`, `canHaveSubtypesAccordingToK1`), deprecation infos (`@Deprecated`,
  `@DeprecatedSinceKotlin`, Java's, local classes' from their annotation calls); the checkers of
  deprecations (calls, qualifiers, types, imports), suspend calls, projections, instantiation,
  Java fields and annotations, JVM module accessibility, platform-mapped classes, operator
  modifiers, companion extensions, collection literals, `const val`, equality, casts and `is`
  checks, Java generic variance and nullability warnings, underscores, type aliases, data class
  `copy`, private-to-this, explicit API, qualifiers, class literals, type parameter bounds.
- **Oracle.** Test data 470/470, everyday + control-flow files 1,266/1,266, corpus
  14,832/14,832 identical (R18 and R21 logged), 0 Go panics; no Rust deviation from kotlinc
  found. `inconsistent_type_parameters` is ported but listed with `supertypes` (its
  INCONSISTENT_TYPE_PARAMETER_VALUES is reported there).
- **Speed.** Checker stage with the 137 ported checkers 5.4 ms (Rust, all checkers: 12.9 ms);
  finishing Go 0.75 ms vs Rust 0.47 ms. One `ConeTypeApproximator` per checked file, not per
  call.
- **Left (part 2b-3).** 33 files (12.0k lines, `inconsistent_type_parameters` included): `inline_functions`, `conflicts`, `opt_in`,
  `annotation_target` with `targets`, `overrides`, `modifier` (and `types/modifiers`),
  `jvm_declarations`, `jvm_annotations`, `jvm_expose_boxed`, `convention_calls`, `supertypes`,
  `exposed_visibility`, `value_class`, `class_kinds`, `functions`, `contracts`, `upper_bound`,
  `small_checkers`, `implementation_mismatch`, `type_parameter_graphs`, `class_variance`,
  `annotation_class`, `annotation_arguments`, `type_in_lhs_of_callable_reference`,
  `not_implemented`, `context_parameters`, `property_accessors`, `repeatable_annotations`,
  `extension_shadowed`, `multiple_defaults`, `jvm_serializable_lambda`; then the fair
  all-checker benchmark.

## Phase 8, part 2b-3 result: every checker, the fair benchmark, R22 and R23

- **Scope.** The last 33 Rust checker files: `inline_functions` (inline declarations and
  properties, reified type parameters, the inline body checks with `@PublishedApi` effective
  visibility, less visible types in inline signatures), `conflicts`, `opt_in`,
  `annotation_target` with `targets`, `overrides`, `implementation_mismatch`, `modifier`,
  `jvm_declarations`, `jvm_annotations`, `jvm_expose_boxed`, `convention_calls` (NO_GET/SET_METHOD,
  `for` loop conventions, destructuring, ASSIGNMENT_OPERATOR_SHOULD_RETURN_UNIT), `supertypes`,
  `exposed_visibility`, `value_class`, `class_kinds`, `functions`, `contracts` (on the CONTRACTS
  phase description), `upper_bound`, `small_checkers`, `type_parameter_graphs`, `class_variance`,
  `annotation_class`, `annotation_arguments`, `type_in_lhs_of_callable_reference`,
  `not_implemented`, `context_parameters`, `property_accessors`, `repeatable_annotations`,
  `extension_shadowed`, `multiple_defaults`, `jvm_serializable_lambda`. **119/119 files, all 254
  checkers of the Rust registry (`common.rs` + `jvm.rs`) in Go, 679 compared factories.**
- **Oracle.** Test data 470/470, everyday + control-flow files 1,266/1,266, 283 test data files of
  `contracts/`, `inline/`, `destructuringDeclarations/`, `controlStructures/`,
  `operatorsOverloading/`, `reified/`, `publishedApi/`, `resolve/invoke/` 283/283, corpus
  14,832/14,832 identical apart from the logged deviations (R18, R21, and R23 on 26 corpus and 2
  test data files), 0 Go panics. The R13
  normalization of the oracle also covers `UnexpectedTypeArguments { part_source: ... }` and
  `Ambiguity([...])` error types (Go prints the kind and the qualifier without node ids; kotlinc's
  readable text for these two is not matched yet).
- **kotlinc deviations of the Rust checkers.** The Rust conformance baseline
  (`conformance_baseline/checkers.txt`) lists 201 FN, 28 FP and 4 verdict lines against kotlinc's
  test data markup. Fixed in Go: R22 (the UNCHECKED_CAST FP and the WRONG_NUMBER_OF_TYPE_ARGUMENTS
  FN of `cast/bare/AsNestedBare.kt`) and R23 (the NO_SET_METHOD FN of `assigningAssignments.kt`).
  Looked at and left: the LESS_VISIBLE_TYPE_ACCESS_IN_INLINE FP of
  `inline/exposingPackagePrivateTypeInInternal.kt` (the qualifier of a Java static member; the
  rule is not inferable from the test data without the upstream checker source, which is not
  vendored) and the verdict of `jvm/inline/wrongInlineTarget.kt` (INLINE_FROM_HIGHER_PLATFORM
  needs per-module JVM targets). The rest of the baseline is the backlog of the Go port.
- **Speed** (everyday corpus, 1,186 files as one module, 10 iterations, 2 runs, Apple M6 12
  cores; `TestChecksBench`, `TestPipelineBench` against `kestrel-oracle bench checks` / `bench
  pipeline`, both with every checker):

  | Measure | Go | Rust | Go/Rust |
  |---|---|---|---|
  | Checker stage (JVM checkers, `@Suppress`, severities; parallel) | 10.4-10.6 ms | 12.96-12.97 ms | 0.81x |
  | Finishing only | 0.74-0.78 ms | 0.44-0.45 ms | 1.7x |
  | Pipeline after parsing (header phases, bodies, checkers), one thread (`GOMAXPROCS=1`, `RAYON_NUM_THREADS=1`) | 222-227 ms | 147-151 ms | 1.5x |
  | Same pipeline, parallel (12 threads) | 51.5-51.6 ms | 69.2 ms | 0.75x |
  | For reference: bodies only (`TestBodiesBench`), sequential / parallel | 176 / 45 ms | 107 / 51 ms | 1.64x / 0.89x |

  The sequential gap is body resolution (tower resolver, garbage collector; Phase 7 part 3b),
  not the checkers. Go reports 5,712 diagnostics, Rust 5,711: the extra one is R23's
  `compound_assignment_as_value.kt` (MISSING_DEPENDENCY_SUPERCLASS of the JDK-less classpath).
- **Left (Phase 8).** `kestrel check` end to end in Go: the Gradle model and compilation loading of
  `kestrel_project`, the sessions of a project, the text/JSON output with messages, the check cache;
  the kotlinc backlog of the conformance baseline.

## Phase 8 review fixes (Codex review of the checker port)

- **R25** error factories keep their severity under `-Xwarning-level`; **R26** `@Suppress` is
  recognized from the annotation class the TYPES phase resolved (a nested `Suppress` class is not
  `kotlin.Suppress`); **R23** extended to declarations wrapped by an error expression.
- **Pinned deviations.** The oracle tests no longer drop whole files for R22 and later: the
  differing lines of each file are pinned (`oracle/testdata/pinned_check_diffs.txt`, 41 files;
  `pinned_body_diffs.txt`, 11 files; generated by `scripts/pin_check_diffs.py` and reviewed). A
  block is accepted only with exactly its pinned Go-only and Rust-only lines, and a pin of a
  compared file that matches Rust again fails as stale. R18 and R21 still exclude their block.
- **Parallel = sequential.** `TestCheckFilesParallelMatchesSequential` runs the everyday corpus
  (1,186 files, one module) through header phases, bodies and checkers on one goroutine and on
  GOMAXPROCS, also under `-race`, and requires the same 5,712 diagnostics. It found R24 (the
  rendering of candidates depended on the order implicit types were computed in).
  `checkers.CheckFiles` documents its concurrency contract (the tree and settings callbacks are
  called concurrently, their results only read).
- **Registry generator.** `ported_rust_files.txt` marks helper-only files (`# helper: ...`); a
  listed file with no checker registered in `common.rs`/`jvm.rs` (a registration removed in Rust)
  or a helper that gained one fails the generation, and the output is gofmt-clean as generated.

## Phase 9, part 1 result: `kestrel project` and `kestrel check` end to end

- **Scope.** `internal/project` is `kestrel_project`: `build/kestrel/model.json` (complete and failed
  compilations, the detekt entries kept unparsed), the compiler settings of a compilation
  (`-Xwarning-level`, `-opt-in`, `-XXLanguage`, the boolean `-X` flags of kotlinc's feature dump,
  explicit API, jvm-default, return value checker, `-Werror`/`-nowarn`/`-Xreport-all-warnings`,
  the compiler version from the stdlib jar), plugin detection, sessions with source dependencies
  and friends from the compilations' outputs, KSP output directories, the incomplete sessions and
  missing build outputs. `internal/check` is the type-check part of `kestrel check`: loading
  (parallel parse and HIR, library providers per binary classpath and language version, friend
  roots, the JDK image, Java sources), header phases, bodies of the sessions to analyze, checkers,
  per-compilation reports like kotlinc's message collector (`-nowarn`, `-Werror`, errors only
  when a compilation has errors, UTF-16 columns, messages), the text and `--format json` output
  (same document as the Rust kestrel), exit codes, the warnings about ignored arguments and
  unsupported plugins, and the cache.
- **Not ported yet.** The lint (detekt, ktlint): without `--types-only` the Go `kestrel check`
  type-checks and then exits 2 with an error (C5: never a pass); `--fix` and checkstyle need the
  lint. The compiler plugin emulations followed in part 2. Java modules (`module-info.java`)
  fail the check (exit 2).
- **Cache** (`build/kestrel/go-cache`, separate from the Rust one). A session's report is reused
  when its fingerprint is unchanged: executable, JDK, settings, its sources' contents, its
  classpath metadata, and the declaration-level key of every source it can see transitively
  (the bodies of `abi.rs`'s `drop_nodes` removed, code tokens only). Coarser than the Rust ABI
  summaries (no split by member and name): a body edit re-checks the edited session only (as
  Rust), a signature edit re-checks every dependent (58/69 sessions on the detekt pilot for
  `Rule.report`). `TestCheckProjectEndToEnd` covers cold, unchanged, body and signature edits.
- **Compatibility** (`scripts/go_check_compat.sh`, Rust vs Go `kestrel check --types-only`, text and
  JSON stdout): detekt (pilot, 69 compilations), moshi and ktor-openapi-tools byte-identical;
  Exposed (kotlinx.serialization), komga (all-open) and spring-petclinic-kotlin (all-open,
  no-arg) differ only through the plugins: unresolved `serializer()`, FINAL_SUPERTYPE /
  OVERRIDING_FINAL_MEMBER on classes all-open makes open, and the warnings kotlinc drops from a
  compilation that has errors. Body and signature edits of the detekt pilot give Rust's output.
- **Speed** (detekt pilot, 69 compilations / 1,001 files, `--types-only`,
  `KESTREL_CHECK_ARGS=--types-only scripts/perf/bench.sh`, interleaved, Apple M6, 12 cores):

  | Scenario | Rust wall / CPU / RSS | Go wall / CPU / RSS |
  |---|---|---|
  | cold (5 rounds) | 0.31-0.32 s / 3.04-3.09 s / 637-660 MB | 0.73-0.88 s / 6.68-7.14 s / 1,039-1,143 MB |
  | unchanged (5) | 0.00 s / 0.02 s / 22 MB | 0.00 s / 0.01 s / 33-34 MB |
  | body edit of `Rule.kt` (6) | 0.05 s / 0.13-0.14 s / 175-186 MB | 0.06 s / 0.16-0.17 s / 118-128 MB |
  | signature edit (6) | 0.29-0.32 s / 2.83-2.94 s / 618-635 MB | 0.71-0.72 s / 6.59-6.76 s / 1,009-1,094 MB |

  The cold gap is new: on one module with warm library providers (`TestPipelineBench`) Go is
  0.75x Rust in parallel. Here body resolution takes 390-420 ms (Rust 154 ms) and the checkers
  ~100 ms (Rust 36 ms). The CPU profile (`KESTREL_CPUPROFILE`) is 36% idle Ps spinning in
  `runqgrab` and 15% `madvise` of a cold heap; with `GOGC=off` the body phase still takes
  323 ms, so the collector is not the main cause. The mutex profile (`KESTREL_MUTEXPROFILE`) shows
  library class loading on 64 sessions' classpaths: `sync.Once` waits of library classes, the
  byte interner, the `firjava` side tables (sharding them changed nothing: not the critical
  path). Next: find the critical path of cold library loading across sessions (a shared
  decoded-class layer across classpaths, as the Rust root cache).
- **Left (Phase 9).** The cold multi-session speed above; the plugin emulations (all-open first:
  Spring and JPA projects get false FINAL errors without it); the lint; the finer ABI cache.

## Phase 9, part 2 result: compiler plugin emulations, the cold profile

- **Plugins** (`resolver/plugins.go`, `plugins_generation.go`, `plugins_serialization.go`; port of
  `kestrel_resolve::plugins`). The configuration from the plugin classpath and the
  `plugin:<id>:<option>=<value>` options (all-open and no-arg annotations and the
  spring/jpa/quarkus/micronaut presets); declaration predicates (`annotated`, `metaAnnotated`) over
  the annotation classes resolved as at COMPILER_REQUIRED_ANNOTATIONS; the all-open status
  transformer in the STATUS phase (classes, through superclasses and meta-annotations, and their
  members open unless declared otherwise; value classes and `@JvmRecord` excluded); no-arg's
  predicate (its constructor is hidden from Kotlin code); the generation phase between IMPORTS and
  SUPERTYPES with the plugin.api builders; kotlinx.serialization's companions, `serializer()` /
  `generatedSerializer()` and the `$serializer` classes with the members copied from
  `KSerializer`/`GeneratedSerializer`. `kestrel check` no longer warns about these three plugins.
- **Compatibility.** `scripts/go_check_compat.sh` on the six public projects: detekt, moshi,
  ktor-openapi-tools, Exposed (kotlinx.serialization), komga (all-open) and
  spring-petclinic-kotlin (all-open, no-arg) are now all byte-identical to the Rust kestrel, text
  and JSON (the Rust kestrel matches kotlinc 2.4.21 on them: STATUS.md, public corpus).
  `TestAllOpen`, `TestPluginOptionsAndPresets` and `TestSerialization` check each plugin with
  and without it.
- **Cold speed.** Single-threaded, the detekt pilot takes Go 2.9 s against Rust 1.46 s; parallel
  speedups are alike (4.1x and 4.7x on 12 cores), so the gap is the work of one thread. A
  `KESTREL_MEMPROFILE` (new, with `KESTREL_CPUPROFILE`/`KESTREL_MUTEXPROFILE`) heap profile showed 3.07 GB
  allocated per run, and a third of the CPU in `madvise` of fresh spans and zeroing (macOS
  `sysUsedOS` per span of a growing heap). The tower resolver rebuilt its step stacks for every
  call; they are now pooled (`calls/tower.go`: `stepStacks`, the scratch of
  `implicitReceiverBlockSteps`): 3.07 GB to 2.15 GB allocated (-30%), cold CPU -7%. The
  library-loading contention of part 1 is waiting, not the critical path (sharding the `firjava`
  side tables changed nothing). The next allocation sites are structural: the persistent copies
  of the tower data context (`towerdata.appended`, 0.14 GB), a 432-byte constraint `Storage` per
  candidate (0.15 GB), the CFG node slices (0.19 GB) and candidates (0.14 GB). `GOGC` moves the
  cold time by ~10% at the price of RSS (200: 0.64 s / 1.4 GB; 50: 0.79 s / 0.85 GB); kept at 100.

  | detekt pilot, `--types-only` | Rust wall / CPU / RSS | Go before | Go now |
  |---|---|---|---|
  | cold (3) | 0.31 s / 3.05-3.07 s / 641-647 MB | 0.73-0.88 s / 6.68-7.14 s / 1,039-1,143 MB | 0.68-0.84 s / 6.28-6.55 s / 1,075-1,100 MB |
  | unchanged (3) | 0.00 s / 0.02 s / 22 MB | 0.00 s / 0.01 s / 33-34 MB | 0.00 s / 0.01-0.02 s / 34-35 MB |
  | body edit (4) | 0.05 s / 0.13-0.14 s / 176-186 MB | 0.06 s / 0.16-0.17 s / 118-128 MB | 0.06 s / 0.17 s / 122-123 MB |
  | signature edit (4) | 0.28-0.30 s / 2.82-2.86 s / 601-633 MB | 0.71-0.72 s / 6.59-6.76 s | 0.66-0.67 s / 6.11-6.22 s / 1,007-1,111 MB |

- **Left (Phase 9).** The cold gap (2.2x): allocation volume of body resolution (the persistent
  tower data context, constraint systems per candidate, CFG nodes) and the macOS cost of heap
  growth; the finer ABI cache.

## Phase 9 review fixes

- **Cache.** A session's key includes the configuration (compilation, settings, plugins,
  dependencies, classpath metadata) of every session it depends on, not only their
  declaration-level texts (`TestCacheKeyCoversDependencySettings`); a damaged entry (`"report":
  null`) is a miss (`TestDamagedCacheIsAMiss`); cache files are written to an `os.CreateTemp` file
  and renamed, never through a symbolic link (`TestCacheWritesDoNotFollowSymlinks`); directory
  stat keys stop at symbolic link loops (by device and inode).
- **Output.** A report that cannot be written (stdout closed, a full disk) exits 2.
- **Plugins.** no-arg's `FirNoArgDeclarationChecker` (NO_NOARG_CONSTRUCTOR_IN_SUPERCLASS,
  NOARG_ON_INNER_CLASS_ERROR; factories and messages added to the generated tables by
  `resolver/plugin_factories.go`; the no-arg plugin sources are not vendored, so they follow the
  2.4.21 sources without test data to compare with); jars on the compiler plugin classpath that
  are neither known plugins nor the Kotlin Gradle plugin's infrastructure (stdlib, scripting,
  kapt, KSP) are warned about as plugins checked as if absent (e.g. `poko-compiler-plugin`).

## Phase 10, part 1 result: `kestrel lint` infrastructure, empty-blocks, CFG node recycling

- **Lint infrastructure** (`internal/lint`, port of `kestrel_lint`'s `config.rs`, `default_config.rs`,
  `engine.rs`, `rule.rs`, `suppress.rs`, `glob.rs`, `line_index.rs`, `report.rs` and the part of
  `psi.rs` the ported rules use). A YAML reader of the subset detekt configs use, with yaml-rust2's
  core-schema resolution (null/boolean spellings, `0x`/`0o`/`+` integers, reals kept as text,
  quoted scalars as strings, duplicate keys rejected); anchors, aliases and tags are rejected with
  an error instead of being read differently. Layered configs (`subConfig`, `CompositeConfig`),
  the embedded detekt 2.0.0-alpha.6 and ktlint wrapper defaults (copies checked against the
  crate's), buildUponDefaultConfig and the non-buildUpon `active: false` layer, rule set and rule
  activation, severities, aliases, `includes`/`excludes` as Java NIO globs (translated to RE2: a
  class never matches `/`), `@Suppress`/`@SuppressWarnings` with detekt's id forms, UTF-16
  columns, text and checkstyle reports, autocorrect edits, the exit code. `rules.tsv` is the Rust
  rule catalog (327 rules with their metadata), generated and kept current by the kestrel_lint test
  `go_rule_catalog_is_current`; rules without a Go implementation are listed, not dropped.
- **Rules.** The 15 rules of detekt's empty-blocks set (`rules_empty_blocks.go`).
- **`kestrel lint`** (`internal/cli/lint.go`): the flags of the Rust CLI; the file walk of the
  `ignore` crate (hidden entries, `build`, `.gitignore` inside a repository with its parents',
  `.git/info/exclude`, `.ignore`, `$XDG_CONFIG_HOME/git/ignore`; `core.excludesFile` is not
  read), parallel. C5: the active rules and settings that are not ported yet (with detekt's
  default config, 146 rules; `ignoreAnnotated`/`ignoreFunction` of ported rules) are linted
  without, then listed with exit 2; `--detekt-version 1.x` and custom rules (`--rules`,
  `kestrel-rules.yml`) exit 2 before linting. Rule settings that are regexes are compiled by RE2;
  Java-only syntax (lookaround, backreferences, possessive quantifiers) falls back to the
  backtracking engine regexp2, and a pattern neither compiles skips the rule with a warning.
- **Oracle.** `TestLintMatchesRust`: `kestrel lint` of both CLIs over the corpus (third_party/kotlin
  and the everyday corpus) with the unported rule sets off: stdout and exit code identical for the
  default settings (18,001 text lines), with rule settings, severities, aliases and path filters,
  in checkstyle, and without buildUponDefaultConfig. Unit tests port detekt's EmptyCodeSpec and
  check suppression forms, the YAML subset, the globs and the walker.
- **CFG node recycling** (`dfa/cfg.go`). Every transformer (a file, an on-demand declaration, a
  contract) built its CFG node array and each node's edge lists from nothing; finished graphs
  now return them to a pool (`ControlFlowGraphBuilder.Release`; the pointer fields are cleared,
  the pointer-free edge lists keep their capacity). Allocation of a cold detekt check: 3.01 GB to
  2.53 GB (-16%). The persistent tower data context was tried with in-place appends for the
  context that owns the tail of its array: siblings branch from the same parent, so it saved
  little (-0.6%) and was not kept. Constraint `Storage` per candidate (0.17 GB) is next.
- **Benchmarks** (detekt pilot, 12 cores; Rust with `--types-only`, as the Go `kestrel check` has no
  lint yet). Interleaved runs (`scripts/perf/bench.sh`):

  | detekt pilot | Rust wall / CPU / RSS | Go Phase 9 | Go now |
  |---|---|---|---|
  | cold (5) | 0.31-0.33 s / 3.02-3.06 s / 635-669 MB | 0.69-0.72 s / 6.39-6.55 s / 1,027-1,110 MB | 0.67-0.69 s / 6.20-6.32 s / 1,015-1,077 MB |
  | unchanged (4) | 0.00 s / 0.02 s / 22 MB | 0.00-0.01 s / 0.01 s / 35 MB | 0.00-0.01 s / 0.01 s / 34-35 MB |
  | body edit (8) | 0.05 s / 0.13-0.14 s / 175-191 MB | 0.06 s / 0.16-0.17 s / 122-124 MB | 0.06 s / 0.17 s / 121-124 MB |
  | `kestrel lint`, empty-blocks only (5) | 0.02 s / 0.19-0.20 s / 61-66 MB; lint 5.1-6.0 ms | | 0.03 s / 0.26-0.27 s / 79-93 MB; lint 8.7-9.4 ms |

  The lint row lints the 1,168 files of the pilot with the 15 ported rules (the default config
  activates rules Go has not ported, so a full-config comparison waits for Part 2).
- **Left (Phase 10 part 2).** The other ~310 rules (detekt's comments, complexity, coroutines,
  exceptions, naming, performance, potential-bugs and style sets, the 100 ktlint rules, typed
  rules with the semantic model), the rest of `psi.rs`, `ignoreAnnotated`/`ignoreFunction`,
  baselines and signatures, detekt 1.x, custom rules (`kestrel-rules.yml`, scripts), and the lint
  stage of `kestrel check` (detekt tasks of the model, groups, type resolution, the lint cache,
  `--fix`, checkstyle/JSON): until then `kestrel check` without `--types-only` exits 2.

## Phase 10, part 2a result: every detekt rule without type resolution

- **Rules.** The detekt rule sets comments, complexity, coroutines (`GlobalCoroutineUsage`),
  exceptions, naming, performance, potential-bugs and style: the 119 rules of the catalog that
  need no type resolution (`rules_*.go`; with empty-blocks all 134 untyped detekt rules; plain
  `kestrel lint` runs these and the 100 ktlint rules). `TestUntypedRulesArePorted`
  keeps the set complete. Supporting ports: the rest of `psi.rs` (`psi.go`, with `none` = 0 as
  "absent": the root is never a helper's answer; the parent of a top-level node is the root, so
  code asking for the file parent uses `ParentOK`), the KDoc lexer and parser (`kdoc.go`, from
  Kotlin's KDoc.flex / KDocParser), detekt-metrics' cyclomatic and cognitive complexity and lines
  of code, `KtPsiUtil.areParenthesesNecessary`, and the style helpers (`style_util.go`).
- **Oracle.** `TestLintMatchesRust` now lints the corpus with every ported rule (its configs
  only switch off the unported ktlint rules; one config switches on every ported rule, inactive
  by default ones included: 188,753 report lines), and `TestLintSnippetsMatchRust` lints the
  6,818 Kotlin snippets of the Rust rule tests (detekt's and ktlint's own spec cases, extracted
  from the raw string literals of `crates/kestrel_lint/src/rules`) with every ported rule active:
  identical text and checkstyle reports and exit codes. The Go CLI parses with the Rust kestrel's
  parser deviations (error recovery, R1-R3) only when the test-only
  `KESTREL_PARSER_RUST_ORACLE_COMPAT=1` is set; otherwise it follows kotlinc.
- **Deviations of the Rust port fixed (L1).** `MethodOverloading` reports the overloaded names
  of one class in detekt's order (Kotlin's `mutableMapOf` is insertion-ordered); the Rust kestrel
  iterates a hash map, so the order of those findings (same position, same rule) varies from run
  to run. The oracle compares runs of findings that differ only in their message as sets.
- **Regexes without a backtracking engine.** detekt's patterns that need lookaround or
  backreferences are emulated exactly where they are fixed: `fullyQualifiedNameGlobToRegex`
  (`.*(?=\.)` before `\.` is `.*`, elsewhere it never matches), the camel case split of
  `DoubleNegativeLambda`, and `MaxLineLength`'s markdown URL pattern (decided from the final
  `)`: the url is the leading non-space run, the quoted or parenthesized title runs to the end).
  User-configured patterns compile with RE2 when they can, else with regexp2 (lookaround,
  backreferences, possessive quantifiers, atomic groups); a pattern neither compiles skips its
  rule with a warning (2026-12-05).
- **Speed** (detekt pilot, 1,168 files, the 76 detekt rules of the default config, ktlint off).
  Per-worker reuse of the tree, the kind index, the line index and the KDoc tokens (allocation
  136 MB to 15 MB per run), a glob matcher without the regexp engine for the usual excludes, and
  lines of code from one prefix sum per file instead of a scan per function:

  | | Rust | Go before | Go now |
  |---|---|---|---|
  | `kestrel lint`, 12 threads (wall / lint phase) | 0.02-0.03 s / 8.6-9.1 ms | 0.04 s / 15.3-15.7 ms | 0.03 s / 11.4-12.5 ms |
  | one thread, whole lint | 57 ms | 72 ms | 64 ms |
  | one thread, parse only | 26.5 ms | 34 ms | 34 ms |

  Without the parser the rules take ~30 ms on one thread in both; the remaining gap is the Go
  parser (1.29x Rust here), a Phase 2 item.
- **Left.** Part 2b: the 100 ktlint rules. Part 2c: the 73 typed detekt rules with the semantic
  model, `ignoreAnnotated`/`ignoreFunction`, baselines and signatures, detekt 1.x, custom rules
  (`kestrel-rules.yml`), and the lint stage of `kestrel check`.

## Phase 10, part 2b result: the 100 ktlint rules

- **Rules.** All 100 rules of the ktlint wrapper (`ktlint_*.go`, ported from
  `crates/kestrel_lint/src/rules/ktlint`): spacing, wrapping, blank lines, comments, naming
  (`ClassName`, `FunctionName`, `PropertyName`, `BackingPropertyNaming`, `PackageName`,
  `Filename`), imports (`ImportOrdering` with its layout parser, `NoUnusedImports` with the
  KDoc link lexer, `NoWildcardImports`), the signature rules (`ClassSignature`,
  `FunctionSignature` with their dry runs), `Wrapping`, `ChainMethodContinuation`,
  `StringTemplateIndent` and `Indentation` (ktlint's indent contexts on a stack, their indents
  in one byte arena). Shared helpers (`ktlint_common.go`): ktlint's `IndentConfig`, code styles
  with the Android variants, `max_line_length`, and the AST edits of autocorrection as text
  edits (`upsertWhitespaceBefore/After`, ...). `TestUntypedRulesArePorted` now requires every
  untyped rule of the catalog, ktlint included; plain `kestrel lint` runs 161 rules with the default
  config.
- **Oracle.** `TestLintMatchesRust` lints the corpus with the default config (ktlint on) and with
  every rule switched on, `TestLintSnippetsMatchRust` the 6,818 snippets (ktlint's own spec cases
  among them), and the new `TestLintAutoCorrectMatchesRust` runs `--auto-correct` on copies of
  the snippets: identical reports, exit codes and corrected files. Beyond the tests, `kestrel lint`
  is identical to the Rust kestrel on 6/6 public projects (detekt pilot, moshi, Exposed, komga,
  spring-petclinic-kotlin, ktor-openapi-tools: 95,283 findings), and `--auto-correct` writes the
  same 1,230 files on moshi, komga and the pilot.
- **Upstream.** The Kdoc rule prints the element type as ktlint does (`'fun'`, from the PSI
  debug name `FUN`); the Rust kestrel prints `'function'` (its node name, R1), which the oracle maps.
  The Rust port's documented choices are kept: a rule that ktlint limits to its official code
  style runs whenever detekt activates it (`NoConsecutiveComments`), and settings ktlint rejects
  (a negative or non-numeric `forceMultilineWhen...`) count as unset instead of failing. Open, as
  in Rust: ktlint reports the first content line of a misindented raw string after `return`
  twice in `StringTemplateIndent` (the Rust test is ignored); the port reports it once.
- **Speed** (detekt pilot, 1,168 files, default config: 76 detekt and 85 ktlint rules active).
  The ktlint rules first allocated 28 MB per run: `strings.Split` per whitespace and per file,
  a slice per `leavesOnLine`, the full reference set of `NoUnusedImports`, a fresh indent stack
  per file. Now: a reusable leaf buffer on the file context (`lineLeaves`), the longest line
  computed once per file, `NoUnusedImports` recording only references an import can match, a
  pooled `Indentation` state with its own traversal, import paths as source substrings, and
  file sorting without splitting paths. 55 MB to 25.7 MB and 758 k to 287 k allocations per run.

  | | Rust | Go |
  |---|---|---|
  | `kestrel lint`, 12 threads (process wall / CPU / RSS) | 0.03-0.04 s / 0.35-0.36 s / 72-75 MB | 0.04 s / 0.42 s / 79-86 MB |
  | lint phase, 12 threads | 19.4-20.7 ms | 22.4-22.9 ms |
  | one thread, whole lint | 137.1-137.4 ms | 142.0-143.0 ms (161 ms before the allocation work) |
  | one thread, parse only | 26.5 ms | 34 ms |

  Without the parser the rules take about 108 ms in Go and 111 ms in Rust on one thread; the
  remaining gap is the Go parser (a Phase 2 item) and, on 12 threads, GC (`GOGC=400` gives
  20.5-22.0 ms but is not adopted: the garbage is the parser's per-worker buffers, which grow
  from empty on every run).
- **Left.** Part 2c: the 73 typed detekt rules with the semantic model,
  `ignoreAnnotated`/`ignoreFunction`, baselines and signatures, detekt 1.x (the ktlint 0.50
  variants of `SpacingAroundColon` and `SpacingAroundParens` are ported and switch on with the
  1.x config marker), custom rules (`kestrel-rules.yml`), and the lint stage of `kestrel check`.

## Phase 10, part 2c result: typed rules, detekt 1.x, baselines, custom rules, the lint of `kestrel check`

- **Semantic model.** `internal/semantic` is `kestrel_semantic` (handles, symbol/type/call
  information, the `Backend` interface and the rule-facing helpers); `internal/resolve/semantic`
  is the resolver's `FileSemantic` (node maps of expressions, callees, declarations and type
  references, calls with their argument mapping, smart casts, compiler diagnostics of the file).
  `TestSemanticCorpusMatchRust` dumps every query on the corpus against `kestrel-oracle semantic`:
  1,484/1,484 sampled files identical (the R24 file pinned).
- **Typed rules.** All 93 typed detekt rules (`lint/typed*.go`), `ignoreAnnotated` and
  `ignoreFunction` (detekt's annotation and function suppressors). Oracle
  (`kestrel-oracle typed-lint`): the 4,522 snippets of the Rust typed rule tests, 4,522/4,522
  identical (39,925 report lines), and the corpus resolved file by file, 1,484/1,484 identical
  (48,294 lines; this covers rules without Rust tests).
- **detekt 1.x** (`lint/detekt1.go`, the 1.23.8 and detekt-formatting default configs embedded):
  renamed and split rules under their 1.x ids, threshold translation, the 1.x rule classes'
  default aliases, `maxIssues`/weights/`excludeCorrectable`, the unported 1.x rules listed;
  `kestrel lint --detekt-version 1.x`. `TestLintMatchesRust` adds four 1.x cases on the corpus
  (defaults, every rule on, thresholds/formatting/maxIssues, without buildUpon): identical,
  376,727 lines for the all-rules case, exit codes included.
- **Baselines.** detekt's entity signatures (`lint/signature.go`, computed only when a group has
  a baseline: `Engine.Signatures`) and `baseline.xml` reading (`check/baseline.go`).
- **Custom rules.** Tier 1 (`kestrel-rules.yml`: patterns with metavariables, combinators, call and
  type predicates) and Tier 2 (JavaScript/TypeScript scripts) with the same prelude as Rust. The
  Rust kestrel embeds QuickJS; Go embeds goja (pure Go, no cgo; owner's decision). goja has no ES
  modules, so a rule module is rewritten to a script (`moduleToScript`: `export default` becomes
  an assignment, `import` is rejected) after the TypeScript stripping of the Rust port. No
  JavaScript runtime exists unless scripts are configured; engines are pooled per script set
  (a goja runtime is single-threaded). Oracle: `TestTypedCustomRulesMatchRust` (pattern rules
  over every matcher, a script reading the whole semantic API, a TypeScript rule reading the
  syntax API and the compiler diagnostics) 799/799 files identical; `kestrel lint --rules` on the
  corpus identical (231,695 lines). A difference found on the way: rquickjs turns a Rust `None`
  into `undefined`, not `null` (`node.name`, `semantic.call`).
- **`kestrel check` lint stage** (`check/lint.go`, `typed.go`, `plugins.go`): detekt tasks grouped
  by settings, `kestrel.yml` (overrides and `excludes`), detekt 1.x per task, baselines, plugin jars
  (rules of detekt plugins that kestrel does not run are warned about), type resolution from the
  type check's resolution (or its own when the type check failed), `--fix`, text/JSON/checkstyle
  output, the lint cache (`go-cache/lint.json`, keys over settings, contents and the sessions'
  fingerprints). The uncached files of all groups are linted in one pool (except with `--fix`,
  where a group reads what the groups before it wrote, as in Rust). `TestCheckLintMatchesRust`
  runs a synthetic project with every feature against the Rust binary: text, JSON, checkstyle,
  cached re-run and `--fix` identical.
- **End to end, 6 public projects** (detekt pilot, moshi, Exposed, komga,
  spring-petclinic-kotlin, ktor-openapi-tools; detekt 1.23.8 on Exposed, petclinic and
  ktor-openapi-tools): full `kestrel check` (type check and lint) identical to the Rust kestrel on 6/6
  in text, and on the pilot, Exposed and ktor-openapi-tools also in JSON, checkstyle, cached
  re-runs and `--fix`; `kestrel lint` with each project's config identical on 6/6 (74,847 findings).
  Stderr differs only in Go's warning about the unknown `poko` compiler plugin (Phase 9 review).
- **Speed** (interleaved `scripts/perf/bench.sh`, 3 rounds, full check without `--types-only`,
  Apple M6, 12 cores; wall / CPU / max RSS, medians):

  | `kestrel check` | Rust | Go |
  |---|---|---|
  | pilot cold | 0.35 s / 3.37 s / 671 MB | 0.78 s / 7.31 s / 1,214 MB |
  | pilot unchanged | 0.01 s / 0.02 s / 28 MB | 0.01 s / 0.01 s / 41 MB |
  | pilot body edit | 0.06 s / 0.15 s / 187 MB | 0.07 s / 0.18 s / 137 MB |
  | pilot signature edit | 0.32 s / 3.09 s / 636 MB | 0.73 s / 6.86 s / 1,156 MB |
  | Exposed cold | 0.49 s / 4.99 s / 890 MB | 1.04 s / 10.96 s / 1,924 MB |
  | komga cold | 0.42 s / 3.73 s / 701 MB | 0.88 s / 8.16 s / 1,174 MB |
  | moshi cold | 0.12 s / 0.65 s / 345 MB | 0.18 s / 1.23 s / 439 MB |
  | ktor-openapi-tools cold | 0.07 s / 0.40 s / 248 MB | 0.12 s / 0.69 s / 272 MB |
  | spring-petclinic-kotlin cold | 0.06 s / 0.33 s / 197 MB | 0.09 s / 0.40 s / 178 MB |
  | unchanged (the five others) | 0.00-0.01 s | 0.00-0.01 s (RSS 30-47 MB vs 12-38 MB) |

  | `kestrel lint` (5 rounds, lint phase / process wall / RSS) | Rust | Go |
  |---|---|---|
  | detekt pilot (1,168 files) | 19.5 ms / 0.04 s / 71 MB | 23.5 ms / 0.04 s / 85 MB |
  | moshi | 7.6 ms / 0.01 s / 61 MB | 11.6 ms / 0.02 s / 81 MB |
  | Exposed (1.x) | 26.9 ms / 0.05 s / 103 MB | 30.9 ms / 0.06 s / 110 MB |
  | komga | 28.3 ms / 0.04 s / 153 MB | 36.9 ms / 0.05 s / 154 MB |
  | spring-petclinic-kotlin (1.x) | 1.5 ms / 0.00 s | 1.5 ms / 0.00 s |
  | ktor-openapi-tools (1.x) | 4.4 ms / 0.01 s | 5.5 ms / 0.01 s |

  The cold gap of `kestrel check` is the type check's (Phase 9: body resolution and checker
  allocation). The typed lint phase itself is 0.28 s CPU on Exposed; its wall time (139 ms vs
  Rust 53 ms) is the per-file compiler diagnostics that rules read (the checkers run again per
  file, ~3x Rust's per-file cost, up to 44 ms on `ColumnType.kt`). Unchanged and body-edit runs
  are at Rust's speed.
- **Left.** The cold speed of the type check (shared with Phase 9); reusing the type check's
  checker output in the semantic model where the settings agree (`WithCheckerDiagnostics`,
  unused: Rust runs the checkers with default settings there); the `headers` command.

## Phase 10 review fixes

- **Script rules.** Every module evaluation and dispatch runs under a timeout (`vm.Interrupt`,
  30 s, `KESTREL_SCRIPT_TIMEOUT`): an endless script fails the run instead of hanging it. A script
  error, a timeout or a forged handle (`__k.name(1e9)`; Go panics of the natives become
  JavaScript exceptions) fails the file's lint with an error (exit 2), not a process panic. Each
  file gets a fresh engine (compiled programs, evaluated per file): module state no longer
  depends on which files a pooled engine saw, so results are deterministic
  (`TestScriptFailuresAreErrors`, `TestScriptStateIsPerFile`).
- **Writing corrections** (`--fix`, `--auto-correct`, `lint.WriteCorrected`): a symbolic link is
  resolved and its target rewritten (the link stays), only regular files, through a temporary
  file in the target's directory renamed over it, with the file's mode.
- **`--fix` over several task groups.** A group lints the text the groups before it wrote; a
  rewritten file is linted without its resolved tree (which is of the old text), so earlier
  corrections are kept (`TestFixOfTwoGroupsKeepsBothCorrections`, fails without the fix).
- **Baselines.** Read with an XML parser: IDs in comments or outside the two lists do not count,
  malformed XML is an error. A file in several tasks of a group drops an issue only if every
  one of them has a baseline listing it (detekt runs each task), independent of task order.
- **YAML.** Nesting is bounded (256 levels, an error beyond); multi-line flow collections are
  scanned incrementally (they were joined and rescanned per line).
- **Auto-corrected counts (R27).** A finding whose correction is discarded because it overlaps
  an earlier one is not reported as auto-corrected (it fails the build like any finding). On the
  6,818 snippets with `--auto-correct`: 20,740 findings auto-corrected (Rust 23,529), corrected
  files still identical.
- **Typed lint indexes.** The models of other files reached through declarations are built once
  per file and shared (they were rebuilt per reference); unknown paths are looked up in a set.
  Exposed, typed lint phase, 8 runs each: median 151 ms (before 157 ms; range 119-160 vs
  117-164 ms, within noise: neither path is hot there).
- **Compatibility after the fixes.** Full `kestrel check` and `kestrel lint` still identical to the
  Rust kestrel on 6/6 public projects.

## Phase 11, part 1 result: conformance against kotlinc 2.4.21 in Go

The Go port now runs kotlinc 2.4.21's diagnostics test data itself (`go/internal/conformance`,
a port of the Rust `kestrel_conformance` runner and `conformance_checkers.rs`): the same scored
factories (read from the Rust suite), markup, skips and verdicts. Each test is analyzed in
process (header phases, bodies, checkers) with the classpath of its directives; the whole suite
takes about 4.5 s. `KESTREL_CONFORMANCE=1 go test ./internal/conformance -run TestCheckersConformance`
ratchets against `testdata/checkers.txt` (`KESTREL_CONFORMANCE_BLESS=1` rewrites it,
`KESTREL_CONFORMANCE_FILTER` keeps a subset, `KESTREL_CONFORMANCE_DUMP=1` prints actual and expected
diagnostics). Harness choices:

- `testsWithJava17`/`FULL_JDK_17` run on a real JDK 17 and `testsWithJava21`/`FULL_JDK_21` on JDK
  21 (`KESTREL_JDK17_HOME`, `KESTREL_JDK21_HOME`, else Homebrew's). Plain `FULL_JDK` uses `JAVA_HOME`
  (21); upstream means JDK 8 there, which is not installed: `securityProvider.kt` keeps an FP.
- Tests with Java modules (10) are skipped; `lambdaInCallInAnnotation.kt` is skipped as a kotlinc
  internal error. The language features without a model are the Rust set plus seven 2.5 features.

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Before (a0e55ef5) | 28 | 201 | 4 |
| After | 7 | 170 | 4 |

Fixed clusters (deviations from the Rust port, R28-R36): the JDK's HIDDEN_FAKE `getFirst`/
`getLast` (6 FP, 2 FN), hidden companions and typealiases to hidden objects (5 FP), flexible
Unit lambda coercion (4 FP, 2 FN), Kotlin/Java supertype cycles (3 FP), Java constants through
Kotlin file facades (1 FP), static callable references in inline functions (1 FP, 1 FN), local
class annotations (1 FP, 2 FN), `@all:` and val-parameter repeated annotations (10 FN),
underscore type arguments (14 FN). `TestFixedConformanceLines` reruns the 21 tests behind the 50
removed baseline lines (`testdata/fixed.txt`) and fails if one comes back; `TestConformanceFixCases`
holds small cases of the same fixes. Both skip without the test environment unless
`KESTREL_REQUIRE_ORACLE=1`.

Remaining FP (7 lines): `securityProvider.kt` (DEPRECATION; needs JDK 8, environmental),
`withInvisibleSynthesized.kt` x3 (needs FirDynamicScope; `dynamic` is not on the JVM),
`invalidCode.kt` SYNTAX x2 (an EOF error after a trailing comment is placed before the comment),
`whenAndLambdaWithExpectedType.kt` (INITIALIZER_TYPE_MISMATCH where kotlinc reports
ARGUMENT_TYPE_MISMATCH on the lambda of a `when` branch).

Remaining FN (170) by factory: RETURN_TYPE_MISMATCH 17, SYNTAX 8, UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL
7, OPT_IN_USAGE_ERROR 7, NULL_FOR_NONNULL_TYPE 7, INVISIBLE_REFERENCE 7, FUNCTION_CALL_EXPECTED 6,
CONFLICTING_OVERLOADS 5, then a tail of 1-4 per factory. Leads for part 2, highest leverage first:

1. An anonymous function returned from a lambda whose expected return type is fixed to a
   non-function type (`runLike { fun(): String {...} }`, `Supplier { fun() ... }`): kotlinc
   reports RETURN_TYPE_MISMATCH twice on it (ArgumentTypeMismatch with
   `anonymousFunctionIfReturnExpression`); Go reports nothing. 8 lines in
   `returnTypeMismatchOnComplexAnonymousFunctionInReturnOfLambda.kt` and the two
   `samConversionToGenericWrongNullabilityForbidden*.kt`.
2. `kt66534.kt` (5): the rest of the flexible-Unit lambda returns.
3. Context parameters (13 in `tests/contextParameters`): UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL
   with the feature disabled, contextual function types in signatures.
4. `exponentialErrorsInCSInitial.kt` (4, PCLA), `classLiteral/typealiases.kt` (4),
   `explicitFieldWithFunctionTypeWithReceiver.kt` (3), `sealedJavaClassEnabled.kt` (3),
   `protectedVisibility/withSmartcast.kt` (3), `anonymousFunctionWithModifiers*` (6).

Speed: `kestrel check` cold, 5 interleaved runs, before vs after: pilot 0.83 / 0.77 s (CPU 7.30 /
7.25 s), Exposed 1.06 / 1.06 s (CPU 11.04 / 10.94 s): no change beyond noise. Full `kestrel check`
still identical to the Rust kestrel on 6/6 public projects (none of them hits a fixed cluster).

## Phase 11, part 2 result: the kotlinc backlog, FN 170 -> 126

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 1 (Phase 11 part 1 commit) | 7 | 170 | 4 |
| After | 7 | 126 | 4 |

Eight kotlinc-following fixes (R37-R44), by FN removed: anonymous functions returned from lambdas
(14: the return-argument constraint errors, reported twice like kotlinc), flexible Unit lambdas
(5), anonymous functions with modifiers (6), context function types in called signatures (7),
nested intersections (3), invisible setters through unsafe calls (3), backing field type
equality (3), non-abstract sealed Java classes (3). `testdata/fixed.txt` now lists the 88 lines
removed in Phase 11 (`TestFixedConformanceLines`); `TestConformanceFixCases` has a case per fix.
Disabling R37 or R42 brings their lines back (checked).

Remaining FP (7), out of scope or deferred:
- `securityProvider.kt`: upstream `FULL_JDK` means JDK 8, which is not installed (environmental).
- `withInvisibleSynthesized.kt` x3: needs FirDynamicScope (`dynamic` is JS-only).
- `invalidCode.kt` SYNTAX x2: an EOF error after a trailing comment is placed before the comment
  (`syntax/builder.go` binding of empty error nodes; broken code only).
- `whenAndLambdaWithExpectedType.kt`: `when { true -> { s1, s2 -> true } else -> null!! }` with
  expected `(String) -> Boolean`: kotlinc reports ARGUMENT_TYPE_MISMATCH on the lambda and no
  INITIALIZER_TYPE_MISMATCH. Go resolves the lambda as a top-level lambda (synthetic outer
  call), keeps its actual type `(String, ???) -> Boolean`, then the WHEN call's equality
  constraint with the expected type is incompatible and not added, so the `when` gets the lambda
  type. Upstream's code reads the same; the difference was not found (traced
  `addConstraintFromExpectedType`, `resolveAnonymousFunctionExpressionWithSyntheticOuterCall`,
  `adaptForTypeMismatch`).

Remaining FN (126) by factory: SYNTAX 8, OPT_IN_USAGE_ERROR 7, INVISIBLE_REFERENCE 7,
FUNCTION_CALL_EXPECTED 6, CONFLICTING_OVERLOADS 5, UNINITIALIZED_ENUM_COMPANION 4, INFERENCE_ERROR
4, DEPRECATION 4, CANNOT_INFER_RECEIVER_PARAMETER_TYPE 4, then 1-3 per factory. Leads:
1. `accessToCompanionInBaseEnumInitSection_*` (4): a delegated member property of an enum class
   with an implicit type (`val d by foo()`) is resolved in IMPLICIT_TYPES and stays an opaque node
   in the class graph (`cfaOpaqueDelegate`); initializers are replayed (`cfaReplay`), delegates
   are not. Replaying the delegate (with its accessors) would give the enum-companion check its
   nodes.
2. `exponentialErrorsInCSInitial.kt` (4, PCLA), `PackagePrivateAndPublicNested.kt` (3, Java
   imports), `invalidCode.kt` (3, SYNTAX).
3. `classLiteral/typealiases.kt` (4) has an upstream `.fail` file: its markup is not a kotlinc
   result; consider skipping `.fail` tests like the Rust runner's other skips.
4. Missed-error tests (4) need binary dependencies or per-module JVM targets (unchanged).

Speed: cold `kestrel check`, 5 interleaved runs, part 1 vs part 2: pilot 0.88 / 0.77 s (CPU 7.39 /
7.22 s), Exposed 1.05 / 1.05 s (CPU 10.91 / 10.95 s): no change beyond noise. Full `kestrel check`
still identical to the Rust kestrel on 6/6 public projects.

## Phase 11 review fixes

- **Strict collection.** `Suite.Files` returns an error for an unreadable directory, a failed
  stat or a selection without tests. `TestCheckersConformance` fails when no test ran or when
  run + failed + skipped differs from the collected count; it refuses to bless with failed tests
  and rejects an empty or malformed baseline.
- **Markup configurations.** `{PSI}`-only markers are dropped, `{LT}`-only markers
  (`Diag.LightTreeOnly`) are matched against the light-tree range of a diagnostic, the others
  against its PSI-view range. An unmatched diagnostic counts as an FP when the PSI view shows it
  (the light-tree validity of Go's ranges is not kotlinc's on broken code: scoring every
  light-tree range adds 87 FP on syntax-error tests).
- **Directives.** Every `// DIAGNOSTICS:` line applies (`TestCase.DirectiveValues`, items split on
  spaces and commas); the verdict reads the parsed directives (`verdictOf`), not the file again.
- **Scoring.** Per case, only the scored factories present in the markup or the diagnostics are
  matched (it looped over every scored factory).
- **File facades (R32).** `PackagePartClassNamePrefix` is NameUtils.getPackagePartClassNamePrefix:
  sanitize (every character but a letter or an ASCII digit becomes `_`), then capitalize or
  prefix `_` (`1foo.kt` -> `_1fooKt`). `TestPackagePartClassNamePrefix`, and a `1foo.kt` case in
  `TestConformanceFixCases` that fails without it. The in-memory harness computes facades only
  when a module has Java sources.
- **Numbers after the fixes:** FP 7, FN 126, missed-error tests 4, false errors 0 (unchanged);
  full `kestrel check` identical to the Rust kestrel on 6/6 public projects.

## Phase 11, part 3 result: FN 126 -> 92

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 2 (+ review fixes) | 7 | 126 | 4 |
| After | 7 | 92 | 4 |

Eleven kotlinc-following fixes (R45-R55, all with cases in `TestConformanceFixCases`; the 122
lines removed in Phase 11 are in `testdata/fixed.txt`): `@JvmStatic` on accessors (6),
ERROR_SUPPRESSION on val parameters (2), FUNCTION_CALL_EXPECTED around inapplicable candidates
(5), no constructors for interfaces (3), destructuring when subjects (2), type arguments on
package parts (2), FirUnnamedPropertyChecker (2), property context parameter clashes (2),
user-defined `contract` calls (2 + 2 OPT_IN), overrides of hidden JDK members (5), suspend
mismatches of intersection overrides (3). The crv suites now run with `+UnnamedLocalVariables`
like upstream's BaseDiagnosticConfiguration, and `-Xreturn-value-checker` enables the feature in
`kestrel check` as kotlinc does (without it, the detekt pilot got false errors on `val _ =`).

Remaining FP (7): unchanged (JDK 8, `dynamic` x3 out of scope; SYNTAX x2 in `invalidCode.kt`;
the `when`-lambda case, see part 2). The SYNTAX pair: e.kt ends with an unfinished supertype
list, a blank line and a block comment; kotlinc places the two EOF errors after the comment and
before the final newline, Go after the newline (and b.kt, without a trailing comment, matches).
The difference is in PsiBuilder's trailing-trivia balancing of error elements at EOF.

Remaining FN (92) by factory: SYNTAX 8, OPT_IN_USAGE_ERROR 7, INVISIBLE_REFERENCE 7,
CONFLICTING_OVERLOADS 5, UNINITIALIZED_ENUM_COMPANION 4, INFERENCE_ERROR 4,
CANNOT_INFER_RECEIVER_PARAMETER_TYPE 4, UNSUPPORTED 3, PLATFORM_CLASS_MAPPED_TO_KOTLIN 3,
NULL_FOR_NONNULL_TYPE 3, then 1-2 per factory. Leads: delegate replay for the enum companion
check (4), `PackagePrivateAndPublicNested.kt` Java imports (3), PCLA `exponentialErrorsInCSInitial.kt`
(4), `classLiteral/typealiases.kt` (4, an upstream `.fail` test).

Speed: cold `kestrel check`, 5 interleaved runs, part 2 vs part 3: pilot 0.87 / 0.80 s, Exposed
1.06 / 1.06 s. Full `kestrel check` identical to the Rust kestrel on 6/6 public projects.

## Phase 11, part 4 result: FN 92 -> 67

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 3 | 7 | 92 | 4 |
| After | 7 | 67 | 4 |

Nine kotlinc-following fixes (R56-R64, all with cases in `TestConformanceFixCases` that fail
without them; the 147 lines removed in Phase 11 are in `testdata/fixed.txt`): outer classes in the
visibility check (6), opt-in on `this` receivers (3), substituted signatures (1), error
references (4) and explicit backing fields (1), captured types in the overload conflict check
(3), Java constructors of the module (1), SYNTAX on callee-less calls (4) and on lambdas typed
by broken function types (2). The OPT_IN_USAGE_ERROR, INVISIBLE_REFERENCE and SYNTAX clusters
are gone apart from the pair below. New Rust-oracle differences are pinned under R57, R59, R63
and R64.

Remaining FP (7): JDK 8, `dynamic` x3 (out of scope), the `when`-lambda case, and the SYNTAX pair
of `invalidCode.kt`. That pair is not a parser difference: kotlinc 2.4.21's CLI
(`scripts/kotlinc.sh`) puts both EOF errors after the final newline, as Go does; the test data
shows them before it.

Remaining FN (67) by factory: INFERENCE_ERROR 4, CANNOT_INFER_RECEIVER_PARAMETER_TYPE 4,
UNINITIALIZED_ENUM_COMPANION 4, PLATFORM_CLASS_MAPPED_TO_KOTLIN 3, NULL_FOR_NONNULL_TYPE 3,
UNSUPPORTED 3, then 1-2 per factory (SYNTAX 2: the `invalidCode.kt` pair). Leads: delegate replay for the enum companion check, PCLA
(`exponentialErrorsInCSInitial.kt`, `stubTypeReceiverRestriction.kt`), the implicit-type
interdependency of `contractAndImplicitTypeInterdependency*.kt`, `classLiteral/typealiases.kt`
(an upstream `.fail` test).

Speed: cold `kestrel check` of the pilot, 5 interleaved runs, part 3 vs part 4: 0.78 / 0.79 s.
Full `kestrel check` identical to the Rust kestrel on 6/6 public projects.

## Phase 11, part 5 result: FN 67 -> 46, the last real FP

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 4 | 7 | 67 | 4 |
| After | 6 | 46 | 4 |

Eleven kotlinc-following fixes (R65-R75, all with cases in `TestConformanceFixCases` that fail
without them; 169 lines removed in Phase 11 are in `testdata/fixed.txt`): lambdas of `when`
branches (the last FP on JVM code, `whenAndLambdaWithExpectedType.kt`), unreported `setValue`
errors, delegates in the class graph (9), contract-phase implicit types (4 INFERENCE_ERROR),
call type argument modifiers, VARIABLE_EXPECTED, annotations with type arguments, local cyclic
bounds, local variable type parameters, anonymous function varargs and expression bodies. The
semantic oracle has a pin file now (`pinned_semantic_diffs.txt`).

Remaining FP (6): JDK 8 `securityProvider.kt`, `dynamic` x3 (out of scope), and the
`invalidCode.kt` SYNTAX pair (kotlinc's CLI places the EOF errors as Go does).

Missed-error tests (4), investigated: three need binary module dependencies the runner models as
source modules (`wrongInlineTarget.kt` runs through a CLI multi-module test with a `.out` file
and needs `INLINE_FROM_HIGHER_PLATFORM` from class file versions; `kt79138` needs the Java class
compiled; `missingTypeOfParameterInFakeOverride_2.kt` says it needs deserialized modules). The
fourth, `successfulProvideDelegateLeadsToRedGetValue.kt`, is delegate inference: kotlinc's
getValue is inapplicable where Go infers `Int & CharSequence` with a warning.

Remaining FN (46): CANNOT_INFER_RECEIVER_PARAMETER_TYPE 4 (an explicit type argument with an
unresolved extension receiver: kotlinc creates postponed variables for receiver and `it`; PCLA
x3), UNSUPPORTED 3, PLATFORM_CLASS_MAPPED_TO_KOTLIN 3, NULL_FOR_NONNULL_TYPE 3, then 1-2 per
factory. Known causes outside the checkers: COMMA_IN_WHEN (one diagnostic with a range per comma;
Go keeps one range, as the CLI renders), FINAL_SUPERTYPE in `innerInsideNestedSealed.kt` (a
redeclared nested class: the type keeps only the ClassId, which names the first declaration),
NOT_AN_ANNOTATION_CLASS twice on a val parameter (the parameter and property copies of the
annotation).

Speed: cold `kestrel check` of the pilot, part 4 vs part 5: 0.79 / 0.79 s. Full `kestrel check`
identical to the Rust kestrel on 6/6 public projects.

## Phase 11, parts 3-5 review fixes

- R67: the delegate replay resolves the delegate as the first resolution did (delegate session,
  provideDelegate, getValue/setValue of the accessors), not as a context-independent expression;
  the accessor bodies of a replay are dropped instead of published. A provideDelegate of the
  enum companion is now in the class graph (UNINITIALIZED_ENUM_COMPANION).
- R68: substitution and intersection overrides of an implicitly typed member are not computed in
  a contract either (kotlinc 2.4.21 fails with an internal error there; Go reports
  INFERENCE_ERROR).
- R47: the original diagnostic of an error reference is kept on its cone diagnostic (ids are
  local to an arena), not in a map shared by all bodies.
- R65: cases for blocks and safe calls returned from lambdas analyzed with an expected return
  type (leaf atoms, as FirCallCompleter makes them).

## Phase 11, part 6 result: FN 46 -> 31

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 5 (+ review fixes) | 6 | 46 | 4 |
| After | 6 | 31 | 4 |

Nine kotlinc-following fixes (R76-R84, with cases in `TestConformanceFixCases` that fail without
them, and `TestFailFileSkipsTest`): tests kotlinc fails on (`.fail`), enhanced bounds of Java
method type parameters, the foreign annotations of the upstream test infrastructure,
annotation aliases, local data classes, `iterator()` contradictions, anonymous function return
types, file annotation arguments, protected supertypes. The Java symbol and member scope oracles
have pin files now (R77).

Remaining FN (31): CANNOT_INFER_RECEIVER_PARAMETER_TYPE 4 (an explicit type argument with an
unresolved extension receiver; PCLA x3), PLATFORM_CLASS_MAPPED_TO_KOTLIN 3 (the type ref of a
class delegation field is shared with the supertype upstream and checked again; Go copies it),
then 1-2 per factory. Known causes: Java overrides of implicitly typed Kotlin members are
enhanced without their types (kotlinc defers the return type, `kjkImplicitReturnType.kt`);
invoke-based delegates whose receiver holds delegate inference variables (`withInvokes.kt`);
an anonymous function in an annotation argument (`incorrectDeprecation.kt`); the rendering and
ClassId-identity limits of part 5.

Missed-error tests (4): unchanged (three need binary module dependencies; whether kotlinc's
diagnostic tests compile dependency modules was not settled), and the delegate inference case.

Speed: cold `kestrel check` of the pilot, before / after: 0.80 / 0.79 s. Full `kestrel check`
identical to the Rust kestrel on 6/6 public projects.

## Phase 11, part 7 result: FN 31 -> 16

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 6 | 6 | 31 | 4 |
| After | 6 | 16 | 4 |

Nine kotlinc-following fixes (R85-R93; cases in `TestConformanceFixCases`, body tests for the
factories the conformance suite does not score, and the fixed lines of `TestFixedConformanceLines`,
each failing without its fix): error-typed `this` receivers, lazy candidate systems, type refs
shared with super type refs and created for lambdas, named functions in expression position,
deprecation on error references, `@field:`/`@delegate:` JvmField, wrong numbers of type
arguments in the upper bound check, local type alias annotations, unmapped arguments of error
calls. The `CANNOT_INFER_RECEIVER_PARAMETER_TYPE`, `PLATFORM_CLASS_MAPPED_TO_KOTLIN`,
`NO_SET_METHOD` and `incorrectDeprecation.kt` items of part 6 are gone. The oracle pins name the
fixes where Go now differs from the Rust kestrel. Conformance crash reasons are printed with
`KESTREL_CONFORMANCE_DUMP`, and checker panics keep the goroutine's stack.

Remaining FN (16), each investigated: `dynamic` scope members (`withInvisibleSynthesized.kt`, with
its 3 FP; no FirDynamicScope in the port), the delegate inference cases (`withInvokes.kt`: the
getValue property's invoke under a provideDelegate; KT-61077, below), Java overrides of
implicitly typed Kotlin members (`kjkImplicitReturnType.kt` x2: deferred enhancement), the
ExplicitTypeArgumentIfMadeFlexibleSynthetically type attribute (`wrongNullability.kt`), the
annotation copy of a val/var parameter kept on both parameter and property
(`RecursivelyIncorrectlyAnnotatedParameter.kt`), a positional argument after named ones of a Java
annotation (`valueArrayAndOtherDefault.kt`), a non-local return out of a statement-level
`suspend {}` lambda (`returnLabelForBuiltInSuspendAfter.kt`), the SYNTAX placement at the end of
`invalidCode.kt` (x2, with the 2 FP), the comma-range and ClassId-identity limits of part 5, the
binary-module test below.

Missed-error tests (4). Three need binary module dependencies, and that is settled now: the
runner of the `.kt` files of `diagnostics/tests` is `AbstractPhasedJvmDiagnosticLightTreeTest` /
`...PsiTest` (`TestGeneratorForFirAnalysisTests`), set up by
`setupJvmPipelineStepsWithoutCompilationErrorHandlers`, whose global defaults are
`dependencyKind = DependencyKind.Binary`: every dependency module is compiled through the JVM
backend and read from class files. Only the latest-LV runners use `DependencyKind.Source`
(`baseFirDiagnosticTestConfiguration`), hence the `.latestLV.kt` variants with
`LATEST_LV_DIFFERENCE` (e.g. `missingTypeOfParameterInFakeOverride_2.latestLV.kt` expects no
error). The Go harness gives all modules one classpath and source dependencies; reproducing the
runner needs per-module classpaths and the library modules of the ~250 multi-module tests
compiled by kotlinc 2.4.21 (a test-environment step like R78), so it is left as the next item.
The fourth, `successfulProvideDelegateLeadsToRedGetValue.kt` (KT-61077): kotlinc's `getValue`
candidate fails after a successful provideDelegate for any declared property type (`Int`,
`String`), Go's only without one; not found yet.

Speed: cold `kestrel check` of the pilot 0.79 s (unchanged). Full `kestrel check` identical to the Rust
kestrel on 6/6 public projects.

## Phase 11, part 8 result: FN 16 -> 10

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 7 | 6 | 16 | 4 |
| After | 4 | 10 | 3 |

Six kotlinc-following fixes (R94-R99, each with a case that fails without it): the provideDelegate
result type without semi-fixation (KT-61077, `successfulProvideDelegateLeadsToRedGetValue.kt`
passes), FirDynamicScope (the 3 FP and the FN of `withInvisibleSynthesized.kt`), the completed
`invoke` of delegate operators found as properties, UNSUPPORTED on implicit `dynamic` type
arguments, one range per extra comma, and the implicit return type ref of lambdas.

Remaining, classified:

- Environment or runner limits (kept out of the harness on purpose):
  - binary module dependencies: 3 missed-error tests and the
    ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED FN of `missingTypeOfParameterInFakeOverride_2.kt`. See
    part 7: kotlinc's runner compiles every dependency module to class files.
  - `securityProvider.kt` DEPRECATION FP: FULL_JDK is the JDK 8 that runs the upstream tests; the
    harness maps it to JDK 21, where the member is deprecated.
  - `invalidCode.kt` SYNTAX x2 (FN + FP): the error position after a trailing comment at the end
    of the file is kotlinc's CLI/PSI placement, not a parser gap (part 4).
- Open, each investigated:
  - `withInvokes.kt` NOT_FUNCTION_AS_OPERATOR FP. R96 reports the getValue property on `a`;
    Go also reports the provideDelegate property, which kotlinc never does (also not with a
    real operator getValue). kotlinc selects the provideDelegate candidate (K2_NOT_FUNCTION_AS_OPERATOR
    counts as successful) and keeps the original call node; why its receiver carries no
    ConeNotFunctionAsOperator is not found yet.
  - `kjkImplicitReturnType.kt` x2: needs deferred return types on enhanced Java members (the
    member scope's deferred return type is not reachable from the Java facade).
  - `wrongNullability.kt`: the ExplicitTypeArgumentIfMadeFlexibleSynthetically type attribute.
  - `RecursivelyIncorrectlyAnnotatedParameter.kt`: the annotation copy of a val/var parameter
    kept on both parameter and property needs the call diagnostics of the TYPES phase reported
    twice; Go deduplicates them.
  - `valueArrayAndOtherDefault.kt` POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION (test10): none
    of the derived argument mappings explains kotlinc's report.
  - `returnLabelForBuiltInSuspendAfter.kt`: the CFG of a statement-level `suspend {}` lambda.
  - `innerInsideNestedSealed.kt` FINAL_SUPERTYPE: kotlinc resolves the redeclared `Node` to the
    second declaration; Go types carry only a ClassId.

Speed: cold `kestrel check` of the pilot is unchanged (Part 7 and Part 8 binaries side by side,
1.19-1.23 s each under a machine load of 5-7; 0.79 s on an idle machine in part 7). Full
`kestrel check` identical to the Rust kestrel on 6/6 public projects.

## Phase 11, part 9 result: FN 10 -> 4, FP 4 -> 3

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 8 | 4 | 10 | 3 |
| After | 3 | 4 | 3 |

Six kotlinc-following fixes (R101-R106, each with a case that fails without it):

- R101: the original provideDelegate call of an implicit invoke stays without receivers, so the
  `withInvokes.kt` FP is gone. kotlinc completes a copy of the call (copyAsImplicitInvokeCall).
- R102: a lambda's returns come only from nested lambdas already analyzed
  (`returnLabelForBuiltInSuspendAfter.kt`).
- R103: ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute (`wrongNullability.kt`).
- R104: the position-keyed argument mapping of Java annotation calls
  (`valueArrayAndOtherDefault.kt`).
- R105: the property copy of a val/var parameter annotation is reported again when it is kept
  (`RecursivelyIncorrectlyAnnotatedParameter.kt`).
- R106: deferred return types of enhanced Java overrides of implicitly typed members
  (`kjkImplicitReturnType.kt` x2).

Remaining:

- Environment limits (unchanged): `securityProvider.kt` DEPRECATION FP (JDK 8) and the
  `invalidCode.kt` SYNTAX pair (FN + FP; kotlinc's CLI placement).
- Binary module dependencies: 3 missed-error tests and 1 FN
  (`missingTypeOfParameterInFakeOverride_2.kt`). Next part: kotlinc's runner compiles every
  dependency module through FIR, Fir2Ir and the JVM backend (DependencyKind.Binary). The plan:
  - per-module classpaths in the harness;
  - a cache of library modules compiled by kotlinc 2.4.21 (plus javac for their Java files),
    keyed by module sources and directives, like the test environment of R78;
  - analyze the library modules from sources for their own diagnostics and feed their compiled
    output to the dependent modules.

  This covers the ~300 multi-module tests.
- `innerInsideNestedSealed.kt` FINAL_SUPERTYPE: kotlinc's class symbols each own a lookup tag
  that the type resolver binds to the resolved symbol. A type resolved to the second of two
  redeclared classes therefore keeps that class in scopes, subtyping and checkers, while Go
  types carry only the ClassId (the provider's first class). Next part: a symbol-bound class
  type for redeclared ClassIds.

Found on the way, outside the suite: an explicit type argument violating a Java type
parameter's bound makes kotlinc's candidate inapplicable (INAPPLICABLE_CANDIDATE with
UPPER_BOUND_VIOLATED, e.g. `Collections.max<Any?>(l)`); Go reports only UPPER_BOUND_VIOLATED.

Speed: cold `kestrel check` of the pilot equals Part 8's binary side by side. Full `kestrel check`
is identical to the Rust kestrel on 6/6 public projects.

## Phase 11, part 10 result: FN 4 -> 2, missed-error tests 3 -> 0

| | FP | FN | Missed-error tests |
|---|---|---|---|
| Part 9 | 3 | 4 | 3 |
| After | 3 | 2 | 0 |

Three kotlinc-following fixes (R107-R109, each with cases that fail without them): an explicit type
argument against a declared bound makes a call with arguments inapplicable (the Rust port's
`contradiction_is_already_reported` removed; `Collections.max<Any>(l)`), redeclared nested classes
keep their own symbol (nested classifier scope and lookup tag binding; `innerInsideNestedSealed.kt`),
and binary module dependencies as in kotlinc's runner (R109; the 252 tests with dependency modules
now see them as compiled classes, all of which compile).

What is left is the environment only: `securityProvider.kt` DEPRECATION FP (the JDK 8 of upstream's
FULL_JDK) and the `invalidCode.kt` SYNTAX pair (FN + FP; the CLI placement). Every code-level FP
and FN of the suite is gone.

Speed: cold `kestrel check` of the pilot unchanged. Full `kestrel check` identical to the Rust kestrel on
6/6 public projects.

## Phase 12, part 1 result: performance (typed lint 2.2-3.1x faster, cold check -14-20%)

Allocation and hot-path work with compatibility unchanged (checker suite FP 3 / FN 2 / VERDICT 0
/ CRASH 0; full `kestrel check` and `kestrel lint` identical to the Rust kestrel on 6/6 public projects;
`TestCheckFilesParallelMatchesSequential` with `-race`). Part 2 (owner, 2026-12-01) replaces the
`g`-pointer assembly of `internal/goroutine` with an explicit context and is measured on its own.

- **Lock-free side tables.** The firjava side tables, the enhanced symbol cache and the Java
  session's binary entries read through `sema.DenseTable` (a copy-on-write directory of chunks
  of atomic pointers); the bytes interner looks interned keys up without a lock. These RWMutex
  read locks led the mutex profile.
- **Typed lint reuses the type check's checker output** (port of
  `check_file_settings_independent`): a checker run that took no settings-dependent branch
  (`CompilerBefore` differing from the ported compiler, an accepted `-opt-in` marker) is
  recorded in the body phase, and the lint semantic model, which checks with default settings,
  reuses it instead of running the checkers again per file.
- **Structural allocation cuts.** Persistent tower data lists append in place to their newest
  version (a compare-and-swap claims the slots past it; older versions copy); a tower element
  holds its immutable local scope by pointer (80 bytes, was 152); member collection in
  `processMembers` reuses the context's collector instead of two escaping closures per call;
  the interner no longer allocates per inserted key; CFG node arrays reset only their used
  slots. Pilot cold check: 2.80 -> 2.46 GB allocated, 24.3M -> 21.4M objects.
- **`default.pgo`** is the merged CPU profile of cold checks of detekt-pilot, Exposed and komga
  (it was the parser benchmark's): Exposed 0.94 -> 0.92 s, CPU -2.5%.

Before = 917c3ef1, after = this part; Rust = the release build. Interleaved, 3 rounds (body
edit: 6 measured runs), medians, `JAVA_HOME` = JDK 21, Apple M6, 12 cores. Typed lint = the
"linted with type resolution" phase of `kestrel check`; `kestrel lint` = lint phase / process wall.

| Workload (wall / CPU / max RSS) | Rust | Go before | Go after |
|---|---|---|---|
| pilot cold | 0.35 s / 3.32 s / 675 MB | 0.79 s / 7.48 s / 1,235 MB | **0.63 s / 6.23 s / 1,179 MB** |
| pilot unchanged | 0.01 s / 0.02 s / 28 MB | 0.01 s / 0.01 s / 42 MB | 0.01 s / 0.02 s / 42 MB |
| pilot body edit | 0.06 s / 0.15 s / 188 MB | 0.07 s / 0.18 s / 138 MB | 0.07 s / 0.18 s / 134 MB |
| Exposed cold | 0.48 s / 4.98 s / 889 MB | 1.08 s / 11.23 s / 1,869 MB | **0.93 s / 9.61 s / 1,829 MB** |
| komga cold | 0.43 s / 3.73 s / 694 MB | 0.89 s / 8.29 s / 1,231 MB | **0.72 s / 7.27 s / 1,327 MB** |
| spring-petclinic-kotlin cold | 0.06 s / 0.34 s / 202 MB | 0.09 s / 0.40 s / 174 MB | 0.08 s / 0.41 s / 177 MB |
| typed lint phase, pilot | 27 ms | 91 ms | **29 ms** |
| typed lint phase, Exposed | 52 ms | 165 ms | **76 ms** |
| `kestrel lint`, pilot | 20.4 ms / 0.04 s / 73 MB | 22.9 ms / 0.04 s / 89 MB | 23.5 ms / 0.04 s / 84 MB |
| `kestrel lint`, Exposed | 40.5 ms / 0.06 s / 120 MB | 45.5 ms / 0.07 s / 130 MB | 46.2 ms / 0.07 s / 141 MB |

Where the rest of the cold gap is (pilot, measured with macOS `sample`, which suspends the task
instead of using SIGPROF; Go's CPU profile on darwin over-attributes `madvise` and idle spinning,
and a startup heap prefault that would have removed the `madvise` calls changed nothing):

- One thread: Go 2.95 s vs Rust 1.67 s (body resolution 1.9 s vs 0.92 s); both scale about 6x on
  12 threads, so the gap is per-thread cost, not parallelism.
- GC is a fifth of it: with `GOGC=off` one thread takes 2.36 s and 12 threads 0.58 s (vs 0.63 s).
  The remaining samples are flat: map lookups 4%, interned type lookups 3%, zeroing 3%, the
  tower resolver's step loop 2%, nothing above 4%. Reaching Rust's cold time needs a broad
  per-operation reduction of body resolution, not one hot spot.
- RSS is GC headroom: the live heap at the end of a pilot check is ~580 MB (Rust's whole RSS is
  675 MB); `GOGC=100` lets the heap reach twice the live data. The interned type table alone
  holds ~2.9M types (fresh type variables of every candidate are interned for the process).

Left for later parts: candidate and constraint-storage size (`inference.Storage` 432 bytes and
`calls.Candidate` 536 bytes per candidate are the largest allocation sites), interning of
candidate-local type variable types, and the 64-byte `TypeData`.

## Phase 12, part 2 result: goroutine key kept, cold check -3-5% more

**Goroutine key (owner's decision B).** The `g`-pointer stubs of `internal/goroutine` stay
(amd64/arm64; `-tags purego` keeps the `runtime.Stack` fallback), documented in the package. An
explicit guard context was measured first: with `golang.org/x/tools` SSA call graphs, 777
functions reach a goroutine-keyed guard through direct calls alone and some 5,600 with interface
and closure edges (type algorithms reach `ensureSupertypes` through `typesystem.Env`, member
scopes reach `firjava.EnsureMembers`), from shared cached objects that cannot carry a per-worker
view. The `runtime.Stack` key makes a cold check 5x slower. So the explicit context would mean a
guard parameter on 1,500-2,500 functions for no speed gain. The owner chose to keep the stubs and
put the effort into cold speed.

**Measuring.** Go's CPU profile on darwin is skewed (SIGPROF lands in syscalls: `madvise`, idle
spinning). Instruments' Time Profiler samples in the kernel and unwinds Go's frame pointers:
`scripts/perf/bench.sh` runs each binary under `KESTREL_BENCH_WRAP` (a script around
`xctrace record --launch --`), and the exported samples are aggregated per function, per package
and per source line. Single-threaded, a cold check of the pilot plus Exposed spends: our code
36%, GC 20% (background marking 10%, assists and write barriers), allocation 14%, Go maps 8%,
memmove/compare 3%. The same profile of the Rust binary on Exposed gives a uniform Go/Rust ratio
of 1.7-1.85 for every pipeline stage (call resolution, completion, lambda analysis, checkers,
DFA). So the gap is the cost of allocation, GC and hashing spread over the whole resolver, not
an algorithmic hot spot. Two real outliers were fixed (see below). The body phase is not
limited by scheduling: per-file times sum to 3.39 s over 12 workers in a 296 ms phase (95%
efficient); per-file work is 1.8x slower in parallel than single-threaded, as in Rust.

**Changes** (each measured, compatibility unchanged):

- Inference: one global pool of constraint injectors (most systems live for one candidate, so
  the per-system pool allocated an injector each), and transaction counts on a per-system stack
  instead of a map per transaction.
- Tower resolver: the session base is the candidate's host and PCLA flag, not a closure;
  pooled step stacks return through their own pointer; constructor lookups reuse a classifier
  collector; the levels of an implicit receiver block are made when reached; the arguments
  mapper no longer escapes (its rare overridden-member callbacks captured it).
- Type system: `IsTrivialFlexible` (which interned two types to compare them) is memoized per
  type in a lock-free two-bit table (`sema.TypeBoolMemo`).
- Checkers: the sorted callable names of a member scope are computed once per file run (seven
  class checkers sorted them again).
- JDK: each module's `module-info.class` is parsed once (every JDK class lookup asked whether
  its package is exported: 2% of a single-threaded Exposed check, the library part of the
  profile 4.6x Rust before, 3.2x after).
- Pilot cold check allocations: 2.46 GB -> 2.25 GB, 21.4M -> 18.3M objects.
- `default.pgo` kept: a profile regenerated from this part's workloads was slower than the
  Part 1 one (pilot 0.64 vs 0.61 s, Exposed 0.93 vs 0.91 s).

Part 1 = d687ddb4, Part 2 = this part, Rust = the release build; interleaved, 4 rounds (body
edit: 6 measured runs), medians, `JAVA_HOME` = JDK 21, Apple M6, 12 cores, machine load 4-6:

| Workload (wall / CPU / max RSS) | Rust | Go Part 1 | Go Part 2 |
|---|---|---|---|
| pilot cold | 0.355 s / 3.38 s / 670 MB | 0.640 s / 6.36 s / 1,279 MB | **0.620 s / 6.04 s / 1,283 MB** |
| Exposed cold | 0.490 s / 5.00 s / 891 MB | 0.935 s / 9.63 s / 1,859 MB | **0.905 s / 9.34 s / 1,842 MB** |
| komga cold | 0.405 s / 3.73 s / 689 MB | 0.715 s / 7.30 s / 1,304 MB | **0.680 s / 6.90 s / 1,287 MB** |
| pilot body edit | 0.06 s / 0.15 s / 191 MB | 0.07 s / 0.18 s / 134 MB | 0.07 s / 0.18 s / 134 MB |
| typed lint phase, pilot | 27 ms | 33 ms | 36 ms |
| typed lint phase, Exposed | 54 ms | 74 ms | 69 ms |

The typed lint phases are within run-to-run noise of each other (25-45 ms on the pilot under
this load).

**GC pacing is a memory trade, not a fix** (pilot, 3 runs each): GOGC=150 0.61 s / 1.48 GB,
GOGC=200 0.59 s / 1.62 GB, GOGC=300 0.58 s / 1.96 GB, against 0.62 s / 1.28 GB at the default.
Left at the default.

**Left.** Reaching Rust's cold time needs the resolver's per-operation allocation and hashing
cut broadly, not one more hot spot. The next structural steps, by size: candidate-local
inference storage and candidates (`inference.Storage` 432 bytes and `calls.Candidate` 536 bytes
per candidate: 14% of the bytes allocated), a pointer-free representation of the long-lived
pointer-heavy data that every GC cycle marks (HIR expressions as interfaces, resolved bodies,
CFG flows), and integer-keyed open-addressing tables for the hottest Go maps (member scope
caches, the generic interners).

## Phase 12, part 3 result: allocation structure of call resolution

Part 2's review fixes first (a pooled injector is reset entirely, transaction order checked
before any change, read-only contracts stated). Then the three levers the Instruments profile
names (GC 20%, allocation 14%, Go maps 8% of a single-threaded check), measured with the new
`KESTREL_MEMSTATS=1` (exact allocated bytes, objects and GC cycles at exit; the sampled heap profile
undercounts large chunk allocations by up to 25%):

- Candidate systems: a constraint storage lives inside its system (one 512-byte object instead
  of 160 + 448 bytes), and shrinks from 432 to 336 bytes (ordered sets without a values slice;
  the built functional types of postponed arguments allocated on first use).
- Candidates: the fields of callable references, error candidates, argument conversions and
  PCLA move to extras allocated on first write; a candidate is 416 bytes (was 536, a 576-byte
  object).
- Java sessions keep their Java type context (boxing the env allocated on every call, 266k
  times on the pilot).
- Tower resolution: callable collectors (with bound processors) pooled across resolutions,
  small empty-scope lists and traversal buffers inline, `FqName.Concat` without a segment slice.
- `default.pgo` re-checked with this part's workloads: no gain (pilot equal, Exposed 0.89 vs
  0.90 s), the Part 1 profile kept.

Rust = release build; Go Part 1 = d687ddb4, Part 2 = 23ce1a63, Part 3 = this part (each built
with the `KESTREL_MEMSTATS` patch, which costs nothing when unset). Interleaved, 4 rounds, medians,
JDK 21, Apple M6, 12 cores, machine load 4.6-6.7. Allocations: one run with `KESTREL_MEMSTATS=1`.

| Cold `kestrel check` | Rust | Go Part 1 | Go Part 2 | Go Part 3 |
|---|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.38 s / 676 MB | 0.65 s / 6.36 s / 1,216 MB | 0.61 s / 6.03 s / 1,216 MB | **0.60 s / 5.95 s / 1,232 MB** |
| pilot allocated (objects, GC cycles) | | 3,400 MB (36.8M, 19) | 3,197 MB (34.4M, 19) | **3,085 MB (32.0M, 17)** |
| Exposed wall / CPU / RSS | 0.49 s / 5.00 s / 895 MB | 0.94 s / 9.66 s / 1,844 MB | 0.91 s / 9.31 s / 1,832 MB | **0.89 s / 9.25 s / 1,806 MB** |
| Exposed allocated | | 5,222 MB (64.8M, 20) | 4,919 MB (61.3M, 20) | **4,813 MB (57.8M, 20)** |
| komga wall / CPU / RSS | 0.42 s / 3.80 s / 686 MB | 0.73 s / 7.41 s / 1,328 MB | 0.69 s / 6.86 s / 1,256 MB | **0.68 s / 6.87 s / 1,236 MB** |
| komga allocated | | 4,223 MB (38.5M, 23) | 3,944 MB (35.7M, 21) | **3,830 MB (33.4M, 22)** |

Since Part 1: cold wall -6 to -8%, allocated objects -11 to -13%, bytes -8 to -9%; Go is 1.7-1.8x
Rust cold (1.6x on komga).

**What parity would take.** No single structure dominates any of the three levers:

- Allocation: the largest object sites are each 1-3% of 32M objects (argument atoms, systems,
  initial constraints, flow snapshots, substitutors, data-flow variables, tasks, candidates), a
  flat tail over calls, inference, DFA, the Java facade and the type system. Shrinking or
  pooling one buys about 1% of CPU. Candidates and systems cannot be pooled: a transformer keeps
  every candidate of its body (`CallState.Candidates`, referenced by id from the HIR) and
  postponed atoms reach them, so their lifetime is the body's.
- GC: the live heap at the end of a pilot check is ~585 MB, of which ~130 MB is already
  pointer-free (type table, syntax trees, interner tables); the rest is spread over HIR (~60 MB),
  Java members, library and Java models, retained candidates and systems, scope caches, each
  a few percent. Mark work follows allocation volume (cycles) times this pointer-dense live heap.
- Maps: the hottest are the generic interner, member scope caches, the body's per-expression
  call state and library memos, each well under 1% of CPU; dense symbol-indexed tables would
  cost one chunk directory per map and session (hundreds of MB on 69 sessions), and type-keyed
  ones are sparse over ~2.9M types.

Closing the remaining 1.7x is a change of memory model, not a set of fixes: index-based,
pointer-free arenas per body for atoms, candidates, constraints and flows (as the Rust port's
ownership gives for free), freed or reused when the body is published, with HIR and resolved
bodies stored as flat arrays. That rewrite spans calls, inference, body and DFA (about 51,000
lines) and is a project of its own.

## "Faster than Rust", part 1: where the wall time goes (measurements and negative results)

Goal set by the owner (2026-12-01): cold `kestrel check` below the Rust kestrel (pilot < 0.35 s,
Exposed < 0.49 s, komga < 0.42 s; now 0.60 / 0.89 / 0.68 s), internal structure free, external
compatibility fixed. This part measured the timeline before changing anything.

**Timeline (pilot, wall / CPU / effective cores per stage, instrumented build):** model and lint
configuration 26 ms / 1.4 cores; fingerprints (read and parse) 21 ms / 10.1; sessions 16 ms /
9.8; imports 23 ms / 3.1; supertypes 22 ms / 4.4; types 10 ms / 8.8; import checks 55 ms / 8.4;
status 8 ms / 10.0; implicit types 34 ms / 9.2; **body 292 ms / 3.41 s CPU / 11.7 cores**;
checkers 83 ms / 7.7; lint 35 ms / 10.4. Exposed: body 457 ms / 5.35 s CPU, checkers 163 ms.
Every stage is about 2x the Rust kestrel's (imports 22 vs 17 ms, import checks 61 vs 30, implicit
42 vs 21, body 294 vs 164, checkers 80 vs 36): a uniform constant factor, not a stage Rust skips.

**The body phase is CPU-bound, and its parallel cost is the hardware.** Body CPU by
GOMAXPROCS: 1.56 s (1), 1.69 s (2), 1.95 s (4), 2.29 s (6), 2.73 s (8), 3.39 s (12): the M6 has
three core tiers (2 + 4 + 6), and work spread over the efficiency cores costs more CPU; the
Rust kestrel inflates the same way. Scheduling is already 95% efficient (largest files first).
So wall time follows single-thread CPU (Go 1.56 s vs Rust 0.92 s for the bodies), and beating
Rust needs about half of the per-thread work removed.

**Tried and measured, no gain (not committed):**

- Single-flight member scope caches. On 12 threads, racing goroutines built the same scopes:
  ~0.8 s of inclusive build time was discarded (first insert wins; none single-threaded).
  Making the others wait for the first builder (a goroutine waits-for graph shared with
  `resolveOnce`) made cold checks slower (pilot 0.60 -> 0.64 s, Exposed 0.90 -> 0.92 s):
  waiting serializes the workers on hot scopes, and the inclusive times overstated the waste.
- Opening the binary roots in the background from the start and building each classpath's
  package index before the header phases: the imports phase drops from 22 to 5.5 ms (its
  workers waited on the lazy index), but the index work only moves, the totals stay equal
  (530 vs 534 ms), and unchanged runs pay for roots they never read (0.02 -> 0.05 s CPU).
  Sharing one `Classpath` per distinct root list alone: within noise.
- Pipelining checkers into the body workers (checkers at 7.7 cores, a barrier): not safe as
  is: the constant evaluator and a backing-field check read the resolved property initializers
  of other files, which may not be resolved yet.
- Memoizing tower lookups in the file's importing scopes: those lookups are 2-5% of the body
  phase (`towerLevel.handle` is 27.5%, mostly candidate processing).

**What can reach the goal (each a project of its own):** cutting the per-thread cost by about
half. In order of expected effect: (1) a memory model for body resolution without per-object
heap allocation (atoms, candidates, constraint systems, flows and resolved bodies in per-body
index arenas): GC, allocation and maps are ~42% of single-thread time; (2) a fast path for the
calls whose resolution is decided before overload resolution (a single applicable candidate at
the first non-empty level, no type variables): measured share of such calls first, then
implemented behind the full resolver as oracle; (3) checkers pipelined per file once the
cross-file reads above resolve their bodies on demand.

## "Faster than Rust", part 2 (Phase 13 part 2): candidate fast path

**Hit rates** (single-threaded, every `collectCandidates`, inclusive times): pilot 78.6k call
and name resolutions walk 932k tower levels and process 337k candidates; Exposed 192k
resolutions, 1.95M levels, 357k candidates. Local variable reads are cheap already (12.8k on
the pilot in 15 ms, 1.2 us each): no gain in a fast path there. The cost is in calls (non-generic
calls with arguments ~27 us each on the pilot, generic ones up to ~100 us), and mostly in
candidates that lose: on the pilot 212k candidates, in resolutions that succeed, first fail at
CheckArguments (377 ms, 14% of the single-threaded check; overloaded assertion methods); on
Exposed 68k (312 ms, 7%), plus 17k at the extension receiver (74 ms).

**The fast path.** Before a candidate's arguments are checked (its constraint system built), a
pre-check rejects it when a plain argument certainly cannot fit: the classes of the argument's
supertypes (computed once per call) do not contain the class of the parameter (non-vararg, not a
function or SAM type, not Any; flexible types by their bounds; no smart cast). The rejected
candidate gets the applicability the full check gives (inapplicable), so the tower and the
collector take the same decisions; only calls whose arguments are all plain expressions use it
(checking a candidate touches nothing else). A call that fails checks its rejected candidates in
full (they make the diagnostics) and asserts the same applicability. The pilot rejects 191k of
the 212k.

| Cold `kestrel check` (wall / CPU / RSS, 4 rounds, medians) | Rust | Before (522ee12f) | After |
|---|---|---|---|
| pilot | 0.35 s / 3.37 s / 673 MB | 0.61 s / 5.92 s / 1,204 MB | **0.57 s / 5.54 s / 1,162 MB** |
| Exposed | 0.49 s / 5.01 s / 894 MB | 0.89 s / 9.23 s / 1,811 MB | **0.88 s / 9.14 s / 1,794 MB** |
| komga | 0.42 s / 3.81 s / 688 MB | 0.68 s / 6.79 s / 1,257 MB | **0.64 s / 6.44 s / 1,318 MB** |

The rest of a losing candidate (creating it, visibility, argument mapping, fresh type variables,
receiver checks: about two thirds of its cost) still runs: the receiver stages can make a
candidate worse than inapplicable, which would change the collector's choice among failing
candidates, so the check cannot move earlier without them.

## "Faster than Rust", part 3 (Phase 13 part 3): measured ceilings, then the profile's targets

**The arena premise, measured first.** The plan was per-body pointer-free index arenas and a flat
HIR, to cut GC scanning and allocation. Their ceiling, measured before writing them: with the GC
switched off entirely (`GOGC=off`), the cold pilot check goes 0.56 -> 0.53 s on 12 threads
(single thread 2.48 -> 2.04 s). On 12 threads the GC mostly runs on cores the phases leave idle,
so even no GC at all buys 5% of the wall time; removing 5-7% of the objects (below) bought 1-2%.
A rewrite of the call, inference and DFA memory model for at most a few percent was not done;
the time went to what the profiles pointed at instead. The GC trade-off is measured for a
decision: `GOGC=200` gives -4% (pilot), -6% (Exposed), -4% (komga) wall time for +23% / +17% /
+30% RSS; `GOGC=off` with a 1.1 GB memory limit thrashes on Exposed (1.40 s, 15 s CPU), its
live heap is near the limit. Neither is adopted (the owner's call: speed vs memory).

**Where Go is still slower** (Exposed, one thread, samples Go / Rust): leaf work is at parity
(plain argument types 222 / 209, constraint addition 184 / 159, header phases 123 / 124, the
lint 356 / 339, the most specific candidate 14 / 14); the aggregates are 1.5x (body 2354 / 1550,
completion 1505 / 992, tower 1421 / 942). The excess sits in the glue between those leaves: the
tower without candidate processing is 1.78x (789 / 444 samples: level walking, step copies, map
lookups). Rust single-thread on the pilot is 1.65 s, Go 2.50 s before this part; both scale about
4.5x on 12 threads, so the gap is per-thread work.

**What changed (each verified: vet, all packages with the oracle, `-race`, conformance FP 3 /
FN 2 / CRASH 0 / VERDICT 0, 12/12 identical):**

1. JVM names are parsed to class ids once per process (`java.topLevelClassIds`, a lock-free
   byte interner): `mapInternalNameToClassId` was 9.8% of komga's CPU (every class file names
   the same classes; parsing interned every segment). komga types 43 -> 25 ms (Rust 25), import
   checks 120 -> 72 ms (Rust 69), cold 0.62 -> 0.55 s.
2. Largest files first in the checker phase and the import phases, as the body phase does
   (pilot checkers 90 -> 65-80 ms, import checks 59 -> 49 ms). The type phases keep the source
   order: a diagnostic rendered there can show a class of another file with type parameter
   bounds that file's TYPES walk sets. **This is a latent race that predates this part**
   (`Table<K : Any>` vs `Table<K>` in WRONG_NUMBER_OF_TYPE_ARGUMENTS on the everyday corpus,
   exposed when the type phases took another order): the source order makes it as unlikely as
   before, the fix is rendering those bounds on demand. Member imports stop walking supertypes
   at the first importable member.
3. Tower steps (184 bytes, nine pointers) change in place instead of being popped, cleared
   under write barriers and pushed back; released stacks are cleared up to the slots used.
   Exposed body 428 -> 405 ms.
4. The argument pre-check of part 2 moved before CreateFreshTypeVariableSubstitutor: the fresh
   type variables, system and receiver checks of a rejected candidate are skipped too. Those
   stages stop a candidate only with failures below ResolvedLowPriority (UnsafeCall, a wrong
   receiver), which a successful resolution never compares; a failing one runs them in
   `checkInFull` and recomputes the collector's applicability (about 1%).
5. The checkers of a file run on the worker that resolved its bodies, while the other files are
   still resolved (`body.RunPipelined`, `checkers.FilePipeline`): no barrier between the body and
   checker stages. The four reads of another file's resolved bodies (constant evaluation,
   backing fields) go through `AwaitFile`: a file not started is resolved on the spot, one in
   progress is waited for (body resolution never waits for a checker, so no deadlock). Header
   diagnostics are taken before the bodies; one reported on the shared sink during the bodies is
   an internal error. The oracle's parallel analysis uses the pipeline, so
   `TestCheckFilesParallelMatchesSequential` covers it (`-race -count=3`). Body + checkers: pilot
   297 -> 288 ms, Exposed 562 -> 547 ms (the stages were already at 11-12 cores; the barrier
   was what it saved).
6. Fewer allocations: one shared diagnostic per parameterless kind (200-byte objects, never
   changed once made), two inline diagnostic slots per candidate, the call's leaf atoms shared
   by its candidates (as makeFreshCopy assumes), a cached type context per session (boxing the
   session environment allocated on every checker `Types()`, `FullyExpandedType` and scope
   walk), the DFA's implicit values in a reused buffer, allocation-free fingerprint hashing.
   Objects -12% (pilot 30.8M -> 27.1M).

**Timeline now (pilot, 12 threads, samples per 10 ms):** body + checkers run at 11-12 cores
from the first body file to the last checker, the lint at 11-12; the idle windows left are the
imports and supertypes phases (about 40 ms at 2-5 cores: workers wait on lazy classpath indexes
and on the guarded supertypes of shared base classes) and startup. Moving the index work
earlier only moves it (part 1); filling those windows needs independent work there, e.g. the
untyped lint rules (44% of the lint CPU on Exposed), which need only syntax trees.

| Cold `kestrel check`, 5 interleaved rounds, medians | Rust | Before (7b16db10) | After (2df7dc14) |
|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.36 s / 681 MB | 0.57 s / 5.54 s / 1,131 MB | **0.50 s / 5.00 s / 1,234 MB** |
| pilot allocated / objects / GC cycles (`KESTREL_MEMSTATS=1`) | | 2,928 MB / 30.8M / 18 | **2,682 MB / 27.1M / 16** |
| Exposed wall / CPU / RSS | 0.49 s / 5.00 s / 890 MB | 0.88 s / 9.12 s / 1,738 MB | **0.81 s / 8.54 s / 1,833 MB** |
| Exposed allocated / objects / GC cycles | | 4,833 MB / 57.8M / 20 | **4,639 MB / 52.5M / 18** |
| komga wall / CPU / RSS | 0.42 s / 3.76 s / 687 MB | 0.65 s / 6.45 s / 1,271 MB | **0.54 s / 5.31 s / 1,286 MB** |
| komga allocated / objects / GC cycles | | 3,674 MB / 32.5M / 21 | **3,362 MB / 28.5M / 20** |

Wall time -12% (pilot), -8% (Exposed), -17% (komga); Rust is still 1.4x / 1.65x / 1.3x faster.
RSS is up 1-9%: the checkers now run while bodies are resolved, so both stages' data are live
at once. Next, in order of measured room: the tower glue (1.78x Rust; step size, level walking),
the idle header windows (overlap the untyped lint rules), the typed lint's re-check of
settings-dependent files (3% of Exposed CPU, at the end of the run: rerun only the checkers that
read a setting), and the TYPES-phase rendering race of item 2.

## "Faster than Rust", part 4 (Phase 13 part 4): waiting workers and the tower

**Review fixes of part 3 first** (separate commits). The type resolver's diagnostics
(WRONG_NUMBER_OF_TYPE_ARGUMENTS, INVISIBLE_REFERENCE, OVERLOAD_RESOLUTION_AMBIGUITY) rendered
their class, callable or type parameter when reported, so in the parallel TYPES phase the
bounds of another file's type parameters showed only if that file's walk had run: they now
carry deferred renderings (the R24 tokens extended to classes and type parameters), expanded
when the sink's diagnostics are taken or a file's are collected, after every bound is published
(as kotlinc renders at report time). The order then changes no text, so all header phases take
the largest files first again. The argument pre-check skips `kotlin.NonError` parameters (the
subtype checker accepts any non-error class there by a special rule), and the pre-check state
(rejected candidates, supertype classes) is dropped when a resolution ends.

**Idle cores: who waits.** `KESTREL_TRACE=<file>` writes a Go execution trace; `go tool trace
-pprof=sync` showed the header phases' idle workers blocked on single-flight loads of shared
library data: a classpath's package index (147-245 ms of summed waiting), the parts of the
default-import packages and other library class files (`onceMap`, 79-290 ms), roots being opened
(85 ms on the pilot) and a module's Java source index (70 ms on komga, built sequentially inside
its `sync.Once`). The single-thread scaling agreed: imports and supertypes stopped at about
20 ms from 4 threads on. Now the library providers of each distinct classpath are created
before the sources are parsed, and a background goroutine loads those indexes and default-import
package parts into the process-wide caches while the parser runs (nothing is reported there; a
load error is still reported by the access that needs it), the Java source index is built in the
background as soon as its provider exists, and its scan reads and lexes the files in parallel
(pure work, safe inside the `Once`) and merges them in file order. Imports phase pilot 19 -> 3
ms, Exposed 35 -> 3 ms, komga 23 -> 6 ms; supertypes -30-50%.

**The tower, measured.** Single-threaded on Exposed the tower without candidate processing is
17% of the run, but the step machinery itself (task loop, step copies and their write barriers)
is about 5%: the rest is first-time construction the tower triggers (use-site member scopes,
library class loading, Java member building, default-import lookups), each 1.2-2x Rust. Running
a level step from its stack slot instead of a copy changed nothing measurable (kept: it removes
a 184-byte copy per level, with a guard against pushes meanwhile). Java member building is 11.5%
of komga's CPU, mostly type interning; argument-less Java class types (three interned types per
parameter) are memoized per class process-wide (about 1%).

| Cold `kestrel check`, 5 interleaved rounds, medians (machine load 4-6) | Rust | Before (bbc7a75e) | After (67c9a764) | After, `GOGC=200` (reference) |
|---|---|---|---|---|
| pilot wall / CPU / RSS | 0.36 s / 3.39 s / 679 MB | 0.51 s / 5.02 s / 1,214 MB | **0.49 s / 5.01 s / 1,201 MB** | 0.45 s / 4.59 s / 1,402 MB |
| pilot allocated / objects / GC cycles | | 2,704 MB / 27.2M / 17 | **2,721 MB / 27.2M / 17** | |
| Exposed wall / CPU / RSS | 0.49 s / 5.00 s / 894 MB | 0.81 s / 8.48 s / 1,884 MB | **0.77 s / 8.51 s / 1,848 MB** | 0.73 s / 7.89 s / 2,248 MB |
| Exposed allocated / objects / GC cycles | | 4,625 MB / 52.5M / 18 | **4,607 MB / 52.5M / 18** | |
| komga wall / CPU / RSS | 0.42 s / 3.78 s / 682 MB | 0.54 s / 5.32 s / 1,293 MB | **0.51 s / 5.20 s / 1,240 MB** | 0.48 s / 4.83 s / 1,572 MB |
| komga allocated / objects / GC cycles | | 3,468 MB / 28.7M / 19 | **3,375 MB / 28.3M / 20** | |

Wall time -4% (pilot), -5% (Exposed), -6% (komga) at the same CPU: the gain is waiting removed,
not work. Rust is still 1.36x / 1.57x / 1.21x faster (from part 3's 1.43x / 1.65x / 1.29x). What
is left is CPU work, spread: body resolution 1.5x Rust single-threaded, the first-time
construction of member scopes and library classes 1.2-2x, the implicit-types barrier (dips to
3 cores for about 10 ms on komga), and the lint's re-check of settings-dependent files.

## "Faster than Rust", part 5 (Phase 13 part 5): barriers, double work, repeated inflation

1. **No IMPLICIT_TYPES barrier.** One worker runs a file's implicit types and then its bodies
   while other files are still in IMPLICIT_TYPES (implicit types a body needs are computed on
   demand, as they already were inside that phase). The checkers cannot follow suit: they read
   the implicit types of any declaration directly (132 `ReturnType.Get()` reads; a
   CONFLICTING_OVERLOADS rendering of another file's function showed `fun entries():` without
   its type in the parallel run), so they start once every file's implicit types are done;
   resolved files wait in a queue, not on a worker. komga 0.51 -> 0.48 s.
2. **The typed lint reruns only settings-dependent checker calls.** Checker calls are numbered
   in visiting order; the type check's run notes the call of every diagnostic and the calls that
   took a branch the default settings would not (an `-opt-in` marker, an older compiler). The
   lint's default-settings output reruns only those calls (a call runs as recorded until such a
   branch) and splices their diagnostics in call order. Validated against a full default run on
   every patched file of the six projects (151 on Exposed, 4 on ktor-openapi-tools): identical.
   Exposed CPU 8.41 -> 8.13 s.
3. **Library classes inflated once.** A Java class of a jar was inflated three times (the
   library provider's Kotlin-or-Java check, the Java header, the Java members); jar reads go
   through a process-wide table of the 1,024 entries read last. About 1-2% wall.

| Cold `kestrel check`, 5 interleaved rounds, medians (machine load 4-6) | Rust | Before (ae051824) | After (aa791f89) | After, `GOGC=200` (reference) |
|---|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.37 s / 672 MB | 0.50 s / 5.02 s / 1,237 MB | **0.49 s / 4.98 s / 1,210 MB** | 0.45 s / 4.57 s / 1,400 MB |
| pilot allocated / objects / GC cycles | | 2,693 MB / 27.2M / 17 | **2,709 MB / 27.1M / 16** | |
| Exposed wall / CPU / RSS | 0.48 s / 5.00 s / 891 MB | 0.79 s / 8.55 s / 1,856 MB | **0.76 s / 8.14 s / 1,838 MB** | 0.71 s / 7.59 s / 2,367 MB |
| Exposed allocated / objects / GC cycles | | 4,673 MB / 52.5M / 18 | **4,584 MB / 50.2M / 19** | |
| komga wall / CPU / RSS | 0.42 s / 3.82 s / 702 MB | 0.51 s / 5.25 s / 1,225 MB | **0.49 s / 5.08 s / 1,213 MB** | 0.46 s / 4.67 s / 1,656 MB |
| komga allocated / objects / GC cycles | | 3,430 MB / 28.4M / 20 | **3,409 MB / 28.4M / 20** | |

Rust is still 1.40x (pilot), 1.58x (Exposed), 1.17x (komga) faster. **Where the gap is now**
(per phase, Go vs Rust): the header phases are faster than Rust's (pilot imports 1.6 vs 17 ms,
supertypes 8 vs 15 ms; the background library loads), the typed lint is too on Exposed (40 vs
55 ms); the gap is the body, implicit and checker work (pilot 320 vs 222 ms, Exposed 575 vs
334 ms, komga 322 vs 260 ms) and the parse + HIR build (15 vs 4 ms on the pilot, now sharing
the cores with the library prefetch). Single-threaded, a third of Go's time is allocation and
GC (16% each) plus maps (9%), spread over many sites; the rest is call resolution at 1.5x
Rust with no single hot spot left. `GOGC=200` closes 6-10% for 15-35% more RSS (not adopted).

## "Faster than Rust", part 6 (Phase 13 part 6): call resolution's allocations

Single-threaded on Exposed, call resolution (tower, candidates, completion) is a third of the
run and a third of Go's time is allocation and GC, so the object profile chose the targets
(Exposed 50.2M objects before).

**Adopted** (each verified as below):
1. One receiver value and one receiver atom per implicit value (the atom per value and type):
   every resolution made new ones for every implicit receiver in scope, the largest allocation
   site (1.1M + 0.5M objects on Exposed). Both never change.
2. The DFA keeps one implicit real variable per symbol and type (variables compare by value;
   `updateImplicits` built 670k), and `Freeze` reuses the mutable flow, never used afterwards,
   as the persistent one (750k copies).
3. Tower tasks are pooled with their step stacks and per-name tower data (1M objects);
   candidates keep no pointer into them.
4. `addConstraint` scans up to 16 constraints for those with the new one's type hash code
   instead of building a grouping map (the map is that filter; 590k objects).

Objects: pilot 27.2M -> 25.6M, Exposed 50.2M -> 46.2M, komga 28.0M -> 27.1M.

**Measured, not adopted:**
- A shared buffer and sink for `processObjectsByName` (one closure and slice per tower level):
  objects -1-2%, wall time unchanged or worse within noise.
- Skipping the constraint system for candidates without type variables: not exact. Adding even
  a variable-free initial constraint updates the system's allowed type depth, which steers the
  type approximation of the completion.
- A `default.pgo` regenerated from the current code (6 cold profiles of the three projects):
  komga 0.48 -> 0.49 s, pilot and Exposed unchanged (the third time; the old profile stays).
- GC tuning, measured separately with a 4 GiB memory limit as a safety cap: `GOGC=150` pilot
  0.46 -> 0.45 s, Exposed 0.73 -> 0.70 s, komga 0.48 -> 0.46 s for +15-20% RSS; `GOGC=200`
  0.45 / 0.69 / 0.46 s for +25-35% RSS. Left to the owner (speed vs memory).

| Cold `kestrel check`, 5 interleaved rounds, medians (machine load 4-7) | Rust | Before (0b07e74c) | After (60b5bef2) |
|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.33 s / 666 MB | 0.48 s / 4.96 s / 1,202 MB | **0.47 s / 4.82 s / 1,168 MB** |
| pilot allocated / objects / GC cycles | | 2,728 MB / 27.2M / 17 | **2,583 MB / 25.6M / 17** |
| Exposed wall / CPU / RSS | 0.49 s / 4.97 s / 910 MB | 0.75 s / 8.11 s / 1,715 MB | **0.72 s / 7.81 s / 1,694 MB** |
| Exposed allocated / objects / GC cycles | | 4,590 MB / 50.2M / 19 | **4,283 MB / 46.2M / 19** |
| komga wall / CPU / RSS | 0.42 s / 3.69 s / 692 MB | 0.49 s / 5.12 s / 1,216 MB | **0.49 s / 5.01 s / 1,208 MB** |
| komga allocated / objects / GC cycles | | 3,351 MB / 28.0M / 20 | **3,281 MB / 27.1M / 20** |

Rust is still 1.34x / 1.47x / 1.17x faster. Allocation cuts at this scale move CPU by 2-4% and
wall time by 0-4%: the remaining gap is spread over the call resolver's work, with no site above
4% of objects left.

## "Faster than Rust", part 7 (Phase 13 part 7): contention, GC policy

**Breakdown first** (12 threads, Instruments, the three projects): runtime is about 40% of CPU
(allocation 18-19%, GC 12-15%, maps 8-10%), the rest is resolution work spread thin. The body
and checker stage keeps 11-12 cores busy to its end on all three: no straggler file (Exposed
has one 20 ms dip before the lint), so declaration-level parallelism would buy nothing. The
largest map group was the comparable-key interners (names, FqNames, ClassIds), whose shards
took an RWMutex read lock per lookup: a cache line every worker writes.

**Adopted:**
1. **Lock-free interner lookups.** `sema.Interner` shards are open-addressing (hash, id)
   tables over the interned keys, read without a lock (ids published after hash, key and
   value; copy-on-write growth), like the byte-keyed interner. pilot 0.42 -> 0.41 s, Exposed
   0.68 -> 0.65 s, komga 0.46 -> 0.43 s, RSS down too: lock contention, not hashing, was the
   cost.
2. **Lock-free reads** of the alias-constructor and integer-operator tables asked for every
   candidate (process-wide mutexes before): 1-3%.
3. **Batch GC policy** (`cmd/kestrel`): unless `GOGC` or `GOMEMLIMIT` is set, GOGC=400 with a soft
   memory limit of half the physical memory (darwin `hw.memsize`, linux `sysinfo`; elsewhere the
   defaults). GC cycles 17-20 -> 6; -7-11% wall; peak RSS +40-80% (Exposed 1.8 -> 3.1 GB,
   komga 1.2 -> 2.1 GB), below the limit. GOGC 800 gains nothing more (pilot 0.42 s, Exposed
   0.66 s) for much more memory.

**Measured, not adopted:** caching a ClassId's concatenated FqName (no wall change); the
sync.Map-backed resolver memo is lock-free already (0.4%).

| Cold `kestrel check`, 5 interleaved rounds, medians (machine load 7-8) | Rust | Before (e3e4eb10) | After (9a0a856d) | After, `GOGC=100` (policy off) |
|---|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.38 s / 668 MB | 0.47 s / 4.75 s / 1,163 MB | **0.41 s / 4.06 s / 1,614 MB** | 0.46 s / 4.67 s / 1,192 MB |
| pilot allocated / objects / GC cycles | | 2,551 MB / 25.4M / 17 | **2,588 MB / 25.5M / 6** | |
| Exposed wall / CPU / RSS | 0.49 s / 5.01 s / 903 MB | 0.73 s / 7.81 s / 1,763 MB | **0.65 s / 6.89 s / 3,063 MB** | 0.71 s / 7.65 s / 1,799 MB |
| Exposed allocated / objects / GC cycles | | 4,268 MB / 46.1M / 19 | **4,239 MB / 46.1M / 6** | |
| komga wall / CPU / RSS | 0.42 s / 3.77 s / 696 MB | 0.49 s / 5.04 s / 1,173 MB | **0.45 s / 4.33 s / 2,132 MB** | 0.47 s / 4.79 s / 1,184 MB |
| komga allocated / objects / GC cycles | | 3,287 MB / 27.0M / 20 | **3,267 MB / 27.1M / 6** | |

Rust is still faster: 1.17x (pilot), 1.33x (Exposed), 1.07x (komga; 0.43 s in a quieter run,
1.02x). **What is left:** body resolution and checkers, CPU-bound on all cores with no
straggler: allocation (19% of CPU; no site above 4% of objects), GC marking of the larger
heap (scanObject/scanSpan ~10%), maps spread over member scopes, memo tables and expression
side tables (0.1-0.5% each), and the call resolver's own work at about 1.5x Rust per thread.
Reaching Rust needs either per-thread work far below Rust's (new algorithms in call
resolution) or a memory model without per-object allocation, both larger than this round.

## "Faster than Rust", part 8 (Phase 13 part 8): slabs, hot maps, constraint bypass

**Part 7 review fixes first:** the batch GC policy takes the minimum of physical memory and the
Linux cgroup limit (v2 `memory.max`, then v1 `memory.limit_in_bytes`; `max`, 0, garbage and
values from 2^62 mean no limit) and turns itself off for an implausible size (below 512 MiB or
above 64 TiB); its test no longer assumes 1 GiB of RAM. The write-only reverse maps of the
alias-constructor and integer-operator tables are gone.

**Adopted** (each kept only with a measured gain):
1. **DFA flow slab** (pillar A). `JoinFlow` and the fork of a persistent flow took one
   `MutableFlow` from the heap per call; the analyzer now carves them from 128-flow chunks it
   owns. Exposed objects 46.1M -> 45.3M, wall 0.65 -> 0.64 s.
2. **Cache hasher buffer.** `io.WriteString` on the SHA-256 digest fell back to `[]byte(s)`
   (the digest is no `io.StringWriter`), one allocation per ABI-key token; strings now go
   through a reused buffer. pilot 25.27M -> 24.97M objects, Exposed 45.34M -> 45.02M.

**Measured or analyzed, not adopted:**
- **Expression qualifiers as a dense slice** (pillar C; `callHost.ExprKind`, the largest single
  map site at 0.5% of CPU): identical wall and CPU on all three projects (within noise), so
  reverted. The remaining hot maps are 0.1-0.4% each; replacing them one by one cannot reach
  the gap.
- **Constraint-system bypass for non-generic single candidates** (pillar B): not exact. A
  candidate's `addInitialSubtypeConstraint` also runs `updateAllowedTypeDepth`, and a nested
  candidate's storage, with its initial constraints, is merged into the outer system during
  completion; skipping the system changes what the outer system sees, which a depth check on
  the candidate alone cannot rule out. (Part 2's skip of certainly inapplicable candidates is
  the exact subset.)
- **Worker-local subtype cache** (pillar B): subtyping is about 5% of single-thread CPU, mostly
  inside inference with fresh type variables that never repeat; a pure (sub, super) cache
  reaches at most about 1%.
- **(Receiver type, name) candidate cache / lazy member scopes** (pillar B): member scopes are
  memoized per class already; their map lookups are 0.2-0.4% of CPU each, the bound of any
  further cache.

| Cold `kestrel check`, 10 interleaved rounds, medians (machine load 3-6) | Rust | Before (a083f6dd) | After (2fc34d57) |
|---|---|---|---|
| pilot wall / CPU / RSS | 0.36 s / 3.38 s / 682 MB | 0.41 s / 4.08 s / 1,664 MB | **0.41 s / 4.04 s / 1,693 MB** |
| pilot allocated / objects / GC cycles | | 2,593 MB / 25.7M / 6 | **2,605 MB / 25.0M / 6** |
| Exposed wall / CPU / RSS | 0.49 s / 5.01 s / 898 MB | 0.65 s / 6.86 s / 3,124 MB | **0.64 s / 6.75 s / 2,700 MB** |
| Exposed allocated / objects / GC cycles | | 4,273 MB / 46.2M / 7 | **4,266 MB / 45.0M / 6** |
| komga wall / CPU / RSS | 0.42 s / 3.79 s / 688 MB | 0.43 s / 4.29 s / 1,841 MB | **0.42 s / 4.23 s / 1,881 MB** |
| komga allocated / objects / GC cycles | | 3,279 MB / 27.0M / 7 | **3,297 MB / 26.6M / 6** |

(Peak RSS varies by +-500 MB between runs under the GC policy; the RSS columns are within it.)

**Result:** komga is at Rust parity (0.42 s, 1.00x); pilot 1.14x and Exposed 1.31x are not.
The targets (pilot < 0.35 s, Exposed < 0.49 s) were not reached. The CPU gap (pilot +0.66 s,
Exposed +1.74 s of CPU) has no concentrated site left: no allocation site above 4% of objects,
no map above 0.5% of CPU, GC at 3.5-4% of CPU under the policy. Closing it needs per-thread
work in call resolution well below Rust's (fewer candidates reaching a constraint system, by an
exact pre-check that also accounts for the outer system), or a memory model without per-object
allocation for the resolution structures (candidates, constraint storages, tower levels in
per-file arenas), both rewrites, not tuning.

## "Faster than Rust", part 9 (Phase 13 part 9): allocation sites in bulk

**Part 8 review fixes first:** the GC policy reads the process's cgroups from
`/proc/self/cgroup`, maps them to directories through `/proc/self/mountinfo` (mounts of a
sub-tree included) and takes the smallest finite limit of the cgroup and every ancestor, in the
v2 (`memory.max`) and the v1 memory hierarchy. A finite 0 is a limit (the policy then keeps the
defaults), a garbled v2 file no longer stops the v1 lookup, and the 64 TiB boundary is tested.

**The allocation profiles were wrong.** A heap profile is as of the last completed GC; with
the batch GC policy (6 cycles) that dropped the tail of the run, on the pilot the whole body
phase, so earlier parts never saw the member scopes (22% of Exposed's objects) or the checkers
(16%). `KESTREL_MEMPROFILE` now runs a GC before writing, and `KESTREL_MEMPROFILE_RATE=256` gives
exact per-site counts. The complete profile is flat: the top 15 sites are 16% of the objects
and the top 45 are 44%, so "the top 10-15 sites" cannot halve the count.

**Adopted:**
1. **Member scopes and class checkers without a closure per name.** The class checkers
   (implementation mismatch, multiple defaults, property hides Java field) and the intersection
   scope context handed a fresh closure over a fresh slice to the scope for every member name;
   one collector (`memberscope.Callables`) per class now. Overridden walks use one walker
   with a linear visited list instead of a map and a closure per level; single-scope
   intersection results are allocated together with their member inline;
   `checkConflictingMembers` stops at fewer than two candidates. Exposed 45.0M -> 41.3M
   objects.
2. **`internal/slab`** (chunks of about 8 KiB per type, slots never reused): checker
   expression nodes, DFA flows, and a per-file **`calls.Arena`** (owned by the body
   transformer, reached through `calls.Host`) for call infos, candidates, collectors, factories,
   checker sinks and, in `inference.Arena`, systems, constraints, initial constraints and
   variables (a system allocates its constraints in its arena; candidate, PCLA and delegate
   systems share their parent's). Opt-in walks reuse one visited list per file. Exposed
   41.3M -> 37.4M objects, wall 0.65 -> 0.63 s.

**Measured, not adopted:** a regenerated `default.pgo` from merged pilot + Exposed + komga
profiles (Exposed CPU +2.3%, pilot +1%, komga equal: worse, as in parts 3, 5 and 7). Darwin's
SIGPROF profiles put 45-47% of the samples in `madvise` and page-fault zeroing (the same on the
old binary), so they are a poor PGO input; Instruments profiles are the reliable breakdown.

**Why halving the objects does not buy 15-25%:** 17% fewer objects gave 3% wall on Exposed.
Allocation cost follows bytes as well as objects (4.25 GB per Exposed run, unchanged: a slab
chunk costs the same bytes as its objects, and under GOGC=400 almost every byte is a freshly
faulted page), and GC is 3-4.5% of CPU by `KESTREL_MEMSTATS`. Instruments at 12 threads after
this part: allocation 18.5%, GC 14.8% (marking a pointer-dense live heap), maps 7.8% (no
caller above 0.4%), resolution work 58.9%. The largest remaining byte sites are the
constraint systems (512 bytes each, 587K on Exposed, 0.34 GB: most of the `Storage` fields are
unused by single-candidate systems), tower data snapshots (0.3 GB) and CFG nodes (0.14 GB).

| Cold `kestrel check`, 10 interleaved rounds, medians (machine load 4-8) | Rust | Before (8680bcd8) | After (62f6793d) |
|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.36 s / 680 MB | 0.41 s / 4.05 s / 1,620 MB | **0.40 s / 4.00 s / 1,714 MB** |
| pilot allocated / objects / GC cycles | | 2,593 MB / 25.0M / 6 | **2,655 MB / 21.4M / 6** |
| Exposed wall / CPU / RSS | 0.49 s / 5.01 s / 889 MB | 0.65 s / 6.80 s / 3,067 MB | **0.62 s / 6.54 s / 2,792 MB** |
| Exposed allocated / objects / GC cycles | | 4,256 MB / 45.0M / 6 | **4,248 MB / 37.4M / 6** |
| komga wall / CPU / RSS | 0.42 s / 3.78 s / 694 MB | 0.43 s / 4.28 s / 1,830 MB | **0.42 s / 4.21 s / 1,790 MB** |
| komga allocated / objects / GC cycles | | 3,206 MB / 26.0M / 7 | **3,299 MB / 23.5M / 5** |

**Result:** objects -9 to -17%, wall -2 to -5%: komga 1.00x, pilot 1.14x, Exposed 1.27x Rust.
`< 1.0x` is not reached. What would: fewer bytes rather than fewer objects (a compact system
whose storage is allocated on first constraint, tower data without snapshot copies), and a
less pointer-dense live heap for the GC (ids instead of pointers in the long-lived member
scope and candidate tables).

## "Faster than Rust", part 10 (Phase 13 part 10): allocated bytes

**Part 9 review fixes first:** cgroup paths are cleaned as absolute paths before they are
joined to a mount (`/../sibling` cannot leave it), mountinfo's octal escapes are decoded, the
mount whose root contains the cgroup with the shortest root is used (a cgroup outside every
mounted root is unknown), an unreadable ancestor keeps the limits read below it, and when the
cgroups cannot be determined on Linux (unreadable `/proc` files, no memory hierarchy, an
unmounted one) the GC policy keeps the defaults instead of using the host's RAM.

**Adopted** (`KESTREL_MEMSTATS` bytes, Exposed unless noted):
1. **Calls without argument subsystems share one empty base storage.** A candidate factory
   built and froze a 512-byte system for its base even when no argument contributed a
   subsystem (most calls); factories and candidates now keep the base storage and the arena,
   and such calls use a shared read-only empty storage. 4,233 -> 4,062 MB (komga -143 MB).
2. **Pooled candidate traversals.** The traversal of `processCandidatesAndPostponedAtoms`
   pointed into itself, which escape analysis treats as an escape (golang.org/issue/35518): a
   192-byte object per completion step.
3. **Jar name indexes sized up front**, entry names read in place instead of copied twice.
   With 2: 4,062 -> 3,926 MB, pilot 2,575 -> 2,501 MB.
4. **Slab chunks start at 4 objects and double** to the 8 KiB size: the arenas of the
   short-lived implicit-type transformers wasted most of their first chunks. 3,926 -> 3,881 MB,
   pilot -41 MB, objects unchanged.

**Analyzed, not adopted:**
- **A compact `System`** (rare fields behind a pointer): the transaction state is used by
  nearly every processed candidate, so most systems would allocate the side object anyway;
  at most about 35 MB (0.9%).
- **Tower data without copies:** the element arrays are copied when a context version that
  is not the latest is extended or its last local scope replaced (190 MB, 80-byte elements).
  Reusing the arrays in place needs to know that no older version (a lambda's or postponed
  call's context) still reads them; `ReplaceTowerDataContext`'s per-update context object (58
  MB) is shared by pointer and mutated in place (`ReplaceImplicitValueType`), so it cannot
  simply become a value. Both need a tower-data redesign (versioned elements with an undo log).
- **CFG nodes** (141 MB, about 240-byte nodes in pooled arrays): compacting them means moving
  the rare fields (jump targets, lambdas, alternate flows, incoming-edge index) to side tables
  across the DFA.
- **The live heap** (about 700 MB at the end of an Exposed run) is spread over HIR clones,
  interned types and member scope caches, no site above 6%; lowering its pointer density
  means id-based representations across HIR and scopes.

| Cold `kestrel check`, 10 interleaved rounds, medians (machine load 5-7) | Rust | Before (10b738b8) | After (e42c128c) |
|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.37 s / 684 MB | 0.41 s / 4.00 s / 1,634 MB | **0.40 s / 3.95 s / 1,504 MB** |
| pilot allocated / objects / GC cycles | | 2,639 MB / 21.6M / 6 | **2,451 MB / 21.4M / 6** |
| Exposed wall / CPU / RSS | 0.49 s / 5.02 s / 894 MB | 0.62 s / 6.47 s / 3,094 MB | **0.61 s / 6.37 s / 2,637 MB** |
| Exposed allocated / objects / GC cycles | | 4,244 MB / 37.4M / 6 | **3,912 MB / 36.9M / 6** |
| komga wall / CPU / RSS | 0.43 s / 3.79 s / 692 MB | 0.42 s / 4.26 s / 2,049 MB | **0.42 s / 4.21 s / 2,064 MB** |
| komga allocated / objects / GC cycles | | 3,304 MB / 23.6M / 7 | **3,148 MB / 23.4M / 6** |

**Result:** allocated bytes -5 to -8%, CPU -1 to -2%, wall within 0.01 s: komga at parity
(0.42 vs 0.43 s in this run), pilot 1.14x, Exposed 1.24x Rust; `< 1.0x` is not reached. Like
the object counts in part 9, the bytes are a long tail (the top 40 sites are 60% of them,
none above 5%), and each 1% of bytes buys about 0.2% of CPU. The remaining large items are the
redesigns listed above.

## "Faster than Rust", part 11 (Phase 13 part 11): tower data lists, compact CFG nodes

First of the three redesigns of part 10 (the third, an id-based live heap, is part 12).

**1. Tower data as persistent lists (87da8186).** The elements, non-local elements and local
scopes of a tower data context were persistent slices: appending wrote in place only for the
newest version, so sibling scopes (statements of a block, members of a class) and every local
variable (which replaces the last local scope) copied whole arrays: on Exposed 311k appends,
147k of them copying, plus 59k replacements, about 8 elements per copy. A mutable context with
an undo log was ruled out: several versions are live at once (`WithScopesForClass` installs
six), and tower levels and candidates keep pointers to elements and local scopes (`&e.Scope`,
`&base[i]`), so a slot reused after an undo would change what a live candidate reads. The
lists are immutable instead, stored innermost first (every consumer walks them that way): a
push is one node, a replaced local scope relinks only the elements inside it, a snapshot keeps
the outer nodes that carry no implicit value, and a local scope element points at the value in
its list node instead of a separate copy. Nodes never change, so element pointers stay valid
and contexts stay shareable between goroutines; the tower copies the non-local elements into
its reused per-name buffer. Allocation profile: the tower data arrays went from 184 MB to
20 MB of nodes plus 15 MB of snapshots.

**2. Compact CFG nodes (538b2498).** A `CfgNode` was 240 bytes, mostly fields few nodes have:
the lambdas of split nodes, jump targets, the alternate flows of finally paths, the index of
nodes with many labeled incoming edges, the explicit receiver exit of call argument exits, and
an unread `Merge` pointer. They live in `Cfg` side maps now (nil until the first entry; node
ids are never reused within a `Cfg`), read through accessors. `Cfg.newNode` (the pooled node
arrays growing): 141 -> 94 MB, with fewer pointers per node to scan.

| Cold `kestrel check`, 10 interleaved rounds, medians (machine load 3.5-7) | Rust | Before (2245a27b) | + tower lists (87da8186) | + compact CFG (538b2498) |
|---|---|---|---|---|
| pilot wall / CPU / RSS | 0.36 s / 3.36 s / 676 MB | 0.41 s / 4.03 s / 1,588 MB | 0.40 s / 3.94 s / 1,468 MB | **0.40 s / 3.94 s / 1,458 MB** |
| pilot allocated / objects | | 2,444 MB / 21.4M | 2,372 MB / 21.4M | **2,359 MB / 21.4M** |
| Exposed wall / CPU / RSS | 0.49 s / 5.01 s / 897 MB | 0.61 s / 6.36 s / 2,569 MB | 0.60 s / 6.29 s / 2,420 MB | **0.60 s / 6.27 s / 2,447 MB** |
| Exposed allocated / objects | | 3,908 MB / 36.8M | 3,651 MB / 36.9M | **3,632 MB / 36.9M** |
| komga wall / CPU / RSS | 0.42 s / 3.80 s / 700 MB | 0.41 s / 4.11 s / 2,026 MB | 0.42 s / 4.10 s / 1,954 MB | **0.41 s / 4.08 s / 1,886 MB** |
| komga allocated / objects | | 3,057 MB / 22.7M | 3,066 MB / 23.3M | **3,024 MB / 23.3M** |

(komga's allocated bytes vary by +-60 MB between runs; in repeated runs the tower lists save
about 110 MB there.)

**Result:** Exposed -276 MB (-7%) allocated and -1.4% CPU, pilot -85 MB and -2.2% CPU; wall
pilot 1.11x, Exposed 1.22x, komga 0.98x Rust (parity within noise).

**Toward part 12 (id-based live heap):** the live heap at the end of an Exposed run is about
700 MB with no site above 6%: cloned HIR expression kinds (interfaces), interned type stores,
member scope caches (`ResultOfIntersection` pointers in per-name maps), raw-builder nodes and
Java member data. `KESTREL_MEMSTATS` puts GC at 3-4% of CPU, Instruments at 12 threads at about
15% (mark work on all workers), so the bound of a less pointer-dense heap is that 15% at best,
taken site by site: the member scope result maps and the HIR expression kinds first.

## "Faster than Rust", part 12 (Phase 13 part 12): the live heap and GC marking

**What GC marking costs.** `GODEBUG=gctrace=1` on plain cold runs (`gcmark.sh`: the assist,
background and idle mark CPU of every cycle, summed): pilot 145-165 ms, Exposed 145-200 ms,
komga 90-200 ms of mark CPU per run, against 4.0 / 6.3 / 4.1 s of CPU, so **about 2.5% of the
CPU**. Under the batch GC policy a run has 5-6 cycles, the last one at about 0.24 s with a
1.5 GB heap; the heap then grows to its peak without another cycle, and all mark phases
together last about 26 ms of wall clock. The "about 15% GC" of earlier parts came from
Instruments profiles: under xctrace the mark workers show about 630 ms of samples, more than
the mark phases of a plain run can hold (26 ms x 12 Ps), so traced runs collect differently
and overstate it. A less pointer-dense live heap can save at most those 2.5%.

**Adopted: 32-byte intersection results (94463ecf).** Member scope caches keep their
`ResultOfIntersection` values for the whole run, and most are one member of one scope. A result
is now that member with its scope (also its only overridden member) plus a pointer, nil unless
the result has several overridden members or is an intersection override; those fields and the
lazily computed override moved behind it (was about 120 bytes with several slices). Exposed live
heap (`inuse_space` after the run's final GC) 722 -> 693 MB, peak RSS 2,451 -> 2,352 MB.

**Measured, not adopted: HIR payloads from slabs.** `Body.Clone` (generated) allocates every
cloned expression, declaration and type-ref payload separately (about 40 MB live on Exposed).
Cloning them from per-type slabs (a `Cloner` in the generator, one per file transformer so that
small bodies share chunks) cut live objects 5.31M -> 4.98M (-6%) but added 7 MB of partly used
chunks, and neither the mark CPU nor wall or CPU moved: reverted. A tagged, pointer-free layout
of the HIR kinds (the other large live site) is bounded by the same 2.5% and was not started.

| Cold `kestrel check`, 10 interleaved rounds, medians (machine load 4-8) | Rust | Before (694d34cf) | 32-byte results (94463ecf) | + HIR slabs (reverted) |
|---|---|---|---|---|
| pilot wall / CPU / RSS | 0.35 s / 3.36 s / 670 MB | 0.40 s / 3.96 s / 1,491 MB | 0.41 s / 3.98 s / 1,538 MB | 0.40 s / 3.97 s / 1,514 MB |
| pilot allocated / objects / mark CPU | | 2,351 MB / 21.4M / 163 ms | 2,322 MB / 21.3M / 144 ms | 2,339 MB / 21.1M / 149 ms |
| Exposed wall / CPU / RSS | 0.49 s / 5.00 s / 896 MB | 0.60 s / 6.29 s / 2,451 MB | **0.60 s / 6.31 s / 2,352 MB** | 0.60 s / 6.31 s / 2,378 MB |
| Exposed allocated / objects / mark CPU | | 3,627 MB / 36.8M / 170 ms | 3,602 MB / 36.9M / 145 ms | 3,584 MB / 36.5M / 159 ms |
| Exposed live heap / live objects | | 722 MB / 5.31M | 693 MB / 5.31M | 703 MB / 4.98M |
| komga wall / CPU / RSS | 0.43 s / 3.82 s / 690 MB | 0.41 s / 4.08 s / 1,932 MB | 0.41 s / 4.07 s / 1,814 MB | 0.41 s / 4.05 s / 1,994 MB |
| komga allocated / objects / mark CPU | | 2,999 MB / 23.1M / 154 ms | 2,979 MB / 23.2M / 171 ms | 3,037 MB / 23.2M / 89 ms |

(Mark CPU: median of three gctrace runs, which vary by +-30 ms; komga's by more.)

**Result and the remaining gap.** Wall and CPU are unchanged within noise: komga at parity
(0.41 vs 0.43 s), pilot 1.14x, Exposed 1.22x Rust; `< 1.0x` is not reached on pilot and
Exposed. After parts 1-12 the gap is CPU in the type check (Exposed 6.3 vs 5.0 s, +26%) and it is
not the collector: marking is about 2.5%, sweeping and scavenging about 1%. At 12 threads the
time splits into allocation (about 17%: `mallocgc`, zeroing and first-touch page faults of the
3.6 GB a run allocates; Rust allocates less and reuses memory without a 5x heap target) and the
resolution work itself (about 70%, call resolution and inference spread over hundreds of
functions at about 1.2-1.5x Rust per thread, no single site above 2%). Closing it needs
resolution doing less work per call than Rust's port (fewer candidates and constraint systems
per call) or allocation volume cut by half, which after parts 6-11 is a long tail of
sites below 3% each.

## "Faster than Rust", part 13 (Phase 13 part 13): where the last 14-19% are

Goal: pilot < 0.35 s, Exposed < 0.49 s, komga < 0.42 s. Starting point (c167ec6c): pilot 0.40 s,
Exposed 0.60 s, komga 0.41 s. This part measured the full timeline and the four proposed ways
to do less work than Rust; none of them reaches the target without giving up exactness, so
no code change is committed. The numbers:

**Step 1, the timeline (cold `kestrel check`, medians of 3; ms).** Go's `body` runs the checkers
pipelined with the bodies and resolves implicit types on demand; Rust reports implicit types,
bodies and diagnostics separately. "Outside" is wall minus the type resolution total: model,
fingerprints, parsing, library and JDK setup, lint, output and exit (Go, instrumented: model
3.5-5, fingerprints and parse 20-25, lint 29 on the pilot and 40 on Exposed).

| ms | pilot Go | pilot Rust | Exposed Go | Exposed Rust |
|---|---|---|---|---|
| sessions + imports | 1.5 | 18 | 2.5 | 27 |
| supertypes + sealed + types | 15 | 25 | 12 | 23 |
| import checks + status | 42 | 35 | 15 | 12 |
| implicit types | (in body) | 25 | (in body) | 30 |
| body + checkers | 255 | 156 + 34 | 445 | 230 + 72 |
| type resolution total | 345 | 300 | 510 | 405 |
| outside (wall - total) | about 50 | about 48 | about 85 | about 90 |
| wall | 0.40 s | 0.35 s | 0.60 s | 0.49 s |

The header phases are already faster in Go and the serial stages outside type resolution are
equal; the whole gap is the parallel body and checker stage (pilot +40 ms, Exposed +110 ms),
which keeps all 12 cores busy to its end (no straggler, part 7). `GOMAXPROCS` 6/8/10/12 gives
0.81/0.71/0.64/0.59 s on Exposed (CPU 4.5/5.3/5.7/6.3 s: the 6 efficiency cores of this machine
inflate CPU time, not wall), so there is no serial section or tail to cut: the gap is CPU volume,
1.26x Rust (Exposed 6.3 vs 5.0 s, pilot 4.0 vs 3.4 s).

**Pillar 1, skipping checkers and trivial CFGs.** The largest checker site is
`notImplementedOverrideChecker` at 4% of the CPU on Exposed, almost all of it filling the
use-site member scope entries of every inherited name of each `Table` subclass; skipping it
moves that cost to `implementationMismatchChecker`, which walks the same names, and proving that
a class cannot report needs the superclass to be error-free (kotlinc reports an unimplemented
member at every subclass). The data-flow analysis is about 3% of the CPU and trivial bodies
already build tiny graphs. Not adopted.

**Pillar 2, memoizing repeated calls.** Counted with a key of (file, receiver type, name, call
kind, argument types) for calls with plain arguments: Exposed resolves 192k calls in 2.65 s of
CPU (42% of it), 60% of them with a key seen before in the file (934 ms). But a call's result
also depends on its tower: local scopes, implicit receivers and their smart-cast types, and the
containing declarations for visibility. With the tower data context identity added to the key
(the minimum for an exact memo; the persistent lists of part 11 make it one pointer), only 32k
calls repeat (220 ms; pilot 5.6k, 64 ms), and a hit must still build and process the winner's
candidate with fresh type variables: at most about 130 ms of CPU on Exposed (2%), 40 ms on the
pilot. Not implemented. The same counters show where call time goes: an explicit-receiver call
costs 10.5 us single-threaded (2.1 candidates at 2.5 us, 5.4 us walking member and extension
levels), an implicit-receiver call 3.6 us; the algorithm is Rust's.

**Pillar 3, serial sections.** None found (table above); lint runs after the type check in both.

**Pillar 4, inlining.** The hottest non-runtime functions are 0.3-1.7% of the CPU each
(`runTasks`, `sema.findIn`, `ExpandTypeAlias`, the id memos, `TypeId.TypeArguments`); splitting
the memo hit path from its locked insertion did not make it inlinable (generic shape
instantiations call through dictionaries), and the remaining candidates are bounded by their
1-2% total. Not adopted.

**What remains.** The type check does the same work as Rust's at 1.26x the CPU, spread over
allocation (about 17% of the CPU at 12 threads), maps and interface dispatch, with no site above
2%. Beating Rust by 14-19% needs either a different resolution architecture (a call resolver
that reuses tower walks across calls of a context version: the extension-level walk is
5.4 us of an explicit-receiver call) or results that are no longer kotlinc's, which this port
does not trade.

## "Faster than Rust", part 14 (Phase 13 part 14): the tower walk, taken apart

Premise from part 13: of an explicit-receiver call's 10.5 us (single-threaded), 5.4 us are the
tower walk, so reusing walks per context version should close the gap. Measured on Exposed
(pilot alike); no change is committed (both prototypes below were within noise or worse).

**What the 5.4 us are.** Counting levels (instrumented build): Exposed runs 192k call
resolutions over 1.95M tower levels (10 per call; pilot 12), and only 194k levels yield a
candidate (about one per call). By kind, Exposed: receiver member levels 688k (617k empty),
static/companion member scopes 289k (276k empty), import and package scopes 174k (119k empty
although the scope has the name: wrong kind or not applicable), local scopes 55k. But an empty
level is cheap: the receiver's use-site member scope answers an absent name with one name-set
lookup (`callableNames`, `classifierNames`), local scopes compare a few names, and import scopes
do a few memoized package lookups. A single-threaded Instruments profile of the calls minus
candidate processing (800 of 3,775 samples, about 4.2 us per call on average over implicit and
explicit calls): level handling 58% (member lookups and first-time scope builds 26%, import
and package lookups 18%, candidate creation 10%), the step machinery (generating steps,
requestGroup, the queue) 24%, per-call setup (call info, task, per-name buffers, reducing the
candidates) 12%. It is ten cheap levels and fixed per-call work, not repeated expensive work.

**Prototypes, measured and not adopted.**
- *Per-file cache of import and package scope lookups by (scope, name)* (exact: those scopes
  do not change in the body phase; kept on the per-file calls arena, no locks): pilot 3.96 ->
  3.93 s CPU, Exposed 6.26 -> 6.23 s, komga 4.03 -> 4.14 s (within noise, komga worse: a file
  queries many distinct names once, so the fills cost what the lookups did).
- *Skipping certainly empty scope levels* (exact by construction: skipped only when the level
  would run at once, neither stopping nor suspending the task, with no invoke-receiver success
  pending, and its import/package or local scope has neither callables nor classifiers with
  the name; the empty-scope bookkeeping is replayed): 745k of the 1.95M levels on Exposed
  skipped, no measurable change (6.29 s CPU before and after).

**Bound of a walk-replay design.** Reusing whole walks per (tower context version, receiver
type, name) would remove at most the step machinery, per-call setup and the lookups, about 60%
of the walk, which is 21% of the CPU (about 12% CPU; Exposed needs 19-26%), and it has to
replay the task interleaving, guards, empty-scope bookkeeping and stops exactly. With the
measured hit rates (only 17% of calls repeat a key once the tower version is in it, part 13)
the realistic gain is a few percent.

| Cold `kestrel check`, 10 interleaved rounds, medians | Rust | Go (c167ec6c) |
|---|---|---|
| pilot wall / CPU | 0.36 s / 3.38 s | 0.40 s / 3.96 s (1.11x) |
| Exposed wall / CPU | 0.49 s / 5.02 s | 0.59 s / 6.26 s (1.20x) |
| komga wall / CPU | 0.43 s / 3.87 s | 0.41 s / 4.03 s (0.95x) |

**Conclusion.** The walk is Rust's algorithm with Rust's level counts; Go spends about 1.25x the
CPU per level and per candidate, spread over allocation, hash lookups and interface dispatch.
Neither reusing walks nor skipping levels changes that per-operation cost.

## "Faster than Rust", part 15 (Phase 13 part 15): member-first, local fast paths, the step machinery

The proposals: resolve explicit-receiver members first and skip the tower, resolve plain local
variable references directly, and replace the step machinery with a direct loop. Measured
first by call category (instrumented build, single-threaded, Exposed; collection =
`collectCandidates`, candidate processing included):

| category | calls | collection | per call | levels per call |
|---|---|---|---|---|
| variable access resolved to a local or parameter | 52.8k | 31 ms | 0.6 us | 1.0 |
| explicit receiver, decided by a member | 49.4k | 397 ms | 8.0 us | 6.3 |
| everything else (extensions, implicit receivers, invoke, ...) | 90.0k | 788 ms | 8.8 us | 17.6 |

(Pilot: 17.4k / 12 ms, 16.4k / 146 ms at 1.8 levels, 44.8k / 627 ms at 19.8 levels; the run's CPU
is 3.35 s on Exposed and 1.96 s on the pilot.)

- **Local variable fast path:** these resolutions cost 0.6 us each, 31 ms in all (0.9% of the
  CPU); a direct path is bounded by that.
- **Member-first:** member hits already stop the walk at their group (the steps are generated
  lazily and `shouldStopAt` cuts the rest); the 6.3 levels are the invoke-receiver tasks that
  kotlinc's tower runs at the same priorities (a property of the same name with `invoke`),
  which a member-first shortcut must run as well to stay exact. Their 8 us are mostly the
  candidates' argument checks.
- **The step machinery:** part 14 skipped 745k empty levels without a measurable change, so an
  empty level costs a few tens of ns; the levels that cost are those that find symbols. The one
  per-level allocation left, the classifier list of `processObjectsByName` (about 0.6M objects
  on Exposed), was moved to the pooled collector: objects 36.90M -> 36.32M, wall and CPU
  unchanged (pilot 3.99 / 3.99 s, Exposed 6.29 / 6.35 s CPU), so it was not kept.

No code change is committed. Go remains at 1.11x (pilot), 1.20x (Exposed) and parity (komga)
against Rust (part 14 table). Every item measured in parts 13-15 is bounded by a few percent of
the CPU, while pilot and Exposed need 11-20%.

## "Faster than Rust", part 16 (Phase 13 part 16): plain hooks and scratch buffers

An architecture audit proposed two structural gaps to Rust: dynamically dispatched type checker
hooks with escaping closures (hypothesis: 3-7% of the wall time), and short-lived maps and slices
where Rust uses `SmallVec` (hypothesis: 6-11%). Both were implemented as separate commits.

**Pillar 2, scratch reuse (725b7991).** The largest short-lived allocations of call resolution
(exact-sized `KESTREL_MEMPROFILE_RATE=512` profile): tower resolvers with their context, task list
and queue (pooled now), the candidate collector's list (two inline slots; dropping candidates
moves to a fresh slice, so a view taken earlier is never overwritten), the atom of an
expression receiver (made once), the injector's list of possible new constraints (its buffer
reused, also across the pooled injector's lives).

**Pillar 1, plain hooks (57a66fdd).** A `TypeCheckerState` records whether its hooks are
`NoHooks`; the hot paths (`CustomIsSubtypeOf`, `AddSubtypeConstraint`, `RunForEquality`,
`RunForkingPoint`, `GetLowerCapturedTypePolicy`) then take its behavior inline, without the
dynamic call and the closures that escaped through it; a single corresponding supertype that
preparing leaves unchanged is not copied. States of constraint systems keep their hooks.

| Cold `kestrel check`, 10 interleaved rounds, medians (load 4-6) | Rust | Before (f89ac31c) | + scratch (725b7991) | + plain hooks (57a66fdd) |
|---|---|---|---|---|
| pilot wall / CPU | 0.36 s / 3.40 s | 0.41 s / 3.99 s | 0.40 s / 3.96 s | **0.41 s / 3.98 s** |
| pilot allocated / objects | | 2,298 MB / 21.13M | 2,312 MB / 20.75M | **2,282 MB / 20.37M** |
| Exposed wall / CPU | 0.51 s / 5.12 s | 0.61 s / 6.38 s | 0.61 s / 6.37 s | **0.61 s / 6.34 s** |
| Exposed allocated / objects | | 3,564 MB / 36.86M | 3,537 MB / 35.37M | **3,525 MB / 35.14M** |
| komga wall / CPU | 0.43 s / 3.83 s | 0.42 s / 4.13 s | 0.41 s / 4.08 s | **0.41 s / 4.09 s** |
| komga allocated / objects | | 3,013 MB / 23.32M | 2,905 MB / 22.14M | **2,989 MB / 22.58M** |

**Result:** objects -3.6 to -4.7%, wall and CPU unchanged within noise: pilot 1.14x, Exposed
1.20x, komga 0.95x Rust. Neither hypothesis holds: allocation volume moved by 1% and object
counts by 4% (part 9: 17% fewer objects bought 3% of the wall time), and the type checker's
dynamic hook calls were a small part of its time (`typesystem` is about 6% of the CPU, the hooks
a fraction of that). Both changes are exact and kept.

## Zero-base plan, P0: measurements, the store chunk race, the oracle

A zero-base review (2026-12-05) planned seven phases, P0-P7: P1 Java class files (one parse,
headers for import checks, no racing builds, members on demand), P2 single-supertype member
scopes and an inheritance summary for the override checkers, P3 the typed lint per file in
the body pipeline, P4 raw HIR released and resolved bodies as overlays on immutable raw HIR
(no `Body.Clone`), P5 directly encoded type variable types, reusable worker arenas and
(gated) region-local inference types, P6 flat inference storage and (gated) a direct call
path, P7 a memory limit that follows the live heap. Every phase must leave the output
byte-identical (`scripts/perf/oracle.sh`), keep the checker suite at FP 3 / FN 2 and pass the
race tests. P0 measures what decides the gated parts and fixes one waste.

**The store chunk race (563522e7).** `sema.store` allocates its 4,096-slot chunks lazily; every
goroutine reaching a new chunk at once allocated one (a `TypeData` chunk is 256 KiB) and all
but the winner of the CompareAndSwap dropped theirs. A leaf mutex now serializes the chunk
allocation; lookups stay lock-free. Cold `kestrel check`, interleaved, medians (wall, CPU, RSS:
10 rounds; allocation: 5 rounds of `KESTREL_MEMSTATS`):

| | pilot before / after | Exposed before / after | komga before / after |
|---|---|---|---|
| wall | 0.41 / 0.40 s | 0.60 / 0.60 s | 0.41 / 0.41 s |
| CPU | 4.00 / 4.00 s | 6.31 / 6.30 s | 4.12 / 4.06 s |
| max RSS | 1,504 / 1,509 MB | 2,274 / 2,238 MB | 1,920 / 1,892 MB |
| allocated | 2,306 / **2,179 MB (-5.5%)** | 3,539 / **3,337 MB (-5.7%)** | 2,974 / **2,818 MB (-5.2%)** |
| objects | 20.62M / 20.59M | 35.15M / 35.12M | 22.42M / 22.42M |

Wall, CPU and RSS are within noise (RSS varies by hundreds of MB between runs).

**Counters (`KESTREL_PERF_COUNTERS=1`, `internal/perfcount`)**, one cold run each (12 threads):

| | pilot | Exposed | komga |
|---|---|---|---|
| types: type variable / stub | 14.7% | 21.9% | 12.4% |
| types containing one (not through a captured type) | 20.2% | 23.4% | 18.6% |
| inference-only types in all (of 377k / 649k / 722k) | 34.9% | **45.3%** | 31.1% |
| captured types | 8.2% | 11.0% | 3.4% |
| resolved bodies / transformers per run | 19,936 / 2,178 | 20,566 / 1,786 | 13,278 / 1,345 |
| bodies in a 15-bit region id space | 60.8% | 62.8% | 40.5% |
| binary Java classes, members never built | 71.5% of 8,088 | 61.8% of 5,461 | 53.6% of 3,238 |
| of those first built by the import checks | 72.9% of 2,590 | 20.0% of 599 | 36.2% of 799 |
| facade class builds lost to a race | 9.0% | 1.5% | 27.4% |
| binary models lost to a race | 45.7% | 6.3% | 30.5% |
| `library.memoMap` builds lost, inclusive time | 5.2%, 13.0% of CPU | 0.6%, 1.9% | 6.7%, 18.1% |
| member scope maps lost, inclusive time | 1.7% + 8.5% of CPU | 0.4% | 2.7% |
| body publications lost | 0 | 0 | 1 |
| regular function calls | 40,858 | 79,453 | 36,264 |
| eligible for the direct call path | 6.9% | 3.4% | 8.5% |
| their resolution and completion, of the CPU | **1.2%** | **0.6%** | **0.9%** |

(Lost times include the nested builds of the lost computation, which other caches may keep:
they bound the waste from above and overlap between rows.)

Decisions from the counters:
- **P6b (direct call path): no.** Its gate is 4% of the CPU; even a free resolution of every
  eligible call saves at most 0.6-1.2%. The calls fail on the resolution mode (an argument
  position, 25-35%), on having no explicit receiver (22-27%) or on the receiver type
  (13-20%). P6 is the flat inference storage alone.
- **P5c (region-local inference types): the type count passes its gate** (Exposed 45% of the
  types are inference-only; the gate is 35%), and the layout must change: one 15-bit region
  id per resolved body uses 61-63% of the ids on pilot and Exposed, so a project 1.6 times
  Exposed (or the private reference project, 15k files) would run out. Region ids must be
  reused, with a generation check of stale ids. `sema/typeid.go` fixes the tag layout of the
  directly encoded types (P5a) and leaves the local layout open.
- **P1 (Java)** targets both the racing builds (komga loses 27-31% of facade classes and
  binary models to races, pilot 46% of binary models) and the member builds that never
  happen for most classes; `library.memoMap` races are as large on pilot and komga and join
  P1's single-flight work.

**Oracle.** `scripts/perf/oracle.sh <out> <base> <candidate> <workload>...` compares a
candidate with a baseline cold (text and checkstyle), runs `verify.sh` on workloads with its
edit target and `determinism.sh` (byte-identical output under GOMAXPROCS 1, 2, 4 and 12,
repeated). P0's own changes (counters off) left pilot byte-identical through `verify.sh`, and
the diagnostics of Exposed and komga equal to the baseline's and between 1 and 12 threads.

## Zero-base plan, P1: Java class builds without races (lazy members measured, not adopted)

**Review fixes of P0 first.** The gate scripts fail on runs that did not complete (exit 0 or 1
and the closing `cache:` line required of both binaries), compare JSON too, and `verify.sh`
restores the edited file on any exit (`edit.py path`); `oracle.sh` adds cached-vs-cold and
`--fix` on copies of the workload (the model rewritten to the copy; never run while it names
the original). The counters write nothing on the hot paths when off (07635a94, 8db3a255).

**Deduplicated builds (e156bf0b, 312d889d, d01706ec).** `internal/flight` deduplicates
concurrent computations of one key: a goroutine needing a value another goroutine is computing
waits for it, unless the wait would close a cycle of waiting goroutines (one process-wide
waits-for graph, shared with the implicit return types of the body phase) or the goroutine
re-enters its own computation; then it computes too, as before. Applied to the binary model of
a located class (a waiter takes the model when its classpath resolves the model's classes the
same way; a build that finds an equal model stored meanwhile returns it instead of keeping its
own copy), the Java facade's class and declaration builds, and the library provider's memoized
lookups. Lost builds (komga): facade 27% -> 0%, binary models 31% -> 0%, declarations 7% ->
0.2%, library lookups 7% -> 1.3%.

Cold `kestrel check`, P0 (72f07856) against P1 (d01706ec), interleaved, medians (wall, CPU, RSS:
10 rounds; allocation: 3 rounds of `KESTREL_MEMSTATS`; live heap: `inuse_space` after the final
GC, MiB as pprof prints it):

| | pilot P0 / P1 | Exposed P0 / P1 | komga P0 / P1 |
|---|---|---|---|
| wall | 0.40 / 0.41 s | 0.60 / 0.60 s | 0.41 / **0.38 s (-7%)** |
| CPU | 3.96 / 3.88 s | 6.27 / 6.31 s | 4.04 / **3.45 s (-15%)** |
| allocated | 2,181 / **2,065 MB (-5%)** | 3,335 / 3,349 MB | 2,816 / **2,214 MB (-21%)** |
| live heap | 451 / **430 MiB (-5%)** | 686 / 690 MiB | 458 / **435 MiB (-5%)** |
| max RSS | 1,645 / 1,724 MB | 2,225 / 2,150 MB | 1,912 / **1,375 MB (-28%)** |

Exposed loads few binary classes concurrently (its races were under 2%) and is unchanged;
pilot's and Exposed's wall, CPU and RSS differences are within noise. Output: text, checkstyle
and JSON of the three projects byte-identical between P0 and P1, between 1 and 12 threads,
and between cold and cached runs.

**Measured, not adopted: binary members decoded on demand** (commit 5e3d7d3b, not merged). Binary class models kept their members undecoded and
decoded them per resolution on first request; a non-allocating signature scanner (equal to the
parser on the JDK's signatures, 10k+ mutations and a fuzz target) and a validation of the
members made a class with malformed members fail to load at the same point as before (33
inconsistency cases agree with the eager build). komga then decodes the members of only 48% of
its binary models, yet allocation stayed equal (the classes that skip decoding are small:
building -122 MB, decoding +125 MB, the owned class file copies +40 MB), wall and CPU did not
move on any project, and komga's live heap grew 437 -> 452 MiB. The counter "members never
built" (54-72% of classes) counts classes, not bytes: the members that cost are those used.

## Zero-base plan, P2: single-supertype member scopes (inheritance summary measured, not adopted)

**Review fixes of P1 first.** `flight.Wait` drops waits-for edges whose event already happened
(a waiter not yet awake no longer makes a later wait look cyclic) and a waiter removes only
its own edge (086da996). `oracle.sh` refuses an output directory inside the workload (real
paths), rewrites the copied model by exact path replacement of both spellings of the workload
and stops when that fails, and checks that a cached run has the cold run's exit code and
analyzes no session again; `verify.sh` fails (exit 3) when it cannot restore the edited file
(d9b0b2f4).

**Single-supertype names (42e4287e).** A class use-site scope with one supertype scope and no
declared member of a name and kind answers with the supertype scope's members (constructors
out, properties before fields), which is what FirTypeIntersectionScopeContext builds for one
scope (no intersection), kept as one slice per name and kind instead of a result per member, a
`membersEntry` and a `propertiesFromSupertypes` per class. `processDirectOverridden` of such a
name is one hop (the member with the supertype scope as base, when the list has it among the
members of that kind: no field, the exact symbol, Stop propagated, nothing otherwise and
nothing before the name was processed, as FIR's caches). A 64-bit mask of the declared names
(the plain declared scope only: synthesized, delegated and JVM-mapped members are not in its
names) skips the declared scope for most inherited names.

Passing the members through without any per-class list was measured first and is slower:
every lookup walked the chain of supertype scopes, and the substitution scopes at its end
again (Exposed: 6% more instructions, CPU 6.28 -> 6.48 s, although the member scope live heap
fell 104 -> 36 MiB); memoizing the end of the chain did not help. One slice per name keeps the
lookup a map hit.

Cold `kestrel check`, P1 (5e45ccc1) against P2 (42e4287e), interleaved, medians (wall, CPU, RSS:
10 rounds; allocation: 3 rounds; live heap and the member scope's flat share of it:
`inuse_space` after the final GC, MiB as pprof prints them):

| | pilot P1 / P2 | Exposed P1 / P2 | komga P1 / P2 |
|---|---|---|---|
| wall | 0.41 / 0.40 s | 0.62 / **0.60 s** | 0.38 / 0.38 s |
| CPU | 3.89 / 3.84 s | 6.40 / **6.25 s (-2%)** | 3.46 / 3.47 s |
| allocated | 2,067 / 2,042 MB | 3,334 / **3,247 MB (-3%)** | 2,220 / 2,210 MB |
| live heap | 432 / 424 MiB | 690 / **645 MiB (-7%)** | 425 / 427 MiB |
| member scope live (flat) | 46.0 / 42.8 MiB | 102.7 / **62.3 MiB (-39%)** | 9.9 / 8.4 MiB |
| max RSS | 1,792 / 1,618 MB | 2,262 / 2,128 MB | 1,456 / 1,408 MB |

RSS and the pilot/komga differences are within noise. Output (text and JSON of the three
projects) is byte-identical to P1's, at 1 and 12 threads; the checker suite stays at FP 3 / FN 2.

**Measured, not adopted: an inheritance summary for the not-implemented check** (commit
822b40a1, not merged). FirNotImplementedOverrideChecker reports only on names with a
delegated, intersection-override or abstract member, so it looked only at the names a class
declares, names reaching it from two or more supertype scopes and names its supertype scopes
have such members of (a summary per supertype scope); `KESTREL_VERIFY_SCOPE_SUMMARY=1` ran both
scans and found no difference on the checker suite and the three projects at 1 and 12
threads. It gains nothing (Exposed CPU 6.25 -> 6.27 s, 0.5B more instructions; pilot 3.82 ->
3.88 s): the multiple-defaults and implementation-mismatch checkers walk every name of every
class anyway, so the scope work the summary skips is done all the same, and the summaries add
their scans. A member that a class inherits through a substitution of a concrete-looking
intersection override (`abstract class G<T> : A(), I` with `A.f` abstract and `I.f` a default;
`class S : G<String>()`) is a substitution override there and reports nothing, with or without
the summary; whether kotlinc reports ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED on `S` is not
checked yet.

## Zero-base plan, P3: typed lint in the body pipeline, snapshot-checked caching

**Review fix of P2 first (42171f1a).** `oracle.sh` never runs `--fix` on a copy that reaches
outside itself: a symbolic link whose target is outside the copy, or a source, project, base,
baseline or config path of the rewritten model outside it, stops the step.

**Typed lint per file in the pipeline (179dd20b, c4f2002a).** The uncached files of the
type-resolution lint groups are linted by the body worker right after their checkers
(RunPipelined's after), with the same `lintFile` and semantic model as `runLint`, which takes
those results instead of linting the files after the phase; `--fix` keeps the sequential lint
(a group lints the text earlier groups rewrote). A path resolved in several sessions is linted
with the semantic model `typedAnalysis.file` chooses, as before. The semantic model's reads of
another file's bodies (InspectDeclaration for the coroutine rule, other files' lambdas) wait
for that file (`AwaitFile`), as the checkers' cross-file reads do, so the cross-file rule needs
no separate summary: the reads see what they saw after the phase. A file linted in several
groups shares one semantic model; its node tables (the dense slot arrays of `New`) go back to
a pool, zeroed, when the file is done (zeroed on release rather than stamped with an epoch:
the clear costs what the allocation's zeroing did, and reads stay one load). The lint workers
of the pipeline are dropped with it at the end of the phase (in a `sync.Pool`, their scratch
kept the last file's semantic model, and through it the analysis, alive through the final
GC of a heap profile).

**Snapshot-checked caching.** A file read for the analysis (`Load`) or the lint
(`groupSources`) whose content is not the content its fingerprint was computed of (it changed
during the run) is reported; no type-check result of the run, and no lint result of the file,
is cached. Cache hits read nothing more than before: the warm path is unchanged.

Cold and warm `kestrel check`, P2 (1945bbb5) against P3 (c4f2002a), interleaved, medians (cold
wall, CPU, RSS: 10 rounds; unchanged, body and signature edits: 10 rounds; allocation: 3
rounds; live heap: `inuse_space` after the final GC):

| | pilot P2 / P3 | Exposed P2 / P3 | komga P2 / P3 |
|---|---|---|---|
| cold wall | 0.40 / 0.41 s | 0.60 / 0.61 s | 0.40 / 0.39 s |
| cold CPU | 3.82 / 3.83 s | 6.34 / 6.32 s | 3.56 / 3.50 s |
| allocated | 2,047 / **2,008 MB (-2%)** | 3,268 / **3,221 MB (-1.5%)** | 2,208 / 2,209 MB |
| live heap | 437 / 431 MiB | 638 / 659 MiB | 420 / 420 MiB |
| max RSS | 1,730 / 1,723 MB | 2,132 / 2,096 MB | 1,544 / 1,442 MB |
| unchanged (warm) | 0.01 / 0.01 s | 0.01 / 0.01 s | 0.00 / 0.00 s |
| body edit / signature edit | 0.06 / 0.05 s, 0.39 / 0.39 s | | |

The lint stage after the phase goes from 37-41 ms to under 1 ms and the body phase grows by
about as much (the phase was already using every core): wall time and CPU are unchanged
within noise; allocation falls by the semantic models' node tables. Exposed's live heap is
higher by the pooled node tables (about 12 MiB: pointer-free, at most one set per worker)
and noise. The point of P3 is the order it establishes: a file's bodies are no longer read
after its worker is done but through AwaitFile, which P4 needs to release them. Output
identical to P2 (oracle on the three projects: cold text, checkstyle and JSON, cached runs,
`--fix` on copies, GOMAXPROCS 1, 2, 4 and 12; `verify.sh`'s edit sequence on pilot).

## Zero-base plan, P4 part 1: releasing function bodies (PR-4a); `Body.Clone` measured, kept

**Review fixes of P3 first.** `oracle.sh` checks the copy's links before it removes the cache
or rewrites the model (6c8f357d). A pipelined lint result is taken only when the final analysis
chooses the file it was linted with (a failure of the same path in another session, known only
at the end, makes `runLint` lint it without a semantic model), and releasing a semantic model
releases the models of the other files it inspected (46d37f2b).

**PR-4a (824de322).** In the pipelined check, once a file's checkers and typed lint ran, its
function, constructor and anonymous initializer bodies, raw and resolved, are released. The
bodies other files read later stay (the pin list): property initializers and delegates (the
constant evaluator and the initializer kinds of `evaluator.go`, also of non-const
properties), accessors (the backing field check of `batch14.go`), parameter defaults,
annotation arguments, enum entries, field initializers, and the bodies of functions with a
legacy contract (read by `contractsource.go`). `dfa/assignments.go:266` reads the file being
resolved, never a released one. Residency is a state machine under the file's lock
(resident, retiring, released) with leases (`AcquireBody`); a released body read again panics
(`hir.File.Body`, `Phase.Resolved`, `FileResults`), so an unknown reader ends the run with an
internal error (exit 2) instead of a wrong result. No release with `--fix` (its typed lint runs
after the phase) or when an active rule reads other files' bodies
(`SuspendFunWithCoroutineScopeReceiver`, through InspectDeclaration). `KESTREL_DISABLE_BODY_EVICT=1`
keeps every body: outputs equal on the three projects at 1 and 12 threads. A test runs the
cross-file readers (constant evaluation and annotation arguments, initializer kinds, defaults,
contracts, an implicit-type cycle) after the file defining them was released, and fails (a
panic) when a body they read is not pinned (checked by unpinning the property initializers).
The checker suite does not go through the pipelined check, so it does not exercise the release.

Cold `kestrel check`, P3 (6d641032) against PR-4a (824de322), interleaved, medians (wall, CPU, RSS:
10 rounds; allocation: 3 rounds; live heap and the flat share of `internal/hir` and
`resolve/body` in it: `inuse_space` after the final GC, MiB as pprof prints them):

| | pilot P3 / PR-4a | Exposed P3 / PR-4a | komga P3 / PR-4a |
|---|---|---|---|
| wall | 0.40 / 0.40 s | 0.59 / 0.60 s | 0.39 / 0.39 s |
| CPU | 3.87 / 3.79 s | 6.21 / 6.24 s | 3.50 / 3.49 s |
| allocated | 2,007 / 2,008 MB | 3,188 / 3,216 MB | 2,212 / 2,213 MB |
| live heap | 436 / **364 MiB (-16%)** | 655 / **513 MiB (-22%)** | 423 / **371 MiB (-12%)** |
| body live (flat) | 110 / **48 MiB** | 207 / **67 MiB (-68%)** | 88 / **28 MiB** |
| max RSS | 1,710 / 1,644 MB | 2,027 / 2,061 MB | 1,482 / 1,435 MB |

Peak RSS does not move: under the batch GC policy it follows the allocation since the last GC
(part P0), not the live heap; P7's memory limit is what turns the smaller live heap into a
smaller RSS.

**`Body.Clone` after PR-4a (PR-4b not adopted).** With the function bodies released per file, the
clones of `WithPrivateBody` are 70 MB of Exposed's 3.1 GB allocation (2.25%), 2.1% of the
objects and 5.9 MiB (1.1%) of the live heap: the ceiling of replacing them with overlays, under
the 3% of cold time below which STATUS.md does not pursue micro-optimizations. An overlay has
to route every write of the transformer to a node payload (358 `Kind` accesses, no
read/write split today) through copy-on-write, or a write lands on raw HIR that concurrent
resolutions and the pinned readers share. Not adopted: PR-4a already brought the body live
heap well under the plan's goal (Exposed 207 -> 67 MiB against <= 95 MiB), and what is left
does not justify the risk.

## Zero-base plan, P5 part 1: encoded type variable types (PR-5a), worker arenas (PR-5b)

**Review fixes of P4 part 1 first.** Every path that reads a file's releasable bodies holds a
lease while it reads: the producers `ResolveFile` and `ResolveDesignated` (an evicted file is
done, so a designated resolution of it has nothing to do), and semantic models from `New`
to `Release`, so `TryEvict` never releases under a reader. `Publish` panics on a released
cell instead of returning the sentinel, and a pipelined file is marked done before it is
queued for its `after` (e5b0477f). `oracle.sh` copies the real workload path and refuses a
copy that is itself a link: `cp -R` of a workload path that is a link made the copy a link to
the workload, so `--fix` would have rewritten the workload (69218c64).

**PR-5a (00f9597e, 95dfd737).** Type variable and stub types without attributes are encoded
in the id: tag 0x1 `[0001][nullability:2][type variable:26]`, tag 0x2
`[0010][stub kind:2][nullability:2][type variable:24]`. `Intern` encodes every encodable spec
and panics if one reaches the table (canonical: id equality stays type equality); larger
variables and types with attributes are interned as before (tested at the range boundary).
`Kind`, `TypeVar`, `Stub`, `Nullability`, `Attrs` and `IsMarkedNullable` read an encoded id
without the table. `Data` of an encoded id is a fresh immutable copy and `Value` a copy by
value; the hot type utilities check the tag first, which brought the copies down to 6k-36k
per run (from 7.8M on Exposed). `TypeBoolMemo` computes the value of an encoded id instead of
indexing its store with it. `Data` is no longer inlined (cost 120 > 80).

**PR-5b (25651bb0, d8ff9590).** `slab.Slab` has `Mark`/`Reset`: a reset frees the objects
handed out since the mark and reuses their chunks (slots with pointers cleared on reset,
pointer-free slots on `New`), keeping at most 256 KiB of chunks per slab. A transformer takes
a set of arenas (`calls.Arena` with its `inference.Arena`, the DFA flow slab) from a free
list, resets it after each top-level declaration of its file and when it is done, and puts
it back; the free list is dropped after the body phase. Contract: no pointer into the arenas
survives a reset. The only reference a published body held (the call diagnostic of an error
reference, read only while its body is resolved) is dropped by `Publish`; the transformer's
own state dies with it. `KESTREL_ARENA_POISON=1` clears freed objects and never reuses their
memory; `KESTREL_DISABLE_ARENA_REUSE=1` gives fresh arenas, never reset. `TestArenaPoisonMatches`
compares poisoned reuse with no reuse. Resetting during call completion makes it fail and
makes the conformance suite crash 2,492 tests under poison, so the check catches stale use.
The released design is unchanged under poison on the conformance suite (9,145 tests, FP 3 /
FN 2) and on the three oracle workloads without a JDK (49k-507k lines of diagnostics,
byte-identical). `oracle.sh` passes on the three workloads against 2e81c3af with a JDK.

Cold `kestrel check`, before this part (P4 part 1, 2e81c3af) against d8ff9590, interleaved, medians
(wall, CPU, RSS: 10 rounds; allocation and objects: 3 rounds; live heap: `inuse_space` after
the final GC):

| | pilot before / after | Exposed before / after | komga before / after |
|---|---|---|---|
| wall | 0.41 / 0.39 s | 0.59 / 0.60 s | 0.38 / 0.39 s |
| CPU | 3.87 / 3.74 s | 6.25 / 6.26 s | 3.46 / 3.54 s (+2.3%) |
| allocated | 2,008 / **1,716 MB (-15%)** | 3,188 / **2,769 MB (-13%)** | 2,206 / **2,027 MB (-8%)** |
| objects | 19.36 / 19.28 M | 32.76 / 32.73 M | 18.05 / 18.02 M |
| live heap | 368 / 368 MiB | 507 / 480 MiB (-5%) | 357 / 356 MiB |
| max RSS | 1,752 / **1,490 MB (-15%)** | 2,126 / **1,888 MB (-11%)** | 1,392 / 1,322 MB (-5%) |

Step by step (10 rounds, CPU / allocation): the review fixes change nothing; PR-5a alone moves
CPU by +0-2% with allocation and live heap flat or slightly lower (the type table shrinks, but
it is 64 B per type); PR-5b takes the allocation down (calls, systems and flows were about 20%
of it) and with it the peak RSS (which follows the allocation since the last GC under
`GOGC=400`). The retired instructions of `/usr/bin/time` moved +1.6 to +4% for PR-5a, but
varied by up to 5% between runs of one binary under the load of this machine, too much to
pin down komga's +2.3% CPU.

**PR-5c measured (type census, `KESTREL_PERF_COUNTERS=1`).** Encoding took the type variable and
stub types out of the global table: pilot 336k -> 213k types, Exposed 606k -> 456k, komga 547k
-> 374k (-37%, -25%, -32%; 1k of attribute-carrying ones stay). What is left for an
inference-local table is the types that contain a type variable: 98,759 (46.5%, about
6.0 MiB of `TypeData` plus their argument slabs) on pilot, 161,080 (35.3%, 9.8 MiB) on Exposed,
147,835 (39.5%, 9.0 MiB) on komga. The global table never shrinks, so this is live heap of
the whole run, but at most 2% of the live heap; region-local ids would also need every
memo keyed by type to handle them.

## Zero-base plan, P6a and P7 (the last phases), and the plan's result

**Review fixes of P5 part 1 first.** A file whose resolution failed was released too, and a
designated resolution of it then returned without resolving: such files keep their bodies
(67f3b064). A type variable or stub type is encoded only when the id holds its whole
interning key: a spec with `ErrNullable` or, for a type variable, `ForSubtyping` set stays in
the table (acdb0fef). A poisoned `Reset` cleared the dropped chunk headers it left in the
backing array, and after the per-declaration reset the graph's nodes created by the
declaration no longer point to their freed flows (`ForgetFlows`: a later read panics as
uninitialized; the conformance suite is unchanged with and without poison) (d462635f).

**P6a measured, not adopted (branch `agatan/p6a-inference-arenas-measured`, e579f230).** The
allocation profile at d462635f (Exposed, 2.6 GB) shows little left in the inference storage
itself: the maps and small slices of `System` and `Storage` do not register (the ordered maps
are already linear below 8 keys), and the flat allocation of `internal/resolve/inference` is
about 60 MB. The largest per-call heap allocations of calls and inference were moved to the
transformer's arenas (the atoms of `createRawAtomForExpr`, `ResolvedCallWrite`, the `CallInfo`
copies of implicit invoke receivers, `DependencyProvider`), and the constraints grouped by
contained type variable became one ordered list instead of a map of slices (order unit
tested; unchanged under poison). 10 rounds against d462635f: CPU 3.71 / 3.73 s (pilot),
6.34 / 6.32 s (Exposed), 3.56 / 3.55 s (komga), wall equal, allocation -0.6% / -1.2% / 0%,
objects -0.4%. No wall or CPU gain, so it is kept off the main line as the plan asks.

**P7 (2371702e).** The batch GC policy was GOGC 400 with a memory limit of half the available
memory, which a check never reaches: between collections the heap grew to 5x its live size,
and that was the peak RSS. The limit now follows the live heap after every collection,
`GOMEMLIMIT = min(maxCap, max(minCap, k x live))` (`/gc/heap/live:bytes`, read on a finalizer
sentinel re-armed per cycle; maxCap stays half the physical or cgroup memory), and GOGC
decides below it. `KESTREL_GCPOLICY=gogc=,k=,min=` sets the parameters for measurement, and
`KESTREL_MEMSTATS` prints the runtime's memory (peak HeapInuse at the end of a collection,
HeapSys and HeapReleased at exit).

Pareto sweep: GOGC 200 / 400 / 800 x k off / 1.5 / 2 / 3 / 4 x minCap 256 MiB / 512 MiB / 1
GiB (39 points), 10 interleaved cold rounds each on the three workloads, against the policy
before (GOGC 400, k off). Wall is the interquartile mean (the median moves in steps of 10 ms,
2.5% of a 0.4 s run), RSS the median; HeapInuse is the median peak:

| GOGC, k, minCap | wall pilot / Exposed / komga | peak RSS pilot / Exposed / komga | HeapInuse (MB) |
|---|---|---|---|
| 400, off (before) | 0 / 0 / 0 | 1,478 / 1,955 / 1,549 MB | 1,399 / 1,766 / 1,311 |
| 800, off | -1.7 / -0.5 / -3.7% | +2 / +37 / +18% | 1,420 / 2,564 / 1,739 |
| 400, 4, 512 MiB | 0.0 / +2.2 / -0.8% | -24 / +2 / -4% | 1,046 / 1,831 / 1,378 |
| **800, 3, 1 GiB** | **+1.2 / +1.9 / 0.0%** | **-28 / -15 / -16%** | 975 / 1,530 / 1,116 |
| 400, 3, 1 GiB | +2.5 / +3.6 / -0.4% | -26 / -15 / -15% | 1,004 / 1,534 / 1,172 |
| 400, 3, 512 MiB | +2.5 / +3.8 / -0.4% | -23 / -16 / -19% | 1,037 / 1,476 / 1,090 |
| 400, 2, 512 MiB | +7.9 / +9.3 / +7.1% | -37 / -29 / -30% | 859 / 1,252 / 942 |
| 400, 1.5, 512 MiB | +26 / +36 / +24% | -45 / -44 / -46% | 731 / 974 / 723 |

HeapReleased stays at 4-8 MB except at k 1.5 (up to 70 MB): the limit makes the collector
run earlier, it does not return much memory. The lowest RSS under 2% more wall on all three
is GOGC 800, k 3, minCap 1 GiB; 10 confirmation rounds against the policy before gave wall
+1.2 / +1.3 / +2.1% (IQR 0.01-0.02 s) and RSS -27 / -20 / -6% (pilot median 1,467 -> 1,079 MB
IQR 35 -> 31, Exposed 2,027 -> 1,619 MB IQR 268 -> 69, komga 1,411 -> 1,322 MB IQR 162 -> 74),
HeapSys 1,393 -> 1,009 / 1,932 -> 1,532 / 1,324 -> 1,234 MB. Over both runs: wall +1.2 / +1.6
/ +1.1%, RSS -27 / -18 / -11%. Its neighbour GOGC 400, k 3, 1 GiB averaged +2.1% and +2.2%
on two workloads.

**The plan's result: 5a1d93c5 against 2371702e.** Cold `kestrel check`, interleaved, medians (wall,
CPU, RSS, warm: 10 rounds; allocation and objects: 3 rounds; live heap: `inuse_space` after the
final GC; warm: the cache of the same binary, nothing edited, and the body edit of detekt-api
`Rule.kt`), with a JDK; `oracle.sh` passes between the two:

| | pilot before / after | Exposed before / after | komga before / after |
|---|---|---|---|
| wall | 0.41 / 0.41 s | 0.60 / 0.62 s (+3%) | 0.41 / 0.40 s |
| CPU | 4.01 / **3.87 s (-3%)** | 6.35 / 6.55 s (+3%) | 4.09 / **3.71 s (-9%)** |
| allocated | 2,304 / **1,721 MB (-25%)** | 3,544 / **2,768 MB (-22%)** | 2,995 / **2,029 MB (-32%)** |
| objects | 20.60 / 19.30 M | 35.16 / 32.74 M | 22.58 / 18.01 M |
| live heap | 458 / **369 MiB (-19%)** | 686 / **488 MiB (-29%)** | 457 / **349 MiB (-24%)** |
| peak RSS | 1,521 / **1,083 MB (-29%)** | 2,372 / **1,645 MB (-31%)** | 1,968 / **1,327 MB (-33%)** |
| warm, unchanged | 0.01 / 0.01 s, 49 / 50 MB | 0.01 / 0.01 s, 55 / 53 MB | 0.00 / 0.00 s, 37 / 37 MB |
| warm, body edit | 0.05 / 0.05 s, CPU 0.14 / 0.12 s | | |

Memory came down by a quarter to a third on every measure. Wall time did not: the run is
about 0.4-0.6 s and its parallel part was not what the plan's phases removed (CPU moved -9%
to +3%); P7 spends +1-2% of it on the lower RSS. The committed targets of the plan
(neon_consensus_v3 section 3: wall 0.31-0.51 s, live heap 220-400 MiB, peak RSS 600-1,000 MB)
are not met on any workload: live heap 349-488 MiB and peak RSS 1,083-1,645 MB remain above
them, and wall time is where it was.

## Wave 2, W0 (gate measurements) and W1a (`TypeId.Data` inlines again)

Wave 2 cuts instructions and algorithmic work for wall time (plan: W0 measures, then W1-W6 by
their gates). W0 adds the counters below (4b597bed, all behind `KESTREL_PERF_COUNTERS`; timers of
functions called millions of times sample 1/64 of the calls, scaled, with the clock reads' own
time taken off; times are inclusive, so they bound a pillar's gain from above). Counter runs are
slower than plain runs; the shares are of their own process CPU.

**Where the Wave 1 instructions went (W0-h, 1 thread, `GOMAXPROCS=1`, medians of 3, retired
instructions of `/usr/bin/time -l`, against eb455b67 with the W0 counters off):**

| change | pilot | Exposed | komga |
|---|---|---|---|
| P7 GC policy (against `KESTREL_GCPOLICY=gogc=400,k=0`) | +2.1% instr, +2.5% CPU | +4.8%, +4.6% | +5.5%, +3.8% |
| P5b arena reuse (against `KESTREL_DISABLE_ARENA_REUSE=1`) | +1.0%, 0.0% | -0.7%, -1.1% | -1.2%, -2.2% |
| PR-5a (69218c64 against 00f9597e, binaries of P5) | +6.4% instr | +5.6% | +5.3% |

PR-5a is the largest share (most of it the calls to the no longer inlined `Data`), then P7's
collections (its 12-thread wall cost was +1-2%: at 1 thread the extra marking is not hidden by
idle cores); P5b is neutral to slightly positive.

**Gate counters (12 threads):**

| counter | pilot | Exposed | komga |
|---|---|---|---|
| body phase utilization (busy / wall x 12 workers) | 99.1% | 98.0% | 97.5% |
| tail: from the first idle worker to the end | 4.2 ms | 18.6 ms | 5.2 ms |
| longest work item (a file's resolution or after) | 56 ms | 99 ms | 233 ms |
| invoke receiver task runs (W2c) | 3.5% CPU | 4.6% | 7.7% |
| ... tasks finding nothing | 99.98% | 99.97% | 100.00% |
| ExpandTypeAlias: lookups / aliases | 6.6M / 0.02% | 12.9M / 0.01% | 6.4M / 0.01% |
| ... memoized non-alias lookups (W1b bit set) | 7.2% CPU | 7.4% | 6.5% |
| isHidden overridden walks (W2b) | 0.5% (1 hidden) | 0.7% (0) | 1.1% (0) |
| shouldSkip subtype checks (W3b) | 0.9% | 1.2% | 0.5% |
| certainArgumentMismatch (W3b) | 3.2% | 1.3% | 3.1% |
| GetCorrespondingSupertypes (W3a) | 1.6% | 3.5% | 2.1% |
| inheritance checkers (W4b: notImplementedOverride, implementationMismatch, propertyHidesJavaField, badInheritedJavaSignatures) | 1.9% | 6.6% | < 0.5% |
| 7 expression checkers of W4c (optIn, deprecation, missingDependency x2, contextParameter, arrayOfNothing, upperBoundViolated) | ~3.1% | ~5.4% | ~3.0% |
| CheckImports phase wall (W5a) | 36.7 ms | 11.4 ms | 44.7 ms |
| ... build time of its classes whose members are never built (W5 header-only) | 38.8 ms CPU (0.95%) | 3.0 ms (0.04%) | 12.3 ms (0.31%) |
| straight-line bodies (W6): of bodies / of expressions | 88.9% / 68.9% | 72.3% / 13.1% | 86.5% / 20.1% |
| W1b tags in the type table: 0x3 / 0x4 / 0x5 / 0x6 / 0x7 | 1.7 / 0.6 / 25.5 / 20.0 / 4.0% | 1.1 / 0.4 / 45.2 / 10.1 / 8.4% | 1.0 / 0.6 / 21.4 / 18.3 / 9.3% |

The body phase is CPU-bound: the workers are busy 97.5-99% of its wall time and the tail after
the first idle worker is 4-19 ms. Body CPU savings therefore shorten its wall time about in
proportion, and a scheduling pillar (W7) has nothing to take. The time outside the body
phase (about 100 ms: fingerprints and parse, header phases, the CheckImports barrier, the
model and the cache) is the other lever. ExpandTypeAlias is asked 6-13 million times a run and
finds an alias in 0.01-0.02% of them; the memoized lookups alone are 6.5-7.4% of the CPU.

**Go / No-Go from W0:**

| pillar | gate | verdict |
|---|---|---|
| W1b (tags, not-an-alias bit set, dense memo, direct interning) | none | **Go** (bit set: up to 6.5-7.4% CPU) |
| W2a (callHost side table) | none | **Go** |
| W2b (isHidden prefilter) | none | **Go**, small (0.5-1.1%) |
| W2c (function and invoke in one walk) | invoke tasks >= 2.5% CPU | **Go** (3.5-7.7%, 99.97-100% find nothing) |
| W3 (hierarchy index, shouldSkip, certainArgumentMismatch, injector) | none | **Go** (3.6-7.9% inclusive) |
| W4a (ExprKind switch) | none | **Go** |
| W4b (shared inheritance summary) | checker-only scopes >= 2.0% | **Go for Exposed** (6.6%); pilot 1.9%, komga < 0.5% |
| W4c (negative summaries) | skippable >= 1.5% | **Go, conditional**: the 7 checkers take 3.0-5.4%; their skip rate is measured when the summaries are defined |
| W5a (CheckImports barrier) | >= 10 ms wall | **Go for pilot and komga** (36.7 / 44.7 ms phases); Exposed 11.4 ms |
| W5 header-only CheckImports | unused classes > 3% wall | **No-Go** (0.04-0.95% CPU) |
| W6 (straight-line DFA) | >= 2.0% CPU | **No-Go**: the straight-line bodies hold 13-20% of the expressions on Exposed and komga (68.9% on pilot, where at the DFA's 3-5% share it would reach about 2%) |
| W7 (critical path, scheduling) | tail dominates | **No-Go** (utilization 97.5-99%) |

**W1a (09e92b93).** `TypeId.Data` reads the chunk directory of the type table and calls nothing
(inline cost 22, was 120). A directly encoded id indexes past the directory and panics instead
of reading another type. The 30 call sites that passed encoded ids were found by logging every
such call over the test suite, the conformance suite and the three workloads (with and without
the counters), and they read them through `Value`. `Kind` (41), `Attrs` (70),
`IsMarkedNullable` (76), `LowerBoundIfFlexible`/`UpperBoundIfFlexible` (55) and
`typesystem.FlexibleBounds` (62) inline again (`TestHotAccessorsInline`).

eb455b67 against W1a, 10 interleaved cold rounds (wall, CPU, RSS: interquartile means), 3 rounds
each of 1 thread and of `KESTREL_MEMSTATS`; `oracle.sh` passes between the two:

| | pilot | Exposed | komga |
|---|---|---|---|
| wall | 0.407 / **0.395 s (-2.9%)** | 0.618 / **0.605 s (-2.2%)** | 0.403 / **0.385 s (-4.5%)** |
| CPU | 3.83 / 3.77 s (-1.6%) | 6.51 / 6.44 s (-1.1%) | 3.67 / 3.54 s (-3.6%) |
| instructions, 1 thread | 39.49 / **38.02 G (-3.7%)** | 64.27 / **61.81 G (-3.8%)** | 34.91 / 34.35 G (-1.6%) |
| IPC, 1 thread | 4.10 / 4.05 | 3.91 / 3.86 | 4.17 / 4.09 |
| instructions, 12 threads | 39.21 / 38.05 G | 64.14 / 60.84 G | 35.44 / 35.04 G |
| allocated | 1,723 / 1,719 MB | 2,765 / 2,768 MB | 2,027 / 2,033 MB |
| peak RSS | 1,093 / 1,088 MB | 1,653 / 1,650 MB | 1,321 / 1,337 MB |

## Wave 2, batch 1: W1a review fix, W1b (type ids and class lookups), W2 (call resolution)

**Review fix of W1a (97a11f4c).** Logging the calls that reached `TypeId.Data` with an
encoded id found only the paths the runs took. Every `TypeId.Data` call site in the packages
that see inference types (typesystem, inference, calls, dfa, memberscope, body, checkers,
semantic; found by compiling with `Data` renamed) reads `Value` now. The exceptions are
functions that test the tag first and reads of `Error`, `Types` or `Original` after a kind
check. Among the converted sites are `ConeEquals`, `ClassIdOfType`, `UnwrapLowerBound` and the
primitive checks; `TestUtilitiesTakeDirectlyEncodedTypes` runs the type utilities on encoded
types. 1-thread instructions moved -0.15% to +0.41%.

**W1b.**
- *Alias bits (1e9db41e).* A session keeps two bits per class id (unknown, not an alias, an
  alias), mirroring its memoized class lookup and cleared with it. `ExpandTypeAlias` answers a
  non-alias with two loads: 1-thread instructions -1.9 / -2.7 / -2.9%.
- *Dense class memo (f1ee69a1).* The class lookups of a session (7.5M per Exposed run) are
  memoized by id in 1,024-slot chunks instead of an open-addressing table: -0.8 / -0.6 / -2.4%.
- *Tags 0x3-0x7 (464ec53b).* Interned rigid class types (without or with arguments, nullable
  or not) and non-nullable type parameter types whose key has no other field are tagged, and
  `Kind`, `Attrs`, `IsMarkedNullable`, the flexible bounds and `TypeArguments` read them from
  the id. `IsGlobal` (26 sites, meaning "not directly encoded") became `IsDirect` and
  `HasTableSlot`, and every use of an id as a table index goes through `Index`. `Data` still
  panics on an encoded id (`indexMasks`). `Value` no longer inlines (cost 86). Result: -1.3% /
  -1.2%, and komga's median of 8 runs 33.82 -> 32.93 G (-2.6%). Komga's 1-thread runs fall into
  two groups about 1.2 G apart, so its 3-run medians are unreliable.
- *Measured, not adopted* (side branches):
  - Direct interning of class types without arguments and of type parameter types by id
    (`agatan/w1b-direct-interning-measured`): -0.18 / -0.14 / -0.59%.
  - Ground flags for `IsProperType` and the type parameter substitution
    (`agatan/w1b-ground-flags-measured`): -0.20 / +0.01 / +0.41%.

**W2.**
- *W2a (c2fc9a7e).* The resolved qualifier and the pending candidate of an expression live in
  a slice indexed by the dense expression ref, not in two maps.
- *W2b (f43e6cd2).* The members that can hide a call (a hidden JDK status, or a special
  builtin copy hidden to overcome a signature clash) record their name in a bit set before
  they are handed out. A candidate whose name is not in it skips the overridden walk; its own
  status and the synthetic property deprecation are checked as before.
- *W2c (a9078eb7).* An invoke receiver task (a variable, property, field or classifier named as
  the called function) is made only if some scope its towers walk may have such a
  declaration. The scopes checked are:
  - the local scopes holding the name, and context parameters;
  - the importing and package scopes, for a top-level property or class (members of imported
    classes count as possible);
  - static scopes, and the member scopes of the implicit and explicit receivers by their names
    (functions included), together with the getters of a synthetic property;
  - a dynamic scope, which always answers yes.

  Qualifier receivers keep their tasks. `KESTREL_VERIFY_TOWER_FUSION=1` makes the predicted tasks
  anyway and panics if one finds something; none did over the test suite, the conformance
  suite and the three workloads. Exposed went from 132k to 104k invoke tasks.
- *Measured, not adopted (W2c):* asking the receiver's member scope for properties of the
  name (not only its names) cut the tasks to 55k but cost more than it saved (-0.9% / -0.6%
  against -1.7% / -1.5%).

10 interleaved cold rounds (wall, CPU: interquartile means; RSS: median), 5 rounds at 1
thread, 3 rounds of `KESTREL_MEMSTATS`, one live heap profile; fc3e2cc3 (W1a) -> 464ec53b (W1b) ->
a9078eb7 (W2). `oracle.sh` passes between fc3e2cc3 and a9078eb7:

| | pilot | Exposed | komga |
|---|---|---|---|
| wall | 0.395 / 0.397 / **0.385 s (-2.5%)** | 0.615 / 0.600 / **0.598 s (-2.7%)** | 0.393 / 0.388 / 0.388 s (-1.3%) |
| CPU | 3.81 / 3.81 / **3.68 s (-3.4%)** | 6.51 / 6.35 / **6.32 s (-2.9%)** | 3.57 / 3.58 / 3.53 s (-1.0%) |
| instructions, 1 thread | 38.09 / 36.88 / **36.24 G (-4.9%)** | 61.85 / 59.51 / **58.20 G (-5.9%)** | 34.54 / 33.56 / **31.62 G (-8.4%)** |
| IPC, 1 thread | 4.05 / 3.99 / 3.98 | 3.87 / 3.78 / 3.74 | 4.11 / 3.96 / 3.98 |
| allocated | 1,721 / 1,736 / 1,726 MB | 2,760 / 2,778 / 2,766 MB | 2,026 / 2,023 / 2,023 MB |
| objects | 19.29 / 19.30 / 18.95 M | 32.69 / 32.72 / 31.86 M | 18.01 / 18.01 / 17.53 M |
| live heap | 363 / 384 / 384 MiB | 463 / 465 / 489 MiB | 343 / 344 / 355 MiB |
| peak RSS | 1,125 / 1,134 / 1,075 MB | 1,654 / 1,671 / 1,649 MB | 1,346 / 1,362 / 1,352 MB |

Instructions fall more than time: IPC fell with them, as the instructions removed were cheap
ones (hits in memo tables and name sets). The live heap is 3-6% higher. That figure comes from one
profile per binary, and the dense memo's own A/B put it at -7 to +8 MiB, so the cause is not
established.

## Wave 2, batch 2: W2c review fixes, W3 (supertypes, hooks), W4 (checkers)

**W2c review fixes.**
- *a13d71e5.* `KESTREL_VERIFY_TOWER_FUSION` checks the collector state before successful
  candidates and forwarded diagnostics are cleared: a predicted-empty task that consumed any
  candidate panics.
- *b8078018.* The explicit receiver probe also asks the original type's scope of a stable smart
  cast (`x is Mark` with `x: Inv` keeps `Inv.foo` reachable). This is tested in
  `internal/check/invokeprobe_test.go`.
- *0bc224a2.* Reserved tags 0x8-0xF have no table slot: `HasTableSlot` is a tag set, and
  `Index` and `Value` mask by tag.

**W3.**
- *W3a/W3b (a09b5200).* The corresponding supertypes cache is lock-free (a chunked directory,
  first entry wins) and keeps the superclass set of each class. `Superclasses`,
  `HasSuperclass` and `StarProjectedSubtypeByHierarchy` answer the argument-mismatch fast
  reject and `shouldSkipCandidateWithInconsistentExtensionReceiver` without a subtype check.
  An alias on the right-hand side is never decided: `Alias<T> = Pair<String, T>` keeps `String`
  under star projection, so it falls back to the checker. `TestStarProjectedSubtypeByHierarchy`
  covers that case, including `Pair<Int, Int>` against `Alias<*>`.
  `KESTREL_VERIFY_HIERARCHY=1` compares every decided answer with the old path; there were no
  mismatches over the tests, the conformance suite and the three workloads. 1-thread
  instructions: -1.20 / -1.70 / -2.68%.
- *W3c, measured, not adopted (`agatan/w3c-devirt-parked`).* `NoHooks` calls were already
  devirtualized (`plainHooks`). Of the injector's hooks, `RunForEquality` and
  `CustomIsSubtypeOf` are no-ops in both implementations. Removing them from the interface
  changed instructions by +0.13 / +0.16 / -2.67% (komga is bimodal). `AddSubtypeConstraint`,
  `GetLowerCapturedTypePolicy` and `RunForkingPoint` do real work, and making them static would
  take generics across `TypeCheckerState`. The injector's hooks account for 1.3% of allocation.

**W4.**
- *W4a (a731d366).* The expression checkers are called directly from a switch on the
  `ExprKind`. `TestExprDispatchGenerated` generates both `checkExpressionDirect` and the list
  path from one table (`exprDispatch`) and JVM's lists. Each direct call runs between
  `beginCall` and `endCall`, so the call log numbers calls the same way in recording and in
  `patchedForDefault` replay. The list path stays for perf counters and for lists changed after
  generation (checked once, by function pointer). Diagnostics are identical. Instructions:
  -0.26% (Exposed, median of 6), -0.09% (pilot).
- *W4b, measured.* In a 1-thread CPU profile of Exposed, the inheritance checkers take 3.45%,
  nearly all of it in `notImplementedOverrideChecker`. It is the first of four checkers (batch25, 29, 32, 34)
  that enumerate every callable name through the session-cached use-site scope, so it pays
  for `delegatedList`, which the other three reuse. The per-class summary already exists in
  that cache, so a shared summary has no repeated work left to remove. The kotlinc 2.4.21
  check of `G<T> : A(), I` was not needed. Pre-sizing the delegated map
  (`agatan/w4b-presize-parked`) moved map growth from 2.69% to 1.08% of CPU, but
  `delegatedList` grew by as much: -0.13 / -0.16%.
- *W4c (25f3e55a).* `upperBoundViolatedQualifiedAccessChecker` (1.1% of CPU in the sampled
  counters, larger than any of the seven inheritance checkers except one) returns early for a
  call with no written type arguments if all its type parameters are bounded only by `Any?`
  and its inferred arguments carry no source. That spares interning a copy of each inferred
  argument with a source attached. `KESTREL_VERIFY_W4_CHECKERS=1` runs the full check wherever the
  summary skipped it, and panics if the check reports anything. It reported nothing over the
  conformance suite and the three workloads. The checker's time on Exposed went from 37.5 to
  24.3 ms. Instructions: Exposed -0.18 to -0.65% over three A/Bs, pilot -0.08 to +0.31%. The
  summaries for deprecation, opt-in and missing dependency (0.6-1.0% of CPU each in the
  counters) are not built.

10 interleaved cold rounds (wall and CPU: interquartile means; RSS: median), 10 rounds at 1
thread (median), 3 rounds of `KESTREL_MEMSTATS` (median), one live heap profile per binary.
Builds: c01b4fd0 (batch 1) -> a09b5200 (W3) -> 25f3e55a (W4). `oracle.sh` passes between
c01b4fd0 and 25f3e55a. The conformance suite gives 9,145 tests at FP 3 / FN 2 / CRASH 0 /
VERDICT 0 with `KESTREL_VERIFY_HIERARCHY=1 KESTREL_VERIFY_W4_CHECKERS=1`.

| | pilot | Exposed | komga |
|---|---|---|---|
| wall | 0.390 / 0.392 / 0.392 s (+0.4%) | 0.605 / 0.592 / **0.588 s (-2.8%)** | 0.387 / 0.387 / 0.387 s (0.0%) |
| CPU | 3.68 / 3.66 / 3.69 s (+0.4%) | 6.30 / 6.13 / **6.12 s (-2.9%)** | 3.49 / 3.50 / 3.45 s (-1.1%) |
| instructions, 1 thread | 36.28 / 35.98 / **35.89 G (-1.07%)** | 58.10 / 57.37 / **57.01 G (-1.88%)** | 31.69 / 31.28 / **31.15 G (-1.68%)** |
| allocated | 1,715 / 1,718 / 1,714 MB | 2,756 / 2,756 / 2,748 MB | 2,025 / 2,003 / 1,995 MB |
| objects | 18.93 / 18.69 / 18.67 M | 31.85 / 31.27 / 31.15 M | 17.53 / 17.27 / 17.25 M |
| live heap | 388 / 383 / 363 MiB | 475 / 475 / 478 MiB | 356 / 349 / 352 MiB |
| peak RSS | 1,077 / 1,106 / 1,078 MB | 1,661 / 1,680 / 1,670 MB | 1,304 / 1,354 / 1,312 MB |

Batch 2 removes 1.1-1.9% of the 1-thread instructions. Wall and CPU move only on Exposed
(-2.8% and -2.9%); on the pilot and komga they stay within the spread of 10 rounds.

## Wave 2, final: batch 2 review fixes, W5a (import check barrier), and the result

**Review fixes of batch 2.**
- *cf694255 (W3b).* The subtype checker requires as many arguments as the class has
  parameters, star projections included. `StarProjectedSubtypeByHierarchy` had answered true for
  `Pair<Int, Int> <: Pair<*>?` and `Int <: Number<*>?`. A count mismatch in `r`, in an `e` of
  class R or in a supertype of class R now goes to the checker.
- *77df9bfb (W4c).* Empty bounds no longer count as `Any?`: the summary requires exactly
  `[Any?]` (`onlyNullableAny`, `TestOnlyNullableAnyBounds`).
- *d47c22d9 (W3a/b).* The supertype slices that `GetCorrespondingSupertypes`,
  `FastCorrespondingSupertypes` and `Superclasses` return can be the cache's own. They are
  documented as read-only.

**W5a (7adc4c16).** The header phases ended with a barrier: the import checks of every file had
to finish before STATUS began (W0: 36.7 ms on pilot, 44.7 ms on komga). The header phases now
skip the import checks of the analyzed sessions' files
(`RunHeaderPhasesDeferringImportChecks`), and each file's pipeline step runs `CheckImports`
itself. The step owns its diagnostics:
- They never reach the resolver's sink, so its late-diagnostic panic stays in force.
- They are merged into the file's header-phase diagnostics with the sink's order and
  deduplication (`SortDiagnostics`; sorting one file's part gives that part of the sorted
  list).
- The merged list goes to the checker pipeline (`CheckWithHeader`) and to the pipelined lint
  (`typedAnalysis` holds one slot per file, written by the file's worker).
- They join the final header list before the returned analysis is built.

`CheckImports` writes nothing to the sink. Lazy class loads during it fall under the same
late-sink check as body resolution. `TestPipelinedImportChecksMatchBarrier` compares the report
with the barrier's, types only and with lint, cold and cached. The import work moves into the
body phase rather than disappearing (pilot's body phase grew by 32 ms), but it now overlaps the
tail. 10 cold rounds against 77df9bfb: wall pilot -2.1%, komga -5.1%, Exposed +0.3%. CPU was
+1.1%, -1.6% and 0.0%. `oracle.sh` (byte identity, cached runs, `--fix`, determinism at
GOMAXPROCS 1/2/4/12) passes.

*Review fix of W5a.* Run after BODY, an import check of a source declaration read state that
STATUS, IMPLICIT_TYPES and BODY set. One case was the inferred return type of a private
function in another file (`fun hidden():` became `fun hidden(): List<...>`, depending on which
files were already resolved). Another was the visibility an override inherits. The import
checks are now split by what they read (`CheckImportsPart`):
- *Header phase.* The checks of imports that can reach a declaration of the project's sources
  stay there. These are a Kotlin or Java source class, a top-level source callable or a
  plugin-generated class, of the session or a dependency. Conservatively, so does every import
  of a class member or nested class, and every star import: a library class can have a source
  supertype.
- *Pipeline.* The rest read only library and builtin declarations, whose state is fixed when
  built, and whether classes exist. They run in the pipeline, together with the conflicting
  imports check.

`TestPipelinedImportChecksMatchBarrier` now covers both modules of a two-module project. It
includes that private inferred function and an object override of a protected member, and
runs the type check, typed lint (`NamedArguments`), `--fix`, the cached and the partly cached
run at GOMAXPROCS 1, 2, 4 and all cores. Against the 7adc4c16 code it fails on the rendering.
Komga's import checks are mostly members of large library classes (assertj `Assertions`, jOOQ
`DSL`), so they stay in the header phase and komga gives up its W5a gain. Against the barrier,
cold wall is pilot -3.0% and komga +1.7 to +2.2% (within 7 ms), Exposed +0.8%. Against
5a1d93c5, cold wall is pilot 0.400 -> 0.383 s (-4.2%), Exposed 0.615 -> 0.585 s (-4.9%), komga
0.417 -> 0.390 s (-6.4%), and CPU is -7.1 / -4.4 / -15.8% (10 rounds). These replace the wall
row of the table below, which was measured at 7adc4c16. `oracle.sh` passes against both the
barrier build and 5a1d93c5.

**Wave 2 against `origin/main` (5a1d93c5) and the zero-base plan's start, final HEAD 7adc4c16.**
- 10 interleaved cold rounds: wall and CPU are interquartile means, max RSS (`time -l`) a median.
- 10 rounds at 1 thread (medians); IPC is instructions over cycles elapsed.
- 3 rounds of `KESTREL_MEMSTATS` with the OS peak memory footprint (medians), and one live heap
  profile per binary.
- Warm: 20 interleaved cached runs, each binary's cache refilled before its run (interquartile
  means, timed in-process; bench.sh rounds them to 10 ms).

`oracle.sh` 5a1d93c5 vs 7adc4c16 passes on the three workloads. Conformance gives 9,145 tests at
FP 3 / FN 2 / CRASH 0 / VERDICT 0.

| | pilot | Exposed | komga |
|---|---|---|---|
| cold wall | 0.408 -> **0.377 s (-7.8%)** | 0.620 -> **0.587 s (-5.4%)** | 0.418 -> **0.370 s (-11.6%)** |
| cold CPU | 3.97 -> **3.66 s (-7.9%)** | 6.36 -> **6.12 s (-3.8%)** | 4.07 -> **3.43 s (-15.8%)** |
| instructions, 1 thread | 37.51 -> **35.72 G (-4.8%)** | 58.44 -> **57.21 G (-2.1%)** | 33.39 -> **30.81 G (-7.7%)** |
| IPC, 1 thread | 4.03 -> 3.94 | 3.83 -> 3.75 | 4.05 -> 3.98 |
| wall, 1 thread | 2.05 -> 1.98 s (-3.4%) | 3.35 -> 3.35 s | 1.81 -> 1.69 s (-6.4%) |
| allocated | 2,311 -> **1,709 MB (-26.0%)** | 3,558 -> **2,754 MB (-22.6%)** | 2,979 -> **2,003 MB (-32.8%)** |
| objects | 20.60 -> 18.64 M (-9.5%) | 35.14 -> 31.17 M (-11.3%) | 22.46 -> 17.26 M (-23.1%) |
| live heap | 460 -> **379 MiB (-17.6%)** | 689 -> **466 MiB (-32.4%)** | 453 -> **340 MiB (-25.1%)** |
| max RSS (cold rounds) | 1,536 -> **1,081 MB (-29.6%)** | 2,298 -> **1,642 MB (-28.5%)** | 1,976 -> **1,288 MB (-34.8%)** |
| OS peak footprint | 1,432 -> **1,126 MB (-21.4%)** | 2,344 -> **1,566 MB (-33.2%)** | 1,922 -> **1,131 MB (-41.1%)** |
| warm (cached) wall | 16.2 -> 16.3 ms | 20.1 -> 19.7 ms | 9.9 -> 10.2 ms |

The zero-base plan cut memory and left wall unchanged; Wave 2 took cold wall down 4-6% on top
of it (after the W5a review fix; 5-12% as measured at 7adc4c16). Warm runs read the cache and did not change. IPC fell by 2%, because the instructions
removed were mostly cheap hits in memo tables and name sets. The consensus targets (Exposed
< 0.44 s, pilot < 0.30 s) are not reached. The body phase is CPU-bound at 97.5-99% utilization
(W0), so going further takes cutting work, not removing barriers.

## Wave 3, W3-P0: what the peak holds, and the gates

**Tooling (9b8a1ff3, 2e8d0d1d).**
- `KESTREL_MEMPROFILE_AT=body-end` writes the `KESTREL_MEMPROFILE` heap profile at the end of the
  body phase, after a collection, while the phase is still held.
- With `KESTREL_PERF_COUNTERS`, the type check also lists the bodies still resident at that point,
  grouped by owning declaration.

**The peak, measured.** All profiles were taken at rate 512, cold, at 4581ef9c.

| | pilot | Exposed | komga |
|---|---|---|---|
| live after the last `gctrace` cycle in the body phase | 457 MB | 738 MB | 503 MB |
| live at body end (`inuse_space` after a GC) | **431 MiB** | **595 MiB** | **392 MiB** |
| live at exit (`KESTREL_MEMPROFILE` at exit) | 375 MiB | 475 MiB | 346 MiB |
| body end minus exit | 56 MiB (syntax 50) | 120 MiB (syntax 92, dfa 15) | 46 MiB (syntax 43) |

The missing ~280 MB on Exposed (738 MB against the exit profile) has two parts.
- About 115 MB is not live. A collection that runs while the body phase allocates marks
  everything allocated during the mark as live, so the third `gctrace` figure overstates the
  live heap by that floating garbage.
- About 120 MiB is held only until the body phase ends: the syntax trees of every file
  (92 MiB, `syntax.resize`) and the control flow graphs of the kept bodies (15 MiB,
  `dfa.(*Cfg).newNode`).

Everything else at the peak is also in the exit profile.

Live heap at body end by package (MiB; pilot / Exposed / komga):

| package | pilot | Exposed | komga |
|---|---|---|---|
| sema | 84.7 | 119.1 | 85.6 |
| syntax | 50.0 | 92.4 | 42.7 |
| resolve/memberscope | 42.3 | 61.3 | 8.6 |
| hir/rawbuilder | 34.0 | 58.0 | 18.9 |
| java + jvm/metadata + resolve/firjava + resolve/library | 65.3 | 47.4+ | 104.1 |
| resolve/dfa | - | 12.7 | 14.1 |

Exposed at body end, the top 20 functions by flat `inuse_space` (595 MiB in all):
1. `syntax.resize[uint32]` 79.0
2. `sema.(*store).slot` (callables) 31.9
3. `sema.(*store).slot` (types) 29.0
4. `memberscope.(*smallMap).getOrInsertWith` (delegatedLists) 24.1
5. `sema.(*bytesShard).grow` 20.6
6. `sema.(*bytesShard).addKey` 18.8
7. `rawbuilder.alloc[Call]` 15.0
8. `syntax.resize[uint16]` 13.3
9. `dfa.(*Cfg).newNode` 12.7
10. `rawbuilder.alloc[QualifiedAccess]` 11.8
11. `bytealg.MakeNoZero` 10.6
12. `rawbuilder.carve[Expr]` 9.8
13. `firjava.(*memberBuilder).alloc` 9.6
14. `resolver.(*denseIdMemo).getOrCompute` 9.3
15. `java.buildBinaryClass` 7.6
16. `proto.(*reader).newType` 7.1
17. `hir.cloneIface_ExprKind` 6.8
18. `zip.FromBytes` 6.4
19. `slices.Clone[[]uint8]` 6.2
20. `sema.(*DenseTable).chunk` 6.2

All figures are in MiB.

**Bodies kept at body end.** Few expressions stay resident, but `hir/rawbuilder` still holds
34 / 58 / 19 MiB.

| | pilot | Exposed | komga |
|---|---|---|---|
| resident bodies (all) | 12,429 | 13,276 | 10,822 |
| raw / resolved expressions in them | 26.8k / 26k | 39.1k / 42k | 19.9k / 14k |
| largest owners | property initializers (2,016), constructor delegated calls, delegates | property initializers (2,926), accessors (1,484), delegates (719) | property initializers (2,940), parameter defaults (1,944) |
| `rawbuilder` live (`withBodyArena` cum) | 35.5 MiB | 53.5 MiB | 20.8 MiB |

That is a few MiB of expressions held through whole slab chunks. The builder allocates
expression payloads (`alloc`: chunks of up to 256 per payload kind) and expression arrays
(`carve`: up to 4,096) per file. One kept body therefore pins the chunks shared with the
released bodies of its file. The release frees the arrays it replaces, but not those chunks.

**`Attrs.key` (the 75.5 MiB).**
- The `[64]byte` key buffer does not escape. The allocation is keys far longer than 64 bytes:
  98 of 72,290 attribute interns on komga, carrying 4.08 million annotations in all.
- Its source is `substituteOriginal` (definitely-non-null types) in the member scopes of
  substitution overrides. Each layer adds the original's annotations to a substituted type that
  already carries them (`AddAttrs` concatenates), so the list doubles per layer.
- kotlinc returns `this` from `CustomAnnotationTypeAttribute.add` only for the same instance.
  Taking "the same interned list" for "the same instance" breaks six `REPEATED_ANNOTATION`
  tests on typealias expansion, where two distinct equal lists must concatenate
  (FN 2 -> 8, VERDICT 0 -> 1). So no fix is committed, and a bigger buffer cannot help.
- What a parity-safe fix is worth on komga (10 rounds, with the parity-breaking variant): wall
  0.380 -> 0.378 s, CPU 3.447 -> 3.388 s (-1.7%), allocation 2,020 -> 1,921 MB (-5%), RSS
  unchanged.
- Low priority. The likely cause is that kestrel stacks substitution overrides of substituted
  members where FIR substitutes from the base declaration.

**Gate counters.**
- CPU is from 1-thread pprof, 8 runs per project, inclusive, with `runtime.madvise` (the macOS
  SIGPROF bias, 35-46% of samples) left out of the base.
- Call shapes are from temporary counters.

| pillar | measurement (pilot / Exposed / komga) | verdict |
|---|---|---|
| A1 deferred body lowering | its gate (unstarted raw bodies at body end >= 30 MB) cannot hold: at body end every file has started | **No-Go** as specified; the syntax trees (50 / 92 / 43 MiB) are the body-end-only holder, excluded by the consensus |
| A2 release of kept bodies | resident bodies hold few expressions, but rawbuilder keeps 35 / 54 / 21 MiB through pinned slab chunks | **Go, reshaped**: allocate the kept kinds' payloads and arrays from their own slabs (released bodies then free theirs), before the 2-bit release of property initializers |
| B1 interner | `bytesShard.addKey` + `grow` 26 / 40 / 37 MiB live | Go (live only) |
| B2 `CallableData` | `unsafe.Sizeof` 160 B (not 200); callable store 25-32 MiB | Go only if the packed layout reaches its gate (-35% size): about -10 MiB |
| B3 Java/metadata models | java + metadata + firjava + library 65 / 47+ / 104 MiB live | Go (komga first) |
| B4 library member imports | import checks phase 21 / 2 / 41 ms; `CheckImports` CPU 1.0 / 0.2 / 1.1% | Go for komga (header-only supertype reader) |
| C0 `Supports` / `containsRec` | 0.25 / 0 / 0% and 0.12 / 0 / 0% | **No-Go** (nothing to gain) |
| E1 ground substitution | `abstractSubstituteOrNull` 4.5 / 9.5 / 12.9% CPU; 45 / 44 / 40% of its calls on ground types (no type parameter, variable, stub or captured type) | **Go** (largest CPU lever) |
| E2 Java enhancement cache | `JavaClassMembersEnhancementScope.ProcessFunctionsByName` 7.8 / 2.4 / 7.6% | **Go**; the `PossibleGetMethodNames` part (0.25 / 0.38 / 0%) No-Go |
| E3 override checker pruning | `notImplementedOverrideChecker` 4.6 / 5.5 / 0.1%, `delegatedList` 6.6 / 7.2 / 0.5% | **Go** for pilot and Exposed |
| E4-1 identical-type argument | 30 / 17 / 14% of the argument checks have `argument == expected` with a ground type; `AddSubtypeConstraintIfCompatible` 1.8 / 3.7 / 4.8% | low (upper bound -0.5 to -0.7%; the initial constraint record must stay) |
| E4-3 builtins `ExpandTypeAlias` | the W1b alias bits answer 99.73 / 99.89 / 99.93%; the rest is the call itself | **No-Go** (duplicate of W1b) |
| E5 lint scratch | `lint.(*Engine).lint` 6.9 / 3.3 / 0% CPU | Go after an allocation profile of the scratch |
| D GC policy | the peak RSS / body-end live ratio is 2.4 / 2.6 / 3.2 | last (W3-P5) |

**Order this gives.**
1. W3-P1: A2 reshaped (kept-kind slabs), then B3.
2. W3-P2: E1, E2, E3.
3. W3-P3: B1, B2.
4. W3-P4: B4.

RSS needs the live heap at body end to fall by about 35% on every project; the levers measured
here reach about 120 MiB on Exposed (A2 54, B1 40, B2 10, B3 part), so syntax trees and member
scopes remain the open items for RSS.

## Wave 3, batch 1: E1, E2, E3, B4

The four batch 1 items were each measured on their own, against b9f145ac (W3-P0).

**E1, parked (`agatan/w3-e1-typeflags-parked`, 308602af; reverted by a1625ed2).**
- Interned types carried TypeFlags (type parameter, type variable or stub, captured,
  flexible, error, anywhere in the type).
- The type parameter substitutor, and the type variable one when its keys are all variables,
  stubs or parameters, returned at once for a type without them. `KESTREL_VERIFY_TYPE_FLAGS`
  ran the walk for every skipped type; it never substituted.
- Result over 10 rounds (1-thread instructions): pilot +0.01%, Exposed -0.21%, komga 0.00%.
  The 40-45% ground calls counted in W3-P0 were the cheap ones. No `IsSubtypeOfFull`
  short-circuit was added.

**E2, parked (`agatan/w3-e2-enhancement-cache-parked`).**
- The Java enhancement scope cached its enhanced members per name.
- Result: komga +0.23% (median of 6), pilot -0.15%. Its time is the first build of the
  use-site members per name, which a cache does not remove.

**E3 (d996e16b, 115b18be).** `notImplementedOverrideChecker` only goes through the names it
can report.
- *Why that is enough.* `implementationStatus` reports nothing for a member the class declares
  in source. A reported member therefore comes from a direct supertype, as one of:
  - abstract, delegated or an intersection override in the supertype's scope (also once
    unwrapped from fake overrides); these names are memoized per class in
    `ScopeSession.ClassSummaries`;
  - an intersection of members of several direct supertypes.
- Classes with delegation, or with a supertype that is not a class, keep every name. The order
  of the names, and so of the reports, is unchanged.
- *Verification.* `KESTREL_VERIFY_OVERRIDE_PRUNE=1` also runs every name. It caught the first
  version, which missed a supertype's intersection override of an abstract class member and
  an interface default (`java8Overrides/abstractBaseClassMemberNotImplemented.kt`); that is
  fixed in 115b18be.
- *Effect.* On Exposed the checker went from 150 to 40 ms. Most of that work moved to
  `implementationMismatchChecker` (34 -> 118 ms), the next checker that goes over every name,
  because it now builds the shared per-name member caches first. That checker also checks the
  class's own declarations, so the pruning does not carry over to it.

**B4 (712ec9e0).** A member or nested import of a library class leaves the header phases when
the class and every class around it are library classes whose JVM supertypes, transitively,
include no class of the project's sources.
- The supertypes come from the class files only (`ClassFileSupertypes`), memoized per session.
- Resolution is source first, so a jar class extending a class the sources declare reaches
  source members even without a library copy (no shadowing). Such a class stays, as do star
  imports and classes without a class file.
- `TestLibraryMemberImportFixed` covers these cases, and it fails when the supertype walk is
  dropped.
- komga's import checks phase: 39.5 -> 5.4 ms.

10 interleaved cold rounds, b9f145ac against 115b18be (E3 and B4). `oracle.sh` passes against
b9f145ac. Conformance gives FP 3 / FN 2 / CRASH 0 / VERDICT 0, also under
`KESTREL_VERIFY_OVERRIDE_PRUNE=1`.

| | pilot | Exposed | komga |
|---|---|---|---|
| wall | 0.382 -> **0.370 s (-3.1%)** | 0.580 -> **0.568 s (-2.0%)** | 0.383 -> **0.367 s (-4.3%)** |
| CPU | 3.65 -> 3.61 s (-1.0%) | 6.12 -> 6.02 s (-1.6%) | 3.47 -> 3.44 s (-1.0%) |
| instructions, 1 thread | 35.64 -> 35.73 G (+0.3%) | 56.83 -> 56.40 G (-0.8%) | 30.88 -> 31.09 G (+0.7%) |
| allocated | 1,716 / 1,716 MB | 2,741 / 2,730 MB | 2,023 / 2,033 MB |
| live at body end | 442 / 444 MiB | 579 / 599 MiB | 390 / 401 MiB |
| peak RSS | 1,134 / 1,110 MB | 1,651 / 1,642 MB | 1,306 / 1,236 MB |

B4 reads class file headers on top of the class builds, which costs 1-thread instructions on
pilot and komga. It takes them off the barrier, which is where the wall time goes down.

## Wave 3, batch 2: batch 1 review fixes, A2, B1 (B3 and D measured, not adopted)

**Batch 1 review fixes.**
- *2c55a8e4 (B4).*
  - The library hierarchy check no longer depends on the order of the queries. Before, a depth
    limit plus per-class memoization could store a different answer for a class first reached
    deep. It now walks the whole class graph of a root, with no depth limit and cycles allowed,
    and memoizes per root. The per-class facts are memoized separately.
  - A class with Kotlin metadata stays in the header phases: its supertypes are the metadata's,
    which the class file header does not give.
  - `TestLibraryMemberImportFixed` adds Kotlin-metadata cases and asks every case again in
    reverse order.
- *bb7a0268 (E3).* `TestOverridePruneMatchesFullScan` runs the checkers with
  `VerifyOverridePrune` on, sequential and pipelined. It covers a supertype's intersection
  override (it fails with the pre-115b18be pruning), Java package-private abstract members, and
  members typed through substituted type arguments.

**A2 reshaped (6699bf0c).** Once a file is built, the arenas that stay for the whole analysis
are deep-copied out of the builder's shared slabs. Those are the file's declarations and the
bodies the release keeps (`hir.File.ReleasableBodies` is the rule `TryEvict` uses too). The
slabs are then held only by releasable bodies and go with them. Releasing non-const property
initializers through a 2-bit kind is not done: once their slabs are their own, the kept bodies
are small.

**B1 (e36c5832).** The type and attribute tables are `CodedInterner`s.
- A slot is 8 bytes (hash, id) and no key copies are kept.
- A lookup is compared with a stored value by re-encoding it with the same key function, so
  the key equivalence is exactly the encoding's.
- `TestCodedInternerConcurrent` (`-race`) covers contention, and values with equal key bytes
  that only the equality tells apart.
- 1-thread instructions rose 0.2-0.6% (the encoding on hits).

**B3, not done.** A built Java class keeps its model (`ClassInfo.Java`), and the facade reads
it lazily, member by member: enhanced signatures, member info, annotations and type parameter
bounds. A class whose members are never all used never reaches a point where the model can go,
and the process-wide model cache shares models across sessions. Releasing them needs the model
data extracted eagerly into the symbols.

**D, measured: no change.** A sweep of the GC policy on the A2 + B1 build, 8 interleaved cold
rounds (wall IQM, RSS median):

| policy | pilot | Exposed | komga |
|---|---|---|---|
| GOGC 800, k 3, 1 GiB (current) | 0.370 s, 1,107 MB | 0.565 s, 1,613 MB | 0.370 s, 1,231 MB |
| 800, k 2.5, 512 MiB | +4.7%, 987 MB | +2.7%, 1,468 MB | +2.7%, 1,172 MB |
| 800, k 2.2, 512 MiB | +6.1%, 957 MB | +5.3%, 1,430 MB | +5.4%, 1,078 MB |
| 800, k 2, 512 MiB | +8.1%, 970 MB | +8.0%, 1,352 MB | +6.8%, 1,026 MB |
| 400, k 2, 512 MiB | +8.1%, 952 MB | +8.4%, 1,390 MB | +6.1%, 996 MB |

Every lower limit costs wall time, so the policy stays. The RSS targets (900 / 1,000 / 900 MB)
are not reached: peak RSS is about 2.9-3.4x the live heap at body end.

**Batch 2: b61a1470 -> bb7a0268 (review fixes) -> 6699bf0c (A2) -> e36c5832 (B1).** 10
interleaved cold rounds (wall and CPU: IQM; RSS: median), 3 rounds of `KESTREL_MEMSTATS` with
the OS peak footprint, and one body-end heap profile per binary.

| | pilot | Exposed | komga |
|---|---|---|---|
| live at body end | 448 / 447 / 402 / **380 MiB (-15%)** | 597 / 598 / 549 / **522 MiB (-13%)** | 395 / 390 / 375 / **353 MiB (-11%)** |
| wall | 0.362 / 0.362 / 0.360 / 0.365 s | 0.577 / 0.585 / 0.583 / 0.582 s | 0.363 / 0.363 / 0.365 / 0.360 s |
| CPU | 3.58 / 3.57 / 3.58 / 3.61 s | 6.15 / 6.18 / 6.19 / 6.17 s | 3.42 / 3.41 / 3.43 / 3.40 s |
| peak RSS | 1,110 / 1,108 / 1,086 / 1,098 MB | 1,662 / 1,664 / 1,670 / 1,604 MB | 1,190 / 1,222 / 1,227 / 1,214 MB |
| OS peak footprint | 1,062 / 1,050 / 1,020 / 1,061 MB | 1,578 / 1,597 / 1,589 / 1,537 MB | 1,249 / 1,155 / 1,123 / 1,123 MB |
| allocated | 1,714 / 1,712 / 1,728 / 1,699 MB | 2,719 / 2,737 / 2,737 / 2,712 MB | 2,034 / 2,031 / 2,039 / 2,076 MB |

**Against `origin/main` (5a1d93c5).**
- Same methods; end-of-run live is `KESTREL_MEMPROFILE` at exit.
- Warm: 20 interleaved cached runs, timed in-process.
- `oracle.sh` 5a1d93c5 vs e36c5832 passes on the three workloads.
- Conformance gives FP 3 / FN 2 / CRASH 0 / VERDICT 0, also under
  `KESTREL_VERIFY_OVERRIDE_PRUNE=1`.

| | pilot | Exposed | komga |
|---|---|---|---|
| cold wall | 0.403 -> **0.363 s (-9.9%)** | 0.603 -> **0.582 s (-3.6%)** | 0.410 -> **0.365 s (-11.0%)** |
| CPU | 3.95 -> **3.60 s (-8.8%)** | 6.31 -> 6.16 s (-2.4%) | 4.08 -> **3.42 s (-16.1%)** |
| allocated | 2,311 -> **1,699 MB (-26%)** | 3,517 -> **2,712 MB (-23%)** | 2,980 -> **2,076 MB (-30%)** |
| live at body end | - -> 380 MiB | - -> 522 MiB | - -> 353 MiB |
| live at exit | 449 -> **330 MiB (-27%)** | 689 -> **400 MiB (-42%)** | 458 -> **306 MiB (-33%)** |
| peak RSS | 1,490 -> **1,102 MB (-26%)** | 2,411 -> **1,622 MB (-33%)** | 1,950 -> **1,262 MB (-35%)** |
| OS peak footprint | 1,504 -> **1,061 MB (-29%)** | 2,249 -> **1,537 MB (-32%)** | 1,919 -> **1,123 MB (-41%)** |
| warm (cached) | 16.2 -> 16.4 ms | 19.6 -> 19.7 ms | 9.5 -> 10.1 ms |

5a1d93c5 has no body-end profile point.

## Phase 5 (next): name resolution, type checker, and R3

1. Port the rest of `kestrel_resolve` and `kestrel_semantic` on the HIR: part 2 is the Java facade
   (`kestrel_resolve/src/java`), scopes, the type resolver, sessions and the header phases (oracle:
   `conformance_header` diagnostics); then bodies, calls, inference, DFA and checkers. The oracle
   compares diagnostics on the everyday corpus and the conformance baselines; the upstream
   check is kotlinc's diagnostics test data.
2. R3: lex KDoc like kotlinc (KDocLexer subtree), then drop the KDoc normalization from
   `TestPSITestData`.
3. The single-thread parse gap (1.22x). Candidates: a contiguous copy of the production list
   before `buildTree`, the 10-byte compact tree layout of `tree.rs`, and one PGO profile of a
   whole pipeline once phase 5 exists.
