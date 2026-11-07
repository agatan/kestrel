//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/inference/InferenceComponents.kt,
//! the type-variable part of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/inference/ConeConstraintSystemUtilContext.kt
//! (with compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/ConstraintSystemUtilContext.kt)
//! and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/inference/ConeTypeVariables.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The postponed-atom part of `ConstraintSystemUtilContext` (`createArgumentConstraintPosition`,
//! `extractLambdaParameterTypesFromDeclaration`, `isFunctionExpression`, ...) depends on FIR
//! atoms and lives on the atom traits in `postponed`.
//!
//! All language-version dependent switches of the inference are read once into
//! `InferenceFeatures` (the upstream components read `languageVersionSettings` in their
//! constructors or on each call).

use std::sync::atomic::AtomicBool;

use ktrs_sema::name::Name;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::typesystem::approximator::ConeTypeApproximator;
use ktrs_sema::typesystem::{LanguageFeature, TypeContext};
use ktrs_sema::types::{TypeParamId, TypeVarData, TypeVarId, TypeVarKind};

/// The language features consulted by the inference, resolved once per session.
#[derive(Clone, Copy, Debug)]
pub struct InferenceFeatures {
    /// `!DisableMaxTypeDepthFromInitialConstraints`.
    pub use_max_type_depth_from_initial_constraints: bool,
    pub inference_enhancements_in_21: bool,
    pub stricter_constraint_incorporation_recursion_detector: bool,
    pub fork_is_not_successful_when_no_branch_is_successful: bool,
    pub consider_fork_points_when_checking_contradictions: bool,
    pub improved_captured_type_approximation_in_inference: bool,
    pub pcla_enhancements_in_21: bool,
    pub allow_empty_intersections_in_result_type_resolver: bool,
    pub fixation_enhancements_in_22: bool,
    pub inference_enhancements_in_23: bool,
    pub discriminate_nothing_as_nullability_constraint_in_inference: bool,
    pub report_upper_bound_violated_in_call_argument_interactions: bool,
    pub lexicographic_variable_readiness_calculation: bool,
    pub dont_ignore_upper_bound_violated_on_implicit_arguments: bool,
    pub enhancements_of_second_incorporation_kind_25: bool,
    pub eliminate_second_kind_incorporation: bool,
    pub call_completion_refinements_for_25: bool,
    pub avoid_star_projecting_supertype_of_recursive_captured_types: bool,
    pub consider_use_site_recursive_bounds_on_captured_types: bool,
    pub eager_lambda_analysis: bool,
}

impl InferenceFeatures {
    pub fn from_context(ctx: TypeContext<'_>) -> Self {
        use LanguageFeature as F;
        let s = |f| ctx.supports(f);
        InferenceFeatures {
            use_max_type_depth_from_initial_constraints: !s(F::DisableMaxTypeDepthFromInitialConstraints),
            inference_enhancements_in_21: s(F::InferenceEnhancementsIn21),
            stricter_constraint_incorporation_recursion_detector: s(F::StricterConstraintIncorporationRecursionDetector),
            fork_is_not_successful_when_no_branch_is_successful: s(F::ForkIsNotSuccessfulWhenNoBranchIsSuccessful),
            consider_fork_points_when_checking_contradictions: s(F::ConsiderForkPointsWhenCheckingContradictions),
            improved_captured_type_approximation_in_inference: s(F::ImprovedCapturedTypeApproximationInInference),
            pcla_enhancements_in_21: s(F::PCLAEnhancementsIn21),
            allow_empty_intersections_in_result_type_resolver: s(F::AllowEmptyIntersectionsInResultTypeResolver),
            fixation_enhancements_in_22: s(F::FixationEnhancementsIn22),
            inference_enhancements_in_23: s(F::InferenceEnhancementsIn23),
            discriminate_nothing_as_nullability_constraint_in_inference: s(F::DiscriminateNothingAsNullabilityConstraintInInference),
            report_upper_bound_violated_in_call_argument_interactions: s(F::ReportUpperBoundViolatedInCallArgumentInteractions),
            lexicographic_variable_readiness_calculation: s(F::LexicographicVariableReadinessCalculation),
            dont_ignore_upper_bound_violated_on_implicit_arguments: s(F::DontIgnoreUpperBoundViolatedOnImplicitArguments),
            enhancements_of_second_incorporation_kind_25: s(F::EnhancementsOfSecondIncorporationKind25),
            eliminate_second_kind_incorporation: s(F::EliminateSecondKindIncorporation),
            call_completion_refinements_for_25: s(F::CallCompletionRefinementsFor25),
            avoid_star_projecting_supertype_of_recursive_captured_types: s(F::AvoidStarProjectingSupertypeOfRecursiveCapturedTypes),
            consider_use_site_recursive_bounds_on_captured_types: s(F::ConsiderUseSiteRecursiveBoundsOnCapturedTypes),
            eager_lambda_analysis: s(F::EagerLambdaAnalysis),
        }
    }
}

/// `PostponedArgumentInputTypesResolver.TYPE_VARIABLE_NAME_*`.
pub const TYPE_VARIABLE_NAME_PREFIX_FOR_LAMBDA_PARAMETER_TYPE: &str = "_RP";
pub const TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE: &str = "_R";
pub const TYPE_VARIABLE_NAME_PREFIX_FOR_CR_PARAMETER_TYPE: &str = "_QP";
pub const TYPE_VARIABLE_NAME_FOR_CR_RETURN_TYPE: &str = "_Q";

