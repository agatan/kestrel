package typesystem

// languageFeatureNames are the upstream LanguageFeature names, in declaration order.
var languageFeatureNames = [...]string{"ImprovedVarianceInCst", "ElvisInferenceImprovementsIn21", "ResolveTopLevelLambdasAsSyntheticCallArgument", "ApproximateLocalTypesInPublicDeclarations", "ImprovedResolutionInSecondaryConstructors", "ResolveEqualsRhsInDependentContextWithCompletion", "ContextSensitiveResolutionUsingExpectedType", "ImprovedExhaustivenessChecksIn21", "ImprovedExhaustivenessChecksIn23", "DataFlowBasedExhaustiveness", "ImprovedExhaustivenessCheckForSubjectVariable24", "FixesForIntersectionTypesIn25", "ChangedIntersectionWithRecursiveCapturedType", "CapturedTypeApproximationReworked", "AvoidApproximationOfRecursiveCapturedTypesWithNoReason", "LexicographicVariableReadinessCalculation", "AllowEmptyIntersectionsInResultTypeResolver", "InferenceEnhancementsIn21", "StricterConstraintIncorporationRecursionDetector", "ForkIsNotSuccessfulWhenNoBranchIsSuccessful", "ConsiderForkPointsWhenCheckingContradictions", "ImprovedCapturedTypeApproximationInInference", "PCLAEnhancementsIn21", "FixationEnhancementsIn22", "InferenceEnhancementsIn23", "DisableMaxTypeDepthFromInitialConstraints", "DiscriminateNothingAsNullabilityConstraintInInference", "ReportUpperBoundViolatedInCallArgumentInteractions", "OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers", "EnhancementsOfSecondIncorporationKind25", "CallCompletionRefinementsFor25", "ForbidInferringTypeVariablesIntoEmptyIntersection", "EagerLambdaAnalysis", "CallableReferenceOverloadResolutionInLambda", "CacheLocalVariableScopes", "CheckLambdaAgainstTypeVariableContradictionInResolution", "CompanionBlocksAndExtensions", "ContextParameters", "ContextReceivers", "CorrectSpecificityCheckForSignedAndUnsigned", "DisableCompatibilityModeForNewInference", "DiscriminateSuspendInOverloadResolution", "DoNotRunSuspendConversionForLambdaReturnStatements", "DontMakeExplicitNullableJavaTypeArgumentsFlexible", "ExplicitContextArguments", "ForbidEnumEntryNamedEntries", "ImplicitSignedToUnsignedIntegerConversion", "SkipHiddenObjectsInResolution", "UnitConversionsOnArbitraryExpressions", "ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables", "RefinedVarargConversionRulesForCallableReferences", "ForbidGetSetValueWithTooManyParameters", "ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects", "ReportTypeVarianceConflictsInDnnAndFlexible", "CollectionLiterals", "ForbidAnnotationsTypeArgumentsAndParenthesesForPackageQualifier", "IntrinsicConstEvaluation", "NameBasedDestructuring", "ProperUninitializedEnumEntryAccessAnalysis", "FixedUninitializedEnumCompanionCheck"}

// String is the upstream name (LanguageFeature.name).
func (f LanguageFeature) String() string { return languageFeatureNames[f] }

// LanguageFeatureNamed is the feature with the upstream name name (false: kestrel does not model it).
func LanguageFeatureNamed(name string) (LanguageFeature, bool) {
	for i, n := range languageFeatureNames {
		if n == name {
			return LanguageFeature(i), true
		}
	}
	return 0, false
}
