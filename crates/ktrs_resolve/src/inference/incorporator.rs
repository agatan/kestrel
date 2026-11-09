//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/ConstraintIncorporator.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The incorporator's `Context` is the injector's type checker state.

use std::collections::VecDeque;

use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration as Conf;
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeTypeSubstitutorByTypeConstructor};
use ktrs_sema::typesystem::TypeConstructor;
use ktrs_sema::types::{CaptureStatus, Projection, TypeId, TypeVarId, Variance};

use crate::inference::injector::{
    add_new_incorporated_constraint, get_constraints_for_variable, get_type_variable, get_variables_with_constraints_containing_given_type_variable,
    process_new_initial_constraint_from_incorporation, ConstraintContext, InjectorState,
};
use crate::inference::model::constraint::{Constraint, ConstraintKind, ConstraintRef, DerivedFrom};
use crate::inference::oracle::TrivialConstraintTypeInferenceOracle;
use crate::inference::utils::is_proper_type_for_fixation;

/// `incorporate(typeVariable, constraint, isCausedByFixation)`: `\alpha` is `type_variable`,
/// `\beta` another type variable registered in the storage.
pub(crate) fn incorporate(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeVarId, constraint: &ConstraintRef, is_caused_by_fixation: bool) {
    // we shouldn't incorporate recursive constraint -- It is too dangerous
    if are_there_recursive_constraints(state, constraint, type_variable) {
        return;
    }
    direct_with_variable(state, type_variable, constraint);
    if !state.hooks.c.components.features.eliminate_second_kind_incorporation {
        inside_other_constraint(state, type_variable, constraint, is_caused_by_fixation);
    }
}

fn are_there_recursive_constraints(state: &InjectorState<'_, '_, '_>, constraint: &Constraint, type_variable: TypeVarId) -> bool {
    let ctx = state.ctx;
    let target = TypeConstructor::TypeVariable(type_variable);
    ctx.contains(constraint.type_, &mut |it| ctx.unwrap_stub_type_variable_constructor(ctx.non_class_type_constructor(it)) == target)
}

/// `TypeVariableMarker.forEachConstraint(action)`: index loop over the variable's constraint
/// list (it may grow during the iteration; if it is replaced, the old list stops growing).
fn for_each_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeVarId, mut action: impl FnMut(&mut InjectorState<'_, '_, '_>, &ConstraintRef)) {
    let constraints = get_constraints_for_variable(state, type_variable);
    let mut i = 0;
    loop {
        let c = {
            let list = constraints.borrow();
            if i >= list.len() {
                break;
            }
            list[i].clone()
        };
        i += 1;
        action(state, &c);
    }
}

/// `A <:(=) \alpha <:(=) B => A <: B`.
fn direct_with_variable(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeVarId, constraint: &ConstraintRef) {
    let ctx = state.ctx;
    let should_be_type_variable_flexible = state.hooks.c.components.util.should_be_flexible(type_variable);

    // `isThereFlexibleEquality` (lazy).
    let mut is_there_flexible_equality: Option<bool> = None;
    let mut compute_flexible_equality = |state: &InjectorState<'_, '_, '_>| -> bool {
        *is_there_flexible_equality.get_or_insert_with(|| {
            get_constraints_for_variable(state, type_variable)
                .borrow()
                .iter()
                .any(|it| it.kind == ConstraintKind::Equality && ctx.has_flexible_nullability(it.type_))
        })
    };

    // \alpha <: constraint.type
    if constraint.kind != ConstraintKind::Lower {
        for_each_constraint(state, type_variable, |state, it| {
            if !std::rc::Rc::ptr_eq(it, constraint) && it.kind != ConstraintKind::Upper {
                let force_inflexibility_for_upper_type =
                    constraint.force_inflexibility_for_upper_type_at_direct_incorporation && !compute_flexible_equality(state);
                let upper_type = if force_inflexibility_for_upper_type { ctx.lower_bound_if_flexible(constraint.type_) } else { constraint.type_ };
                let new_derived_from = compute_new_derived_from(state, constraint, it);
                process_new_initial_constraint_from_incorporation(
                    state,
                    it.type_,
                    upper_type,
                    should_be_type_variable_flexible && !force_inflexibility_for_upper_type,
                    new_derived_from,
                    it.is_nullability_constraint,
                    false,
                    constraint.is_no_infer || it.is_no_infer,
                );
            }
        });
    }

    // constraint.type <: \alpha
    if constraint.kind != ConstraintKind::Upper {
        for_each_constraint(state, type_variable, |state, it| {
            if !std::rc::Rc::ptr_eq(it, constraint) && it.kind != ConstraintKind::Lower {
                let is_from_declared_upper_bound =
                    it.position.from().is_declared_upper_bound() && !matches!(ctx.type_constructor(it.type_), TypeConstructor::TypeVariable(_));
                let force_inflexibility_for_upper_type =
                    it.force_inflexibility_for_upper_type_at_direct_incorporation && !compute_flexible_equality(state);
                let upper_type = if force_inflexibility_for_upper_type { ctx.lower_bound_if_flexible(it.type_) } else { it.type_ };
                let new_derived_from = compute_new_derived_from(state, constraint, it);
                process_new_initial_constraint_from_incorporation(
                    state,
                    constraint.type_,
                    upper_type,
                    should_be_type_variable_flexible && !force_inflexibility_for_upper_type,
                    new_derived_from,
                    false,
                    is_from_declared_upper_bound,
                    constraint.is_no_infer || it.is_no_infer,
                );
            }
        });
    }
}

