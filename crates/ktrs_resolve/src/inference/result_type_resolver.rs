//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/ResultTypeResolver.kt
//! and TypeVariableDirectionCalculator.kt (`ResolveDirection`) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! The variable is passed by id instead of its `VariableWithConstraints`: transactions run in
//! between (`isEqualityConstraintCompatible`) may add and roll back constraints, and the
//! constraints are re-read afterwards, as upstream reads the same mutable object.

use smallvec::SmallVec;

use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration as Conf;
use ktrs_sema::typesystem::common_supertype::common_super_type;
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, StubTypesToTypeVariablesSubstitutor};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeConstructor};
use ktrs_sema::types::{CaptureStatus, Projection, TypeId, TypeVarId};

use crate::inference::model::constraint::{check_constraint, ConstraintKind, ConstraintRef};
use crate::inference::model::position::ConstraintPosition;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::oracle::TrivialConstraintTypeInferenceOracle;
use crate::inference::utils::{
    extract_type_for_given_recursive_type_parameter, has_recursion_captured_types, has_recursive_type_parameters_with_given_self_type, is_proper_type_for_fixation,
};

/// `TypeVariableDirectionCalculator.ResolveDirection`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResolveDirection {
    ToSubtype,
    ToSupertype,
    Unknown,
}

fn constraints_of(c: &NewConstraintSystemImpl<'_>, variable: TypeVarId) -> SmallVec<[ConstraintRef; 8]> {
    c.not_fixed_type_variables().get(&variable).expect("not fixed type variable").constraints_snapshot()
}

/// `findResultType(variableWithConstraints, direction)`.
pub fn find_result_type(c: &mut NewConstraintSystemImpl<'_>, variable: TypeVarId, direction: ResolveDirection) -> TypeId {
    if let Some(r) = find_result_type_or_null(c, variable, direction) {
        return r;
    }
    // no proper constraints
    let ctx = c.ctx();
    if direction == ResolveDirection::ToSubtype {
        ctx.nothing_type()
    } else {
        ctx.nullable_any_type()
    }
}

fn approximate_to_super_type_or_self(c: &NewConstraintSystemImpl<'_>, t: TypeId, super_type_candidate: Option<TypeId>) -> TypeId {
    let ctx = c.ctx();
    let approximator = c.components.approximator;
    // In case we have an ILT as the subtype, we approximate it using the upper type as the expected type.
    if ctx.is_integer_literal_type_constructor(ctx.type_constructor(t)) {
        return approximator
            .approximate_to_super_type(t, Conf::TopLevelIntegerLiteralTypeApproximationWithExpectedType { expected_type_for_integer_literal_type: super_type_candidate })
            .unwrap_or(t);
    }
    approximator.approximate_to_super_type(t, Conf::InternalTypesApproximation).unwrap_or(t)
}

fn approximate_to_sub_type_or_self(c: &NewConstraintSystemImpl<'_>, t: TypeId) -> TypeId {
    c.components.approximator.approximate_to_sub_type(t, Conf::InternalTypesApproximation).unwrap_or(t)
}

/// `findResultTypeOrNull(variableWithConstraints, direction)`.
pub fn find_result_type_or_null(c: &mut NewConstraintSystemImpl<'_>, variable: TypeVarId, direction: ResolveDirection) -> Option<TypeId> {
    let ctx = c.ctx();
    let result_type_from_equal_constraint = find_result_if_there_is_equals_constraint(c, variable, false);
    if let Some(r) = result_type_from_equal_constraint {
        if is_appropriate_result_type_from_equality_constraints(c, r) {
            return Some(r);
        }
    }

    let sub_type = find_sub_type(c, variable);
    let super_type = find_super_type(c, variable);

    let (prepared_sub_type, prepared_super_type) = if c.components.features.improved_captured_type_approximation_in_inference {
        prepare_sub_and_super_types(c, variable, sub_type, super_type)
    } else {
        prepare_sub_and_super_types_legacy(c, variable, sub_type, super_type)
    };

    let result_type_from_direction = if direction == ResolveDirection::ToSubtype || direction == ResolveDirection::Unknown {
        result_type(c, variable, prepared_sub_type, prepared_super_type)
    } else {
        result_type(c, variable, prepared_super_type, prepared_sub_type)
    };

    // In the general case, we can have here two types, one from EQUAL constraint which must be ILT-based,
    // and the second one from UPPER/LOWER constraints (subType/superType based)
    match (result_type_from_equal_constraint, result_type_from_direction) {
        (None, d) => d,
        (e, None) => e,
        (Some(e), Some(d)) => {
            if !ctx.is_nothing_constructor(ctx.type_constructor(d)) && AbstractTypeChecker::is_subtype_of_ctx(ctx, d, e, true) {
                Some(d)
            } else {
                Some(e)
            }
        }
    }
}

