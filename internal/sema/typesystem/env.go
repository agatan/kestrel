package typesystem

// The boundary between the type system and the symbol layer (port of
// crates/kestrel_sema/src/typesystem/env.rs). Upstream, ConeTypeContext reaches classifier facts
// through FirSession; Env is exactly that surface, so the symbol layer can implement it with
// lazy phase resolution.

import . "github.com/agatan/kestrel/internal/sema"

// ClassInfo are the classifier facts the type system needs about a class-like symbol.
type ClassInfo struct {
	Like ClassLikeKind
	// Status is the resolved status (modality, inner, value, expect, ...).
	Status Status
}

// ClassKind is the class kind; false for anonymous objects and type aliases.
func (i ClassInfo) ClassKind() (ClassKind, bool) { return i.Like.Class, i.Like.Tag == LikeClass }
func (i ClassInfo) Modality() Modality           { return i.Status.Modality }

// LanguageFeature is a feature the ported algorithms branch on (upstream
// org.jetbrains.kotlin.config.LanguageFeature names).
type LanguageFeature uint8

const (
	ImprovedVarianceInCst LanguageFeature = iota
	ElvisInferenceImprovementsIn21
	ResolveTopLevelLambdasAsSyntheticCallArgument
	ApproximateLocalTypesInPublicDeclarations
	ImprovedResolutionInSecondaryConstructors
	ResolveEqualsRhsInDependentContextWithCompletion
	ContextSensitiveResolutionUsingExpectedType
	ImprovedExhaustivenessChecksIn21
	ImprovedExhaustivenessChecksIn23
	DataFlowBasedExhaustiveness
	ImprovedExhaustivenessCheckForSubjectVariable24
	FixesForIntersectionTypesIn25
	ChangedIntersectionWithRecursiveCapturedType
	CapturedTypeApproximationReworked
	AvoidApproximationOfRecursiveCapturedTypesWithNoReason
	LexicographicVariableReadinessCalculation
	AllowEmptyIntersectionsInResultTypeResolver
	InferenceEnhancementsIn21
	StricterConstraintIncorporationRecursionDetector
	ForkIsNotSuccessfulWhenNoBranchIsSuccessful
	ConsiderForkPointsWhenCheckingContradictions
	ImprovedCapturedTypeApproximationInInference
	PCLAEnhancementsIn21
	FixationEnhancementsIn22
	InferenceEnhancementsIn23
	DisableMaxTypeDepthFromInitialConstraints
	DiscriminateNothingAsNullabilityConstraintInInference
	ReportUpperBoundViolatedInCallArgumentInteractions
	OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers
	EnhancementsOfSecondIncorporationKind25
	CallCompletionRefinementsFor25
	ForbidInferringTypeVariablesIntoEmptyIntersection
	EagerLambdaAnalysis
	CallableReferenceOverloadResolutionInLambda
	CacheLocalVariableScopes
	CheckLambdaAgainstTypeVariableContradictionInResolution
	CompanionBlocksAndExtensions
	ContextParameters
	ContextReceivers
	CorrectSpecificityCheckForSignedAndUnsigned
	DisableCompatibilityModeForNewInference
	DiscriminateSuspendInOverloadResolution
	DoNotRunSuspendConversionForLambdaReturnStatements
	DontMakeExplicitNullableJavaTypeArgumentsFlexible
	ExplicitContextArguments
	ForbidEnumEntryNamedEntries
	ImplicitSignedToUnsignedIntegerConversion
	SkipHiddenObjectsInResolution
	UnitConversionsOnArbitraryExpressions
	ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables
	RefinedVarargConversionRulesForCallableReferences
	ForbidGetSetValueWithTooManyParameters
	ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects
	ReportTypeVarianceConflictsInDnnAndFlexible
	CollectionLiterals
	ForbidAnnotationsTypeArgumentsAndParenthesesForPackageQualifier
	IntrinsicConstEvaluation
	NameBasedDestructuring
	ProperUninitializedEnumEntryAccessAnalysis
	FixedUninitializedEnumCompanionCheck
	featureCount
)

// LanguageVersion is a Kotlin language version.
type LanguageVersion struct{ Major, Minor uint8 }

var (
	Kotlin20 = LanguageVersion{2, 0}
	Kotlin21 = LanguageVersion{2, 1}
	Kotlin22 = LanguageVersion{2, 2}
	Kotlin23 = LanguageVersion{2, 3}
	Kotlin24 = LanguageVersion{2, 4}
	Kotlin25 = LanguageVersion{2, 5}
	Kotlin26 = LanguageVersion{2, 6}
	// LatestStable is LanguageVersion.LATEST_STABLE of Kotlin 2.4.21 (the default).
	LatestStable = Kotlin24
	// Latest is LanguageVersion.entries.last() of Kotlin 2.4.21.
	Latest = Kotlin26
)

