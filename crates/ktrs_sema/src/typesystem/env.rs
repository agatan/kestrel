//! The boundary between the type system and the symbol layer.
//!
//! Upstream, `ConeTypeContext` reaches classifier facts through `FirSession`
//! (`lookupTag.toSymbol(session)`, `symbol.fir.typeParameters`, `superConeTypes`,
//! `resolvedBounds`, `fullyExpandedType`, `languageVersionSettings`, the
//! `correspondingSupertypesCache` session component). `TypeEnv` is exactly that surface and
//! nothing more, so the symbol layer can implement it with lazy phase resolution.

use crate::hir::{ClassKind, Modality};
use crate::name::ClassId;
use crate::symbols::{ClassLikeKind, Status};
use crate::types::{TypeId, TypeParamId};

use super::supertypes_cache::CorrespondingSupertypesCache;

/// Classifier facts the type system needs about a class-like symbol.
#[derive(Clone, Copy, Debug)]
pub struct ClassInfo {
    pub like: ClassLikeKind,
    /// Resolved status (modality, `inner`, `value`, `expect`, ...).
    pub status: Status,
}

impl ClassInfo {
    pub fn class_kind(&self) -> Option<ClassKind> {
        match self.like {
            ClassLikeKind::Class(k) => Some(k),
            _ => None,
        }
    }
    pub fn modality(&self) -> Modality {
        self.status.modality
    }
}

