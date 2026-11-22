//! Conformance of the checkers (compiler/fir/checkers) against
//! compiler/testData/diagnostics/{tests,testsWithStdLib} of the Kotlin checkout (`KOTLIN_REPO`,
//! default: the vendored copy in `third_party/kotlin`): every case is resolved through BODY_RESOLVE
//! and checked; the factories of ported checkers ([`FACTORIES`]) are scored in all positions.
//! Reports precision and recall per factory and the mismatches (`FP`/`FN` lines) to
//! `$KTRS_CONFORMANCE_OUT` when set; `KTRS_CONFORMANCE_FILTER` restricts the run to test paths
//! containing it; `KTRS_CONFORMANCE_DUMP` prints the errors of each case (stderr). Cases run in child processes (`ktrs_conformance::shard`).
//! Configuration of the default runners: `LanguageVersion.LATEST_STABLE` (2.4) with the test's
//! `// LANGUAGE` directives applied (`common/language.rs`, as `KTRS_CONFORMANCE_LV=stable` of the
//! body suite; tests toggling a feature ktrs does not model are skipped); the Java sources of a
//! test are compiled with it. Per test, the verdict (`VERDICT` lines): kotlinc's from
//! `RUN_PIPELINE_TILL`, ktrs's = any error of any factory.
//!
//! `cargo test --release -p ktrs_resolve --test conformance_checkers -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/environment.rs"]
mod environment;
#[path = "common/language.rs"]
mod language;
use environment::TestEnvironment;
use language::{case_settings, upstream_features, Configuration, UpstreamFeature};