func (v LanguageVersion) AtMost(o LanguageVersion) bool {
	return v.Major < o.Major || (v.Major == o.Major && v.Minor <= o.Minor)
}

// SinceVersion is LanguageFeature.sinceVersion; false when not enabled by default anywhere.
func (f LanguageFeature) SinceVersion() (LanguageVersion, bool) {
	switch f {
	case AllowEmptyIntersectionsInResultTypeResolver, DisableCompatibilityModeForNewInference:
		return Kotlin20, true
	case ElvisInferenceImprovementsIn21, ImprovedExhaustivenessChecksIn21, CheckLambdaAgainstTypeVariableContradictionInResolution,
		CorrectSpecificityCheckForSignedAndUnsigned, ImprovedVarianceInCst, AvoidApproximationOfRecursiveCapturedTypesWithNoReason,
		InferenceEnhancementsIn21, StricterConstraintIncorporationRecursionDetector, ForkIsNotSuccessfulWhenNoBranchIsSuccessful,
		ConsiderForkPointsWhenCheckingContradictions, ImprovedCapturedTypeApproximationInInference, PCLAEnhancementsIn21,
		ProperUninitializedEnumEntryAccessAnalysis:
		return Kotlin21, true
	case CallableReferenceOverloadResolutionInLambda, DoNotRunSuspendConversionForLambdaReturnStatements, ForbidEnumEntryNamedEntries,
		CapturedTypeApproximationReworked, FixationEnhancementsIn22:
		return Kotlin22, true
	case ImprovedExhaustivenessChecksIn23, DataFlowBasedExhaustiveness, ResolveTopLevelLambdasAsSyntheticCallArgument, InferenceEnhancementsIn23:
		return Kotlin23, true
	case ImprovedExhaustivenessCheckForSubjectVariable24, ApproximateLocalTypesInPublicDeclarations, ImprovedResolutionInSecondaryConstructors,
		ResolveEqualsRhsInDependentContextWithCompletion, ContextParameters, CacheLocalVariableScopes,
		DontMakeExplicitNullableJavaTypeArgumentsFlexible, SkipHiddenObjectsInResolution,
		ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables, RefinedVarargConversionRulesForCallableReferences,
		ChangedIntersectionWithRecursiveCapturedType, LexicographicVariableReadinessCalculation, DisableMaxTypeDepthFromInitialConstraints,
		DiscriminateNothingAsNullabilityConstraintInInference, ReportUpperBoundViolatedInCallArgumentInteractions,
		OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers, ForbidGetSetValueWithTooManyParameters,
		FixedUninitializedEnumCompanionCheck:
		return Kotlin24, true
	case FixesForIntersectionTypesIn25, EnhancementsOfSecondIncorporationKind25, CallCompletionRefinementsFor25, ExplicitContextArguments,
		ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects, ReportTypeVarianceConflictsInDnnAndFlexible, NameBasedDestructuring,
		ForbidAnnotationsTypeArgumentsAndParenthesesForPackageQualifier:
		return Kotlin25, true
	}
	return LanguageVersion{}, false
}

// IsEnabledByDefault reports whether the feature is on for version without -XXLanguage.
func (f LanguageFeature) IsEnabledByDefault(version LanguageVersion) bool {
	since, ok := f.SinceVersion()
	return ok && since.AtMost(version)
}

// Env are the classifier lookups of the type system (the FirSession side of
// ConeTypeContext). Returned slices are never modified. Implementations may resolve lazily.
type Env interface {
	// ClassInfo is ConeClassLikeLookupTag.toSymbol(session); false when unresolved.
	ClassInfo(class ClassId) (ClassInfo, bool)
	// ClassTypeParameters are symbol.fir.typeParameters (with the outer classes' parameters
	// for inner classes); empty when unresolved.
	ClassTypeParameters(class ClassId) []TypeParamId
	// ClassSupertypes are the supertypes of a class (after SUPERTYPES) or [expansion] of a
	// type alias; false when unresolved (upstream then uses [kotlin.Any]).
	ClassSupertypes(class ClassId) ([]TypeId, bool)
	// ExpandTypeAlias is fullyExpandedType for a type whose classifier is a type alias; false
	// when it is not one.
	ExpandTypeAlias(t TypeId) (TypeId, bool)
	// TypeParameterBounds are resolvedBounds (kotlin.Any? when undeclared).
	TypeParameterBounds(p TypeParamId) []TypeId
	// SupportsFeature is languageVersionSettings.supportsFeature.
	SupportsFeature(f LanguageFeature) bool
	// CorrespondingSupertypesCache is session.correspondingSupertypesCache.
	CorrespondingSupertypesCache() *CorrespondingSupertypesCache
}
