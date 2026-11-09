//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/VariableFixationFinder.kt
//! (`VariableFixationFinder`, `AbstractVariableReadinessCalculator`) and
//! LegacyVariableReadinessCalculator.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! The lexicographic `VariableReadinessCalculator.kt` (LanguageFeature
//! LexicographicVariableReadinessCalculation, Kotlin 2.4, with
//! `hasDependencyToOtherTypeVariablesViaSelfTypeAndShallowConstraint` for
//! EliminateSecondKindIncorporation, Kotlin 2.5) is ported as [`lexicographic_readiness`].

use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration;
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeTypeSubstitutorByTypeConstructor};
use ktrs_sema::typesystem::TypeConstructor;
use ktrs_sema::types::{CaptureStatus, Projection, TypeId, TypeKind, TypeVarId, Variance};

use crate::inference::completion::ConstraintSystemCompletionMode;
use crate::inference::dependency_provider::TypeVariableDependencyInformationProvider;
use crate::inference::model::constraint::{Constraint, ConstraintKind};
use crate::inference::model::storage::ConstraintList;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::oracle::TrivialConstraintTypeInferenceOracle;
use crate::inference::postponed::PostponedResolvedAtomMarker;
use crate::inference::utils::{contains_type_variable, has_recursive_type_parameters_with_given_self_type, is_proper_type_for_fixation, is_recursive_type_parameter};

/// `VariableFixationFinder.VariableForFixation`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VariableForFixation {
    pub variable: TypeVarId,
    has_proper_constraint: bool,
    has_dependency_on_outer_type_variable: bool,
}

impl VariableForFixation {
    pub fn is_ready(&self) -> bool {
        self.has_proper_constraint && !self.has_dependency_on_outer_type_variable
    }
}

/// `LegacyVariableReadinessCalculator.TypeVariableFixationReadiness` (declaration order is
/// the priority order: later is better).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum TypeVariableFixationReadiness {
    Forbidden,
    /// Proper constraint from arguments -- not from upper bound for type parameters.
    WithoutProperArgumentConstraint,
    /// PCLA-only readiness.
    OuterTypeVariableDependency,
    /// Self-type-based bounds (2.2+: only for reified type parameters).
    ReadyForFixationDeclaredUpperBoundWithSelfTypes,
    /// After 2.2: the variable only has non-proper constraints or constraints with ILT.
    WithComplexDependency,
    WithComplexDependencyAndProperNonIlt,
    WithComplexDependencyAndProperNonIltEquality,
    /// Proper trivial constraint from arguments, `Nothing <: T`.
    AllConstraintsTrivialOrNonProper,
    RelatedToAnyOutputType,
    FromIncorporationOfDeclaredUpperBound,
    /// LOWER `T >: SomeRegularType` is preferred to UPPER `T <: SomeRegularType` (KT-41934).
    ReadyForFixationUpper,
    ReadyForFixationLower,
    /// 2.2+: self-type based declared upper bounds in particular situations.
    ReadyForFixationCapturedUpperBoundWithSelfTypes,
    ReadyForFixationReified,
}

/// `VariableFixationFinder.findFirstVariableForFixation(allTypeVariables, postponedKtPrimitives, completionMode, topLevelType)`.
pub fn find_first_variable_for_fixation(
    c: &NewConstraintSystemImpl<'_>,
    all_type_variables: &[TypeVarId],
    postponed_kt_primitives: &[&dyn PostponedResolvedAtomMarker],
    completion_mode: ConstraintSystemCompletionMode,
    top_level_type: TypeId,
) -> Option<VariableForFixation> {
    let r = find_type_variable_for_fixation(c, all_type_variables, postponed_kt_primitives, completion_mode, top_level_type);
    if let Some(variable) = r {
        debug_assert!(
            !variable.is_ready()
                || c.not_fixed_type_variables().get(&variable.variable).is_some_and(|v| v.constraints().borrow().iter().any(|it| !it.is_no_infer))
        );
    }
    r
}