/// The type-variable part of `ConeConstraintSystemUtilContext`.
pub struct ConeConstraintSystemUtilContext<'a> {
    pub ctx: TypeContext<'a>,
}

impl ConeConstraintSystemUtilContext<'_> {
    /// `TypeVariableMarker.shouldBeFlexible()`: the original type parameter has a flexible bound.
    pub fn should_be_flexible(&self, var: TypeVarId) -> bool {
        let Some(p) = var.data().original_type_parameter else { return false };
        self.ctx.get_upper_bounds(p).iter().any(|b| self.ctx.is_flexible(*b))
    }

    /// `TypeVariableMarker.hasOnlyInputTypesAttribute()`.
    pub fn has_only_input_types_attribute(&self, var: TypeVarId) -> bool {
        let d = var.data();
        match (d.kind, d.original_type_parameter) {
            (TypeVarKind::TypeParameterBased, Some(p)) => {
                // `typeParameterSymbol.resolvedAnnotationClassIds.any { it == OnlyInputTypes }`
                let only_input_types = standard_class_ids().annotations.only_input_types;
                p.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == only_input_types))
            }
            _ => false,
        }
    }

    /// `TypeVariableMarker.isReified()`.
    pub fn is_reified(&self, var: TypeVarId) -> bool {
        let d = var.data();
        match (d.kind, d.original_type_parameter) {
            (TypeVarKind::TypeParameterBased, Some(p)) => p.data().is_reified,
            _ => false,
        }
    }

    /// `createTypeVariableForLambdaReturnType()`.
    pub fn create_type_variable_for_lambda_return_type(&self) -> TypeVarId {
        new_type_variable(TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE, None, TypeVarKind::PostponedAtom)
    }

    /// `createTypeVariableForLambdaParameterType(argument, index)`.
    pub fn create_type_variable_for_lambda_parameter_type(&self, index: usize) -> TypeVarId {
        new_type_variable(&format!("{}{}", TYPE_VARIABLE_NAME_PREFIX_FOR_LAMBDA_PARAMETER_TYPE, index), None, TypeVarKind::LambdaParameterType)
    }

    /// `createTypeVariableForCallableReferenceParameterType(argument, index)`.
    pub fn create_type_variable_for_callable_reference_parameter_type(&self, index: usize) -> TypeVarId {
        new_type_variable(&format!("{}{}", TYPE_VARIABLE_NAME_PREFIX_FOR_CR_PARAMETER_TYPE, index), None, TypeVarKind::PostponedAtom)
    }

    /// `createTypeVariableForCallableReferenceReturnType()` (upstream reuses the lambda name).
    pub fn create_type_variable_for_callable_reference_return_type(&self) -> TypeVarId {
        new_type_variable(TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE, None, TypeVarKind::PostponedAtom)
    }
}

/// Allocates a `ConeTypeVariable` of the given kind.
pub fn new_type_variable(name: &str, original_type_parameter: Option<TypeParamId>, kind: TypeVarKind) -> TypeVarId {
    TypeVarId::alloc(TypeVarData {
        debug_name: Name::new(name),
        original_type_parameter,
        contained_in_invariant_or_contravariant_positions: AtomicBool::new(false),
        kind,
    })
}

/// `ConeTypeParameterBasedTypeVariable(typeParameterSymbol)`.
pub fn new_type_parameter_based_type_variable(p: TypeParamId) -> TypeVarId {
    new_type_variable(p.name().as_str(), Some(p), TypeVarKind::TypeParameterBased)
}

/// `ConeTypeVariableForLambdaReturnType(argument, name)`.
pub fn new_type_variable_for_lambda_return_type(name: &str) -> TypeVarId {
    new_type_variable(name, None, TypeVarKind::LambdaReturnType)
}

/// `InferenceComponents`: the session-wide inference components. The upstream component
/// objects (`ConstraintIncorporator`, `ConstraintInjector`, `ResultTypeResolver`,
/// `VariableFixationFinder`, `PostponedArgumentInputTypesResolver`) are stateless apart from
/// these settings, so they are free functions over `InferenceComponents`.
pub struct InferenceComponents<'a> {
    pub ctx: TypeContext<'a>,
    /// `session.typeApproximator`.
    pub approximator: &'a ConeTypeApproximator<'a>,
    pub util: ConeConstraintSystemUtilContext<'a>,
    pub features: InferenceFeatures,
}

impl<'a> InferenceComponents<'a> {
    pub fn new(ctx: TypeContext<'a>, approximator: &'a ConeTypeApproximator<'a>) -> Self {
        let features = InferenceFeatures::from_context(ctx);
        // `hasDependencyToOtherTypeVariablesViaSelfTypeAndShallowConstraint` of the
        // lexicographic readiness calculator is not ported (Kotlin 2.5); refuse it.
        assert!(
            !features.eliminate_second_kind_incorporation || !features.lexicographic_variable_readiness_calculation,
            "LanguageFeature.EliminateSecondKindIncorporation (Kotlin 2.5) is not supported yet"
        );
        InferenceComponents { ctx, approximator, util: ConeConstraintSystemUtilContext { ctx }, features }
    }

    /// `createConstraintSystem()`.
    pub fn create_constraint_system(&'a self) -> crate::inference::model::system::NewConstraintSystemImpl<'a> {
        crate::inference::model::system::NewConstraintSystemImpl::new(self)
    }
}