use ktrs_conformance::shard::Outcome;
use ktrs_conformance::{parse_test, Diag, TestCase};
use ktrs_resolve::checkers::check_files;
use ktrs_resolve::checkers::factory::DiagnosticSettings;
use ktrs_resolve::harness::{build, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// Factories reported by the ported checkers.
const FACTORIES: &[&str] = &[
    // FirLocalEntityNotAllowedChecker, FirConstructorAllowedChecker, FirTypeParametersInObjectChecker,
    // FirManyCompanionObjectsChecker, FirNestedClassChecker, FirThrowableSubclassChecker,
    // FirEnumClassSimpleChecker, FirDataClassPrimaryConstructorChecker,
    // FirEnumEntriesRedeclarationChecker, FirInlineClassDeclarationChecker,
    // FirValueClassDeclarationChecker, FirJvmInlineApplicabilityChecker
    "LOCAL_OBJECT_NOT_ALLOWED",
    "LOCAL_INTERFACE_NOT_ALLOWED",
    "CONSTRUCTOR_IN_OBJECT",
    "CONSTRUCTOR_IN_INTERFACE",
    "NON_PRIVATE_CONSTRUCTOR_IN_ENUM",
    "NON_PRIVATE_OR_PROTECTED_CONSTRUCTOR_IN_SEALED",
    "TYPE_PARAMETERS_IN_OBJECT",
    "MANY_COMPANION_OBJECTS",
    "NESTED_CLASS_NOT_ALLOWED",
    "NESTED_CLASS_NOT_ALLOWED_IN_LOCAL_ERROR",
    "NESTED_CLASS_NOT_ALLOWED_IN_LOCAL_WARNING",
    "GENERIC_THROWABLE_SUBCLASS",
    "INNER_CLASS_OF_GENERIC_THROWABLE_SUBCLASS",
    "CLASS_IN_SUPERTYPE_FOR_ENUM",
    "TYPE_PARAMETERS_IN_ENUM",
    "DATA_CLASS_WITHOUT_PARAMETERS",
    "DATA_CLASS_VARARG_PARAMETER",
    "DATA_CLASS_NOT_PROPERTY_PARAMETER",
    "DECLARATION_OF_ENUM_ENTRY_ENTRIES_ERROR",
    "DECLARATION_OF_ENUM_ENTRY_ENTRIES_WARNING",
    "INLINE_CLASS_DEPRECATED",
    "VALUE_CLASS_NOT_TOP_LEVEL",
    "VALUE_CLASS_NOT_FINAL",
    "VALUE_CLASS_CANNOT_EXTEND_CLASSES",
    "VALUE_CLASS_CANNOT_BE_CLONEABLE",
    "INNER_CLASS_INSIDE_VALUE_CLASS",
    "DELEGATED_PROPERTY_INSIDE_VALUE_CLASS",
    "PROPERTY_WITH_BACKING_FIELD_INSIDE_VALUE_CLASS",
    "VALUE_CLASS_CANNOT_IMPLEMENT_INTERFACE_BY_DELEGATION",
    "RESERVED_MEMBER_INSIDE_VALUE_CLASS",
    "RESERVED_MEMBER_FROM_INTERFACE_INSIDE_VALUE_CLASS",
    "INLINE_CLASS_CONSTRUCTOR_WRONG_PARAMETERS_SIZE",
    "ABSENCE_OF_PRIMARY_CONSTRUCTOR_FOR_VALUE_CLASS",
    "VALUE_CLASS_CONSTRUCTOR_NOT_FINAL_READ_ONLY_PARAMETER",
    "VALUE_CLASS_HAS_INAPPLICABLE_PARAMETER_TYPE",
    "VALUE_CLASS_CANNOT_BE_RECURSIVE",
    "VALUE_CLASS_CANNOT_BE_RECURSIVE_VIA_TYPE_PARAMETERS_ERROR",
    "VALUE_CLASS_CANNOT_BE_RECURSIVE_VIA_TYPE_PARAMETERS_WARNING",
    "VALUE_CLASS_WITHOUT_JVM_INLINE_ANNOTATION",
    "JVM_INLINE_WITHOUT_VALUE_CLASS",
    // FirSupertypesChecker, FirPrimaryConstructorSuperTypeChecker, FirSealedSupertypeChecker,
    // FirDelegationInInterfaceSyntaxChecker, FirCommonConstructorDelegationIssuesChecker
    "NULLABLE_SUPERTYPE",
    "NULLABLE_SUPERTYPE_THROUGH_TYPEALIAS_ERROR",
    "NULLABLE_SUPERTYPE_THROUGH_TYPEALIAS_WARNING",
    "SUPERTYPE_IS_EXTENSION_OR_CONTEXT_FUNCTION_TYPE",
    "ANNOTATION_ON_SUPERCLASS_ERROR",
    "SUPERTYPE_APPEARS_TWICE",
    "MANY_CLASSES_IN_SUPERTYPE_LIST",
    "INTERFACE_WITH_SUPERCLASS",
    "FINAL_SUPERTYPE",
    "SINGLETON_IN_SUPERTYPE",
    "CLASS_CANNOT_BE_EXTENDED_DIRECTLY",
    "PROJECTION_IN_IMMEDIATE_ARGUMENT_TO_SUPERTYPE",
    "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION_ERROR",
    "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION_WARNING",
    "DELEGATION_NOT_TO_INTERFACE",
    "DELEGATION_IN_INTERFACE",
    "SUPERTYPE_NOT_INITIALIZED",
    "SUPERTYPE_INITIALIZED_IN_INTERFACE",
    "SUPERTYPE_INITIALIZED_WITHOUT_PRIMARY_CONSTRUCTOR",
    "SEALED_SUPERTYPE_IN_LOCAL_CLASS",
    "SEALED_INHERITOR_IN_DIFFERENT_PACKAGE",
    "SEALED_INHERITOR_IN_DIFFERENT_MODULE",
    "CLASS_INHERITS_JAVA_SEALED_CLASS",
    "PRIMARY_CONSTRUCTOR_DELEGATION_CALL_EXPECTED",
    "EXPLICIT_DELEGATION_CALL_REQUIRED",
    "CYCLIC_CONSTRUCTOR_DELEGATION_CALL",
    // FirAnnotationClassDeclarationChecker
    "LOCAL_ANNOTATION_CLASS_ERROR",
    "SUPERTYPES_FOR_ANNOTATION_CLASS",
    "MISSING_VAL_ON_ANNOTATION_PARAMETER",
    "VAR_ANNOTATION_PARAMETER",
    "NULLABLE_TYPE_OF_ANNOTATION_MEMBER",
    "INVALID_TYPE_OF_ANNOTATION_MEMBER",
    "PROJECTION_IN_TYPE_OF_ANNOTATION_MEMBER_ERROR",
    "PROJECTION_IN_TYPE_OF_ANNOTATION_MEMBER_WARNING",
    "ANNOTATION_CLASS_MEMBER",
    "RESTRICTED_RETENTION_FOR_EXPRESSION_ANNOTATION_ERROR",
    "CYCLE_IN_ANNOTATION_PARAMETER_ERROR",
    // FirAnnotationChecker, FirExpressionAnnotationChecker (repeated annotations)
    "REPEATED_ANNOTATION",
    // FirJvmFieldApplicabilityChecker, FirJvmStaticChecker
    "INAPPLICABLE_JVM_FIELD",
    "INAPPLICABLE_JVM_FIELD_WARNING",
    "JVM_STATIC_NOT_IN_OBJECT_OR_COMPANION",
    "JVM_STATIC_ON_NON_PUBLIC_MEMBER",
    "JVM_STATIC_ON_EXTERNAL_IN_INTERFACE",
    "JVM_STATIC_ON_CONST_OR_JVM_FIELD",
    "OVERRIDE_CANNOT_BE_STATIC",
    // FirInlineDeclarationChecker, FirInlinePropertyChecker, FirReifiedTypeParameterChecker,
    // FirInlineBodyResolvableExpressionChecker, FirInlineBodyVariableAssignmentChecker
    "ILLEGAL_INLINE_PARAMETER_MODIFIER",
    "NOT_YET_SUPPORTED_LOCAL_INLINE_FUNCTION",
    "INLINE_SUSPEND_FUNCTION_TYPE_UNSUPPORTED",
    "NULLABLE_INLINE_PARAMETER",
    "INVALID_DEFAULT_FUNCTIONAL_PARAMETER_FOR_INLINE",
    "REIFIED_TYPE_PARAMETER_IN_OVERRIDE",
    "CONTEXT_PARAMETER_MUST_BE_NOINLINE",
    "NOTHING_TO_INLINE",
    "DECLARATION_CANT_BE_INLINED",
    "OVERRIDE_BY_INLINE",
    "INLINE_PROPERTY_WITH_BACKING_FIELD",
    "INLINE_PROPERTY_WITH_BACKING_FIELD_DEPRECATION",
    "REIFIED_TYPE_PARAMETER_NO_INLINE",
    "REIFIED_TYPE_PARAMETER_ON_ALIAS",
    "NON_PUBLIC_CALL_FROM_PUBLIC_INLINE",
    "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE",
    "PRIVATE_CLASS_MEMBER_FROM_INLINE",
    "PROTECTED_CALL_FROM_PUBLIC_INLINE_ERROR",
    "PROTECTED_CONSTRUCTOR_CALL_FROM_PUBLIC_INLINE",
    "RECURSION_IN_INLINE",
    "USAGE_IS_NOT_INLINABLE",
    "NON_LOCAL_RETURN_NOT_ALLOWED",
    // FirReifiedChecker, FirClassLiteralChecker (type parameters)
    "TYPE_PARAMETER_AS_REIFIED",
    "TYPE_PARAMETER_AS_REIFIED_ARRAY_ERROR",
    "DEFINITELY_NON_NULLABLE_AS_REIFIED",
    "REIFIED_TYPE_FORBIDDEN_SUBSTITUTION",
    "TYPE_INTERSECTION_AS_REIFIED_ERROR",
    "TYPE_INTERSECTION_AS_REIFIED_WARNING",
    // Syntax errors (error elements of the parser; `KotlinLightParser.checkOrReportSyntaxErrors`)
    "SYNTAX",
    // Jump targets, FirReturnSyntaxAndLabelChecker, FirImplicitNothingReturnTypeChecker
    "BREAK_OR_CONTINUE_OUTSIDE_A_LOOP",
    "NOT_A_LOOP_LABEL",
    "UNRESOLVED_LABEL",
    "NOT_A_FUNCTION_LABEL",
    "BREAK_OR_CONTINUE_JUMPS_ACROSS_FUNCTION_BOUNDARY",
    "RETURN_NOT_ALLOWED",
    "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY",
    "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_AND_IMPLICIT_TYPE",
    "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_WARNING",
    "REDUNDANT_RETURN",
    "IMPLICIT_NOTHING_RETURN_TYPE",
    "IMPLICIT_NOTHING_PROPERTY_TYPE",
    "ABBREVIATED_NOTHING_RETURN_TYPE",
    "ABBREVIATED_NOTHING_PROPERTY_TYPE",
    // FirConventionFunctionCallChecker, FirAssignmentOperatorCallChecker, FirForLoopChecker,
    // FirDestructuringDeclarationChecker
    "NO_GET_METHOD",
    "NO_SET_METHOD",
    "COMPARE_TO_TYPE_MISMATCH",
    "ASSIGNMENT_OPERATOR_SHOULD_RETURN_UNIT",
    "ITERATOR_MISSING",
    "ITERATOR_ON_NULLABLE",
    "ITERATOR_AMBIGUITY",
    "HAS_NEXT_MISSING",
    "HAS_NEXT_FUNCTION_AMBIGUITY",
    "HAS_NEXT_FUNCTION_NONE_APPLICABLE",
    "NEXT_MISSING",
    "NEXT_AMBIGUITY",
    "NEXT_NONE_APPLICABLE",
    "VAL_OR_VAR_ON_LOOP_PARAMETER",
    "COMPONENT_FUNCTION_MISSING",
    "COMPONENT_FUNCTION_AMBIGUITY",
    "COMPONENT_FUNCTION_ON_NULLABLE",
    "COMPONENT_FUNCTION_RETURN_TYPE_MISMATCH",
    "INITIALIZER_REQUIRED_FOR_DESTRUCTURING_DECLARATION",
    // FirAbstractClassInstantiationChecker, FirConstructorCallChecker,
    // FirSealedClassConstructorCallChecker, FirProtectedConstructorNotInSuperCallChecker,
    // FirAbstractSuperCallChecker, FirSuperCallWithDefaultsChecker
    "CREATING_AN_INSTANCE_OF_ABSTRACT_CLASS",
    "ENUM_CLASS_CONSTRUCTOR_CALL",
    "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION",
    "SEALED_CLASS_CONSTRUCTOR_CALL",
    "PROTECTED_CONSTRUCTOR_NOT_IN_SUPER_CALL",
    "ABSTRACT_SUPER_CALL",
    "SUPER_CALL_WITH_DEFAULT_PARAMETERS",
    // FirStandaloneQualifierChecker, `DiagnosticKind.ExpressionExpected`
    "NO_COMPANION_OBJECT",
    "EXPRESSION_EXPECTED_PACKAGE_FOUND",
    "ASSIGNMENT_IN_EXPRESSION_CONTEXT",
    "EXPRESSION_EXPECTED",
    "EXPECTED_CONDITION",
    "ANONYMOUS_FUNCTION_WITH_NAME",
    // FirWhenConditionChecker, FirLoopConditionChecker, FirLogicExpressionTypeChecker
    "CONDITION_TYPE_MISMATCH",
    "HAS_NEXT_FUNCTION_TYPE_MISMATCH",
    "DUPLICATE_BRANCH_CONDITION_IN_WHEN",
    // FirThrowExpressionTypeChecker, FirCatchParameterChecker
    "TYPE_MISMATCH",
    "THROWABLE_TYPE_MISMATCH",
    "CATCH_PARAMETER_WITH_DEFAULT_VALUE",
    "VAL_OR_VAR_ON_CATCH_PARAMETER",
    "TYPE_PARAMETER_IN_CATCH_CLAUSE",
    // FirSuspendCallChecker (call context)
    "ILLEGAL_SUSPEND_FUNCTION_CALL",
    "ILLEGAL_SUSPEND_PROPERTY_ACCESS",
    "NON_LOCAL_SUSPENSION_POINT",
    "ILLEGAL_RESTRICTED_SUSPENDING_FUNCTION_CALL",
    // FirJvmSuspensionPointInsideMutexLockChecker
    "SUSPENSION_POINT_INSIDE_CRITICAL_SECTION",
    // FirAnnotationExpressionChecker (argument constness), FirConstPropertyChecker,
    // FirAnnotationClassDeclarationChecker (default values)
    "ANNOTATION_ARGUMENT_MUST_BE_CONST",
    "ANNOTATION_ARGUMENT_MUST_BE_ENUM_CONST",
    "ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL",
    "ANNOTATION_ARGUMENT_KCLASS_LITERAL_OF_TYPE_PARAMETER_ERROR",
    "ANNOTATION_ARGUMENT_WITH_CONTROL_FLOW_NOT_SUPPORTED",
    "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION",
    "ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT",
    "CONST_VAL_WITH_CONTROL_FLOW_IN_INITIALIZER",
    // FirProjectionRelationChecker
    "REDUNDANT_PROJECTION",
    "CONFLICTING_PROJECTION",
    "CONFLICTING_PROJECTION_IN_TYPEALIAS_EXPANSION",
    // FirClassVarianceChecker
    "TYPE_VARIANCE_CONFLICT_ERROR",
    "TYPE_VARIANCE_CONFLICT_IN_EXPANDED_TYPE",
    // FirInapplicableLateinitChecker
    "INAPPLICABLE_LATEINIT_MODIFIER",
    // FirOperatorModifierChecker
    "INAPPLICABLE_OPERATOR_MODIFIER",
    "INAPPLICABLE_OPERATOR_MODIFIER_WARNING",
    // FirDelegatedPropertyChecker
    "DELEGATE_SPECIAL_FUNCTION_MISSING",
    "DELEGATE_SPECIAL_FUNCTION_AMBIGUITY",
    "DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE",
    "DELEGATE_SPECIAL_FUNCTION_RETURN_TYPE_MISMATCH",
    // ErrorNodeDiagnosticCollectorComponent.visitErrorExpression
    "UNDERSCORE_IS_RESERVED",
    "MULTIPLE_LABELS_ARE_FORBIDDEN",
    "INT_LITERAL_OUT_OF_RANGE",
    "INT_LITERAL_WITH_LEADING_ZEROS",
    "FLOAT_LITERAL_OUT_OF_RANGE",
    "WRONG_LONG_SUFFIX",
    "ILLEGAL_CONST_EXPRESSION",
    "ILLEGAL_UNDERSCORE",
    "INCORRECT_CHARACTER_LITERAL",
    "EMPTY_CHARACTER_LITERAL",
    "TOO_MANY_CHARACTERS_IN_CHARACTER_LITERAL",
    "ILLEGAL_ESCAPE",
    "UNSUPPORTED_CLASS_LITERALS_WITH_EMPTY_LHS",
    // NO_RECEIVER_ALLOWED is mostly a resolution diagnostic (`5.(::f)()`), not scored here.
    "ILLEGAL_SELECTOR",
    "UNUSED_EXPRESSION",
    "UNUSED_LAMBDA_EXPRESSION",
    "WRONG_ANNOTATION_TARGET",
    // FirAnnotationChecker.checkAnnotationUseSiteTarget, CONSTRUCTOR_PARAMETER branch
    "INAPPLICABLE_PARAM_TARGET",
    "REDUNDANT_ANNOTATION_TARGET",
    "EXPOSED_FUNCTION_RETURN_TYPE",
    "EXPOSED_PARAMETER_TYPE",
    "EXPOSED_PROPERTY_TYPE",
    "EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR",
    "EXPOSED_RECEIVER_TYPE",
    "EXPOSED_SUPER_CLASS",
    "EXPOSED_SUPER_INTERFACE",
    "EXPOSED_TYPEALIAS_EXPANDED_TYPE",
    "EXPOSED_TYPE_PARAMETER_BOUND",
    "EXPOSED_TYPE_PARAMETER_BOUND_DEPRECATION_WARNING",
    // FirJvmInvalidAndDangerousCharactersChecker
    "INVALID_CHARACTERS",
    "DANGEROUS_CHARACTERS",
    // FirModifierChecker
    "REPEATED_MODIFIER",
    "REDUNDANT_MODIFIER",
    "INCOMPATIBLE_MODIFIERS",
    "WRONG_MODIFIER_TARGET",
    "WRONG_MODIFIER_CONTAINING_DECLARATION",
    "REDUNDANT_MODIFIER_FOR_TARGET",
    "DEPRECATED_MODIFIER_FOR_TARGET",
    // type ref checkers
    "REDUNDANT_NULLABLE",
    "PLATFORM_CLASS_MAPPED_TO_KOTLIN",
    // FirExtensionShadowedByMemberChecker
    "EXTENSION_SHADOWED_BY_MEMBER",
    "EXTENSION_FUNCTION_SHADOWED_BY_MEMBER_PROPERTY_WITH_INVOKE",
    // FirAnnotationChecker.checkPossibleMigrationToPropertyOrField
    "ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD",
    // FirTypeParameterBoundsChecker
    "FINAL_UPPER_BOUND",
    // FirCastOperatorsChecker
    "USELESS_CAST",
    "CAST_NEVER_SUCCEEDS",
    "USELESS_IS_CHECK",
    "IMPOSSIBLE_IS_CHECK_ERROR",
    "IMPOSSIBLE_IS_CHECK_WARNING",
    "UNCHECKED_CAST",
    "CANNOT_CHECK_FOR_ERASED",
    "SAFE_CAST_RELYING_ON_NULL",
    "UNSAFE_CAST_RELYING_ON_NULL",
    "NUMERIC_CAST_NEVER_SUCCEEDS_BUT_CAN_BE_REPLACED_WITH_TO_CALL",
    "INTEGER_LITERAL_CAST_INSTEAD_OF_TO_CALL",
    // FirEqualityCompatibilityChecker
    "SENSELESS_COMPARISON",
    "SENSELESS_NULL_IN_WHEN",
    "EQUALITY_NOT_APPLICABLE",
    "EQUALITY_NOT_APPLICABLE_WARNING",
    "INCOMPATIBLE_TYPES",
    "INCOMPATIBLE_TYPES_WARNING",
    "INCOMPATIBLE_ENUM_COMPARISON",
    "INCOMPATIBLE_ENUM_COMPARISON_ERROR",
    "FORBIDDEN_IDENTITY_EQUALS",
    "FORBIDDEN_IDENTITY_EQUALS_WARNING",
    "DEPRECATED_IDENTITY_EQUALS",
    "IMPLICIT_BOXING_IN_IDENTITY_EQUALS",
    // nullability
    "UNNECESSARY_SAFE_CALL",
    "UNEXPECTED_SAFE_CALL",
    "UNNECESSARY_NOT_NULL_ASSERTION",
    "NOT_NULL_ASSERTION_ON_LAMBDA_EXPRESSION",
    "NOT_NULL_ASSERTION_ON_CALLABLE_REFERENCE",
    "USELESS_ELVIS",
    "USELESS_ELVIS_LEFT_IS_NULL",
    "USELESS_ELVIS_RIGHT_IS_NULL",
    // suppression
    "ERROR_SUPPRESSION",
    // FirExhaustiveWhenChecker
    "NO_ELSE_IN_WHEN",
    "INVALID_IF_AS_EXPRESSION",
    "ELSE_MISPLACED_IN_WHEN",
    "REDUNDANT_ELSE_IN_WHEN",
    // type mismatches
    "INITIALIZER_TYPE_MISMATCH",
    "RETURN_TYPE_MISMATCH",
    "ASSIGNMENT_TYPE_MISMATCH",
    "NULL_FOR_NONNULL_TYPE",
    "RESULT_TYPE_MISMATCH",
    "SETTER_PROJECTED_OUT",
    // FirConflictsDeclarationChecker
    "CONFLICTING_OVERLOADS",
    "REDECLARATION",
    "CLASSIFIER_REDECLARATION",
    // FirOverrideChecker
    "NOTHING_TO_OVERRIDE",
    "OVERRIDING_FINAL_MEMBER",
    "VIRTUAL_MEMBER_HIDDEN",
    "VAR_OVERRIDDEN_BY_VAL",
    "CANNOT_WEAKEN_ACCESS_PRIVILEGE",
    "CANNOT_CHANGE_ACCESS_PRIVILEGE",
    "RETURN_TYPE_MISMATCH_ON_OVERRIDE",
    "PROPERTY_TYPE_MISMATCH_ON_OVERRIDE",
    "VAR_TYPE_MISMATCH_ON_OVERRIDE",
    "DEFAULT_VALUE_NOT_ALLOWED_IN_OVERRIDE",
    "NON_SUSPEND_OVERRIDDEN_BY_SUSPEND",
    "SUSPEND_OVERRIDDEN_BY_NON_SUSPEND",
    "PARAMETER_NAME_CHANGED_ON_OVERRIDE",
    "REDUNDANT_CALL_OF_CONVERSION_METHOD",
    "DATA_CLASS_INVISIBLE_COPY_USAGE_WARNING",
    "DATA_CLASS_INVISIBLE_COPY_USAGE_ERROR",
    "UPPER_BOUND_VIOLATED",
    "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS_WARNING",
    "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS_ERROR",
    "TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS",
    "DEPRECATION",
    "DEPRECATION_ERROR",
    "OPT_IN_USAGE",
    "OPT_IN_USAGE_ERROR",
    "OPT_IN_OVERRIDE",
    "FINITE_BOUNDS_VIOLATION",
    "FINITE_BOUNDS_VIOLATION_IN_JAVA",
    "EXPANSIVE_INHERITANCE",
    "EXPANSIVE_INHERITANCE_IN_JAVA",
    "SELF_CALL_IN_NESTED_OBJECT_CONSTRUCTOR_ERROR",
    "NOT_A_CLASS",
    "ANNOTATION_IN_WHERE_CLAUSE_ERROR",
    "RECURSIVE_TYPEALIAS_EXPANSION",
    "TYPEALIAS_EXPANDS_TO_ARRAY_OF_NOTHINGS",
    "TYPEALIAS_EXPANSION_CAPTURES_OUTER_TYPE_PARAMETERS",
    "TYPEALIAS_SHOULD_EXPAND_TO_CLASS",
    "TYPEALIAS_EXPANDS_TO_COMPILER_REQUIRED_ANNOTATION_ERROR",
    "TYPEALIAS_EXPANDS_TO_COMPILER_REQUIRED_ANNOTATION_WARNING",
    "UNSUPPORTED_ARRAY_OF_NOTHING_IN_CLASS_LITERAL_LHS",
    "UNDERSCORE_USAGE_WITHOUT_BACKTICKS",
    "OPT_IN_OVERRIDE_ERROR",
    "CONST_VAL_NOT_TOP_LEVEL_OR_OBJECT",
    "CONST_VAL_WITH_GETTER",
    "CONST_VAL_WITH_DELEGATE",
    "CONST_VAL_WITHOUT_INITIALIZER",
    "TYPE_CANT_BE_USED_FOR_CONST_VAL",
    "CONST_VAL_WITH_NON_CONST_INITIALIZER",
    "ABSTRACT_MEMBER_NOT_IMPLEMENTED",
    "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED",
    "ABSTRACT_MEMBER_NOT_IMPLEMENTED_BY_ENUM_ENTRY",
    "MANY_IMPL_MEMBER_NOT_IMPLEMENTED",
    "MANY_INTERFACES_MEMBER_NOT_IMPLEMENTED",
    // FirReassignmentAndInvisibleSetterChecker (VAL_REASSIGNMENT also FirPropertyInitializationAnalyzer)
    "VAL_REASSIGNMENT",
    "VAL_REASSIGNMENT_VIA_BACKING_FIELD_ERROR",
    "VARIABLE_EXPECTED",
    "INVISIBLE_SETTER",
    // FirPropertyInitializationAnalyzer (local variables), FirMemberPropertiesChecker /
    // FirTopLevelPropertiesChecker (`collectInitializationInfo`)
    "UNINITIALIZED_VARIABLE",
    "CAPTURED_VAL_INITIALIZATION",
    "CAPTURED_MEMBER_VAL_INITIALIZATION",
    "NON_INLINE_MEMBER_VAL_INITIALIZATION",
    // FirFunctionReturnChecker
    "NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY",
    // FirMemberPropertiesChecker, FirTopLevelPropertiesChecker (`checkProperty`)
    "MUST_BE_INITIALIZED",
    "MUST_BE_INITIALIZED_WARNING",
    "MUST_BE_INITIALIZED_OR_BE_ABSTRACT",
    "MUST_BE_INITIALIZED_OR_BE_ABSTRACT_WARNING",
    "MUST_BE_INITIALIZED_OR_BE_FINAL",
    "MUST_BE_INITIALIZED_OR_BE_FINAL_WARNING",
    "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT",
    "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT_WARNING",
    "EXPLICIT_FIELD_MUST_BE_INITIALIZED",
    "EXTENSION_PROPERTY_MUST_HAVE_ACCESSORS_OR_BE_ABSTRACT",
    "UNNECESSARY_LATEINIT",
    "PROPERTY_WITH_NO_TYPE_NO_INITIALIZER",
    "LATEINIT_PROPERTY_WITHOUT_TYPE",
    "ABSTRACT_PROPERTY_WITHOUT_TYPE",
    "BACKING_FIELD_IN_INTERFACE",
    "PROPERTY_INITIALIZER_IN_INTERFACE",
    "PROPERTY_INITIALIZER_NO_BACKING_FIELD",
    "EXTENSION_PROPERTY_WITH_BACKING_FIELD",
    "DELEGATED_PROPERTY_IN_INTERFACE",
    "EXPECTED_PROPERTY_INITIALIZER",
    "EXPECTED_DELEGATED_PROPERTY",
    "EXPECTED_LATEINIT_PROPERTY",
    "PRIVATE_PROPERTY_IN_INTERFACE",
    "ABSTRACT_PROPERTY_IN_NON_ABSTRACT_CLASS",
    "ABSTRACT_PROPERTY_WITH_INITIALIZER",
    "ABSTRACT_DELEGATED_PROPERTY",
    "REDUNDANT_OPEN_IN_INTERFACE",
    // FirPropertyInitializationChecker
    "INITIALIZATION_BEFORE_DECLARATION",
    "INITIALIZATION_BEFORE_DECLARATION_WARNING",
    // FirPropertyAccessorsTypesChecker
    "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY",
    "ABSTRACT_PROPERTY_WITH_GETTER",
    "WRONG_GETTER_RETURN_TYPE",
    "VAL_WITH_SETTER",
    "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY",
    "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY",
    "PRIVATE_SETTER_FOR_OPEN_PROPERTY",
    "ABSTRACT_PROPERTY_WITH_SETTER",
    "WRONG_SETTER_PARAMETER_TYPE",
    "WRONG_SETTER_RETURN_TYPE",
    "ACCESSOR_FOR_DELEGATED_PROPERTY",
    // FirMemberFunctionsChecker, FirNonMemberFunctionsChecker, FirInfixFunctionDeclarationChecker,
    // FirFunctionParameterChecker, FirNamedVarargChecker, FirFunctionNameChecker
    "FUNCTION_DECLARATION_WITH_NO_NAME",
    // FirTypeParameterInQualifiedAccessChecker
    "TYPE_PARAMETER_IS_NOT_AN_EXPRESSION",
    "TYPE_PARAMETER_ON_LHS_OF_DOT",
    "CALLABLE_REFERENCE_LHS_NOT_A_CLASS",
    // FirCommaInWhenConditionChecker
    "COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT",
    // FirOpenMemberChecker
    "NON_FINAL_MEMBER_IN_FINAL_CLASS",
    "NON_FINAL_MEMBER_IN_OBJECT",
    // FirPublishedApiChecker
    "NON_INTERNAL_PUBLISHED_API",
    // FirDefinitelyNotNullableChecker (not INCORRECT_RIGHT_COMPONENT_OF_INTERSECTION)
    "NULLABLE_ON_DEFINITELY_NOT_NULLABLE",
    "INCORRECT_LEFT_COMPONENT_OF_INTERSECTION",
    "ABSTRACT_FUNCTION_IN_NON_ABSTRACT_CLASS",
    "ABSTRACT_FUNCTION_WITH_BODY",
    "PRIVATE_FUNCTION_WITH_NO_BODY",
    "NON_ABSTRACT_FUNCTION_WITH_NO_BODY",
    "NON_MEMBER_FUNCTION_NO_BODY",
    "INAPPLICABLE_INFIX_MODIFIER",
    "MULTIPLE_VARARG_PARAMETERS",
    "FORBIDDEN_VARARG_PARAMETER_TYPE",
    "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE",
    "UNINITIALIZED_PARAMETER",
    "VAL_OR_VAR_ON_FUN_PARAMETER",
    "VAL_OR_VAR_ON_SECONDARY_CONSTRUCTOR_PARAMETER",
    "ASSIGNING_SINGLE_ELEMENT_TO_VARARG_IN_NAMED_FORM_FUNCTION_ERROR",
    "ASSIGNING_SINGLE_ELEMENT_TO_VARARG_IN_NAMED_FORM_FUNCTION_WARNING",
    "REDUNDANT_SPREAD_OPERATOR_IN_NAMED_FORM_IN_FUNCTION",
    "NAMED_ARGUMENTS_NOT_ALLOWED",
    // FirConfusingWhenBranchSyntaxChecker
    "CONFUSING_BRANCH_CONDITION_ERROR",
    "WRONG_CONDITION_SUGGEST_GUARD",
    // FirDivisionByZeroChecker, FirConstPropertyChecker
    "DIVISION_BY_ZERO",
    // FirWhenSubjectChecker
    "ILLEGAL_DECLARATION_IN_WHEN_SUBJECT",
    // FirPropertyFromParameterChecker
    "ABSTRACT_PROPERTY_IN_PRIMARY_CONSTRUCTOR_PARAMETERS",
    // FirPrefixAndSuffixSyntaxChecker and others
    "UNSUPPORTED",
    // FirPrivateToThisAccessChecker; visibility errors of resolution
    "INVISIBLE_REFERENCE",
    "INVISIBLE_REFERENCE_WARNING",
    // FirFunctionReturnTypeMismatchChecker and others; unstable smart casts of resolution
    "SMARTCAST_IMPOSSIBLE",
    // FirClassLiteralChecker
    "CLASS_LITERAL_LHS_NOT_A_CLASS",
    "CLASS_LITERAL_LHS_NOT_A_CLASS_WARNING",
    "EXPRESSION_OF_NULLABLE_TYPE_IN_CLASS_LITERAL_LHS",
    "EXPRESSION_OF_NULLABLE_TYPE_IN_CLASS_LITERAL_LHS_WARNING",
    "NULLABLE_TYPE_IN_CLASS_LITERAL_LHS",
    "WRONG_NUMBER_OF_TYPE_ARGUMENTS_IN_GET_CLASS_WARNING",
    "TYPE_ARGUMENTS_NOT_ALLOWED_WARNING",
    // FirMissingDependencyClassChecker, FirMissingDependencyClassInTypeAliasTypeChecker
    "MISSING_DEPENDENCY_CLASS",
    "MISSING_DEPENDENCY_CLASS_IN_EXPRESSION_TYPE",
    "MISSING_DEPENDENCY_CLASS_IN_TYPEALIAS",
    // FirPropertyAccessTypeArgumentsChecker, FirStandaloneQualifierChecker
    "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS",
    "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS_WARNING",
    // FirCallableReferenceChecker
    "SAFE_CALLABLE_REFERENCE_CALL",
    "CALLABLE_REFERENCE_TO_ANNOTATION_CONSTRUCTOR",
    "EXTENSION_IN_CLASS_REFERENCE_NOT_ALLOWED",
    "CALLABLE_REFERENCE_TO_CONTEXTUAL_DECLARATION",
    "MUTABLE_PROPERTY_WITH_CAPTURED_TYPE",
    // FirConventionFunctionCallChecker
    "NOT_FUNCTION_AS_OPERATOR",
    // FirDeprecationChecker, FirDeprecatedQualifierChecker, FirDeprecatedTypeChecker
    "TYPEALIAS_EXPANSION_DEPRECATION",
    "TYPEALIAS_EXPANSION_DEPRECATION_ERROR",
    "DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING",
    // FirRecursiveProblemChecker
    "TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM",
    // FirSuspendCallChecker (checkSuspendModifierForm)
    "MODIFIER_FORM_FOR_NON_BUILT_IN_SUSPEND",
    "MODIFIER_FORM_FOR_NON_BUILT_IN_SUSPEND_FUN_ERROR",
    "NON_MODIFIER_FORM_FOR_BUILT_IN_SUSPEND",
    // FirAnnotationChecker (use-site targets, `@DeprecatedSinceKotlin`)
    "INAPPLICABLE_TARGET_ON_PROPERTY",
    "INAPPLICABLE_TARGET_ON_PROPERTY_WARNING",
    "INAPPLICABLE_TARGET_PROPERTY_HAS_NO_BACKING_FIELD",
    "INAPPLICABLE_TARGET_PROPERTY_HAS_NO_DELEGATE",
    "INAPPLICABLE_TARGET_PROPERTY_IMMUTABLE",
    "INAPPLICABLE_FILE_TARGET",
    "INAPPLICABLE_ALL_TARGET",
    "WRONG_ANNOTATION_TARGET_WARNING",
    "DEPRECATED_SINCE_KOTLIN_OUTSIDE_KOTLIN_SUBPACKAGE",
    "DEPRECATED_SINCE_KOTLIN_WITHOUT_DEPRECATED",
    "DEPRECATED_SINCE_KOTLIN_WITH_DEPRECATED_LEVEL",
    // FirTypeAnnotationChecker
    "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET",
    "WRONG_EXTENSION_FUNCTION_TYPE",
    // FirAnnotationExpressionChecker
    "ANNOTATION_ON_ANNOTATION_ARGUMENT",
    "ANNOTATION_USED_AS_ANNOTATION_ARGUMENT",
    "DEPRECATED_SINCE_KOTLIN_WITHOUT_ARGUMENTS",
    "DEPRECATED_SINCE_KOTLIN_WITH_UNORDERED_VERSIONS",
    "ILLEGAL_KOTLIN_VERSION_STRING_VALUE",
    "NEWER_VERSION_IN_SINCE_KOTLIN",
    // FirForLoopChecker, FirSpreadOfNullableChecker
    "OPERATOR_MODIFIER_REQUIRED",
    "SPREAD_OF_NULLABLE",
    // FirLateinitIntrinsicApplicabilityChecker
    "LATEINIT_INTRINSIC_CALL_IN_INLINE_FUNCTION",
    "LATEINIT_INTRINSIC_CALL_ON_NON_ACCESSIBLE_PROPERTY",
    "LATEINIT_INTRINSIC_CALL_ON_NON_LATEINIT",
    "LATEINIT_INTRINSIC_CALL_ON_NON_LITERAL",
    // FirMultipleDefaultsInheritedFromSupertypesChecker
    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES",
    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_DEPRECATION_ERROR",
    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_DEPRECATION_WARNING",
    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE",
    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE_DEPRECATION_ERROR",
    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE_DEPRECATION_WARNING",
    // checkInconsistentTypeParameters (FirSupertypesChecker, FirTypeParameterBoundsChecker)
    "INCONSISTENT_TYPE_PARAMETER_VALUES",
    "INCONSISTENT_TYPE_PARAMETER_BOUNDS",
    // FirOptInUsageTypeRefChecker (inheritance), FirOptInAnnotationCallChecker,
    // FirOptInMarkedDeclarationChecker, FirOptInAnnotationClassChecker
    "OPT_IN_TO_INHERITANCE",
    "OPT_IN_TO_INHERITANCE_ERROR",
    "OPT_IN_WITHOUT_ARGUMENTS",
    "OPT_IN_ARGUMENT_IS_NOT_MARKER",
    "SUBCLASS_OPT_IN_INAPPLICABLE",
    "SUBCLASS_OPT_IN_ARGUMENT_IS_NOT_MARKER",
    "OPT_IN_MARKER_ON_WRONG_TARGET",
    "OPT_IN_MARKER_WITH_WRONG_RETENTION",
    "OPT_IN_MARKER_WITH_WRONG_TARGET",
    // Small declaration checkers (checkers/declaration/small_checkers.rs)
    "ANONYMOUS_FUNCTION_PARAMETER_WITH_DEFAULT_VALUE",
    "USELESS_VARARG_ON_PARAMETER",
    "ANONYMOUS_SUSPEND_FUNCTION",
    "VARIANCE_ON_TYPE_PARAMETER_NOT_ALLOWED",
    "INCORRECT_TYPE_PARAMETER_OF_PROPERTY",
    "LOCAL_EXTENSION_PROPERTY",
    "METHOD_OF_ANY_IMPLEMENTED_IN_INTERFACE",
    "UNSUPPORTED_SEALED_FUN_INTERFACE",
    "DELEGATION_SUPER_CALL_IN_ENUM_CONSTRUCTOR",
    "DATA_OBJECT_CUSTOM_EQUALS_OR_HASH_CODE",
    "EXPLICIT_BACKING_FIELD_IN_INTERFACE",
    "EXPLICIT_BACKING_FIELD_IN_ABSTRACT_PROPERTY",
    "NON_FINAL_PROPERTY_WITH_EXPLICIT_BACKING_FIELD",
    "EXPLICIT_BACKING_FIELD_IN_EXTENSION",
    "EXPECT_PROPERTY_WITH_EXPLICIT_BACKING_FIELD",
    "EXPLICIT_FIELD_VISIBILITY_MUST_BE_LESS_PERMISSIVE",
    "SINGLE_ANONYMOUS_FUNCTION_WITH_NAME_ERROR",
    "SINGLE_ANONYMOUS_FUNCTION_WITH_NAME_WARNING",
    // FirInlineDeclarationChecker (checkSuperCalls)
    "SUPER_CALL_FROM_PUBLIC_INLINE",
    // FirInlineBody{NamedFunction,RegularClass}Checker, inherited default values
    "NOT_YET_SUPPORTED_IN_INLINE",
    // Function type parameter checkers, FirFunctionTypeParametersSyntaxChecker,
    // FirMissingConstructorKeywordSyntaxChecker
    "DUPLICATE_PARAMETER_NAME_IN_FUNCTION_TYPE",
    "DEPRECATED_TYPE_PARAMETER_SYNTAX",
    "MISSING_CONSTRUCTOR_KEYWORD",
    // FirRepeatableAnnotationChecker
    "REPEATED_ANNOTATION_WITH_CONTAINER",
    "REPEATABLE_ANNOTATION_HAS_NESTED_CLASS_NAMED_CONTAINER_ERROR",
    "REPEATABLE_CONTAINER_MUST_HAVE_VALUE_ARRAY_ERROR",
    "REPEATABLE_CONTAINER_HAS_NON_DEFAULT_PARAMETER_ERROR",
    "REPEATABLE_CONTAINER_HAS_SHORTER_RETENTION_ERROR",
    "REPEATABLE_CONTAINER_TARGET_SET_NOT_A_SUBSET_ERROR",
    // FirDelegateUsesExtensionPropertyTypeParameterChecker
    "DELEGATE_USES_EXTENSION_PROPERTY_TYPE_PARAMETER_ERROR",
    // FirJvmDefaultChecker
    "JVM_DEFAULT_WITHOUT_COMPATIBILITY_NOT_IN_ENABLE_MODE",
    "JVM_DEFAULT_WITH_COMPATIBILITY_NOT_IN_NO_COMPATIBILITY_MODE",
    // FirStrictfpApplicabilityChecker, FirJvmSyntheticApplicabilityChecker
    "STRICTFP_ON_CLASS",
    "JVM_SYNTHETIC_ON_DELEGATE",
    // FirOverrideChecker (checkDataClassMembers)
    "DATA_CLASS_OVERRIDE_CONFLICT",
    "DATA_CLASS_OVERRIDE_DEFAULT_VALUES",
    // FirCyclicTypeBoundsChecker
    "CYCLIC_GENERIC_UPPER_BOUND",
    // FirPackageConflictsWithClassifierChecker
    "PACKAGE_CONFLICTS_WITH_CLASSIFIER",
    // FirContractChecker, FirContractNotFirstStatementChecker
    "CONTRACT_NOT_ALLOWED",
    "ERROR_IN_CONTRACT_DESCRIPTION",
    "ANNOTATION_IN_CONTRACT_ERROR",
    // FirExplicitApiDeclarationChecker
    "NO_EXPLICIT_VISIBILITY_IN_API_MODE",
    "NO_EXPLICIT_VISIBILITY_IN_API_MODE_WARNING",
    "NO_EXPLICIT_RETURN_TYPE_IN_API_MODE",
    "NO_EXPLICIT_RETURN_TYPE_IN_API_MODE_WARNING",
    // FirFunInterfaceDeclarationChecker
    "FUN_INTERFACE_WRONG_COUNT_OF_ABSTRACT_MEMBERS",
    "FUN_INTERFACE_CANNOT_HAVE_ABSTRACT_PROPERTIES",
    "FUN_INTERFACE_ABSTRACT_METHOD_WITH_TYPE_PARAMETERS",
    "FUN_INTERFACE_ABSTRACT_METHOD_WITH_DEFAULT_VALUE",
    // FirTailrecFunctionChecker
    "TAILREC_ON_VIRTUAL_MEMBER_ERROR",
    "NON_TAIL_RECURSIVE_CALL",
    "NO_TAIL_CALLS_FOUND",
    "TAIL_RECURSION_IN_TRY_IS_NOT_SUPPORTED",
    // FirEnumCompanionInEnumConstructorCallChecker
    "UNINITIALIZED_ENUM_COMPANION",
    // FirEnumEntryInitializationChecker (not FirUninitializedEnumChecker, its predecessor before 2.1)
    "UNINITIALIZED_ENUM_ENTRY",
    // FirPropertyHidesJavaFieldChecker
    "PROPERTY_HIDES_JAVA_FIELD",
    // FirSynchronizedAnnotationChecker, FirOverloadsChecker, FirJvmNameChecker, FirUpperBoundsChecker,
    // FirJvmExternalDeclarationChecker
    "SYNCHRONIZED_ON_INLINE",
    "SYNCHRONIZED_ON_SUSPEND_ERROR",
    "SYNCHRONIZED_IN_INTERFACE",
    "SYNCHRONIZED_IN_ANNOTATION",
    "SYNCHRONIZED_ON_VALUE_CLASS",
    "SYNCHRONIZED_ON_ABSTRACT",
    "OVERLOADS_INTERFACE",
    "OVERLOADS_ABSTRACT",
    "OVERLOADS_LOCAL",
    "OVERLOADS_ANNOTATION_CLASS_CONSTRUCTOR_ERROR",
    "OVERLOADS_PRIVATE",
    "OVERLOADS_WITHOUT_DEFAULT_ARGUMENTS",
    "ILLEGAL_JVM_NAME",
    "INAPPLICABLE_JVM_NAME",
    "UPPER_BOUND_CANNOT_BE_ARRAY",
    "EXTERNAL_DECLARATION_IN_INTERFACE",
    "EXTERNAL_DECLARATION_CANNOT_BE_ABSTRACT",
    "EXTERNAL_DECLARATION_CANNOT_HAVE_BODY",
    "EXTERNAL_DECLARATION_CANNOT_BE_INLINED",
    // FirTypeParameterBoundsChecker (the rest)
    "BOUNDS_NOT_ALLOWED_IF_BOUNDED_BY_TYPE_PARAMETER",
    "BOUND_ON_TYPE_ALIAS_PARAMETER_NOT_ALLOWED",
    "CONFLICTING_UPPER_BOUNDS",
    "ONLY_ONE_CLASS_BOUND_ALLOWED",
    "REPEATED_BOUND",
    "UPPER_BOUND_IS_EXTENSION_OR_CONTEXT_FUNCTION_TYPE",
    // FirMixedFunctionalTypesInSupertypesChecker
    "MIXING_SUSPEND_AND_NON_SUSPEND_SUPERTYPES",
    "MIXING_FUNCTIONAL_KINDS_IN_SUPERTYPES",
    // FirImplementationMismatchChecker (CONFLICTING_OVERLOADS above)
    "RETURN_TYPE_MISMATCH_ON_INHERITANCE",
    "PROPERTY_TYPE_MISMATCH_ON_INHERITANCE",
    "VAR_TYPE_MISMATCH_ON_INHERITANCE",
    "RETURN_TYPE_MISMATCH_BY_DELEGATION",
    "PROPERTY_TYPE_MISMATCH_BY_DELEGATION",
    "VAR_OVERRIDDEN_BY_VAL_BY_DELEGATION",
    "DIFFERENT_NAMES_FOR_THE_SAME_PARAMETER_IN_SUPERTYPES",
    "CONFLICTING_INHERITED_MEMBERS",
    // FirContractChecker (`checkContractNotAllowed`), FirContractNotFirstStatementChecker: the
    // entry above
    // FirJvmInconsistentOperatorFromJavaCallChecker
    "CONCURRENT_HASH_MAP_CONTAINS_OPERATOR_ERROR",
    // FirJvmReflectionApiCallChecker
    "NO_REFLECTION_IN_CLASS_PATH",
    // FirJavaAnnotationsChecker
    "DEPRECATED_JAVA_ANNOTATION",
    "POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION",
    // FirJvmProtectedInSuperClassCompanionCallChecker
    "SUBCLASS_CANT_CALL_COMPANION_PROTECTED_NON_STATIC",
    // FirJvmIdentityEqualsOnJavaValueBasedClass, FirJvmIdentitySensitiveCallWithValueTypeObjectChecker
    "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE",
    "SYNCHRONIZED_BLOCK_ON_JAVA_VALUE_BASED_CLASS",
    "SYNCHRONIZED_BLOCK_ON_VALUE_CLASS_OR_PRIMITIVE_ERROR",
    "SYNCHRONIZED_BLOCK_ON_VALUE_CLASS_OR_PRIMITIVE_WARNING",
    // FirPropertyFieldTypeChecker
    "PROPERTY_INITIALIZER_WITH_EXPLICIT_FIELD_DECLARATION",
    "VAR_PROPERTY_WITH_EXPLICIT_BACKING_FIELD",
    "LATEINIT_NULLABLE_BACKING_FIELD",
    "BACKING_FIELD_FOR_DELEGATED_PROPERTY",
    "PROPERTY_WITH_EXPLICIT_FIELD_AND_ACCESSORS",
    "REDUNDANT_EXPLICIT_BACKING_FIELD",
    "INCONSISTENT_BACKING_FIELD_TYPE",
    // FirOverrideChecker (ported before, now scored)
    "OVERRIDE_DEPRECATION",
    "CANNOT_WEAKEN_ACCESS_PRIVILEGE_WARNING",
    "CANNOT_CHANGE_ACCESS_PRIVILEGE_WARNING",
    // FirUpperBoundViolatedHelpers (type alias expansions)
    "UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION",
    "UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION_DEPRECATION_WARNING",
    // FirTypeInLhsOfCallableReferenceChecker
    "WRONG_NUMBER_OF_TYPE_ARGUMENTS_WARNING",
    "WRONG_NUMBER_OF_TYPE_ARGUMENTS_IN_LOCAL_CLASS_IN_LHS_WARNING",
    "INVALID_QUALIFIER_IN_LHS_OF_CALLABLE_REFERENCE_TO_STATIC_ERROR",
    "INVALID_QUALIFIER_IN_LHS_OF_CALLABLE_REFERENCE_TO_STATIC_WARNING",
    "PLACEHOLDER_PROJECTION_IN_QUALIFIER",
    "CONFLICTING_PROJECTION_IN_CALLABLE_REFERENCE_WARNING",
    // FirProjectionsOnNonClassTypeArgumentChecker
    "PROJECTION_ON_NON_CLASS_TYPE_ARGUMENT",
    // FirAmbiguousAnonymousTypeChecker
    "AMBIGUOUS_ANONYMOUS_TYPE_INFERRED",
    // FirJvmPolymorphicSignatureCallChecker
    "SPREAD_ON_SIGNATURE_POLYMORPHIC_CALL_ERROR",
    // CheckReceiverShadowedByContextParameter (resolution stage)
    "RECEIVER_SHADOWED_BY_CONTEXT_PARAMETER",
    // FirCoroutineContextAsContextParameterDeclarationChecker (and its type ref checker),
    // FirContextualPropertyWithBackingFieldChecker
    "COROUTINE_CONTEXT_AS_CONTEXT_PARAMETER_IS_RESERVED",
    "CONTEXT_PARAMETERS_WITH_BACKING_FIELD",
];

/// A factory listed twice would be scored twice (its stats and FP/FN lines doubled).
#[test]
fn scored_factories_are_unique() {
    for list in [FACTORIES, JAVA_FACTORIES] {
        let mut seen = std::collections::BTreeSet::new();
        let duplicates: Vec<&str> = list.iter().copied().filter(|f| !seen.insert(*f)).collect();
        assert!(duplicates.is_empty(), "listed more than once: {duplicates:?}");
    }
}

/// The factories scored in cases with Java sources: the Java-dependent JVM checkers. Other
/// factories are not scored there (those cases were skipped before the JVM checkers were ported).
const JAVA_FACTORIES: &[&str] = &[
    // FirRepeatableAnnotationChecker
    "REPEATED_ANNOTATION_WITH_CONTAINER",
    "REPEATABLE_ANNOTATION_HAS_NESTED_CLASS_NAMED_CONTAINER_ERROR",
    "REPEATABLE_CONTAINER_MUST_HAVE_VALUE_ARRAY_ERROR",
    "REPEATABLE_CONTAINER_HAS_NON_DEFAULT_PARAMETER_ERROR",
    "REPEATABLE_CONTAINER_HAS_SHORTER_RETENTION_ERROR",
    "REPEATABLE_CONTAINER_TARGET_SET_NOT_A_SUBSET_ERROR",
    // FirFieldAccessShadowedByInvisibleKotlinProperty
    "JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY",
    // FirJvmConflictsChecker
    "CLASSIFIER_REDECLARATION",
    // FirPropertyHidesJavaFieldChecker
    "PROPERTY_HIDES_JAVA_FIELD",
    // FirJvmInconsistentOperatorFromJavaCallChecker
    "CONCURRENT_HASH_MAP_CONTAINS_OPERATOR_ERROR",
    // FirJavaAnnotationsChecker
    "DEPRECATED_JAVA_ANNOTATION",
    "POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION",
    // FirJavaGenericVarianceViolationTypeChecker
    "JAVA_TYPE_MISMATCH",
];

fn kotlin_repo() -> PathBuf {
    std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/kotlin"))
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if !name.ends_with(".kt") {
                continue;
            }
            let stem = &name[..name.len() - 3];
            if stem.contains('.') {
                // `.fir.kt`, `.ll.kt`, `.reversed.kt`, ... are variants of a base test.
                continue;
            }
            let fir = p.with_file_name(format!("{stem}.fir.kt"));
            out.push(if fir.exists() { fir } else { p });
        }
    }
}