/// Language features consulted by the ported algorithms (`LanguageVersionSettings`
/// `supportsFeature` calls). Only the features the ported code branches on are listed; names
/// are the upstream `org.jetbrains.kotlin.config.LanguageFeature` entry names.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LanguageFeature {
    /// `ConeInferenceContext.supportsImprovedVarianceInCst` (NewCommonSuperTypeCalculator).
    ImprovedVarianceInCst,
    // ---- body resolution
    ElvisInferenceImprovementsIn21,
    ResolveTopLevelLambdasAsSyntheticCallArgument,
    ApproximateLocalTypesInPublicDeclarations,
    ImprovedResolutionInSecondaryConstructors,
    ResolveEqualsRhsInDependentContextWithCompletion,
    DnnTypeForUnboundedReifiedTypeParameters,
    ContextSensitiveResolutionUsingExpectedType,
    ImprovedExhaustivenessChecksIn21,
    ImprovedExhaustivenessChecksIn23,
    DataFlowBasedExhaustiveness,
    ImprovedExhaustivenessCheckForSubjectVariable24,
    /// Intersection type fixes (`makeConeTypeDefinitelyNotNullOrNotNull`, capturing).
    FixesForIntersectionTypesIn25,
    /// `ConeTypeIntersector.removeIfNonSingleErrorOrInRelation`.
    ChangedIntersectionWithRecursiveCapturedType,
    /// `AbstractTypeApproximator.capturedTypeApproximationReworked`.
    CapturedTypeApproximationReworked,
    /// `ConeTypeApproximator.fastPathSkipApproximation`.
    AvoidApproximationOfRecursiveCapturedTypesWithNoReason,
    /// `ConeInferenceContext.lexicographicVariableReadinessCalculation`.
    LexicographicVariableReadinessCalculation,
    // ---- inference (resolution.common .../calls/inference, fir .../resolve/inference)
    /// `ResultTypeResolver.computeUpperType`.
    AllowEmptyIntersectionsInResultTypeResolver,
    /// Fork point for `Foo <: T?` (`TypeCheckerStateForConstraintSystem`), fork branch
    /// processing in `ConstraintInjector.processGivenForkPointBranchConstraints`.
    InferenceEnhancementsIn21,
    /// `ConstraintIncorporator.computeNewDerivedFrom`.
    StricterConstraintIncorporationRecursionDetector,
    /// `TypeCheckerStateForConstraintInjector.runForkingPoint`.
    ForkIsNotSuccessfulWhenNoBranchIsSuccessful,
    /// `NewConstraintSystemImpl.hasContradiction` / `asReadOnlyStorage`.
    ConsiderForkPointsWhenCheckingContradictions,
    /// `ResultTypeResolver.findResultTypeOrNull`.
    ImprovedCapturedTypeApproximationInInference,
    /// `TypeVariableDependencyInformationProvider.isRelatedToOuterTypeVariable`.
    PCLAEnhancementsIn21,
    /// `AbstractVariableReadinessCalculator.fixationEnhancementsIn22`.
    FixationEnhancementsIn22,
    /// `ResultTypeResolver.findSuperType`.
    InferenceEnhancementsIn23,
    /// `ConstraintInjector.useMaxTypeDepthFromInitialConstraints`.
    DisableMaxTypeDepthFromInitialConstraints,
    /// `ResultTypeResolver.mayNothingBeConsideredAsSuitableResultType`.
    DiscriminateNothingAsNullabilityConstraintInInference,
    /// `ResultTypeResolver.representativeFromEqualityConstraints`.
    ReportUpperBoundViolatedInCallArgumentInteractions,
    /// `JvmTypeSpecificityComparator.isDefinitelyLessSpecificForSameEnhancedNotNullable` (KT-9182).
    OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers,
    /// `ConstraintIncorporator.addNewConstraintForSecondIncorporationKind`, `ResultTypeResolver.findSuperType`.
    DontIgnoreUpperBoundViolatedOnImplicitArguments,
    /// `ConstraintIncorporator.generateNewConstraintForSecondIncorporationKind`.
    EnhancementsOfSecondIncorporationKind25,
    /// Replaces the second incorporation kind by substitution at fixation.
    EliminateSecondKindIncorporation,
    /// `ConstraintSystemCompleter.completionRefinementsFor25Enabled`.
    CallCompletionRefinementsFor25,
    /// `ResultTypeResolver.getDefaultTypeForSelfType`.
    AvoidStarProjectingSupertypeOfRecursiveCapturedTypes,
    /// `ResultTypeResolver.hasRecursionInTypeParametersOrCapturedTypes`.
    ConsiderUseSiteRecursiveBoundsOnCapturedTypes,
    /// `EmptyIntersectionTypeKind.isError` (`NewConstraintSystemImpl.checkInferredEmptyIntersection`).
    ForbidInferringTypeVariablesIntoEmptyIntersection,
    /// `ConstraintSystemCompleter.isEagerLambdaAnalysisEnabled`.
    EagerLambdaAnalysis,
    // ---- call resolution (fir .../resolve/calls)
    CallableReferenceOverloadResolutionInLambda,
    /// `DispatchReceiverMemberScopeTowerLevel` reuses the scopes of local variable receivers.
    CacheLocalVariableScopes,
    CallableReferencesWithBoundCompanionDontWinOverDefaultImports,
    CheckLambdaAgainstTypeVariableContradictionInResolution,
    CompanionBlocks,
    ContextParameters,
    ContextReceivers,
    CorrectSpecificityCheckForSignedAndUnsigned,
    DisableCompatibilityModeForNewInference,
    DiscriminateSuspendInOverloadResolution,
    DoNotRunSuspendConversionForLambdaReturnStatements,
    DontMakeExplicitNullableJavaTypeArgumentsFlexible,
    ExplicitContextArguments,
    FixApplicabilityOfEmptyIntersection,
    ForbidEnumEntryNamedEntries,
    ImplicitSignedToUnsignedIntegerConversion,
    SkipHiddenObjectsInResolution,
    UnitConversionsOnArbitraryExpressions,
    ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables,
    RefinedVarargConversionRulesForCallableReferences,
    // ---- checkers
    /// `OperatorFunctionChecks` (`getValue`/`setValue` arity).
    ForbidGetSetValueWithTooManyParameters,
    /// `OperatorFunctionChecks.EqualsOverridesEqualsOfAny` outside regular classes.
    ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects,
    /// `FirClassVarianceChecker` (definitely non-null and flexible types).
    ReportTypeVarianceConflictsInDnnAndFlexible,
    /// `operator fun of`. Not in [`LanguageFeature::ALL`]: collection literals are not modeled.
    CollectionLiterals,
    /// `FirExpressionEvaluator` intrinsics (unsigned and `String` operations, `Enum.name`).
    /// Not in [`LanguageFeature::ALL`]: only the checkers' evaluator branches on it, and the
    /// intrinsic values are not computed.
    IntrinsicConstEvaluation,
    /// `val (val a = x)` destructuring by name (FirDestructuringDeclarationChecker). Not in
    /// [`LanguageFeature::ALL`]: only the checkers branch on it.
    NameBasedDestructuring,
}