/// `Constraint.computeNewDerivedFrom(other)` (reflexive).
fn compute_new_derived_from(state: &InjectorState<'_, '_, '_>, this: &Constraint, other: &Constraint) -> DerivedFrom {
    if !state.hooks.c.components.features.stricter_constraint_incorporation_recursion_detector {
        return DerivedFrom::EMPTY;
    }
    this.derived_from.union(&other.derived_from)
}

/// `\alpha <: Number, \beta <: Inv<\alpha> => \beta <: Inv<out Number>` (only without
/// EliminateSecondKindIncorporation).
fn inside_other_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeVarId, constraint: &ConstraintRef, is_caused_by_fixation: bool) {
    if constraint.derived_from.contains(type_variable) {
        return;
    }
    let ctx = state.ctx;
    for other_variable in get_variables_with_constraints_containing_given_type_variable(state, type_variable) {
        let other_constraints = match state.hooks.c.storage().not_fixed_type_variables.get(&other_variable) {
            Some(storage_for_other_variable) => storage_for_other_variable.get_constraints_contained_specified_type_variable(ctx, type_variable),
            None => continue,
        };
        for other_constraint in other_constraints {
            generate_new_constraint_for_second_incorporation_kind(state, type_variable, constraint, is_caused_by_fixation, other_variable, &other_constraint);
        }
    }
}

fn generate_new_constraint_for_second_incorporation_kind(
    state: &mut InjectorState<'_, '_, '_>,
    // \alpha
    cause_of_incorporation_variable: TypeVarId,
    // \alpha <: Number
    cause_of_incorporation_constraint: &Constraint,
    is_caused_by_fixation: bool,
    // \beta
    other_variable: TypeVarId,
    // \beta <: Inv<\alpha>
    other_constraint: &Constraint,
) {
    let ctx = state.ctx;
    let features = state.hooks.c.components.features;
    if other_constraint.derived_from.contains(cause_of_incorporation_variable)
        || (features.enhancements_of_second_incorporation_kind_25
            // Soon the constraint will be used to fix the variable as EQUALITY constraints are the most prioritized,
            // so we can wait with the constraint incorporation to avoid constraint explosion, as described in KT-66469
            && cause_of_incorporation_constraint.kind == ConstraintKind::Equality
            // We don't want to block variable fixation at all
            && !is_caused_by_fixation
            // It should be possible to use this constraint for variable fixation
            && {
                let storage = state.hooks.c.storage();
                let is_not_fixed = |v: TypeVarId| storage.not_fixed_type_variables.contains_key(&v);
                is_proper_type_for_fixation(ctx, cause_of_incorporation_constraint.type_, state.hooks.c.allow_semi_fixation_to_other_type_variables, is_not_fixed, |t| {
                    !ctx.contains(t, &mut |it| matches!(ctx.type_constructor(it), TypeConstructor::TypeVariable(v) if is_not_fixed(v)))
                })
            })
    {
        return;
    }
    let (t, need_approximation) =
        compute_constraint_type_for_second_incorporation_kind(state, cause_of_incorporation_variable, cause_of_incorporation_constraint, other_constraint);

    let prepare_type = |state: &mut InjectorState<'_, '_, '_>, to_super: bool| -> TypeId {
        if need_approximation {
            approximate_captured_types(state, t, to_super)
        } else {
            t
        }
    };

    if other_constraint.kind != ConstraintKind::Lower {
        let prepared = prepare_type(state, true);
        add_new_constraint_for_second_incorporation_kind(
            state,
            cause_of_incorporation_variable,
            cause_of_incorporation_constraint,
            other_variable,
            other_constraint,
            prepared,
            false,
            is_caused_by_fixation,
        );
    }
    if other_constraint.kind != ConstraintKind::Upper {
        let prepared = prepare_type(state, false);
        add_new_constraint_for_second_incorporation_kind(
            state,
            cause_of_incorporation_variable,
            cause_of_incorporation_constraint,
            other_variable,
            other_constraint,
            prepared,
            true,
            is_caused_by_fixation,
        );
    }
}