fn skip(case: &TestCase) -> Option<&'static str> {
    if case.files.iter().any(|f| !f.name.ends_with(".kt") && !f.name.ends_with(".java")) {
        return Some("non-Kotlin files");
    }
    for (d, v) in &case.directives {
        match d.as_str() {
            "TARGET_BACKEND" | "TARGET_PLATFORM" if !v.contains("JVM") => {
                return Some("non-JVM target")
            }
            // `LANGUAGE` and `LANGUAGE_FEATURE_TOGGLED` are applied by the runner ([`case_settings`]).
            "API_VERSION" | "LANGUAGE_VERSION" => return Some("language version"),
            "FIR_DISABLE_LAZY_RESOLVE_CHECKS"
            | "IGNORE_FIR"
            | "IGNORE_K2"
            | "ALLOW_KOTLIN_PACKAGE"
            | "STDLIB_COMPILATION" => return Some("special mode"),
            // `AnalysisFlags.ideMode`: set by the IDE only, no compiler option reaches it.
            "IDE_MODE" => return Some("IDE mode"),
            "MODULE" => {}
            _ => {}
        }
    }
    // Declarations newer than the kotlin-stdlib of the Gradle cache / unported features
    // (`IntroducedAt` is stable since 2.5; the 2.4 stdlib requires ExperimentalVersionOverloading).
    if case.files.iter().any(|f| {
        ["RichError", "WillBecomeValue", "KotlinActual", "IntroducedAt"]
            .iter()
            .any(|n| f.text.contains(n))
    }) {
        return Some("newer stdlib or unported feature");
    }
    None
}