/// A Kotlin language version (`LanguageVersion`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct LanguageVersion {
    pub major: u8,
    pub minor: u8,
}

impl LanguageVersion {
    pub const KOTLIN_2_0: LanguageVersion = LanguageVersion { major: 2, minor: 0 };
    pub const KOTLIN_2_1: LanguageVersion = LanguageVersion { major: 2, minor: 1 };
    pub const KOTLIN_2_2: LanguageVersion = LanguageVersion { major: 2, minor: 2 };
    pub const KOTLIN_2_3: LanguageVersion = LanguageVersion { major: 2, minor: 3 };
    pub const KOTLIN_2_4: LanguageVersion = LanguageVersion { major: 2, minor: 4 };
    pub const KOTLIN_2_5: LanguageVersion = LanguageVersion { major: 2, minor: 5 };
    pub const KOTLIN_2_6: LanguageVersion = LanguageVersion { major: 2, minor: 6 };
}

impl LanguageFeature {
    /// All features (to validate language directives of tests against what resolution models).
    pub const ALL: &'static [LanguageFeature] = &[
        LanguageFeature::ImprovedVarianceInCst,
        LanguageFeature::ElvisInferenceImprovementsIn21,
        LanguageFeature::ResolveTopLevelLambdasAsSyntheticCallArgument,
        LanguageFeature::ApproximateLocalTypesInPublicDeclarations,
        LanguageFeature::ImprovedResolutionInSecondaryConstructors,
        LanguageFeature::ResolveEqualsRhsInDependentContextWithCompletion,
        LanguageFeature::DnnTypeForUnboundedReifiedTypeParameters,
        LanguageFeature::ContextSensitiveResolutionUsingExpectedType,
        LanguageFeature::ImprovedExhaustivenessChecksIn21,
        LanguageFeature::ImprovedExhaustivenessChecksIn23,
        LanguageFeature::DataFlowBasedExhaustiveness,
        LanguageFeature::ImprovedExhaustivenessCheckForSubjectVariable24,
        LanguageFeature::FixesForIntersectionTypesIn25,
        LanguageFeature::ChangedIntersectionWithRecursiveCapturedType,
        LanguageFeature::CapturedTypeApproximationReworked,
        LanguageFeature::AvoidApproximationOfRecursiveCapturedTypesWithNoReason,
        LanguageFeature::LexicographicVariableReadinessCalculation,
        LanguageFeature::AllowEmptyIntersectionsInResultTypeResolver,
        LanguageFeature::InferenceEnhancementsIn21,
        LanguageFeature::StricterConstraintIncorporationRecursionDetector,
        LanguageFeature::ForkIsNotSuccessfulWhenNoBranchIsSuccessful,
        LanguageFeature::ConsiderForkPointsWhenCheckingContradictions,
        LanguageFeature::ImprovedCapturedTypeApproximationInInference,
        LanguageFeature::PCLAEnhancementsIn21,
        LanguageFeature::FixationEnhancementsIn22,
        LanguageFeature::InferenceEnhancementsIn23,
        LanguageFeature::DisableMaxTypeDepthFromInitialConstraints,
        LanguageFeature::DiscriminateNothingAsNullabilityConstraintInInference,
        LanguageFeature::ReportUpperBoundViolatedInCallArgumentInteractions,
        LanguageFeature::OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers,
        LanguageFeature::DontIgnoreUpperBoundViolatedOnImplicitArguments,
        LanguageFeature::EnhancementsOfSecondIncorporationKind25,
        LanguageFeature::EliminateSecondKindIncorporation,
        LanguageFeature::CallCompletionRefinementsFor25,
        LanguageFeature::AvoidStarProjectingSupertypeOfRecursiveCapturedTypes,
        LanguageFeature::ConsiderUseSiteRecursiveBoundsOnCapturedTypes,
        LanguageFeature::ForbidInferringTypeVariablesIntoEmptyIntersection,
        LanguageFeature::EagerLambdaAnalysis,
        LanguageFeature::CallableReferenceOverloadResolutionInLambda,
        LanguageFeature::CacheLocalVariableScopes,
        LanguageFeature::CallableReferencesWithBoundCompanionDontWinOverDefaultImports,
        LanguageFeature::CheckLambdaAgainstTypeVariableContradictionInResolution,
        LanguageFeature::CompanionBlocks,
        LanguageFeature::ContextParameters,
        LanguageFeature::ContextReceivers,
        LanguageFeature::CorrectSpecificityCheckForSignedAndUnsigned,
        LanguageFeature::DisableCompatibilityModeForNewInference,
        LanguageFeature::DiscriminateSuspendInOverloadResolution,
        LanguageFeature::DoNotRunSuspendConversionForLambdaReturnStatements,
        LanguageFeature::DontMakeExplicitNullableJavaTypeArgumentsFlexible,
        LanguageFeature::ExplicitContextArguments,
        LanguageFeature::FixApplicabilityOfEmptyIntersection,
        LanguageFeature::ForbidEnumEntryNamedEntries,
        LanguageFeature::ImplicitSignedToUnsignedIntegerConversion,
        LanguageFeature::SkipHiddenObjectsInResolution,
        LanguageFeature::UnitConversionsOnArbitraryExpressions,
        LanguageFeature::ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables,
        LanguageFeature::RefinedVarargConversionRulesForCallableReferences,
        LanguageFeature::ForbidGetSetValueWithTooManyParameters,
        LanguageFeature::ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects,
        LanguageFeature::ReportTypeVarianceConflictsInDnnAndFlexible,
    ];

    /// `LanguageFeature.sinceVersion` (`None`: not enabled by default in any version).
    pub fn since_version(self) -> Option<LanguageVersion> {
        use LanguageFeature::*;
        Some(match self {
            AllowEmptyIntersectionsInResultTypeResolver => LanguageVersion::KOTLIN_2_0,
            ElvisInferenceImprovementsIn21 | ImprovedExhaustivenessChecksIn21 => LanguageVersion::KOTLIN_2_1,
            ImprovedExhaustivenessChecksIn23 | DataFlowBasedExhaustiveness => LanguageVersion::KOTLIN_2_3,
            ImprovedExhaustivenessCheckForSubjectVariable24 => LanguageVersion::KOTLIN_2_4,
            ResolveTopLevelLambdasAsSyntheticCallArgument => LanguageVersion::KOTLIN_2_3,
            ApproximateLocalTypesInPublicDeclarations | ImprovedResolutionInSecondaryConstructors | ResolveEqualsRhsInDependentContextWithCompletion => {
                LanguageVersion::KOTLIN_2_4
            }
            DnnTypeForUnboundedReifiedTypeParameters => LanguageVersion::KOTLIN_2_5,
            ContextSensitiveResolutionUsingExpectedType => return None,
            DisableCompatibilityModeForNewInference => LanguageVersion::KOTLIN_2_0,
            CheckLambdaAgainstTypeVariableContradictionInResolution | CorrectSpecificityCheckForSignedAndUnsigned => LanguageVersion::KOTLIN_2_1,
            CallableReferenceOverloadResolutionInLambda | DoNotRunSuspendConversionForLambdaReturnStatements | ForbidEnumEntryNamedEntries => {
                LanguageVersion::KOTLIN_2_2
            }
            ContextParameters
            | CacheLocalVariableScopes
            | DontMakeExplicitNullableJavaTypeArgumentsFlexible
            | SkipHiddenObjectsInResolution
            | ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables
            | RefinedVarargConversionRulesForCallableReferences => {
                LanguageVersion::KOTLIN_2_4
            }
            FixApplicabilityOfEmptyIntersection => LanguageVersion::KOTLIN_2_5,
            CallableReferencesWithBoundCompanionDontWinOverDefaultImports | ExplicitContextArguments => LanguageVersion::KOTLIN_2_6,
            CompanionBlocks | ContextReceivers | DiscriminateSuspendInOverloadResolution | ImplicitSignedToUnsignedIntegerConversion | UnitConversionsOnArbitraryExpressions => {
                return None
            }
            ImprovedVarianceInCst
            | AvoidApproximationOfRecursiveCapturedTypesWithNoReason
            | InferenceEnhancementsIn21
            | StricterConstraintIncorporationRecursionDetector
            | ForkIsNotSuccessfulWhenNoBranchIsSuccessful
            | ConsiderForkPointsWhenCheckingContradictions
            | ImprovedCapturedTypeApproximationInInference
            | PCLAEnhancementsIn21 => LanguageVersion::KOTLIN_2_1,
            CapturedTypeApproximationReworked | FixationEnhancementsIn22 => LanguageVersion::KOTLIN_2_2,
            InferenceEnhancementsIn23 => LanguageVersion::KOTLIN_2_3,
            ChangedIntersectionWithRecursiveCapturedType
            | LexicographicVariableReadinessCalculation
            | DisableMaxTypeDepthFromInitialConstraints
            | DiscriminateNothingAsNullabilityConstraintInInference
            | ReportUpperBoundViolatedInCallArgumentInteractions
            | OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers => LanguageVersion::KOTLIN_2_4,
            FixesForIntersectionTypesIn25
            | DontIgnoreUpperBoundViolatedOnImplicitArguments
            | EnhancementsOfSecondIncorporationKind25
            | EliminateSecondKindIncorporation
            | CallCompletionRefinementsFor25 => LanguageVersion::KOTLIN_2_5,
            AvoidStarProjectingSupertypeOfRecursiveCapturedTypes | ConsiderUseSiteRecursiveBoundsOnCapturedTypes => {
                LanguageVersion::KOTLIN_2_6
            }
            ForbidInferringTypeVariablesIntoEmptyIntersection | EagerLambdaAnalysis | CollectionLiterals => return None,
            ForbidGetSetValueWithTooManyParameters => LanguageVersion::KOTLIN_2_4,
            ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects | ReportTypeVarianceConflictsInDnnAndFlexible | IntrinsicConstEvaluation | NameBasedDestructuring => {
                LanguageVersion::KOTLIN_2_5
            }
        })
    }

    /// Whether the feature is enabled by default for `version` (no explicit `-XXLanguage`).
    pub fn is_enabled_by_default(self, version: LanguageVersion) -> bool {
        self.since_version().is_some_and(|since| since <= version)
    }
}