/// In K2, we don't allow fixing to a result type from EQ constraints if they contain ILTs.
fn is_appropriate_result_type_from_equality_constraints(c: &NewConstraintSystemImpl<'_>, t: TypeId) -> bool {
    let ctx = c.ctx();
    !ctx.contains(t, &mut |x| ctx.is_integer_literal_constant_type_constructor(ctx.type_constructor(x)))
}

/// `prepareSubAndSuperTypes`: always approximate ILTs and captured types unless this leads to a
/// contradiction (e.g. `A<C> <: T <: A<C>` with `C = Captured(*)`).
fn prepare_sub_and_super_types(
    c: &mut NewConstraintSystemImpl<'_>,
    variable: TypeVarId,
    sub_type: Option<TypeId>,
    super_type: Option<TypeId>,
) -> (Option<TypeId>, Option<TypeId>) {
    let ctx = c.ctx();
    let approximated_sub_type = sub_type.map(|s| approximate_to_super_type_or_self(c, s, super_type));
    let approximated_super_type = super_type.map(|s| approximate_to_sub_type_or_self(c, s));

    let prepared_sub_type = match approximated_sub_type {
        None => None,
        Some(a) => {
            let s = sub_type.expect("sub type");
            if should_be_used_without_approximation(c, s, a, variable) {
                Some(s)
            } else {
                Some(a)
            }
        }
    };

    let prepared_super_type = match approximated_super_type {
        None => None,
        Some(a) => {
            let s = super_type.expect("super type");
            if should_be_used_without_approximation(c, s, a, variable) || has_recursion_in_type_parameters_or_captured_types(c, ctx.type_constructor(s)) {
                Some(s)
            } else {
                Some(a)
            }
        }
    };
    // Super type should be the most flexible, sub type should be the least one
    let prepared_super_type = make_flexible_if_necessary(c, variable, prepared_super_type);
    (prepared_sub_type, prepared_super_type)
}

fn has_recursion_in_type_parameters_or_captured_types(c: &NewConstraintSystemImpl<'_>, tc: TypeConstructor) -> bool {
    if c.components.features.consider_use_site_recursive_bounds_on_captured_types {
        has_recursion_captured_types(c.ctx(), tc)
    } else {
        has_recursive_type_parameters_with_given_self_type(c.ctx(), tc)
    }
}

/// Whether using `approximated_result_type` as the result type leads to a contradiction
/// (`false` when nothing was approximated).
fn should_be_used_without_approximation(c: &mut NewConstraintSystemImpl<'_>, result_type: TypeId, approximated_result_type: TypeId, variable: TypeVarId) -> bool {
    if result_type == approximated_result_type || c.has_contradiction() {
        return false;
    }
    let ctx = c.ctx();
    // TODO(related to KT-64802) upstream: this check shouldn't be necessary
    if ctx.is_integer_literal_type_constructor(ctx.type_constructor(result_type)) {
        return false;
    }
    let default_type = ctx.type_variable_default_type(variable);
    !c.is_equality_constraint_compatible(approximated_result_type, default_type)
}