/// `VariableFixationFinder.typeVariableHasProperConstraint(typeVariable)`.
pub fn type_variable_has_proper_constraint(c: &NewConstraintSystemImpl<'_>, type_variable: TypeVarId) -> bool {
    let dependency_provider = TypeVariableDependencyInformationProvider::new(c, &[], None);
    if c.components.features.lexicographic_variable_readiness_calculation {
        let r = lexicographic_readiness(c, type_variable, &dependency_provider);
        return r & Q_ALLOWED != 0 && r & Q_HAS_PROPER_CONSTRAINTS != 0;
    }
    !matches!(
        get_readiness(c, type_variable, &dependency_provider),
        TypeVariableFixationReadiness::Forbidden | TypeVariableFixationReadiness::WithoutProperArgumentConstraint
    )
}

fn find_type_variable_for_fixation(
    c: &NewConstraintSystemImpl<'_>,
    all_type_variables: &[TypeVarId],
    postponed_arguments: &[&dyn PostponedResolvedAtomMarker],
    completion_mode: ConstraintSystemCompletionMode,
    top_level_type: TypeId,
) -> Option<VariableForFixation> {
    if all_type_variables.is_empty() {
        return None;
    }
    let dependency_provider = TypeVariableDependencyInformationProvider::new(
        c,
        postponed_arguments,
        // We only prevent from fixation type variables related to return types for PARTIAL-like modes
        if completion_mode.prevent_fixing_type_variables_related_to_return_type() { Some(top_level_type) } else { None },
    );
    let candidate = choose_best_type_variable_candidate(c, all_type_variables, &dependency_provider)?;
    prepare_variable_for_fixation(c, candidate, &dependency_provider)
}

/// `chooseBestTypeVariableCandidateWithLogging`: `maxByOrNull` (the first maximum wins).
pub fn choose_best_type_variable_candidate(
    c: &NewConstraintSystemImpl<'_>,
    all_type_variables: &[TypeVarId],
    dependency_provider: &TypeVariableDependencyInformationProvider,
) -> Option<TypeVarId> {
    if c.components.features.lexicographic_variable_readiness_calculation {
        let mut best: Option<(TypeVarId, u32)> = None;
        for &v in all_type_variables {
            let r = lexicographic_readiness(c, v, dependency_provider);
            match best {
                Some((_, br)) if br >= r => {}
                _ => best = Some((v, r)),
            }
        }
        return best.map(|(v, _)| v);
    }
    let mut best: Option<(TypeVarId, TypeVariableFixationReadiness)> = None;
    for &v in all_type_variables {
        let r = get_readiness(c, v, dependency_provider);
        match best {
            Some((_, br)) if br >= r => {}
            _ => best = Some((v, r)),
        }
    }
    best.map(|(v, _)| v)
}

/// `LegacyVariableReadinessCalculator.prepareVariableForFixation(candidate, dependencyProvider)`.
pub fn prepare_variable_for_fixation(
    c: &NewConstraintSystemImpl<'_>,
    candidate: TypeVarId,
    dependency_provider: &TypeVariableDependencyInformationProvider,
) -> Option<VariableForFixation> {
    use TypeVariableFixationReadiness as R;
    if c.components.features.lexicographic_variable_readiness_calculation {
        let r = lexicographic_readiness(c, candidate, dependency_provider);
        if r & Q_ALLOWED == 0 {
            return None;
        }
        return Some(VariableForFixation {
            variable: candidate,
            has_proper_constraint: r & Q_HAS_PROPER_CONSTRAINTS != 0,
            has_dependency_on_outer_type_variable: r & Q_HAS_NO_OUTER_TYPE_VARIABLE_DEPENDENCY == 0,
        });
    }
    match get_readiness(c, candidate, dependency_provider) {
        R::Forbidden => None,
        R::WithoutProperArgumentConstraint => {
            Some(VariableForFixation { variable: candidate, has_proper_constraint: false, has_dependency_on_outer_type_variable: false })
        }
        R::OuterTypeVariableDependency => {
            Some(VariableForFixation { variable: candidate, has_proper_constraint: true, has_dependency_on_outer_type_variable: true })
        }
        _ => Some(VariableForFixation { variable: candidate, has_proper_constraint: true, has_dependency_on_outer_type_variable: false }),
    }
}

