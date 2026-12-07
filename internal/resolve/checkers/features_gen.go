package checkers

// Generated from crates/kestrel_resolve/src/checkers/features.rs: the LanguageFeature entries the
// checkers branch on (upstream names, LanguageFeature.sinceVersion of kotlinc 2.4.21).

import ts "github.com/agatan/kestrel/internal/sema/typesystem"

// Feature is a LanguageFeature with its sinceVersion (HasSince false: not enabled by default).
type Feature struct {
	Name     string
	Since    ts.LanguageVersion
	HasSince bool
}

var (
	FeatureDataClassCopyRespectsConstructorVisibility                          = Feature{Name: "DataClassCopyRespectsConstructorVisibility"}
	FeatureDontIgnoreUpperBoundViolatedOnImplicitArguments                     = Feature{Name: "DontIgnoreUpperBoundViolatedOnImplicitArguments", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureProperSupportOfInnerClassesInCallableReferenceLHS                   = Feature{Name: "ProperSupportOfInnerClassesInCallableReferenceLHS", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureProhibitCallableReferencesToStaticsWithTypeArgumentsOrNullMarkInLhs = Feature{Name: "ProhibitCallableReferencesToStaticsWithTypeArgumentsOrNullMarkInLhs"}
	FeatureEnableDfaWarningsInK2                                               = Feature{Name: "EnableDfaWarningsInK2", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureReportExposedTypeForMoreCasesOfTypeParameterBounds                  = Feature{Name: "ReportExposedTypeForMoreCasesOfTypeParameterBounds", Since: ts.LanguageVersion{Major: 2, Minor: 2}, HasSince: true}
	FeatureReportExposedTypeForInternalTypeParameterBounds                     = Feature{Name: "ReportExposedTypeForInternalTypeParameterBounds", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureAllowCheckForErasedTypesInContracts                                 = Feature{Name: "AllowCheckForErasedTypesInContracts", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureReportErrorsForComparisonOperators                                  = Feature{Name: "ReportErrorsForComparisonOperators"}
	FeatureProhibitInlineModifierOnPrimaryConstructorParameters                = Feature{Name: "ProhibitInlineModifierOnPrimaryConstructorParameters", Since: ts.LanguageVersion{Major: 2, Minor: 1}, HasSince: true}
	FeatureProperUninitializedEnumEntryAccessAnalysis                          = Feature{Name: "ProperUninitializedEnumEntryAccessAnalysis", Since: ts.LanguageVersion{Major: 2, Minor: 1}, HasSince: true}
	FeatureLocalVariableTargetedAnnotationOnDestructuring                      = Feature{Name: "LocalVariableTargetedAnnotationOnDestructuring", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureForbidInlineEnumEntries                                             = Feature{Name: "ForbidInlineEnumEntries", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureForbidExternalEnumEntriesAndPrimaryConstructorProperties            = Feature{Name: "ForbidExternalEnumEntriesAndPrimaryConstructorProperties", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureNoDeprecationOnImportStatements                                     = Feature{Name: "NoDeprecationOnImportStatements", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureReportDeprecatedCompanionInDelegation                               = Feature{Name: "ReportDeprecatedCompanionInDelegation", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureReportOptInUsageOnCompanionObjectAccesses                           = Feature{Name: "ReportOptInUsageOnCompanionObjectAccesses", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureForbidArrayOfNothingInLhsOfClassLiteral                             = Feature{Name: "ForbidArrayOfNothingInLhsOfClassLiteral", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureNestedTypeAliases                                                   = Feature{Name: "NestedTypeAliases", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureLocalTypeAliases                                                    = Feature{Name: "LocalTypeAliases"}
	FeatureProhibitJavaClassInheritingPrivateKotlinClass                       = Feature{Name: "ProhibitJavaClassInheritingPrivateKotlinClass", Since: ts.LanguageVersion{Major: 2, Minor: 1}, HasSince: true}
	FeatureReferencesToSyntheticJavaProperties                                 = Feature{Name: "ReferencesToSyntheticJavaProperties"}
	FeatureCheckOptInOnPureEnumEntries                                         = Feature{Name: "CheckOptInOnPureEnumEntries", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureMultiPlatformProjects                                               = Feature{Name: "MultiPlatformProjects"}
	FeatureCompanionBlocksAndExtensions                                        = Feature{Name: "CompanionBlocksAndExtensions"}
	FeatureFullValueClasses                                                    = Feature{Name: "FullValueClasses"}
	FeatureForbidInitializationBeforeDeclarationInAnonymous                    = Feature{Name: "ForbidInitializationBeforeDeclarationInAnonymous", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureProhibitOpenValDeferredInitialization                               = Feature{Name: "ProhibitOpenValDeferredInitialization", Since: ts.LanguageVersion{Major: 2, Minor: 0}, HasSince: true}
	FeatureProhibitMissedMustBeInitializedWhenThereIsNoPrimaryConstructor      = Feature{Name: "ProhibitMissedMustBeInitializedWhenThereIsNoPrimaryConstructor", Since: ts.LanguageVersion{Major: 2, Minor: 0}, HasSince: true}
	FeatureFunctionalTypeWithExtensionAsSupertype                              = Feature{Name: "FunctionalTypeWithExtensionAsSupertype"}
	FeatureForbidAliasedRepeatedAnnotationsOnExpressionsInMultiplatform        = Feature{Name: "ForbidAliasedRepeatedAnnotationsOnExpressionsInMultiplatform", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureAnnotationDefaultTargetMigrationWarning                             = Feature{Name: "AnnotationDefaultTargetMigrationWarning", Since: ts.LanguageVersion{Major: 2, Minor: 2}, HasSince: true}
	FeaturePropertyParamAnnotationDefaultTargetMode                            = Feature{Name: "PropertyParamAnnotationDefaultTargetMode", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureProhibitFunctionCallsInDefaultParametersOfInline                    = Feature{Name: "ProhibitFunctionCallsInDefaultParametersOfInline", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureForbidJvmAnnotationsOnAnnotationParameters                          = Feature{Name: "ForbidJvmAnnotationsOnAnnotationParameters", Since: ts.LanguageVersion{Major: 2, Minor: 2}, HasSince: true}
	FeatureForbidFieldAnnotationsOnAnnotationParameters                        = Feature{Name: "ForbidFieldAnnotationsOnAnnotationParameters", Since: ts.LanguageVersion{Major: 2, Minor: 2}, HasSince: true}
	FeatureAllowReturnInExpressionBodyWithExplicitType                         = Feature{Name: "AllowReturnInExpressionBodyWithExplicitType", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureForbidReturnInExpressionBodyWithoutExplicitTypeEdgeCases            = Feature{Name: "ForbidReturnInExpressionBodyWithoutExplicitTypeEdgeCases", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureReportReificationProblemsInDnnAndFlexible                           = Feature{Name: "ReportReificationProblemsInDnnAndFlexible", Since: ts.LanguageVersion{Major: 2, Minor: 6}, HasSince: true}
	FeatureNullableNothingInReifiedPosition                                    = Feature{Name: "NullableNothingInReifiedPosition", Since: ts.LanguageVersion{Major: 2, Minor: 1}, HasSince: true}
	FeatureCollectionLiteralsBasedAnnotationResolution                         = Feature{Name: "CollectionLiteralsBasedAnnotationResolution"}
	FeatureConditionImpliesReturnsContracts                                    = Feature{Name: "ConditionImpliesReturnsContracts", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureHoldsInContracts                                                    = Feature{Name: "HoldsInContracts", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureForbidPrivateToThisUnboundCallableReferences                        = Feature{Name: "ForbidPrivateToThisUnboundCallableReferences", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureForbidClassLiteralWithPotentiallyNullableReifiedLhs                 = Feature{Name: "ForbidClassLiteralWithPotentiallyNullableReifiedLhs", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureForbidUselessTypeArgumentsIn25                                      = Feature{Name: "ForbidUselessTypeArgumentsIn25", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureForbidUsingExpressionTypesWithInaccessibleContent                   = Feature{Name: "ForbidUsingExpressionTypesWithInaccessibleContent", Since: ts.LanguageVersion{Major: 2, Minor: 2}, HasSince: true}
	FeatureForbidTypeAliasWithMissingDependencyType                            = Feature{Name: "ForbidTypeAliasWithMissingDependencyType", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureAllowEagerSupertypeAccessibilityChecks                              = Feature{Name: "AllowEagerSupertypeAccessibilityChecks", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureForbidLambdaParameterWithMissingDependencyType                      = Feature{Name: "ForbidLambdaParameterWithMissingDependencyType", Since: ts.LanguageVersion{Major: 2, Minor: 1}, HasSince: true}
	FeatureContextParameters                                                   = Feature{Name: "ContextParameters", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureContextReceivers                                                    = Feature{Name: "ContextReceivers"}
	FeatureCallableReferencesToContextual                                      = Feature{Name: "CallableReferencesToContextual"}
	FeatureReportDeprecationsOfClassifiersInImplicitInvokes                    = Feature{Name: "ReportDeprecationsOfClassifiersInImplicitInvokes", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureReportDeprecationsOfOuterImportedClasses                            = Feature{Name: "ReportDeprecationsOfOuterImportedClasses", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureAllowAnnotationsOnArgumentsOfAnnotations                            = Feature{Name: "AllowAnnotationsOnArgumentsOfAnnotations", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureFixedUninitializedEnumCompanionCheck                                = Feature{Name: "FixedUninitializedEnumCompanionCheck", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureAllowAnyAsAnActualTypeForExpectInterface                            = Feature{Name: "AllowAnyAsAnActualTypeForExpectInterface"}
	FeatureAllowContractsOnPropertyAccessors                                   = Feature{Name: "AllowContractsOnPropertyAccessors", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureAllowContractsOnSomeOperators                                       = Feature{Name: "AllowContractsOnSomeOperators", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureProperFieldAccessGenerationForFieldAccessShadowedByKotlinProperty   = Feature{Name: "ProperFieldAccessGenerationForFieldAccessShadowedByKotlinProperty"}
	FeatureProhibitUseSiteGetTargetAnnotations                                 = Feature{Name: "ProhibitUseSiteGetTargetAnnotations", Since: ts.LanguageVersion{Major: 2, Minor: 0}, HasSince: true}
	FeatureAnnotationAllUseSiteTarget                                          = Feature{Name: "AnnotationAllUseSiteTarget", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
	FeatureAllowReturnsResultOfContract                                        = Feature{Name: "AllowReturnsResultOfContract", Since: ts.LanguageVersion{Major: 2, Minor: 5}, HasSince: true}
	FeatureAllowAccessToProtectedFieldFromSuperCompanion                       = Feature{Name: "AllowAccessToProtectedFieldFromSuperCompanion", Since: ts.LanguageVersion{Major: 2, Minor: 1}, HasSince: true}
)