fn prepare_sub_and_super_types_legacy(
    c: &mut NewConstraintSystemImpl<'_>,
    variable: TypeVarId,
    sub_type: Option<TypeId>,
    super_type: Option<TypeId>,
) -> (Option<TypeId>, Option<TypeId>) {
    let ctx = c.ctx();
    let approximator = c.components.approximator;
    let similar_captured_types_in_k2 = similar_or_closely_bound_captured_types(c, sub_type, super_type);

    let prepared_sub_type = sub_type.map(|s| {
        if similar_captured_types_in_k2 {
            s
        } else {
            approximator.approximate_to_super_type(s, Conf::InternalTypesApproximation).unwrap_or(s)
        }
    });
    let prepared_super_type = super_type.map(|s| {
        if similar_captured_types_in_k2 || has_recursive_type_parameters_with_given_self_type(ctx, ctx.type_constructor(s)) {
            s
        } else {
            approximator.approximate_to_sub_type(s, Conf::InternalTypesApproximation).unwrap_or(s)
        }
    });
    let prepared_super_type = make_flexible_if_necessary(c, variable, prepared_super_type);
    (prepared_sub_type, prepared_super_type)
}

fn similar_or_closely_bound_captured_types(c: &NewConstraintSystemImpl<'_>, sub_type: Option<TypeId>, super_type: Option<TypeId>) -> bool {
    let (Some(sub_type), Some(super_type)) = (sub_type, super_type) else { return false };
    let ctx = c.ctx();
    let sub_type_lower_constructor = ctx.type_constructor(ctx.lower_bound_if_flexible(sub_type));
    if !ctx.is_captured_type_constructor(sub_type_lower_constructor) {
        return false;
    }
    if ctx.supertypes(sub_type_lower_constructor).contains(&super_type)
        && ctx.contains(super_type, &mut |it| ctx.is_captured_type_constructor(ctx.type_constructor(it)))
    {
        return true;
    }
    sub_type_lower_constructor == ctx.type_constructor(ctx.upper_bound_if_flexible(sub_type))
        && sub_type_lower_constructor == ctx.type_constructor(ctx.lower_bound_if_flexible(super_type))
        && sub_type_lower_constructor == ctx.type_constructor(ctx.upper_bound_if_flexible(super_type))
}

/// `makeFlexibleIfNecessary(constraints)`: propagates nullness flexibility from type variables
/// in other constraints into the result type (`UPPER(T..T?)`, `UPPER(Foo?)` => `Foo!`).
fn make_flexible_if_necessary(c: &NewConstraintSystemImpl<'_>, variable: TypeVarId, t: Option<TypeId>) -> Option<TypeId> {
    let t = t?;
    let ctx = c.ctx();
    if !ctx.is_rigid_type(t) {
        return Some(t);
    }
    let any = constraints_of(c, variable)
        .iter()
        .any(|it| matches!(ctx.type_constructor(it.type_), TypeConstructor::TypeVariable(_)) && ctx.has_flexible_nullability(it.type_));
    if any {
        Some(ctx.create_trivial_flexible_type_or_self(ctx.make_definitely_not_null_or_not_null(t, false)))
    } else {
        Some(t)
    }
}

fn result_type(c: &mut NewConstraintSystemImpl<'_>, variable: TypeVarId, first_candidate: Option<TypeId>, second_candidate: Option<TypeId>) -> Option<TypeId> {
    let (Some(first), Some(second)) = (first_candidate, second_candidate) else { return first_candidate.or(second_candidate) };

    if let Some(intersection_with_alternative) = special_result_for_intersection_type(c, first, second) {
        return Some(intersection_with_alternative);
    }
    if is_suitable_type(c, first, variable) {
        return Some(first);
    }
    if is_suitable_type(c, second, variable) {
        Some(second)
    } else {
        Some(first)
    }
}

fn special_result_for_intersection_type(c: &NewConstraintSystemImpl<'_>, first_candidate: TypeId, second_candidate: TypeId) -> Option<TypeId> {
    let ctx = c.ctx();
    if ctx.is_intersection(ctx.type_constructor(first_candidate))
        && !AbstractTypeChecker::is_subtype_of_ctx(ctx, to_public_type(c, first_candidate), to_public_type(c, second_candidate), true)
    {
        return Some(ctx.create_type_with_upper_bound_for_intersection_result(first_candidate, second_candidate));
    }
    None
}