/// The case's language settings ([`case_settings`]) with the analysis flags of the case:
/// explicit API mode of the `testsWithExplicitApi` / `testsWithExplicitReturnTypes` suites
/// (STRICT, as their upstream test classes configure it) and of `// EXPLICIT_API_MODE:`.
fn case_language_settings(path: &Path, root: &Path, case: &TestCase, language: &LanguageVersionSettings) -> LanguageVersionSettings {
    use ktrs_resolve::session::ExplicitApiMode;
    let mut s = language.clone();
    if path.starts_with(root.join("tests/testsWithExplicitApi")) {
        s.explicit_api_mode = ExplicitApiMode::Strict;
    }
    if path.starts_with(root.join("tests/testsWithExplicitReturnTypes")) {
        s.explicit_return_types = ExplicitApiMode::Strict;
    }
    // `RETURN_VALUE_CHECKER_MODE` of the `crv` (CHECKER) and `crvFull` (FULL) suites, and
    // `+AllowReturnsResultOfContract` of `crvFull/contracts`.
    s.return_value_checker = path.starts_with(root.join("tests/crv")) || path.starts_with(root.join("tests/crvFull"));
    if path.starts_with(root.join("tests/crvFull/contracts")) {
        s.explicit_features.insert("AllowReturnsResultOfContract".into(), true);
    }
    if let Some(v) = case.directive("JVM_DEFAULT_MODE") {
        s.jvm_default_mode = ktrs_resolve::session::JvmDefaultMode::from_compiler_value(v.trim()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    if let Some(v) = case.directive("EXPLICIT_API_MODE") {
        s.explicit_api_mode = ExplicitApiMode::from_compiler_value(&v.trim().to_lowercase()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    s
}

#[test]
#[ignore]
fn checkers_conformance() {
    let environment = TestEnvironment::locate();
    let root = kotlin_repo().join("compiler/testData/diagnostics");
    let mut files = Vec::new();
    collect(&root.join("tests"), &mut files);
    collect(&root.join("testsWithStdLib"), &mut files);
    if let Ok(filter) = std::env::var("KTRS_CONFORMANCE_FILTER") {
        files.retain(|p| p.to_string_lossy().contains(&filter));
    }
    let settings = DiagnosticSettings::default();
    // The default runners: `LanguageVersion.LATEST_STABLE` plus the test's `LANGUAGE` directives.
    let features = upstream_features(&kotlin_repo());
    let total = ktrs_conformance::shard::drive("checkers_conformance", &files, |range| {
        let mut out = Outcome::default();
        // The checkers recurse over deep expressions like body resolution does.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .stack_size(256 << 20)
            .build()
            .expect("thread pool");
        pool.install(|| {
            for path in &files[range] {
                let c = match run_case(path, &root, &environment, &settings, &features) {
                    Ok(c) => c,
                    Err(reason) => {
                        out.skip(reason);
                        continue;
                    }
                };
                match c {
                    Err(msg) => {
                        out.failed += 1;
                        out.report.push_str(&ktrs_conformance::shard::crash_line(path, &format!("panic: {msg}")));
                    }
                    Ok((case, actual, disabled, internal_errors)) => {
                        out.run += 1;
                        // Files whose resolution panicked (caught per file by the pipeline).
                        if let Some(msg) = internal_errors.first() {
                            out.report.push_str(&ktrs_conformance::shard::crash_line(path, &format!("internal error: {msg}")));
                        }
                        let has_java = case.files.iter().any(|f| f.name.ends_with(".java"));
                        let relevant = |n: &str| {
                            FACTORIES.contains(&n)
                                && (!has_java || JAVA_FACTORIES.contains(&n))
                                && !disabled.iter().any(|d| d == n)
                        };
                        let expected: Vec<&Diag> = case
                            .expected
                            .iter()
                            .filter(|d| relevant(&d.name) && !case.files[d.file].name.ends_with(".java"))
                            .collect();
                        if !has_java {
                            compare_messages(path, &case, &actual, &mut out);
                        }
                        // The verdict, all factories counted (scored or not).
                        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                        // `FRONTEND` means rejected only when the markup expects an error (factory
                        // table severities, deprecation factories by their `_ERROR` form, and the
                        // parser's SYNTAX) or `DIAGNOSTICS: -F` hides an error factory from it.
                        // OTHER_ERROR_WITH_REASON is not an error of the compiler: only the test
                        // handler reports it (`FirDiagnosticsHandler` runs
                        // `LossDiagnosticCollectorComponent` over files without errors;
                        // `collectLostDiagnosticsOnFile` has no other caller). kotlinc 2.4.21 compiles
                        // `testsWithStdLib/typealias/upperBoundViolated{,2}.kt` with a warning.
                        let is_error = |name: &str| {
                            name == "SYNTAX"
                                || name != "OTHER_ERROR_WITH_REASON"
                                    && ktrs_resolve::checkers::factory::find(name).is_some_and(|f| f.severity == ktrs_resolve::checkers::factory::FactorySeverity::Error)
                        };
                        let markup_has_error = case.expected.iter().any(|d| is_error(&d.name)) || disabled.iter().any(|d| is_error(d));
                        if let Some(kotlinc) = ktrs_conformance::shard::kotlinc_verdict(&text, markup_has_error) {
                            let ktrs_rejects = actual.iter().any(|d| d.4.starts_with("error:"));
                            if std::env::var_os("KTRS_CONFORMANCE_DUMP").is_some() {
                                for (file, start, end, factory, message) in actual.iter().filter(|d| d.4.starts_with("error:")) {
                                    let t = &case.files[*file].text[*start as usize..*end as usize];
                                    eprintln!("ERROR {} {}:{start} {factory} `{}` {message}", path.display(), case.files[*file].name, t.lines().next().unwrap_or(""));
                                }
                            }
                            if let Some(line) = ktrs_conformance::shard::verdict_line(&mut out, path, kotlinc, ktrs_rejects) {
                                out.report.push_str(&line);
                            }
                        }
                        for f in FACTORIES {
                            let e: Vec<_> = expected
                                .iter()
                                .filter(|d| d.name == *f)
                                .map(|d| (d.file, d.start, d.end))
                                .collect();
                            let a: Vec<_> = actual
                                .iter()
                                .filter(|d| d.3 == *f && relevant(d.3))
                                .map(|d| (d.0, d.1, d.2))
                                .collect();
                            // Multiset matching: kotlinc reports a diagnostic once per
                            // `reportOn`, so repeated diagnostics at one position count.
                            let mut unmatched_e = e.clone();
                            let mut unmatched_a = Vec::new();
                            for x in &a {
                                match unmatched_e.iter().position(|y| y == x) {
                                    Some(i) => {
                                        unmatched_e.swap_remove(i);
                                    }
                                    None => unmatched_a.push(*x),
                                }
                            }
                            let s = out.stats.entry(f.to_string()).or_default();
                            s.expected += e.len();
                            s.actual += a.len();
                            s.matched += a.len() - unmatched_a.len();
                            for x in &unmatched_a {
                                let t = &case.files[x.0].text;
                                out.report.push_str(&format!(
                                    "FP {f} {}:{} `{}`\n",
                                    path.display(),
                                    x.1,
                                    &t[x.1 as usize..x.2 as usize]
                                ));
                            }
                            for x in &unmatched_e {
                                let t = &case.files[x.0].text;
                                out.report.push_str(&format!(
                                    "FN {f} {}:{} `{}`\n",
                                    path.display(),
                                    x.1,
                                    &t[x.1 as usize..x.2 as usize]
                                ));
                            }
                        }
                    }
                }
            }
        });
        out
    });
    let Some(total) = total else { return };
    total.print();
    if let Some(out) = std::env::var_os("KTRS_CONFORMANCE_OUT") {
        let mut lines: Vec<&str> = total.report.lines().collect();
        lines.sort();
        std::fs::write(out, lines.join("\n")).expect("write report");
    }
}

/// (file index, start, end, factory, `severity: message` as in `.diag.txt` files).
type Actual = Vec<(usize, u32, u32, &'static str, String)>;

fn dump_file_name(name: &str) -> String {
    name.replace('/', "__")
}

/// Writes `ktrs.txt` of a dumped case: the diagnostics of its Kotlin files as `ktrs check`
/// prints them (columns in characters, as kotlinc counts them).
fn dump_messages(dir: &Path, files: &[(String, String)], trees: &[ktrs_syntax::SyntaxTree], diagnostics: &[ktrs_resolve::diagnostics::Diagnostic]) {
    let kotlin: Vec<&(String, String)> = files.iter().filter(|(n, _)| !n.ends_with(".java")).collect();
    let mut lines = Vec::new();
    for d in diagnostics {
        let (name, text) = kotlin[d.file.idx()];
        let Some((start, _)) = d.range(&trees[d.file.idx()]) else { continue };
        let before = &text[..start as usize];
        let line = before.matches('\n').count() + 1;
        let col = before.chars().count() - before.rfind('\n').map(|p| before[..=p].chars().count()).unwrap_or(0) + 1;
        let prefix = if d.severity == ktrs_resolve::diagnostics::Severity::Error { "e" } else { "w" };
        let path = dir.join(dump_file_name(name));
        let entry = format!("{prefix}: file://{}:{line}:{col} {}\t{}\t{}", path.display(), ktrs_resolve::checkers::messages::render_or_raw(d.factory, &d.args).replace('\n', "\\n"), d.factory, d.args.len());
        // A message repeated at one position prints once (`GroupingMessageCollector`).
        if !lines.contains(&entry) {
            lines.push(entry);
        }
    }
    let file = dir.join("ktrs.txt");
    std::fs::write(&file, lines.join("\n")).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
}

/// Compares the messages of the diagnostics with the compiler's of the case's `.diag.txt`
/// (`/<file>:<line>:<column>: <severity>: <message>` entries): every diagnostic at a position
/// and severity of an entry is compared. Mismatches are `MSG` report lines (newlines as `\n`).
fn compare_messages(path: &Path, case: &TestCase, actual: &Actual, out: &mut Outcome) {
    let diag = PathBuf::from(format!("{}.diag.txt", path.to_string_lossy().trim_end_matches(".kt")));
    let Ok(text) = std::fs::read_to_string(&diag) else { return };
    let header = |l: &str| -> Option<(String, String)> {
        let rest = l.strip_prefix('/')?;
        let mut parts = rest.splitn(4, ':');
        let (file, line, col) = (parts.next()?, parts.next()?, parts.next()?);
        line.parse::<u32>().ok()?;
        col.parse::<u32>().ok()?;
        let message = parts.next()?.strip_prefix(' ')?;
        ["error: ", "warning: ", "info: "].iter().any(|s| message.starts_with(s)).then(|| (format!("{file}:{line}:{col}"), message.to_string()))
    };
    // Entries are separated by an empty line; messages may span lines.
    let mut expected: Vec<(String, String)> = Vec::new();
    for l in text.lines() {
        match header(l) {
            Some(e) => expected.push(e),
            None => {
                if let Some((_, m)) = expected.last_mut() {
                    m.push('\n');
                    m.push_str(l);
                }
            }
        }
    }
    for (_, m) in &mut expected {
        while m.ends_with('\n') {
            m.pop();
        }
    }
    for (file, start, _, _, message) in actual {
        let f = &case.files[*file];
        let before = &f.text[..*start as usize];
        let line = before.matches('\n').count() + 1;
        let col = before.chars().count() - before.rfind('\n').map(|p| before[..=p].chars().count()).unwrap_or(0) + 1;
        let at = format!("{}:{line}:{col}", f.name);
        let severity = message.split(':').next().unwrap_or("");
        let candidates: Vec<usize> = expected.iter().enumerate().filter(|(_, (p, m))| *p == at && m.split(':').next() == Some(severity)).map(|(i, _)| i).collect();
        if candidates.is_empty() {
            continue;
        }
        out.messages_compared += 1;
        match candidates.iter().find(|i| expected[**i].1 == *message) {
            Some(i) => {
                out.messages_identical += 1;
                expected.remove(*i);
            }
            None => out.report.push_str(&format!(
                "MSG {} {at} actual {:?} expected {:?}\n",
                path.display(),
                message,
                candidates.iter().map(|i| expected[*i].1.as_str()).collect::<Vec<_>>()
            )),
        }
    }
}

/// Resolves and checks one test case: `None` when skipped, `Err` on a panic.
fn run_case(
    path: &Path,
    root: &Path,
    environment: &TestEnvironment,
    settings: &DiagnosticSettings,
    features: &BTreeMap<String, UpstreamFeature>,
) -> Result<Result<(TestCase, Actual, Vec<String>, Vec<String>), String>, &'static str> {
    if std::env::var_os("KTRS_CONFORMANCE_TRACE").is_some() {
        eprintln!("CASE {}", path.display());
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return Err("unreadable");
    };
    // The test framework also accepts directives without a space after `//`.
    let text = text
        .replace("\n//FILE:", "\n// FILE:")
        .replace("\n//MODULE:", "\n// MODULE:");
    let depends_on = text
        .lines()
        .any(|l| l.starts_with("// MODULE:") && l.matches('(').count() >= 3);
    if path.components().any(|c| c.as_os_str() == "multiplatform")
        || text.contains("-common")
        || depends_on
    {
        return Err("multiplatform");
    }
    let name = path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .replace(".fir.kt", ".kt");
    // JvmDiagnosticConfiguration applies LANGUAGE: +CollectionLiterals to this
    // entire directory. Like explicit LANGUAGE directives below, this unported
    // experimental mode must not be scored using the default language settings.
    if path.starts_with(root.join("tests/collectionLiterals")) {
        return Err("collection literals");
    }
    // `tests/headerMode` runs with `-Xheader-mode` (AbstractFirHeaderModeDiagnosticTest: bodies are
    // dropped before resolution, so e.g. a non-inline function body is never checked). `ktrs check`
    // has no such mode.
    if path.starts_with(root.join("tests/headerMode")) {
        return Err("header mode");
    }
    // The expectation of this test holds only when module `lib` is a binary dependency
    // (`DependencyKind.Binary`, as the test's own comment says): annotations of annotation
    // properties are then not loaded and `@Deprecated(ERROR)` is not seen. The suite resolves the
    // modules of a test from source, where kotlinc 2.4.21 reports the same DEPRECATION_ERROR.
    if path.ends_with("annotations/LoadAnnotationsOnAnnotationProperties_before.kt") {
        return Err("binary module dependency");
    }
    let Ok(mut case) = parse_test(&text, &name) else {
        return Err("markup");
    };
    case.directives.splice(0..0, environment::default_directives(path, root));
    if let Some(reason) = skip(&case) {
        return Err(reason);
    }
    let language = case_settings(&case.directives, Configuration::Stable, features)?;
    // Kotlin's JvmDiagnosticConfiguration disables DEFAULT_UNUSED_DIAGNOSTICS
    // by default, enabling them for these suites and through DIAGNOSTICS: +NAME.
    let unused_enabled = ["tests/crv", "tests/crvFull", "tests/controlFlowAnalysis", "tests/extraCheckers"]
        .iter().any(|dir| path.starts_with(root.join(dir)));
    let mut disabled: Vec<String> = if unused_enabled { vec![] } else {
        vec!["UNUSED_EXPRESSION".into(), "UNUSED_LAMBDA_EXPRESSION".into()]
    };
    if let Some(directives) = case.directive("DIAGNOSTICS") {
        for directive in directives.split_whitespace().map(|t| t.trim_end_matches(',')) {
            if let Some(name) = directive.strip_prefix('-') {
                disabled.push(name.to_owned());
            } else if let Some(name) = directive.strip_prefix('+') {
                disabled.retain(|d| d != name);
            }
        }
    }
    // Modules.
    let module_names: Vec<String> = if case.modules.is_empty() {
        vec!["main".into()]
    } else {
        case.modules.iter().map(|m| m.name.clone()).collect()
    };
    let mut modules: Vec<MemoryModule> = module_names
        .iter()
        .map(|n| MemoryModule {
            name: n.clone(),
            files: Vec::new(),
            dependencies: Vec::new(),
            friends: Vec::new(),
            language: case_language_settings(path, root, &case, &language),
        })
        .collect();
    // `// MODULE: name(dependencies)(friends)(dependsOn)`.
    for line in text.lines() {
        let Some(spec) = line.strip_prefix("// MODULE:") else {
            continue;
        };
        let spec = spec.trim();
        let name = spec
            .split(|c: char| c == '(' || c.is_whitespace())
            .next()
            .unwrap_or("");
        let Some(i) = module_names.iter().position(|n| n == name) else {
            continue;
        };
        let groups: Vec<Vec<usize>> = spec[name.len()..]
            .split(')')
            .filter_map(|g| g.trim().strip_prefix('('))
            .map(|g| {
                g.split(',')
                    .map(str::trim)
                    .filter_map(|d| module_names.iter().position(|n| n == d))
                    .collect()
            })
            .collect();
        modules[i].dependencies = groups.first().cloned().unwrap_or_default();
        modules[i].friends = groups.get(1).cloned().unwrap_or_default();
        for f in modules[i].friends.clone() {
            if !modules[i].dependencies.contains(&f) {
                modules[i].dependencies.push(f);
            }
        }
    }
    // File indices in the test map to FileIds in module order.
    let mut file_order: Vec<usize> = Vec::new();
    for (mi, mn) in module_names.iter().enumerate() {
        for (fi, f) in case.files.iter().enumerate() {
            let in_module = match &f.module {
                Some(m) => m == mn,
                None => mi == 0,
            };
            if in_module {
                modules[mi].files.push((f.name.clone(), f.text.clone()));
                // Java sources get no `FileId`.
                if !f.name.ends_with(".java") {
                    file_order.push(fi);
                }
            }
        }
    }
    // Helper files added by test directives (`AbstractKotlinCompilerTest` helpers).
    let helpers = root.join("helpers");
    for (directive, files) in [
        ("CHECK_TYPE", &["types/checkType.kt"][..]),
        (
            "CHECK_TYPE_WITH_EXACT",
            &["types/checkTypeWithExact.kt"][..],
        ),
        (
            "WITH_COROUTINES",
            &[
                "coroutines/CoroutineHelpers.kt",
                "coroutines/CoroutineUtil.kt",
            ][..],
        ),
        ("INFERENCE_HELPERS", &["inference/inferenceUtils.kt"][..]),
    ] {
        if case.has_directive(directive) {
            for f in files {
                let text = std::fs::read_to_string(helpers.join(f)).expect("helper file");
                // After the Kotlin files of the first module (FileIds are assigned in module order).
                let kotlin_files = modules[0].files.iter().filter(|(n, _)| !n.ends_with(".java")).count();
                file_order.insert(kotlin_files, usize::MAX);
                modules[0].files.push((f.to_string(), text));
            }
        }
    }
    // `KTRS_CONFORMANCE_MESSAGES_DIR`: single-module cases are written there for a comparison
    // of all messages with kotlinc (scripts/messages/compare_conformance.sh).
    let dump = std::env::var_os("KTRS_CONFORMANCE_MESSAGES_DIR").filter(|_| modules.len() == 1).map(|d| {
        let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('/', "__");
        let dir = PathBuf::from(d).join(rel);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        for (name, text) in &modules[0].files {
            let file = dir.join(dump_file_name(name));
            std::fs::write(&file, text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        }
        dir
    });
    let project = build(&modules, &environment.classpath(path, root, &case));
    // `// OPT_IN: a.B, c.D` or `a.B c.D` (the `-opt-in` compiler argument; values split as
    // `RegisteredDirectivesParser.SPACES_PATTERN`).
    let mut case_settings = settings.clone();
    if let Some(v) = case.directive("OPT_IN") {
        case_settings.opt_in.extend(v.split(|c: char| c == ',' || c.is_whitespace()).filter(|m| !m.is_empty()).map(str::to_string));
    }
    // `AnalysisFlags.dontWarnOnErrorSuppression`.
    if case.has_directive("DONT_WARN_ON_ERROR_SUPPRESSION") {
        case_settings.dont_warn_on_error_suppression = true;
    }
    let settings = &case_settings;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let resolved = project.resolve_all();
        let internal_errors: Vec<String> = resolved.internal_errors.iter().map(|(_, msg)| msg.clone()).collect();
        let file_ids: Vec<FileId> = (0..resolved.trees.len() as u32).map(FileId::new).collect();
        let trees = &resolved.trees;
        let all = resolved
            .diagnostics
            .iter()
            .map(|(d, _)| d.clone())
            .collect();
        let checked = check_files(
            resolved.phase,
            &|f: FileId| &trees[f.idx()],
            &file_ids,
            &|_| settings,
            all,
        );
        if let Some(dir) = &dump {
            dump_messages(dir, &modules[0].files, trees, &checked);
        }
        let actual = checked
            .into_iter()
            .filter(|d| file_order[d.file.idx()] != usize::MAX)
            .filter_map(|d| {
                let severity = match d.severity {
                    ktrs_resolve::diagnostics::Severity::Error => "error",
                    ktrs_resolve::diagnostics::Severity::Warning => "warning",
                    _ => "info",
                };
                let message = format!("{severity}: {}", ktrs_resolve::checkers::messages::render_or_raw(d.factory, &d.args));
                // The vendored test data is the ported release's: its positioning strategies.
                settings
                    .range_in(&d, &trees[d.file.idx()], ktrs_resolve::diagnostics::TreeView::Psi)
                    .map(|(s, e)| (file_order[d.file.idx()], s, e, d.factory, message))
            })
            .collect::<Actual>();
        (actual, internal_errors)
    }));
    Ok(match result {
        Ok((mut actual, internal_errors)) => {
            // `FirDiagnosticsHandler` drops UNDERSCORE_USAGE_WITHOUT_BACKTICKS from the
            // diagnostics of a CHECK_TYPE test (the helper's `_<T>()`).
            if case.has_directive("CHECK_TYPE") {
                actual.retain(|d| d.3 != "UNDERSCORE_USAGE_WITHOUT_BACKTICKS");
            }
            Ok((case, actual, disabled, internal_errors))
        }
        Err(e) => Err(e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()),
    })
}