/// `\alpha <: Number, \beta <: Inv<\alpha> => \beta <: Inv<out Number>`: returns
/// `(Inv<Captured(out Number)>, true)`; the flag tells whether approximation is required.
fn compute_constraint_type_for_second_incorporation_kind(
    state: &InjectorState<'_, '_, '_>,
    cause_of_incorporation_variable: TypeVarId,
    cause_of_incorporation_constraint: &Constraint,
    other_constraint: &Constraint,
) -> (TypeId, bool) {
    let ctx = state.ctx;
    let is_base_generic_type = ctx.arguments_count(other_constraint.type_) != 0;
    let is_base_or_other_captured_type = ctx.is_captured_type(other_constraint.type_) || ctx.is_captured_type(cause_of_incorporation_constraint.type_);
    let simple = !is_base_generic_type && !is_base_or_other_captured_type;
    let cause_type = cause_of_incorporation_constraint.type_;

    let (alpha_replacement, needs_approximation) = match cause_of_incorporation_constraint.kind {
        ConstraintKind::Equality => (cause_type, false),
        // Creating a captured type isn't needed due to its future approximation to `Nothing` or itself
        ConstraintKind::Upper => match other_constraint.kind {
            ConstraintKind::Lower if simple => (ctx.nothing_type(), false),
            ConstraintKind::Upper if simple => (cause_type, false),
            _ => (ctx.create_captured_type(Projection::Out(cause_type), vec![cause_type], None, CaptureStatus::ForIncorporation), true),
        },
        // Creating a captured type isn't needed due to its future approximation to `Any?` or itself
        ConstraintKind::Lower => match other_constraint.kind {
            ConstraintKind::Upper if simple => (ctx.nullable_any_type(), false),
            ConstraintKind::Lower if simple => (cause_type, false),
            _ => (ctx.create_captured_type(Projection::In(cause_type), Vec::new(), Some(cause_type), CaptureStatus::ForIncorporation), true),
        },
    };

    let substitutor =
        ConeTypeSubstitutorByTypeConstructor::new(vec![(TypeConstructor::TypeVariable(cause_of_incorporation_variable), alpha_replacement)], false);
    (substitutor.substitute_or_self(ctx, other_constraint.type_), needs_approximation)
}

#[allow(clippy::too_many_arguments)]
fn add_new_constraint_for_second_incorporation_kind(
    state: &mut InjectorState<'_, '_, '_>,
    // \alpha
    cause_of_incorporation_variable: TypeVarId,
    // \alpha <: Number
    cause_of_incorporation_constraint: &Constraint,
    // \beta
    target_variable: TypeVarId,
    // \beta <: Inv<\alpha>
    other_constraint: &Constraint,
    // Inv<out Number>
    new_constraint_type: TypeId,
    is_subtype: bool,
    is_caused_by_fixation: bool,
) {
    let ctx = state.ctx;
    let features = state.hooks.c.components.features;
    let preserve_constraints_with_nested_type_variables = is_caused_by_fixation && features.dont_ignore_upper_bound_violated_on_implicit_arguments;
    if !preserve_constraints_with_nested_type_variables && contains_nested_type_variable(state, new_constraint_type, target_variable) {
        return;
    }

    let oracle = TrivialConstraintTypeInferenceOracle { ctx };
    let is_useful_for_nullability_constraint =
        is_potential_useful_nullability_constraint(state, new_constraint_type, cause_of_incorporation_constraint.type_, cause_of_incorporation_constraint.kind);
    let is_from_variable_fixation =
        other_constraint.position.from().fix_variable().is_some() || cause_of_incorporation_constraint.position.from().fix_variable().is_some();

    if !cause_of_incorporation_constraint.kind.is_equal()
        && !is_useful_for_nullability_constraint
        && !is_from_variable_fixation
        && !contains_constraining_type_without_projection(state, new_constraint_type, cause_of_incorporation_constraint)
    {
        return;
    }

    if oracle.is_generated_constraint_trivial(other_constraint, cause_of_incorporation_constraint, new_constraint_type, is_subtype) {
        return;
    }

    let derived_from = other_constraint.derived_from.union_with(&cause_of_incorporation_constraint.derived_from, cause_of_incorporation_variable);
    let kind = if is_subtype { ConstraintKind::Lower } else { ConstraintKind::Upper };

    let input_type_position = if other_constraint.position.from().is_only_input_type() {
        Some(other_constraint.position.from().clone())
    } else {
        other_constraint.input_type_position_before_incorporation.clone()
    };

    let is_new_constraint_useful_for_nullability = is_useful_for_nullability_constraint && ctx.is_nullable_nothing_marker(new_constraint_type);
    let is_other_constraint_useful_for_nullability =
        cause_of_incorporation_constraint.is_nullability_constraint && ctx.is_nullable_nothing_marker(cause_of_incorporation_constraint.type_);
    let is_nullability_constraint = is_new_constraint_useful_for_nullability || is_other_constraint_useful_for_nullability;

    add_new_incorporated_constraint(
        state,
        target_variable,
        new_constraint_type,
        ConstraintContext {
            kind,
            derived_from,
            input_type_position_before_incorporation: input_type_position,
            is_nullability_constraint,
            is_no_infer: cause_of_incorporation_constraint.is_no_infer || other_constraint.is_no_infer,
            force_inflexibility_for_upper_type_at_direct_incorporation: false,
        },
    );
}