/// Classifier lookups for the type system (the `FirSession` side of `ConeTypeContext`).
///
/// All returned slices live for the whole process (symbol data is arena-allocated).
/// Implementations resolve lazily: a call may trigger the SUPERTYPES / TYPES phase for the
/// requested declaration, exactly where upstream calls `lazyResolveToPhase`.
pub trait TypeEnv: Sync {
    /// `ConeClassLikeLookupTag.toSymbol(session)` (regular class, anonymous object, type
    /// alias); `None` if the classifier cannot be resolved. Replaces `toClassLikeSymbol()`,
    /// `toFirRegularClass()`, `isInterface`, `isFinalClassConstructor`,
    /// `isCommonFinalClassConstructor`, `isInnerClass`, `isInlineClass` checks.
    fn class_info(&self, class: ClassId) -> Option<ClassInfo>;

    /// `symbol.fir.typeParameters` of a class-like symbol (for inner classes this includes
    /// the outer classes' parameters, as in FIR). Empty when unresolved
    /// (`parametersCount()`/`getParameter(i)`/`getParameters()`).
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId];

    /// `TypeConstructorMarker.supertypes()` for a class-like lookup tag: `superConeTypes` of a
    /// class (after SUPERTYPES), `[expandedConeType]` for a type alias. `None` when the
    /// classifier is unresolved (upstream then uses `[kotlin.Any]`).
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]>;

    /// `ConeClassLikeType.fullyExpandedType(session)` for a class-like type whose classifier
    /// is a type alias: the recursively expanded type with nullability/attributes applied and
    /// the abbreviation attribute set. `None` when the classifier is not a type alias.
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId>;

    /// `typeParameterSymbol.resolvedBounds` (after TYPES; `kotlin.Any?` when undeclared).
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId];

    /// `session.languageVersionSettings.supportsFeature(feature)`.
    fn supports_feature(&self, feature: LanguageFeature) -> bool;

    /// `session.correspondingSupertypesCache`.
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache;
}