fn to_public_type(c: &NewConstraintSystemImpl<'_>, t: TypeId) -> TypeId {
    c.components.approximator.approximate_to_super_type(t, Conf::SAVE_ANONYMOUS_TYPES).unwrap_or(t)
}

fn is_suitable_type(c: &NewConstraintSystemImpl<'_>, result_type: TypeId, variable: TypeVarId) -> bool {
    let ctx = c.ctx();
    let filtered_constraints: SmallVec<[ConstraintRef; 8]> = constraints_of(c, variable).into_iter().filter(|it| is_proper_constraint(c, it)).collect();

    // TODO(KT-68213) upstream: only used for checking of incompatible ILT approximations in K1
    for constraint in &filtered_constraints {
        if !check_constraint(ctx, constraint.type_, constraint.kind, result_type) {
            return false;
        }
    }

    // if resultType is not Nothing
    if (TrivialConstraintTypeInferenceOracle { ctx }).is_suitable_resulted_type(result_type) {
        return true;
    }
    // Nothing and Nothing? is not allowed for reified parameters
    if c.is_reified(variable) {
        return false;
    }
    if !ctx.is_nullable_type(result_type) {
        may_nothing_be_considered_as_suitable_result_type(c, &filtered_constraints)
    } else {
        // K2: allUpperConstraintsAreFromBounds
        all_upper_constraints_are_from_bounds(&filtered_constraints)
    }
}

fn may_nothing_be_considered_as_suitable_result_type(c: &NewConstraintSystemImpl<'_>, constraints: &[ConstraintRef]) -> bool {
    if c.components.features.discriminate_nothing_as_nullability_constraint_in_inference {
        // Nothing <: T can't be used to infer T = Nothing in case it's a nullability constraint (KT-81948).
        !is_there_single_lower_nullability_constraint(constraints)
    } else {
        // It's ok to fix result to non-nullable Nothing and parameter is not reified (2.3 and earlier)
        true
    }
}

fn all_upper_constraints_are_from_bounds(constraints: &[ConstraintRef]) -> bool {
    constraints.iter().all(|it| !it.kind.is_upper() || it.position.is_from_declared_upper_bound || it.position.from().is_declared_upper_bound())
}

fn is_there_single_lower_nullability_constraint(constraints: &[ConstraintRef]) -> bool {
    let mut lower = constraints.iter().filter(|c| c.kind.is_lower());
    match (lower.next(), lower.next()) {
        (Some(single), None) => single.is_nullability_constraint,
        _ => false,
    }
}

fn find_sub_type(c: &NewConstraintSystemImpl<'_>, variable: TypeVarId) -> Option<TypeId> {
    let ctx = c.ctx();
    let lower_constraint_types = prepare_lower_constraints(c, variable);
    if lower_constraint_types.is_empty() {
        return None;
    }
    // CST for a set of type variables is not defined
    if lower_constraint_types.len() > 1
        && lower_constraint_types.iter().all(|it| ctx.is_stub_type_for_variable_in_subtyping_or_captured(tu::unwrap_to_simple_type_using_lower_bound(*it)))
    {
        // This situation is only allowed to happen when semi-fixing for input types for OverloadResolutionByLambdaReturnType
        assert!(
            c.allow_semi_fixation_to_other_type_variables,
            "Only type-variable built constraints {:?} found for {}",
            lower_constraint_types,
            variable.data().debug_name.as_str()
        );
        return None;
    }
    let types = sink_integer_literal_types(c, lower_constraint_types);
    let mut common_super_type = common_super_type(ctx, &types);

    let contains_stub = |t: TypeId| ctx.contains(t, &mut |it| ctx.as_rigid_type(it).is_some_and(|r| ctx.is_stub_type_for_variable_in_subtyping(r)));
    if contains_stub(common_super_type) {
        let types_without_stubs: SmallVec<[TypeId; 4]> = types.iter().copied().filter(|t| !contains_stub(*t)).collect();
        if !types_without_stubs.is_empty() {
            common_super_type = common_super_type_fn(c, &types_without_stubs);
        } else if c.outer_system_variables_prefix_size() > 0 {
            // No lower constraints without type variables: only possible for PCLA, substitute local
            // stub types with the corresponding type variables.
            common_super_type = StubTypesToTypeVariablesSubstitutor.substitute_or_self(ctx, common_super_type);
        }
    }
    Some(common_super_type)
}