fn contains_constraining_type_without_projection(state: &InjectorState<'_, '_, '_>, t: TypeId, other_constraint: &Constraint) -> bool {
    let ctx = state.ctx;
    let other_constructor = ctx.type_constructor(other_constraint.type_);
    any_nested_argument(state, t, |_, p| {
        p.type_or_none().is_some_and(|x| ctx.type_constructor(x) == other_constructor) && p.kind() == Some(Variance::Invariant)
    })
}

fn is_potential_useful_nullability_constraint(state: &InjectorState<'_, '_, '_>, t: TypeId, other_constraint: TypeId, kind: ConstraintKind) -> bool {
    let ctx = state.ctx;
    let oracle = TrivialConstraintTypeInferenceOracle { ctx };
    if oracle.is_suitable_resulted_type(t) {
        return false;
    }
    let this_nullable = ctx.can_be_null(t, false);
    let other_nullable = ctx.can_be_null(other_constraint, false);
    let other_constraint_can_add_nullability_to_new_one = !this_nullable && other_nullable && kind == ConstraintKind::Lower;
    let new_constraint_can_add_nullability_to_other_one = this_nullable && !other_nullable && kind == ConstraintKind::Upper;
    other_constraint_can_add_nullability_to_new_one || new_constraint_can_add_nullability_to_other_one
}

fn contains_nested_type_variable(state: &InjectorState<'_, '_, '_>, t: TypeId, target_variable: TypeVarId) -> bool {
    let ctx = state.ctx;
    any_nested_argument(state, t, |state, type_argument| match type_argument.type_or_none() {
        Some(x) => get_type_variable(state, ctx.unwrap_stub_type_variable_constructor(ctx.non_class_type_constructor(x))) == Some(target_variable),
        None => false,
    })
}

fn approximate_captured_types(state: &mut InjectorState<'_, '_, '_>, t: TypeId, to_super: bool) -> TypeId {
    let approximator = state.hooks.c.components.approximator;
    let caches = &mut state.hooks.c.storage_mut().approximator_caches;
    let r = if to_super {
        approximator.approximate_to_super_type_with_caches(t, Conf::IncorporationConfiguration, Some(caches))
    } else {
        approximator.approximate_to_sub_type_with_caches(t, Conf::IncorporationConfiguration, Some(caches))
    };
    r.unwrap_or(t)
}

/// `KotlinTypeMarker.anyNestedArgument(predicate)`: a deque-based walk (`push`/`pop` at the
/// front, `add` at the back, as `java.util.ArrayDeque`).
fn any_nested_argument(state: &InjectorState<'_, '_, '_>, t: TypeId, mut predicate: impl FnMut(&InjectorState<'_, '_, '_>, Projection) -> bool) -> bool {
    let ctx = state.ctx;
    let mut stack: VecDeque<Projection> = VecDeque::new();
    match ktrs_sema::typesystem::type_utils::flexible_bounds(t) {
        Some((lower, upper)) => {
            stack.push_front(ctx.create_type_argument(lower, Variance::Invariant));
            if !ctx.is_trivially_flexible(t) {
                stack.push_front(ctx.create_type_argument(upper, Variance::Invariant));
            }
        }
        None => stack.push_front(ctx.create_type_argument(t, Variance::Invariant)),
    }
    stack.push_front(ctx.create_type_argument(t, Variance::Invariant));

    let add_arguments_to_stack = |stack: &mut VecDeque<Projection>, projected_type: TypeId| {
        for argument_index in 0..ctx.arguments_count(projected_type) {
            stack.push_back(ctx.get_argument(projected_type, argument_index));
        }
    };

    while let Some(type_projection) = stack.pop_front() {
        let Some(type_projection_type) = type_projection.type_or_none() else { continue };
        if predicate(state, type_projection) {
            return true;
        }
        match ktrs_sema::typesystem::type_utils::flexible_bounds(type_projection_type) {
            Some((lower, upper)) => {
                add_arguments_to_stack(&mut stack, lower);
                if !ctx.is_trivially_flexible(type_projection_type) {
                    add_arguments_to_stack(&mut stack, upper);
                }
            }
            None => add_arguments_to_stack(&mut stack, type_projection_type),
        }
    }
    false
}