/// `LegacyVariableReadinessCalculator.getReadiness(dependencyProvider)`.
pub fn get_readiness(c: &NewConstraintSystemImpl<'_>, v: TypeVarId, dependency_provider: &TypeVariableDependencyInformationProvider) -> TypeVariableFixationReadiness {
    use TypeVariableFixationReadiness as R;
    if !c.not_fixed_type_variables().contains_key(&v)
        || dependency_provider.is_variable_related_to_top_level_type(v)
        || has_unprocessed_constraints_in_forks(c, v)
        || dependency_provider.is_related_to_atom_with_expected_type_as_static_receiver(v)
    {
        return R::Forbidden;
    }
    // Pre-2.2: might be fixed, but this condition should come earlier than the next one,
    // because self-type-based cases do not have proper constraints, though they assumed to be fixed.
    // 2.2+: self-type-based upper bounds are considered captured upper bounds (with another
    // constraint like T <: K available, see KT-80577). Reified variables keep the old behavior.
    if are_all_proper_constraints_self_type_based(c, v) {
        return if c.components.features.fixation_enhancements_in_22 && !is_reified(c, v) && has_direct_constraint_to_not_fixed_relevant_variable(c, v) {
            R::ReadyForFixationCapturedUpperBoundWithSelfTypes
        } else {
            R::ReadyForFixationDeclaredUpperBoundWithSelfTypes
        };
    }
    // Prevents from fixation
    if !has_proper_argument_constraints(c, v) {
        return R::WithoutProperArgumentConstraint;
    }
    // PCLA only
    if dependency_provider.is_related_to_outer_type_variable(v) {
        return R::OuterTypeVariableDependency;
    }
    // All cases below do not prevent fixation but just define the priority order of a variable
    if has_dependency_to_other_type_variables(c, v) {
        return compute_readiness_for_variable_with_dependencies(c, v);
    }
    // TODO: Consider removing this kind of readiness, see KT-63032
    if all_constraints_trivial_or_non_proper(c, v) {
        return R::AllConstraintsTrivialOrNonProper;
    }
    if dependency_provider.is_variable_related_to_any_output_type(v) {
        return R::RelatedToAnyOutputType;
    }
    if has_only_incorporated_constraints_from_declared_upper_bound_legacy_version(c, v) {
        return R::FromIncorporationOfDeclaredUpperBound;
    }
    if is_reified(c, v) {
        return R::ReadyForFixationReified;
    }
    // 1.5+ (questionable) logic: we prefer LOWER constraints to UPPER constraints, mostly because of KT-41934
    if has_lower_non_nothing_proper_constraint(c, v) {
        R::ReadyForFixationLower
    } else {
        R::ReadyForFixationUpper
    }
}