fn common_super_type_fn(c: &NewConstraintSystemImpl<'_>, types: &[TypeId]) -> TypeId {
    common_super_type(c.ctx(), types)
}

fn prepare_lower_constraints(c: &NewConstraintSystemImpl<'_>, variable: TypeVarId) -> SmallVec<[TypeId; 4]> {
    let ctx = c.ctx();
    let mut at_least_one_proper = false;
    let mut at_least_one_non_proper = false;
    let mut lower_constraint_types: SmallVec<[TypeId; 4]> = SmallVec::new();

    for constraint in constraints_of(c, variable) {
        if constraint.kind != ConstraintKind::Lower || constraint.is_no_infer {
            continue;
        }
        let t = constraint.type_;
        lower_constraint_types.push(t);
        if is_proper_type_for_fixation_rtr(c, t) {
            at_least_one_proper = true;
        } else {
            at_least_one_non_proper = true;
        }
    }
    if !at_least_one_proper {
        return SmallVec::new();
    }

    // PCLA slow path: we only allow using TVs fixation for nested PCLA calls
    if c.outer_system_variables_prefix_size() > 0 {
        let s = c.build_not_fixed_variables_to_stub_types_substitutor();
        return lower_constraint_types.into_iter().map(|t| s.substitute_or_self(ctx, t)).collect();
    }
    if !at_least_one_non_proper {
        return lower_constraint_types;
    }
    let s = c.build_not_fixed_variables_to_stub_types_substitutor();
    lower_constraint_types.into_iter().map(|t| if is_proper_type_for_fixation_rtr(c, t) { t } else { s.substitute_or_self(ctx, t) }).collect()
}

fn sink_integer_literal_types(c: &NewConstraintSystemImpl<'_>, mut types: SmallVec<[TypeId; 4]>) -> SmallVec<[TypeId; 4]> {
    let ctx = c.ctx();
    // stable sort by "contains an integer literal type"
    types.sort_by_key(|t| ctx.contains(*t, &mut |it| ctx.as_rigid_type(it).is_some_and(|r| ctx.is_integer_literal_type(r))) as u8);
    types
}

fn compute_upper_type(c: &NewConstraintSystemImpl<'_>, upper_constraints: &[ConstraintRef]) -> TypeId {
    let ctx = c.ctx();
    let types: SmallVec<[TypeId; 4]> = upper_constraints.iter().map(|it| it.type_).collect();
    if c.components.features.allow_empty_intersections_in_result_type_resolver {
        return ctx.intersect_types(&types);
    }
    let intersection_upper_type = ctx.intersect_types(&types);
    let tc = ctx.type_constructor(intersection_upper_type);
    let is_there_unwanted_intersected_types = if ctx.is_intersection(tc) {
        let intersection_supertypes = ctx.supertypes(tc);
        let intersection_classes = intersection_supertypes
            .iter()
            .filter(|it| {
                let c2 = ctx.type_constructor(**it);
                ctx.is_class_type_constructor(c2) && !ctx.is_interface(c2)
            })
            .count();
        let are_there_intersection_final_classes = intersection_supertypes.iter().any(|it| ctx.is_common_final_class_constructor(ctx.type_constructor(*it)));
        intersection_classes > 1 || are_there_intersection_final_classes
    } else {
        false
    };
    if is_there_unwanted_intersected_types {
        // We shouldn't infer a type variable into the intersection type if there is an explicit expected type
        let filtered: SmallVec<[TypeId; 4]> = upper_constraints.iter().filter(|it| !it.is_expected_type_position()).map(|it| it.type_).collect();
        if !filtered.is_empty() {
            ctx.intersect_types(&filtered)
        } else {
            intersection_upper_type
        }
    } else {
        intersection_upper_type
    }
}