/// The (simplified) constraint list of a not fixed variable; readiness computations do not
/// mutate the system, so callers borrow it for the whole computation.
fn constraints_of(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> Option<ConstraintList> {
    c.not_fixed_type_variables().get(&v).map(|x| x.constraints())
}

fn has_lower_non_nothing_proper_constraint(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let ctx = c.ctx();
    let Some(list) = constraints_of(c, v) else { return false };
    let constraints = list.borrow();
    constraints
        .iter()
        .any(|it| it.kind.is_lower() && is_proper_argument_constraint(c, it) && !ctx.is_nothing_constructor(ctx.type_constructor(it.type_)))
}

fn has_only_incorporated_constraints_from_declared_upper_bound_legacy_version(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let Some(list) = constraints_of(c, v) else { return false };
    let constraints = list.borrow();
    constraints.iter().filter(|it| is_proper_argument_constraint(c, it)).all(|it| it.position.is_from_declared_upper_bound)
}

fn compute_readiness_for_variable_with_dependencies(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> TypeVariableFixationReadiness {
    use TypeVariableFixationReadiness as R;
    let (has_proper_non_ilt_equality_constraint, has_proper_non_ilt_constraint) = compute_ilt_constraints_related_flags(c, v);
    if has_proper_non_ilt_equality_constraint {
        R::WithComplexDependencyAndProperNonIltEquality
    } else if has_proper_non_ilt_constraint {
        R::WithComplexDependencyAndProperNonIlt
    } else {
        R::WithComplexDependency
    }
}

// ------------------------------------------------------------------ AbstractVariableReadinessCalculator

fn has_direct_constraint_to_not_fixed_relevant_variable(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    constraints_of(c, v).is_some_and(|cs| cs.borrow().iter().any(|it| is_not_fixed_relevant_variable(c, it.type_)))
}

fn has_unprocessed_constraints_in_forks(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let ctx = c.ctx();
    for entry in c.constraints_from_all_fork_points() {
        for constraints in &entry.1 {
            for (type_variable_from_constraint, constraint) in constraints {
                if *type_variable_from_constraint == v {
                    return true;
                }
                if contains_type_variable(ctx, constraint.type_, v) {
                    return true;
                }
            }
        }
    }
    false
}

fn all_constraints_trivial_or_non_proper(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let oracle = TrivialConstraintTypeInferenceOracle { ctx: c.ctx() };
    match constraints_of(c, v) {
        Some(cs) => cs.borrow().iter().all(|constraint| oracle.is_not_interesting_constraint(constraint) || !is_proper_argument_constraint(c, constraint)),
        None => false,
    }
}

fn has_dependency_to_other_type_variables(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    match constraints_of(c, v) {
        Some(cs) => cs.borrow().iter().any(|it| has_dependency_to_other_type_variable(c, it, v)),
        None => false,
    }
}

fn has_dependency_to_other_type_variable(c: &NewConstraintSystemImpl<'_>, constraint: &Constraint, owner: TypeVarId) -> bool {
    let ctx = c.ctx();
    ctx.arguments_count(ctx.lower_bound_if_flexible(constraint.type_)) != 0
        && ctx.contains(constraint.type_, &mut |it| match ctx.non_class_type_constructor(it) {
            TypeConstructor::TypeVariable(x) => x != owner && c.not_fixed_type_variables().contains_key(&x),
            _ => false,
        })
}

/// `computeIltConstraintsRelatedFlags()`: (hasProperNonIltEqualityConstraint, hasProperNonIltConstraint).
fn compute_ilt_constraints_related_flags(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> (bool, bool) {
    let ctx = c.ctx();
    let constraints = constraints_of(c, v);
    let Some(list) = constraints.filter(|_| c.components.features.fixation_enhancements_in_22) else { return (false, false) };
    let constraints = list.borrow();
    let mut has_proper_non_ilt_equality_constraint = false;
    let mut has_proper_non_ilt_constraint = false;
    for it in constraints.iter() {
        let is_proper = is_proper_argument_constraint(c, it);
        let contains_ilt = ctx.contains(it.type_, &mut |x| ctx.is_integer_literal_type_constructor(ctx.non_class_type_constructor(x)));
        let is_proper_non_ilt = is_proper && !contains_ilt;
        has_proper_non_ilt_equality_constraint = has_proper_non_ilt_equality_constraint || (is_proper_non_ilt && it.kind == ConstraintKind::Equality);
        has_proper_non_ilt_constraint = has_proper_non_ilt_constraint || is_proper_non_ilt;
    }
    (has_proper_non_ilt_equality_constraint, has_proper_non_ilt_constraint)
}

fn has_proper_argument_constraints(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let ctx = c.ctx();
    let Some(list) = constraints_of(c, v) else { return false };
    let constraints = list.borrow();
    let any_proper_constraint = constraints.iter().any(|it| is_proper_argument_constraint(c, it));
    if !any_proper_constraint {
        return false;
    }
    // temporary hack to fail calls which contain callable references resolved though OI with uninferred type parameters
    let are_there_constraints_with_uninferred_type_parameter = constraints.iter().any(|x| ctx.contains(x.type_, &mut |it| ctx.is_uninferred_parameter(it)));
    if are_there_constraints_with_uninferred_type_parameter {
        return false;
    }
    // Only relevant to semi-fixation of input types for OverloadResolutionByLambdaReturnType.
    if !c.allow_semi_fixation_to_other_type_variables {
        return true;
    }
    let proper_constraints: Vec<_> = constraints.iter().filter(|it| is_proper_argument_constraint(c, it)).collect();
    if proper_constraints.iter().any(|it| it.kind != ConstraintKind::Lower) {
        return true;
    }
    // NB: All proper constraints are LOWER here. The common supertype is undefined when all of
    // them are type variables and there are more than one of them.
    let common_supertype_is_undefined = proper_constraints.len() > 1
        && proper_constraints
            .iter()
            .all(|it| matches!(ctx.type_constructor(it.type_), TypeConstructor::TypeVariable(x) if c.not_fixed_type_variables().contains_key(&x)));
    !common_supertype_is_undefined
}

/// `Constraint.isProperArgumentConstraint()`.
pub(crate) fn is_proper_argument_constraint(c: &NewConstraintSystemImpl<'_>, constraint: &Constraint) -> bool {
    is_proper_type(c, constraint.type_)
        && !constraint.position.initial_constraint.position.is_declared_upper_bound()
        && !constraint.is_nullability_constraint
        && !constraint.is_no_infer
}

fn is_proper_type(c: &NewConstraintSystemImpl<'_>, t: TypeId) -> bool {
    let ctx = c.ctx();
    let not_fixed = c.not_fixed_type_variables();
    is_proper_type_for_fixation(ctx, t, c.allow_semi_fixation_to_other_type_variables, |v| not_fixed.contains_key(&v), |x| {
        !ctx.contains(x, &mut |it| is_not_fixed_relevant_variable(c, it))
    })
}

fn is_not_fixed_relevant_variable(c: &NewConstraintSystemImpl<'_>, t: TypeId) -> bool {
    let TypeConstructor::TypeVariable(key) = c.ctx().non_class_type_constructor(t) else { return false };
    if !c.not_fixed_type_variables().contains_key(&key) {
        return false;
    }
    if c.type_variables_that_are_counted_as_proper_types.as_ref().is_some_and(|s| s.contains(&key)) {
        return false;
    }
    true
}

fn is_reified(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    c.not_fixed_type_variables().contains_key(&v) && c.is_reified(v)
}

fn is_proper_self_type_constraint(c: &NewConstraintSystemImpl<'_>, constraint: &Constraint, owner: TypeVarId) -> bool {
    let ctx = c.ctx();
    let type_constructor = ctx.type_constructor(constraint.type_);
    constraint.position.from().is_declared_upper_bound()
        && (has_recursive_type_parameters_with_given_self_type(ctx, type_constructor) || is_recursive_type_parameter(ctx, type_constructor))
        && !has_dependency_to_other_type_variable(c, constraint, owner)
}

fn are_all_proper_constraints_self_type_based(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let Some(list) = constraints_of(c, v) else { return false };
    let constraints = list.borrow();
    if constraints.is_empty() {
        return false;
    }
    let mut has_self_type_constraint = false;
    let mut has_other_proper_constraint = false;
    for constraint in constraints.iter() {
        if is_proper_self_type_constraint(c, constraint, v) {
            has_self_type_constraint = true;
        }
        if is_proper_argument_constraint(c, constraint) {
            has_other_proper_constraint = true;
        }
        if has_self_type_constraint && has_other_proper_constraint {
            break;
        }
    }
    has_self_type_constraint && !has_other_proper_constraint
}

// ------------------------------------------------------------------ VariableReadinessCalculator

/// `TypeVariableFixationReadinessQuality` masks: `1 shl (30 - ordinal)`; readiness values compare
/// as integers (lexicographic order of the qualities).
const fn q(ordinal: u32) -> u32 {
    1 << (30 - ordinal)
}
const Q_ALLOWED: u32 = q(0);
const Q_HAS_PROPER_CONSTRAINTS: u32 = q(1);
const Q_HAS_NO_OUTER_TYPE_VARIABLE_DEPENDENCY: u32 = q(2);
const Q_HAS_CAPTURED_UPPER_BOUND_WITH_SELF_TYPES: u32 = q(3);
const Q_HAS_PROPER_NON_SELF_TYPE_BASED_CONSTRAINT: u32 = q(4);
const Q_HAS_NO_DEPENDENCIES_TO_OTHER_VARIABLES: u32 = q(5);
const Q_HAS_PROPER_NON_TRIVIAL_CONSTRAINTS: u32 = q(6);
const Q_HAS_PROPER_NON_TRIVIAL_CONSTRAINTS_OTHER_THAN_INCORPORATED_FROM_DECLARED_UPPER_BOUND: u32 = q(7);
const Q_REIFIED: u32 = q(8);
const Q_HAS_PROPER_FLEXIBLE_LOWER_CONSTRAINT: u32 = q(9);
const Q_HAS_PROPER_NON_ILT_CONSTRAINT: u32 = q(10);
const Q_HAS_NO_EXPLICIT_LOWER_NOTHING_CONSTRAINT: u32 = q(11);
const Q_HAS_PROPER_EQUALITY_CONSTRAINT: u32 = q(12);
const Q_HAS_PROPER_NON_NOTHING_NON_UPPER_CONSTRAINT: u32 = q(13);

/// `hasDependencyToOtherTypeVariablesViaSelfTypeAndShallowConstraint` (EliminateSecondKindIncorporation):
/// a variable with a nested self-occurrence (`T <: Comparable<T>`) and a shallow bound to another
/// not fixed variable `S` (`T <: S`, `S <: T`, `T == S`) is parameterized by `S`, so `S` goes
/// first. Before 2.5 the second incorporation kind derived `T <: Comparable<S>` eagerly, which
/// made [`has_dependency_to_other_type_variables`] true directly.
fn has_dependency_to_other_type_variables_via_self_type_and_shallow_constraint(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    if !c.components.features.eliminate_second_kind_incorporation {
        return false;
    }
    let Some(variable_with_constraints) = c.not_fixed_type_variables().get(&v) else { return false };
    let ctx = c.ctx();
    // Only nested self-occurrences (inside a type argument) matter.
    let self_referred_constraints: Vec<_> = variable_with_constraints
        .get_constraints_contained_specified_type_variable(ctx, v)
        .into_iter()
        .filter(|it| ctx.arguments_count(ctx.lower_bound_if_flexible(it.type_)) != 0)
        .collect();
    if self_referred_constraints.is_empty() {
        return false;
    }
    let mut has_upper_shallow_neighbor = false;
    let mut has_lower_shallow_neighbor = false;
    for constraint in variable_with_constraints.constraints().borrow().iter() {
        let rigid_type = ctx.lower_bound_if_flexible(constraint.type_);
        let TypeConstructor::TypeVariable(neighbor) = ctx.type_constructor(ctx.original_if_definitely_not_nullable(rigid_type)) else { continue };
        if neighbor == v {
            continue;
        }
        if c.not_fixed_type_variables().contains_key(&neighbor) {
            match constraint.kind {
                // An EQUALITY bound is substituted without approximation.
                ConstraintKind::Equality => return true,
                ConstraintKind::Upper => has_upper_shallow_neighbor = true,
                ConstraintKind::Lower => has_lower_shallow_neighbor = true,
            }
        }
    }
    if !has_upper_shallow_neighbor && !has_lower_shallow_neighbor {
        return false;
    }
    // A type that survives approximation as evidence of a complex dependency on the neighbor:
    // `T <: SomeSelfType<T>` and `T <: S` give `T <: SomeSelfType<out S>` (`Captured(out Stub(T))`),
    // and `S <: T` symmetrically with `Captured(in Stub(T))`.
    let stub = ctx.create_stub_type_for_type_variables_in_subtyping(v);
    if has_upper_shallow_neighbor {
        let captured = ctx.create_captured_type(ctx.create_type_argument(stub, Variance::Out), vec![stub], None, CaptureStatus::ForIncorporation);
        if any_approximated_constraint_has_stub_type_survived(c, &self_referred_constraints, v, captured, v) {
            return true;
        }
    }
    if has_lower_shallow_neighbor {
        let captured = ctx.create_captured_type(ctx.create_type_argument(stub, Variance::In), Vec::new(), Some(stub), CaptureStatus::ForIncorporation);
        if any_approximated_constraint_has_stub_type_survived(c, &self_referred_constraints, v, captured, v) {
            return true;
        }
    }
    false
}

/// `anyApproximatedConstraintHasStubTypeSurvived` (`stub_variable`: the variable of the stub's
/// constructor).
fn any_approximated_constraint_has_stub_type_survived(c: &NewConstraintSystemImpl<'_>, self_referred_constraints: &[crate::inference::model::constraint::ConstraintRef], type_variable: TypeVarId, captured_substitution: TypeId, stub_variable: TypeVarId) -> bool {
    let ctx = c.ctx();
    let substitutor = ConeTypeSubstitutorByTypeConstructor::new(vec![(TypeConstructor::TypeVariable(type_variable), captured_substitution)], false);
    for constraint in self_referred_constraints {
        let substituted_type = substitutor.substitute_or_self(ctx, constraint.type_);
        assert!(substituted_type != constraint.type_, "Substitution should not non-trivial for self-referred constraint {constraint:?}");
        // The approximation direction mirrors the self-referred constraint.
        if constraint.kind.implies_upper() && stub_survives_captured_type_approximation(c, substituted_type, true, stub_variable) {
            return true;
        }
        if constraint.kind.implies_lower() && stub_survives_captured_type_approximation(c, substituted_type, false, stub_variable) {
            return true;
        }
    }
    false
}

fn stub_survives_captured_type_approximation(c: &NewConstraintSystemImpl<'_>, t: TypeId, to_super: bool, stub_variable: TypeVarId) -> bool {
    let approximator = c.components.approximator;
    let conf = TypeApproximatorConfiguration::StubTypesAwareIncorporation;
    let approximated = if to_super { approximator.approximate_to_super_type(t, conf) } else { approximator.approximate_to_sub_type(t, conf) }.unwrap_or(t);
    contains_unprojected_stub(c, approximated, stub_variable)
}

/// `containsUnprojectedStub`: mirrors the legacy `containsConstrainingTypeWithoutProjection`
/// filter of the second incorporation kind (only an invariant occurrence of the neighbor counts).
fn contains_unprojected_stub(c: &NewConstraintSystemImpl<'_>, t: TypeId, stub_variable: TypeVarId) -> bool {
    let ctx = c.ctx();
    if let TypeKind::Flexible { lower, upper } = *t.kind() {
        return contains_unprojected_stub(c, lower, stub_variable) || (!ctx.is_trivially_flexible(t) && contains_unprojected_stub(c, upper, stub_variable));
    }
    for argument in t.type_arguments() {
        let argument_type = match argument {
            Projection::Star => continue,
            Projection::Invariant(a) => {
                if matches!(*a.kind(), TypeKind::Stub { var, .. } if var == stub_variable) {
                    return true;
                }
                *a
            }
            Projection::In(a) | Projection::Out(a) | Projection::Conflicting(a) => *a,
        };
        if contains_unprojected_stub(c, argument_type, stub_variable) {
            return true;
        }
    }
    false
}

/// `VariableReadinessCalculator.getReadiness(dependencyProvider)` as a bit mask.
pub fn lexicographic_readiness(c: &NewConstraintSystemImpl<'_>, v: TypeVarId, dependency_provider: &TypeVariableDependencyInformationProvider) -> u32 {
    let forbidden = !c.not_fixed_type_variables().contains_key(&v)
        || dependency_provider.is_variable_related_to_top_level_type(v)
        || has_unprocessed_constraints_in_forks(c, v)
        || dependency_provider.is_related_to_atom_with_expected_type_as_static_receiver(v);
    if forbidden {
        return 0;
    }
    let ctx = c.ctx();
    let self_type_based = are_all_proper_constraints_self_type_based(c, v);
    let mut r = Q_ALLOWED;
    let mut set = |m: u32, b: bool| {
        if b {
            r |= m;
        }
    };
    let has_proper = has_proper_argument_constraints(c, v) || self_type_based;
    set(Q_HAS_PROPER_CONSTRAINTS, has_proper);
    set(Q_HAS_NO_OUTER_TYPE_VARIABLE_DEPENDENCY, !dependency_provider.is_related_to_outer_type_variable(v));
    set(
        Q_HAS_CAPTURED_UPPER_BOUND_WITH_SELF_TYPES,
        self_type_based && c.components.features.fixation_enhancements_in_22 && !is_reified(c, v) && has_direct_constraint_to_not_fixed_relevant_variable(c, v),
    );
    set(Q_HAS_PROPER_NON_SELF_TYPE_BASED_CONSTRAINT, has_proper && !self_type_based);
    set(Q_HAS_NO_DEPENDENCIES_TO_OTHER_VARIABLES, !has_dependency_to_other_type_variables(c, v) && !has_dependency_to_other_type_variables_via_self_type_and_shallow_constraint(c, v));
    set(Q_HAS_PROPER_NON_TRIVIAL_CONSTRAINTS, !all_constraints_trivial_or_non_proper(c, v));
    set(Q_HAS_PROPER_NON_TRIVIAL_CONSTRAINTS_OTHER_THAN_INCORPORATED_FROM_DECLARED_UPPER_BOUND, !has_only_incorporated_constraints_from_declared_upper_bound(c, v));
    let list = constraints_of(c, v).expect("not fixed variable");
    let constraints = list.borrow();
    set(Q_HAS_PROPER_FLEXIBLE_LOWER_CONSTRAINT, constraints.iter().any(|it| it.kind.is_lower() && is_proper_argument_constraint(c, it) && ctx.is_flexible(it.type_)));
    let (_, has_proper_non_ilt_constraint) = compute_ilt_constraints_related_flags(c, v);
    set(Q_REIFIED, is_reified(c, v));
    set(Q_HAS_PROPER_NON_ILT_CONSTRAINT, has_proper_non_ilt_constraint);
    set(Q_HAS_NO_EXPLICIT_LOWER_NOTHING_CONSTRAINT, !constraints.iter().any(|it| it.kind.is_lower() && ctx.is_nothing_constructor(ctx.type_constructor(it.type_))));
    set(Q_HAS_PROPER_EQUALITY_CONSTRAINT, constraints.iter().any(|it| it.kind.is_equal() && is_proper_argument_constraint(c, it)));
    set(
        Q_HAS_PROPER_NON_NOTHING_NON_UPPER_CONSTRAINT,
        constraints.iter().any(|it| !it.kind.is_upper() && is_proper_argument_constraint(c, it) && !ctx.is_nothing_constructor(ctx.type_constructor(it.type_))),
    );
    r
}

/// `hasOnlyIncorporatedConstraintsFromDeclaredUpperBound` (non-legacy: trivial constraints ignored).
fn has_only_incorporated_constraints_from_declared_upper_bound(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> bool {
    let Some(list) = constraints_of(c, v) else { return false };
    let constraints = list.borrow();
    let ctx = c.ctx();
    let is_trivial = |it: &Constraint| {
        (it.kind == ConstraintKind::Lower && ctx.is_nothing_marker(it.type_)) || (it.kind == ConstraintKind::Upper && ctx.is_nullable_any_marker(it.type_))
    };
    constraints.iter().filter(|it| is_proper_argument_constraint(c, it) && !is_trivial(it)).all(|it| it.position.is_from_declared_upper_bound)
}