fn find_super_type(c: &mut NewConstraintSystemImpl<'_>, variable: TypeVarId) -> Option<TypeId> {
    let ctx = c.ctx();
    let constraints = constraints_of(c, variable);
    let mut has_not_null = false;
    let upper_constraints: SmallVec<[ConstraintRef; 4]> = constraints
        .iter()
        .filter(|it| {
            if it.kind != ConstraintKind::Upper {
                return false;
            }
            if is_proper_constraint(c, it) {
                return true;
            }
            // Non-proper constraints like recursive upper bounds can still contribute nullability information
            if !ctx.is_nullable_type(it.type_) {
                has_not_null = true;
            }
            false
        })
        .cloned()
        .collect();

    let mut components: SmallVec<[TypeId; 2]> = SmallVec::new();
    if !upper_constraints.is_empty() {
        let it = compute_upper_type(c, &upper_constraints);
        components.push(if has_not_null && ctx.is_nullable_type(it) && c.components.features.inference_enhancements_in_23 {
            ctx.make_definitely_not_null_or_not_null(it, false)
        } else {
            it
        });
    }

    // The computed upper type most likely satisfies the recursive constraints already, but if
    // it's not (e.g., it's a supertype of one), we need to manually account for them too.
    let dont_ignore = c.components.features.dont_ignore_upper_bound_violated_on_implicit_arguments;
    let needs_explicit_self_type = components.is_empty() || (dont_ignore && {
        let default_type = ctx.type_variable_default_type(variable);
        !c.is_subtype_constraint_compatible(components[0], default_type)
    });

    if needs_explicit_self_type {
        let use_only_constraints_from_declared_upper_bounds = !dont_ignore;
        let constraints = constraints_of(c, variable);
        if let Some(captured_type_for_self) = get_default_type_for_self_type(c, variable, &constraints, use_only_constraints_from_declared_upper_bounds) {
            components.push(captured_type_for_self);
        }
    }

    if components.is_empty() {
        None
    } else {
        Some(ctx.intersect_types(&components))
    }
}

fn get_default_type_for_self_type(
    c: &NewConstraintSystemImpl<'_>,
    variable: TypeVarId,
    constraints: &[ConstraintRef],
    use_only_constraints_from_declared_upper_bounds: bool,
) -> Option<TypeId> {
    let ctx = c.ctx();
    let type_parameter = ctx.type_variable_type_parameter(variable)?;

    let types_for_recursive_type_parameters: SmallVec<[TypeId; 2]> = constraints
        .iter()
        .filter_map(|constraint| {
            if (use_only_constraints_from_declared_upper_bounds && !constraint.position.from().is_declared_upper_bound()) || constraint.kind == ConstraintKind::Lower {
                return None;
            }
            extract_type_for_given_recursive_type_parameter(ctx, constraint.type_, type_parameter)
        })
        .collect();
    if types_for_recursive_type_parameters.is_empty() {
        return None;
    }

    if c.components.features.avoid_star_projecting_supertype_of_recursive_captured_types {
        let super_type = prepare_supertype_for_captured(c, variable, &types_for_recursive_type_parameters, &|it| it);
        ctx.create_captured_type_for_self_referential_supertypes(variable, &[super_type], CaptureStatus::FromExpression)
    } else {
        let star_projection = ctx.create_star_projection();
        let super_type = prepare_supertype_for_captured(c, variable, &types_for_recursive_type_parameters, &|_| star_projection);
        Some(ctx.create_captured_type(star_projection, vec![super_type], None, CaptureStatus::FromExpression))
    }
}

fn prepare_supertype_for_captured(
    c: &NewConstraintSystemImpl<'_>,
    type_variable: TypeVarId,
    types_for_recursive_type_parameters: &[TypeId],
    map_type_variable: &dyn Fn(Projection) -> Projection,
) -> TypeId {
    let ctx = c.ctx();
    let mapped: SmallVec<[TypeId; 2]> = types_for_recursive_type_parameters
        .iter()
        .map(|t| {
            ctx.replace_arguments_deeply(*t, &mut |it| match it.type_or_none().map(|x| ctx.type_constructor(x)) {
                Some(TypeConstructor::TypeVariable(v)) if v == type_variable => map_type_variable(it),
                // We only support self-recursion with a single type variable, so map all the others to uninferred types.
                Some(tc @ TypeConstructor::TypeVariable(_)) => ctx.create_type_argument(ctx.create_uninferred_type(tc), ctx.projection_variance(it)),
                _ => it,
            })
        })
        .collect();
    ctx.intersect_types(&mapped)
}

fn is_proper_constraint(c: &NewConstraintSystemImpl<'_>, constraint: &ConstraintRef) -> bool {
    is_proper_type_for_fixation_rtr(c, constraint.type_) && !constraint.is_no_infer
}

/// `KotlinTypeMarker.isProperTypeForFixation()` (ResultTypeResolver's: `c.isProperType`).
fn is_proper_type_for_fixation_rtr(c: &NewConstraintSystemImpl<'_>, t: TypeId) -> bool {
    let not_fixed = c.not_fixed_type_variables();
    is_proper_type_for_fixation(c.ctx(), t, c.allow_semi_fixation_to_other_type_variables, |v| not_fixed.contains_key(&v), |x| c.is_proper_type(x))
}

/// `findResultIfThereIsEqualsConstraint(variableWithConstraints, isStrictMode)`.
pub fn find_result_if_there_is_equals_constraint(c: &NewConstraintSystemImpl<'_>, variable: TypeVarId, is_strict_mode: bool) -> Option<TypeId> {
    let proper_equality_constraints: SmallVec<[ConstraintRef; 4]> =
        constraints_of(c, variable).into_iter().filter(|it| it.kind == ConstraintKind::Equality && is_proper_constraint(c, it)).collect();
    representative_from_equality_constraints(c, variable, &proper_equality_constraints, is_strict_mode)
}

/// Discriminates integer literal types as they are less specific than separate integer types.
fn representative_from_equality_constraints(
    c: &NewConstraintSystemImpl<'_>,
    variable: TypeVarId,
    proper_equality_constraints: &[ConstraintRef],
    is_strict_mode: bool,
) -> Option<TypeId> {
    if proper_equality_constraints.is_empty() {
        return None;
    }
    let ctx = c.ctx();
    let constraint_types: SmallVec<[TypeId; 4]> = proper_equality_constraints.iter().map(|it| it.type_).collect();
    let non_literal_types: SmallVec<[TypeId; 4]> = constraint_types
        .iter()
        .copied()
        .filter(|t| {
            if is_strict_mode {
                !ctx.contains(*t, &mut |it| ctx.is_integer_literal_type_constructor(ctx.type_constructor(it)))
            } else {
                !ctx.is_integer_literal_type_constructor(ctx.type_constructor(*t))
            }
        })
        .collect();

    if let Some(r) = ctx.single_best_representative(&non_literal_types) {
        return Some(r);
    }
    if is_strict_mode {
        return None;
    }
    if let Some(r) = ctx.single_best_representative(&constraint_types) {
        return Some(r);
    }
    // At this point, it seems like the constraint system has found a contradiction.
    // If there's a contradiction, it's best if we fix the variable to exactly the type argument the
    // user has provided for it (ReportUpperBoundViolatedInCallArgumentInteractions).
    let default_type = ctx.type_variable_default_type(variable);
    let future_type = proper_equality_constraints
        .iter()
        .find(|it| matches!(it.position.from(), ConstraintPosition::ExplicitTypeParameter { .. }) && it.position.initial_constraint.a == default_type)
        .map(|it| it.type_);
    // `LanguageFeature.chooseType`: without the feature upstream returns the fallback type with
    // a `TypeWillChangeAttribute(futureType)`; that attribute is not modeled (warning only).
    match future_type {
        Some(f) if c.components.features.report_upper_bound_violated_in_call_argument_interactions => Some(f),
        _ => Some(constraint_types[0]),
    }
}
