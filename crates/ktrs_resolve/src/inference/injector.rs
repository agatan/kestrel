//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/ConstraintInjector.kt
//! (with its inner `TypeCheckerStateForConstraintInjector`) and
//! .../components/TypeCheckerStateForConstraintSystem.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! `TypeCheckerStateForConstraintInjector` is a `TypeCheckerState` whose open members are
//! overridden; here it is `TypeCheckerState<InjectorHooks>`. The hooks hold the constraint
//! system mutably (the injector's `Context`), so incorporation and fork resolution reach the
//! system through `state.hooks.c`.

use std::rc::Rc;

use smallvec::SmallVec;

use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration as Conf;
use ktrs_sema::typesystem::checker::LowerCapturedTypePolicy;
use ktrs_sema::typesystem::{AbstractNullabilityChecker, AbstractTypeChecker, TypeCheckerHooks, TypeCheckerState, TypeConstructor, TypeContext};
use ktrs_sema::types::{CaptureStatus, TypeId, TypeKind, TypeVarId, Variance};

use crate::inference::incorporator;
use crate::inference::model::constraint::{Constraint, ConstraintKind, ConstraintRef, DerivedFrom, InitialConstraint};
use crate::inference::model::position::{ConstraintPosition, ConstraintSystemError, IncorporationConstraintPosition};
use crate::inference::model::storage::{ForkPointBranchDescription, ForkPointData};
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::utils::extract_all_containing_type_variables;

/// `ConstraintInjector.ALLOWED_DEPTH_DELTA_FOR_INCORPORATION`.
const ALLOWED_DEPTH_DELTA_FOR_INCORPORATION: usize = 1;

/// `ConstraintContext`.
pub(crate) struct ConstraintContext {
    pub kind: ConstraintKind,
    pub derived_from: DerivedFrom,
    pub input_type_position_before_incorporation: Option<ConstraintPosition>,
    pub is_nullability_constraint: bool,
    pub is_no_infer: bool,
    pub force_inflexibility_for_upper_type_at_direct_incorporation: bool,
}

/// The state of `TypeCheckerStateForConstraintInjector` (plus the flag of
/// `TypeCheckerStateForConstraintSystem`).
pub(crate) struct InjectorHooks<'s, 'a> {
    pub c: &'s mut NewConstraintSystemImpl<'a>,
    pub position: IncorporationConstraintPosition,
    /// `possibleNewConstraints` (`None` is `null`).
    possible_new_constraints: Option<Vec<(TypeVarId, ConstraintRef)>>,
    fork_points_data: Option<Vec<ForkPointData>>,
    stack_for_constraints_sets_from_current_fork_point: Vec<Vec<ForkPointBranchDescription>>,
    stack_for_constraint_set_from_current_fork_point_branch: Vec<Vec<(TypeVarId, ConstraintRef)>>,
    base_lower_type: TypeId,
    base_upper_type: TypeId,
    /// True only if direct incorporation happens for some `Type1 <: X <: Type2` where neither
    /// type is a variable (see `Constraint.force_inflexibility_for_upper_type_at_direct_incorporation`).
    is_non_trivial_direct_incorporation: bool,
    is_incorporating_constraint_from_declared_upper_bound: bool,
    is_incorporating_constraint_from_no_infer: bool,
    current_derived_from_set: DerivedFrom,
    /// `TypeCheckerStateForConstraintSystem.isEqualityConstraintForFlexibleTypeVariable`.
    is_equality_constraint_for_flexible_type_variable: bool,
}

/// `'t` is the type context lifetime of the checker state (any; the system's is `'a`).
pub(crate) type InjectorState<'t, 's, 'a> = TypeCheckerState<'t, InjectorHooks<'s, 'a>>;

/// `TypeCheckerStateForConstraintInjector(c, position)`.
fn new_state<'s, 'a>(c: &'s mut NewConstraintSystemImpl<'a>, position: IncorporationConstraintPosition) -> InjectorState<'a, 's, 'a> {
    let ctx = c.ctx();
    let base_lower_type = position.initial_constraint.a;
    let base_upper_type = position.initial_constraint.b;
    let hooks = InjectorHooks {
        c,
        position,
        possible_new_constraints: None,
        fork_points_data: None,
        stack_for_constraints_sets_from_current_fork_point: Vec::new(),
        stack_for_constraint_set_from_current_fork_point_branch: Vec::new(),
        base_lower_type,
        base_upper_type,
        is_non_trivial_direct_incorporation: false,
        is_incorporating_constraint_from_declared_upper_bound: false,
        is_incorporating_constraint_from_no_infer: false,
        current_derived_from_set: DerivedFrom::EMPTY,
        is_equality_constraint_for_flexible_type_variable: false,
    };
    // TypeCheckerStateForConstraintSystem: errors and stubs equal to anything, no DNN/flexible
    // equality, type variables are not allowed (they go to the constraint system).
    let mut state = TypeCheckerState::new(ctx, true, true, false, hooks);
    state.allowed_type_variable = false;
    state
}

// ------------------------------------------------------------------------------ ConstraintInjector

/// `addInitialSubtypeConstraint(lowerType, upperType, position)`.
pub(crate) fn add_initial_subtype_constraint(c: &mut NewConstraintSystemImpl<'_>, lower_type: TypeId, upper_type: TypeId, position: ConstraintPosition) {
    let initial_constraint = Rc::new(InitialConstraint { a: lower_type, b: upper_type, constraint_kind: ConstraintKind::Upper, position });
    c.add_initial_constraint(initial_constraint.clone());

    update_allowed_type_depth(c, lower_type);
    update_allowed_type_depth(c, upper_type);

    let mut state = new_state(c, IncorporationConstraintPosition::new(initial_constraint));
    add_sub_type_constraint_and_incorporate_it(&mut state, lower_type, upper_type);
}

fn add_initial_equality_constraint_through_subtyping(state: &mut InjectorState<'_, '_, '_>, a: TypeId, b: TypeId) {
    update_allowed_type_depth(state.hooks.c, a);
    update_allowed_type_depth(state.hooks.c, b);
    add_sub_type_constraint_and_incorporate_it(state, a, b);
    add_sub_type_constraint_and_incorporate_it(state, b, a);
}

/// `addInitialEqualityConstraint(a, b, position)`.
pub(crate) fn add_initial_equality_constraint(c: &mut NewConstraintSystemImpl<'_>, a: TypeId, b: TypeId, position: ConstraintPosition) {
    let ctx = c.ctx();
    let (type_variable, equal_type) = if matches!(ctx.type_constructor(a), TypeConstructor::TypeVariable(_)) {
        (a, b)
    } else if matches!(ctx.type_constructor(b), TypeConstructor::TypeVariable(_)) {
        (b, a)
    } else {
        return;
    };
    let initial_constraint = Rc::new(InitialConstraint { a: type_variable, b: equal_type, constraint_kind: ConstraintKind::Equality, position });
    c.add_initial_constraint(initial_constraint.clone());

    let mut state = new_state(c, IncorporationConstraintPosition::new(initial_constraint));
    // We add constraints like `T? == Foo!` in the old way
    if !ctx.is_rigid_type(type_variable) || ctx.is_marked_nullable(type_variable) {
        add_initial_equality_constraint_through_subtyping(&mut state, type_variable, equal_type);
        return;
    }
    update_allowed_type_depth(state.hooks.c, equal_type);
    add_equality_constraint_and_incorporate_it(&mut state, type_variable, equal_type);
}

/// `addSubstitutedConstraintReplacementAfterVariableFixation(typeVariable, existingConstraint, newType, position)`:
/// for a freshly fixed `T := ResultType` and a constraint `F <: SomeOtherType<T>` (already
/// removed by the caller), adds `F <: SomeOtherType<ResultType>`.
pub(crate) fn add_substituted_constraint_replacement_after_variable_fixation(
    c: &mut NewConstraintSystemImpl<'_>,
    type_variable: TypeVarId,
    existing_constraint: &Constraint,
    new_type: TypeId,
    position: ConstraintPosition,
) {
    let default_type = c.ctx().type_variable_default_type(type_variable);
    let initial_constraint = Rc::new(InitialConstraint { a: default_type, b: new_type, constraint_kind: existing_constraint.kind, position });
    c.add_initial_constraint(initial_constraint.clone());

    let mut state = new_state(c, IncorporationConstraintPosition::new(initial_constraint));
    let input_type_position_before_incorporation = if existing_constraint.position.from().is_only_input_type() {
        Some(existing_constraint.position.from().clone())
    } else {
        existing_constraint.input_type_position_before_incorporation.clone()
    };
    add_new_incorporated_constraint(
        &mut state,
        type_variable,
        new_type,
        ConstraintContext {
            kind: existing_constraint.kind,
            derived_from: DerivedFrom::EMPTY, // derivedFrom was only used for the second kind incorporation
            input_type_position_before_incorporation,
            is_nullability_constraint: existing_constraint.is_nullability_constraint,
            is_no_infer: existing_constraint.is_no_infer,
            force_inflexibility_for_upper_type_at_direct_incorporation: existing_constraint.force_inflexibility_for_upper_type_at_direct_incorporation,
        },
    );
    process_constraints(&mut state);
}

fn add_sub_type_constraint_and_incorporate_it(state: &mut InjectorState<'_, '_, '_>, lower_type: TypeId, upper_type: TypeId) {
    set_constraining_types_to_print_debug_info(state, lower_type, upper_type);
    run_is_subtype_of(state, lower_type, upper_type, false, false);
    process_constraints(state);
}

fn add_equality_constraint_and_incorporate_it(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeId, equal_type: TypeId) {
    set_constraining_types_to_print_debug_info(state, type_variable, equal_type);
    let tc = state.ctx.type_constructor(type_variable);
    add_constraint(state, tc, equal_type, ConstraintKind::Equality, false, false, false);
    process_constraints(state);
}

/// `processGivenForkPointBranchConstraints(constraintSet, position)`.
pub(crate) fn process_given_fork_point_branch_constraints(
    c: &mut NewConstraintSystemImpl<'_>,
    constraint_set: &ForkPointBranchDescription,
    position: IncorporationConstraintPosition,
) {
    let inference_enhancements_in_21 = c.components.features.inference_enhancements_in_21;
    let mut state = new_state(c, position);
    process_given_constraints(&mut state, constraint_set);
    if inference_enhancements_in_21 {
        process_constraints_ignoring_forks_data(&mut state);
    }
}

fn process_constraints(state: &mut InjectorState<'_, '_, '_>) {
    process_constraints_ignoring_forks_data(state);
    if let Some(all_fork_points_data) = state.hooks.fork_points_data.take() {
        for fork_point_data in all_fork_points_data {
            let entry = Rc::new((state.hooks.position.clone(), fork_point_data));
            state.hooks.c.storage_mut().constraints_from_all_fork_points.push(entry);
        }
        state.hooks.c.on_new_constraint_or_fork_point();
        // During completion, we start processing fork constrains immediately
        if state.hooks.c.at_completion_state {
            state.hooks.c.resolve_fork_points_constraints();
        }
    }
}

fn process_constraints_ignoring_forks_data(state: &mut InjectorState<'_, '_, '_>) {
    while let Some(constraints) = state.hooks.possible_new_constraints.take() {
        process_given_constraints(state, &constraints);
    }
}

fn process_given_constraints(state: &mut InjectorState<'_, '_, '_>, constraints_to_process: &[(TypeVarId, ConstraintRef)]) {
    let ctx = state.ctx;
    for (type_variable, constraint) in constraints_to_process {
        let type_variable = *type_variable;
        if should_we_skip_constraint(ctx, type_variable, constraint) {
            continue;
        }

        // it is important, that we add constraint here(not inside TypeCheckerContext), because inside incorporation we read constraints
        if !state.hooks.c.storage().not_fixed_type_variables.contains_key(&type_variable) {
            fixed_type_variable(state, type_variable);
        }
        let (added_or_non_redundant_existed_constraint, was_added) =
            state.hooks.c.storage_mut().not_fixed_type_variables.get_mut(&type_variable).expect("not fixed").add_constraint(constraint.clone());
        let position_from = constraint.position.from();
        let constraint_to_incorporate = if (was_added && !constraint.is_nullability_constraint)
            || (position_from.fix_variable() == Some(type_variable) && constraint.kind == ConstraintKind::Equality)
        {
            Some(added_or_non_redundant_existed_constraint)
        } else {
            None
        };

        if was_added {
            state.hooks.c.on_new_constraint_or_fork_point();
            record_references_of_other_type_variable_in_constraint(state, constraint, type_variable);
        }

        if let Some(constraint_to_incorporate) = constraint_to_incorporate {
            let is_caused_by_fixation = matches!(
                constraint.position.initial_constraint.position,
                ConstraintPosition::FixVariable { .. } | ConstraintPosition::SemiFixVariable { .. } | ConstraintPosition::ProvideDelegateFixation
            );
            incorporator::incorporate(state, type_variable, &constraint_to_incorporate, is_caused_by_fixation);
        }
    }
}

fn record_references_of_other_type_variable_in_constraint(state: &mut InjectorState<'_, '_, '_>, constraint: &Constraint, owner: TypeVarId) {
    let ctx = state.ctx;
    for referenced in extract_all_containing_type_variables(ctx, constraint.type_) {
        state.hooks.c.record_type_variable_reference_in_constraint(owner, referenced);
    }
}

fn update_allowed_type_depth(c: &mut NewConstraintSystemImpl<'_>, t: TypeId) {
    if !c.components.features.use_max_type_depth_from_initial_constraints {
        return;
    }
    let depth = c.ctx().type_depth(t);
    c.update_max_type_depth_from_initial_constraints(depth);
}

fn should_we_skip_constraint(ctx: TypeContext<'_>, type_variable: TypeVarId, constraint: &Constraint) -> bool {
    if constraint.kind == ConstraintKind::Equality {
        return false;
    }
    let constraint_type = constraint.type_;
    if ctx.non_class_type_constructor(constraint_type) == TypeConstructor::TypeVariable(type_variable) {
        if ctx.is_marked_nullable(ctx.lower_bound_if_flexible(constraint_type)) && constraint.kind == ConstraintKind::Lower {
            return false; // T? <: T
        }
        return true; // T <: T(?!)
    }
    if constraint.position.from().is_declared_upper_bound() && constraint.kind == ConstraintKind::Upper && ctx.is_nullable_any_marker(constraint_type) {
        return true; // T <: Any?
    }
    false
}

fn is_allowed_type(state: &InjectorState<'_, '_, '_>, t: TypeId) -> bool {
    state.ctx.type_depth(t) <= state.hooks.c.storage().max_type_depth_from_initial_constraints + ALLOWED_DEPTH_DELTA_FOR_INCORPORATION
}

// ------------------------------------------------------------------------------ TypeCheckerStateForConstraintInjector

fn set_constraining_types_to_print_debug_info(state: &mut InjectorState<'_, '_, '_>, lower_type: TypeId, upper_type: TypeId) {
    state.hooks.base_lower_type = lower_type;
    state.hooks.base_upper_type = upper_type;
}

fn add_possible_new_constraint(state: &mut InjectorState<'_, '_, '_>, variable: TypeVarId, constraint: ConstraintRef) {
    let h = &mut state.hooks;
    if !h.stack_for_constraints_sets_from_current_fork_point.is_empty() {
        let current = h
            .stack_for_constraint_set_from_current_fork_point_branch
            .last_mut()
            .unwrap_or_else(|| panic!("Constraint has been added not under fork {{...}} call "));
        current.push((variable, constraint));
        return;
    }
    h.possible_new_constraints.get_or_insert_with(Vec::new).push((variable, constraint));
}

/// `runIsSubtypeOf(lowerType, upperType, shouldTryUseDifferentFlexibilityForUpperType, isFromNullabilityConstraint)`.
pub(crate) fn run_is_subtype_of(
    state: &mut InjectorState<'_, '_, '_>,
    lower_type: TypeId,
    upper_type: TypeId,
    should_try_use_different_flexibility_for_upper_type: bool,
    is_from_nullability_constraint: bool,
) {
    if AbstractTypeChecker::is_subtype_of_full(state, lower_type, upper_type, is_from_nullability_constraint) {
        return;
    }
    let ctx = state.ctx;
    if should_try_use_different_flexibility_for_upper_type && ctx.is_rigid_type(upper_type) {
        // Please don't reuse this logic.
        // It's necessary to solve constraint systems when flexibility isn't propagated through a type variable.
        let flexible_upper_type = ctx.create_trivial_flexible_type_or_self(upper_type);
        if !AbstractTypeChecker::is_subtype_of_full(state, lower_type, flexible_upper_type, is_from_nullability_constraint) {
            let position = state.hooks.position.clone();
            state.hooks.c.add_error(ConstraintSystemError::NewConstraintError { lower_type, upper_type: flexible_upper_type, position });
        }
    } else {
        let position = state.hooks.position.clone();
        state.hooks.c.add_error(ConstraintSystemError::NewConstraintError { lower_type, upper_type, position });
    }
}

/// `isMyTypeVariable(type)` for a rigid type.
fn is_my_type_variable(state: &InjectorState<'_, '_, '_>, t: TypeId) -> bool {
    let ctx = state.ctx;
    match ctx.unwrap_stub_type_variable_constructor(ctx.type_constructor_rigid(t)) {
        TypeConstructor::TypeVariable(v) => state.hooks.c.storage().all_type_variables.contains(&v),
        _ => false,
    }
}

/// `KotlinTypeMarker.anyBound(::isMyTypeVariable)`.
fn any_bound_is_my_type_variable(state: &InjectorState<'_, '_, '_>, t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => {
            is_my_type_variable(state, *lower) || is_my_type_variable(state, *upper)
        }
        _ => is_my_type_variable(state, t),
    }
}

fn type_variable_of_constructor(state: &InjectorState<'_, '_, '_>, c: TypeConstructor) -> TypeVarId {
    match state.ctx.unwrap_stub_type_variable_constructor(c) {
        TypeConstructor::TypeVariable(v) if state.hooks.c.storage().all_type_variables.contains(&v) => v,
        other => panic!("Should by type variableConstructor: {:?}", other),
    }
}

/// `addConstraint(typeVariableConstructor, type, kind, isFromNullabilityConstraint, isNoInfer, isFromFlexibleTypeVariablePositionAtUpperConstraint)`.
fn add_constraint(
    state: &mut InjectorState<'_, '_, '_>,
    type_variable_constructor: TypeConstructor,
    t: TypeId,
    kind: ConstraintKind,
    is_from_nullability_constraint: bool,
    is_no_infer: bool,
    is_from_flexible_type_variable_position_at_upper_constraint: bool,
) {
    let type_variable = type_variable_of_constructor(state, type_variable_constructor);
    let force = is_from_flexible_type_variable_position_at_upper_constraint && state.hooks.is_non_trivial_direct_incorporation;
    let derived_from = state.hooks.current_derived_from_set.clone();
    add_new_incorporated_constraint(
        state,
        type_variable,
        t,
        ConstraintContext {
            kind,
            derived_from,
            input_type_position_before_incorporation: None,
            is_nullability_constraint: is_from_nullability_constraint,
            is_no_infer,
            // T! <: MyComparable && from MyComparable <: Comparable<in T!>!
            force_inflexibility_for_upper_type_at_direct_incorporation: force,
        },
    );
}

fn add_upper_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeConstructor, super_type: TypeId, is_no_infer: bool, is_upper_constraint_made_flexible_not_equality_position: bool) {
    add_constraint(state, type_variable, super_type, ConstraintKind::Upper, false, is_no_infer, is_upper_constraint_made_flexible_not_equality_position);
}

fn add_lower_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeConstructor, sub_type: TypeId, is_from_nullability_constraint: bool, is_no_infer: bool) {
    add_constraint(state, type_variable, sub_type, ConstraintKind::Lower, is_from_nullability_constraint, is_no_infer, false);
}

fn is_captured_type_from_subtyping(state: &InjectorState<'_, '_, '_>, t: TypeId) -> bool {
    let TypeKind::Captured { constructor, .. } = *t.kind() else { return false };
    match constructor.data().capture_status {
        CaptureStatus::FromExpression => false,
        CaptureStatus::ForSubtyping => true,
        CaptureStatus::ForIncorporation => panic!(
            "Captured type for incorporation shouldn't escape from incorporation: {:?}\n{}",
            t,
            render_base_constraint(state)
        ),
    }
}

/// `processNewInitialConstraintFromIncorporation(...)` (ConstraintIncorporator.Context).
#[allow(clippy::too_many_arguments)]
pub(crate) fn process_new_initial_constraint_from_incorporation(
    state: &mut InjectorState<'_, '_, '_>,
    lower_type: TypeId,
    upper_type: TypeId,
    should_try_use_different_flexibility_for_upper_type: bool,
    new_derived_from: DerivedFrom,
    is_from_nullability_constraint: bool,
    is_from_declared_upper_bound: bool,
    is_no_infer: bool,
) {
    // Avoid checking trivial incorporated constraints
    if lower_type == upper_type {
        return;
    }
    let use_max = state.hooks.c.components.features.use_max_type_depth_from_initial_constraints;
    if !use_max || (is_allowed_type(state, lower_type) && is_allowed_type(state, upper_type)) {
        let is_non_trivial = !matches!(state.ctx.type_constructor(lower_type), TypeConstructor::TypeVariable(_));
        // No immediate recursive incorporation should happen
        debug_assert!(state.hooks.current_derived_from_set.is_empty());
        state.hooks.is_non_trivial_direct_incorporation = is_non_trivial;
        state.hooks.current_derived_from_set = new_derived_from;
        state.hooks.is_incorporating_constraint_from_declared_upper_bound = is_from_declared_upper_bound;
        state.hooks.is_incorporating_constraint_from_no_infer = is_no_infer;

        run_is_subtype_of(state, lower_type, upper_type, should_try_use_different_flexibility_for_upper_type, is_from_nullability_constraint);

        state.hooks.current_derived_from_set = DerivedFrom::EMPTY;
        state.hooks.is_non_trivial_direct_incorporation = false;
        state.hooks.is_incorporating_constraint_from_declared_upper_bound = false;
        state.hooks.is_incorporating_constraint_from_no_infer = false;
    }
}

/// `addNewIncorporatedConstraint(typeVariable, type, constraintContext)`.
pub(crate) fn add_new_incorporated_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeVarId, t: TypeId, constraint_context: ConstraintContext) {
    let ctx = state.ctx;
    let ConstraintContext { kind, derived_from, input_type_position_before_incorporation, is_nullability_constraint, is_no_infer, force_inflexibility_for_upper_type_at_direct_incorporation } =
        constraint_context;

    let mut target_type = t;
    if ctx.is_uninferred_parameter(target_type) {
        // there already should be an error, so there is no point in reporting one more
        return;
    }
    if ctx.is_error(target_type) {
        let position = state.hooks.position.clone();
        state.hooks.c.add_error(ConstraintSystemError::ConstrainingTypeIsError { type_variable, constraint_type: target_type, position });
        return;
    }

    if ctx.contains(t, &mut |x| is_captured_type_from_subtyping(state, x)) {
        let approximator = state.hooks.c.components.approximator;
        let mut approximated = false;
        // TypeVariable <: type -> if TypeVariable <: subType => TypeVariable <: type
        if kind == ConstraintKind::Upper {
            if let Some(sub_type) = approximator.approximate_to_sub_type(t, Conf::SubtypeCapturedTypesApproximation) {
                target_type = sub_type;
                approximated = true;
            }
        }
        if kind == ConstraintKind::Lower {
            if let Some(super_type) = approximator.approximate_to_super_type(t, Conf::SubtypeCapturedTypesApproximation) {
                // todo rethink error reporting for Any cases
                target_type = super_type;
                approximated = true;
            }
        }
        if !approximated {
            let position = ConstraintPosition::Incorporation(state.hooks.position.clone());
            state.hooks.c.add_error(ConstraintSystemError::CapturedTypeFromSubtyping { type_variable, constraint_type: t, position });
            return;
        }
    }

    let position = if state.hooks.is_incorporating_constraint_from_declared_upper_bound {
        IncorporationConstraintPosition { initial_constraint: state.hooks.position.initial_constraint.clone(), is_from_declared_upper_bound: true }
    } else {
        state.hooks.position.clone()
    };

    let eliminate_second_kind = state.hooks.c.components.features.eliminate_second_kind_incorporation;
    let new_constraint = Rc::new(Constraint::new(
        kind,
        target_type,
        position,
        derived_from,
        is_nullability_constraint,
        is_no_infer || state.hooks.is_incorporating_constraint_from_no_infer,
        input_type_position_before_incorporation,
        force_inflexibility_for_upper_type_at_direct_incorporation && eliminate_second_kind,
    ));
    add_possible_new_constraint(state, type_variable, new_constraint);
}

/// `getVariablesWithConstraintsContainingGivenTypeVariable(variableConstructorMarker)` (a snapshot).
pub(crate) fn get_variables_with_constraints_containing_given_type_variable(state: &InjectorState<'_, '_, '_>, variable: TypeVarId) -> SmallVec<[TypeVarId; 4]> {
    let storage = state.hooks.c.storage();
    match storage.type_variable_dependencies.get(&variable) {
        Some(dependents) => dependents.iter().copied().filter(|v| storage.not_fixed_type_variables.contains_key(v)).collect(),
        None => SmallVec::new(),
    }
}

/// `getTypeVariable(typeConstructor)`: fails if the variable is already fixed.
pub(crate) fn get_type_variable(state: &InjectorState<'_, '_, '_>, c: TypeConstructor) -> Option<TypeVarId> {
    let TypeConstructor::TypeVariable(v) = c else { return None };
    let storage = state.hooks.c.storage();
    if !storage.all_type_variables.contains(&v) {
        return None;
    }
    if !storage.not_fixed_type_variables.contains_key(&v) {
        fixed_type_variable(state, v);
    }
    Some(v)
}

/// `getConstraintsForVariable(typeVariable)`: fails if the variable is already fixed.
pub(crate) fn get_constraints_for_variable(state: &InjectorState<'_, '_, '_>, type_variable: TypeVarId) -> crate::inference::model::storage::ConstraintList {
    match state.hooks.c.storage().not_fixed_type_variables.get(&type_variable) {
        Some(v) => v.constraints(),
        None => fixed_type_variable(state, type_variable),
    }
}

fn fixed_type_variable(state: &InjectorState<'_, '_, '_>, variable: TypeVarId) -> ! {
    panic!("Type variable {} should not be fixed!\n{}", variable.data().debug_name.as_str(), render_base_constraint(state))
}

fn render_base_constraint(state: &InjectorState<'_, '_, '_>) -> String {
    format!("Base constraint: {:?} <: {:?} from position: {:?}", state.hooks.base_lower_type, state.hooks.base_upper_type, state.hooks.position)
}

// ------------------------------------------------------------------------------ TypeCheckerStateForConstraintSystem

impl<'s, 'a> TypeCheckerHooks for InjectorHooks<'s, 'a> {
    fn get_lower_captured_type_policy(state: &mut TypeCheckerState<'_, Self>, sub: TypeId, super_captured: TypeId) -> LowerCapturedTypePolicy {
        let ctx = state.ctx;
        if is_my_type_variable(state, sub) {
            let cc = ctx.as_captured_type(super_captured).expect("captured super type");
            let projection = ctx.projection(cc);
            let t = projection.type_or_none().and_then(|t| ctx.as_rigid_type(t));
            if projection.kind() == Some(Variance::In) && t.is_some_and(|t| is_my_type_variable(state, t)) {
                LowerCapturedTypePolicy::CheckOnlyLower
            } else {
                LowerCapturedTypePolicy::SkipLower
            }
        } else if ctx.contains(sub, &mut |it| any_bound_is_my_type_variable(state, it)) {
            LowerCapturedTypePolicy::CheckOnlyLower
        } else {
            LowerCapturedTypePolicy::CheckSubtypeAndLower
        }
    }

    fn add_subtype_constraint(state: &mut TypeCheckerState<'_, Self>, sub: TypeId, sup: TypeId, is_from_nullability_constraint: bool) -> Option<bool> {
        let ctx = state.ctx;
        let sub_type_has_no_infer = is_type_variable_with_no_infer(state, sub);
        let super_type_has_no_infer = is_type_variable_with_no_infer(state, sup);
        let is_no_infer = sub_type_has_no_infer || super_type_has_no_infer;
        // isK2: NoInfer constraints are kept (marked)

        let has_exact = is_type_variable_with_exact(state, sub) || is_type_variable_with_exact(state, sup);

        // we should strip annotation's because we have incorporation operation and they should be not affected
        let my_sub_type =
            if has_exact { extract_type_for_projected_type(ctx, sub, true).unwrap_or_else(|| ctx.remove_exact_annotation(sub)) } else { sub };
        let my_super_type =
            if has_exact { extract_type_for_projected_type(ctx, sup, false).unwrap_or_else(|| ctx.remove_exact_annotation(sup)) } else { sup };

        let result = internal_add_subtype_constraint(state, my_sub_type, my_super_type, is_from_nullability_constraint, is_no_infer);
        if !has_exact {
            return result;
        }
        let result2 = internal_add_subtype_constraint(state, my_super_type, my_sub_type, is_from_nullability_constraint, is_no_infer);
        if result.is_none() && result2.is_none() {
            return None;
        }
        Some(result.unwrap_or(true) && result2.unwrap_or(true))
    }

    fn run_for_equality(state: &mut TypeCheckerState<'_, Self>, a: TypeId, b: TypeId, block: &mut dyn FnMut(&mut TypeCheckerState<'_, Self>) -> bool) -> bool {
        let ctx = state.ctx;
        let is_flexible_type_variable = |t: TypeId| match t.kind() {
            TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => ctx.is_type_variable_type(*lower),
            _ => false,
        };
        state.hooks.is_equality_constraint_for_flexible_type_variable = is_flexible_type_variable(a) || is_flexible_type_variable(b);
        let r = block(state);
        state.hooks.is_equality_constraint_for_flexible_type_variable = false;
        r
    }

    /// `TypeCheckerStateForConstraintInjector.runForkingPoint` (`allowForking` is always true
    /// in K2: `ConeConstraintSystemUtilContext.isForcedAllowForkingInferenceSystem`).
    fn run_forking_point(state: &mut TypeCheckerState<'_, Self>, count: usize, fork: &mut dyn FnMut(&mut TypeCheckerState<'_, Self>, usize) -> bool) -> bool {
        state.hooks.stack_for_constraints_sets_from_current_fork_point.push(Vec::new());
        let mut any_fork_successful = false;
        for i in 0..count {
            state.hooks.stack_for_constraint_set_from_current_fork_point_branch.push(Vec::new());
            if fork(state, i) {
                any_fork_successful = true;
            }
            let branch = state.hooks.stack_for_constraint_set_from_current_fork_point_branch.pop().expect("fork branch");
            if !branch.is_empty() {
                // `.toSet()`: pairs compare by variable and `Constraint.equals`.
                let mut set: ForkPointBranchDescription = Vec::with_capacity(branch.len());
                for (v, c) in branch {
                    if !set.iter().any(|(v2, c2)| *v2 == v && c2.upstream_equals(&c)) {
                        set.push((v, c));
                    }
                }
                state.hooks.stack_for_constraints_sets_from_current_fork_point.last_mut().expect("fork point").push(set);
            }
        }
        let constraint_sets = state.hooks.stack_for_constraints_sets_from_current_fork_point.pop().expect("fork point");

        match constraint_sets.len() {
            // Just an optimization
            0 => any_fork_successful,
            1 => {
                // The emptiness case has been already handled above
                let position = state.hooks.position.clone();
                let set = constraint_sets.into_iter().next().expect("single");
                process_given_fork_point_branch_constraints(state.hooks.c, &set, position);
                any_fork_successful
            }
            _ => {
                state.hooks.fork_points_data.get_or_insert_with(Vec::new).push(constraint_sets);
                if state.hooks.c.components.features.fork_is_not_successful_when_no_branch_is_successful {
                    any_fork_successful
                } else {
                    true
                }
            }
        }
    }
}

fn is_type_variable_with_exact(state: &InjectorState<'_, '_, '_>, t: TypeId) -> bool {
    state.ctx.has_exact_annotation(t) && any_bound_is_my_type_variable(state, t)
}

fn is_type_variable_with_no_infer(state: &InjectorState<'_, '_, '_>, t: TypeId) -> bool {
    state.ctx.has_no_infer_annotation(t) && any_bound_is_my_type_variable(state, t)
}

fn extract_type_for_projected_type(ctx: TypeContext<'_>, t: TypeId, out: bool) -> Option<TypeId> {
    let rigid_type = ctx.as_rigid_type(t)?;
    let type_marker = ctx.as_captured_type_unwrapping_dnn(rigid_type)?;
    let projection = ctx.projection(type_marker);

    let Some(projection_type) = projection.type_or_none() else {
        return if out {
            let supertypes = ctx.supertypes(ctx.type_constructor_rigid(rigid_type));
            Some(if supertypes.is_empty() { ctx.nullable_any_type() } else { ctx.intersect_types(&supertypes) })
        } else {
            ctx.lower_type(type_marker)
        };
    };
    match projection.kind() {
        Some(Variance::In) => {
            if !out {
                Some(ctx.lower_type(type_marker).unwrap_or(projection_type))
            } else {
                None
            }
        }
        Some(Variance::Out) => {
            if out {
                Some(projection_type)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn internal_add_subtype_constraint(state: &mut InjectorState<'_, '_, '_>, sub_type: TypeId, super_type: TypeId, is_from_nullability_constraint: bool, is_no_infer: bool) -> Option<bool> {
    let mut answer: Option<bool> = None;

    if any_bound_is_my_type_variable(state, super_type) {
        answer = Some(simplify_lower_constraint(state, super_type, sub_type, is_no_infer, is_from_nullability_constraint));
    }

    if any_bound_is_my_type_variable(state, sub_type) {
        return Some(simplify_upper_constraint(state, sub_type, super_type, is_no_infer) && answer.unwrap_or(true));
    }
    if let Some(it) = extract_type_variable_for_subtype(state, sub_type, super_type, is_no_infer) {
        return Some(simplify_upper_constraint(state, it, super_type, is_no_infer) && answer.unwrap_or(true));
    }
    simplify_constraint_for_possible_intersection_sub_type(state, sub_type, super_type, is_no_infer).or(answer)
}

/// Extracts a type variable only from a type like `Captured(out T)`.
fn extract_type_variable_for_subtype(state: &mut InjectorState<'_, '_, '_>, sub_type: TypeId, super_type: TypeId, is_no_infer: bool) -> Option<TypeId> {
    let ctx = state.ctx;
    let type_marker = ctx.rigid_as_captured_type_unwrapping_dnn(sub_type)?;
    let projection = ctx.projection(type_marker);
    let projection_type = projection.type_or_none()?;
    if projection.kind() == Some(Variance::In) {
        let t = ctx.as_rigid_type(projection_type)?;
        if is_my_type_variable(state, t) {
            simplify_lower_constraint(state, t, super_type, is_no_infer, false);
            let super_rigid = ctx.as_rigid_type(super_type)?;
            if is_my_type_variable(state, super_rigid) {
                let tc = ctx.type_constructor(super_type);
                add_lower_constraint(state, tc, ctx.nullable_any_type(), false, is_no_infer);
            }
        }
        return None;
    }
    if projection.kind() == Some(Variance::Out) {
        return match projection_type.kind() {
            TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => {
                if is_my_type_variable(state, *lower) {
                    Some(*lower)
                } else {
                    None
                }
            }
            _ => {
                if is_my_type_variable(state, projection_type) {
                    Some(projection_type)
                } else {
                    None
                }
            }
        };
    }
    None
}

/// `simplifyLowerConstraint(typeVariable, subType, isNoInfer, isFromNullabilityConstraint)`:
///
/// - `Foo <: T` -- leave as is
/// - `Foo <: T?` -- `Foo & Any <: T` (or a fork with `Foo <: T`, see below)
/// - `Foo <: T!` -- `Foo! <: T`; `Foo? <: T!` -- `Foo? <: T`; `(Foo..Bar) <: T!` -- `(Foo!! .. Bar) <: T`
/// - `Foo? <: T & Any` => ERROR (for K2 only); `Foo <: T & Any` => `Foo <: T`
fn simplify_lower_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeId, sub_type: TypeId, is_no_infer: bool, is_from_nullability_constraint: bool) -> bool {
    let ctx = state.ctx;
    // Only compared with type variable constructors.
    let sub_type_constructor = ctx.non_class_type_constructor(sub_type);
    let lower_constraint = match type_variable.kind() {
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => {
            debug_assert!(
                ctx.type_constructor_rigid(*lower) == ctx.type_constructor_rigid(*upper),
                "Flexible type variable ({:?}) should have bounds with the same type constructor, i.e. (T..T?)",
                type_variable
            );
            if ctx.is_rigid_type(sub_type) {
                if !ctx.is_marked_nullable(sub_type) {
                    // Foo <: T! -- Foo! <: T
                    ctx.create_trivial_flexible_type_or_self(sub_type)
                } else {
                    // Foo? <: T! -- Foo? <: T
                    sub_type
                }
            } else {
                // (Foo..Bar) <: T! -- (Foo!! .. Bar) <: T
                ctx.make_lower_bound_definitely_not_null_or_not_null(sub_type)
            }
        }
        _ => {
            if ctx.is_definitely_not_null_type(type_variable)
                && !matches!(sub_type_constructor, TypeConstructor::TypeVariable(_))
                && !AbstractNullabilityChecker::is_subtype_of_any_ctx(ctx, sub_type)
            {
                // Foo? (any type which cannot be used as dispatch receiver because of nullability) <: T & Any => ERROR (for K2 only)
                return false;
            } else if ctx.is_marked_nullable(type_variable) {
                let TypeConstructor::TypeVariable(var) = ctx.type_constructor(type_variable) else {
                    panic!("Unexpected type constructor for {:?}", type_variable)
                };
                let need_to_make_def_not_null = matches!(sub_type_constructor, TypeConstructor::TypeVariable(_))
                    || !var.data().contained_in_invariant_or_contravariant_positions.load(std::sync::atomic::Ordering::Relaxed);

                if need_to_make_def_not_null {
                    ctx.make_definitely_not_null_or_not_null(sub_type, false)
                } else {
                    let not_null_type = ctx.with_nullability(sub_type, false);
                    if add_fork_point_for_different_dnn_and_marked_not_nullable(state, sub_type, not_null_type, var, is_from_nullability_constraint, is_no_infer) {
                        return true;
                    }
                    not_null_type
                }
            } else {
                // Foo <: T => Foo <: T
                sub_type
            }
        }
    };
    let tc = ctx.type_constructor(type_variable);
    add_lower_constraint(state, tc, lower_constraint, is_from_nullability_constraint, is_no_infer);
    true
}

/// Creates a fork point `Foo <: T?` --> `(1) Foo <: T` | `(2) Foo!! <: T` (2.1+). The order
/// matters: the less conservative `Foo <: T` is preferred.
fn add_fork_point_for_different_dnn_and_marked_not_nullable(
    state: &mut InjectorState<'_, '_, '_>,
    sub_type: TypeId,
    not_null_sub_type: TypeId,
    type_variable: TypeVarId,
    is_from_nullability_constraint: bool,
    is_no_infer: bool,
) -> bool {
    if !state.hooks.c.components.features.inference_enhancements_in_21 {
        return false;
    }
    let ctx = state.ctx;
    let dnn_sub_type = ctx.make_definitely_not_null_or_not_null(sub_type, false);
    if dnn_sub_type == not_null_sub_type {
        return false;
    }
    let variants = [not_null_sub_type, dnn_sub_type];
    InjectorHooks::run_forking_point(state, variants.len(), &mut |s, i| {
        add_lower_constraint(s, TypeConstructor::TypeVariable(type_variable), variants[i], is_from_nullability_constraint, is_no_infer);
        true
    });
    true
}

/// `simplifyUpperConstraint(typeVariable, superType, isNoInfer)`:
/// `T! <: Foo <=> T <: Foo!`, `T? <: Foo <=> T <: Foo && Nothing? <: Foo`, `T <: Foo` as is,
/// `T & Any <: Foo <=> T <: Foo?`.
fn simplify_upper_constraint(state: &mut InjectorState<'_, '_, '_>, type_variable: TypeId, super_type: TypeId, is_no_infer: bool) -> bool {
    let ctx = state.ctx;
    let type_variable_lower_bound = ctx.lower_bound_if_flexible(type_variable);

    let new_upper_constraint_type = if ctx.is_definitely_not_null_type(type_variable_lower_bound) {
        // T & Any <: Foo <=> T <: Foo?
        ctx.with_nullability(super_type, true)
    } else if ctx.is_flexible(type_variable) {
        // T..T? <: Foo => T <: Foo! (see KT-88593)
        ctx.create_trivial_flexible_type_or_self(super_type)
    } else {
        super_type
    };

    let is_upper_constraint_made_flexible = ctx.is_rigid_type(super_type) && ctx.is_flexible(new_upper_constraint_type);
    let not_equality = !state.hooks.is_equality_constraint_for_flexible_type_variable;
    let tc = ctx.type_constructor(type_variable_lower_bound);
    add_upper_constraint(state, tc, new_upper_constraint_type, is_no_infer, is_upper_constraint_made_flexible && not_equality);

    // T? <: Type
    if ctx.is_marked_nullable(type_variable_lower_bound) {
        // T? <: F (or F! or F?)
        let supertype_is_type_variable = any_bound_is_my_type_variable(state, new_upper_constraint_type);
        // For T? <: F => add Nothing? <: F (EliminateSecondKindIncorporation; previously this
        // came from `insideOtherConstraint`).
        if supertype_is_type_variable
            && state.hooks.c.components.features.eliminate_second_kind_incorporation
            && !ctx.is_marked_nullable(ctx.upper_bound_if_flexible(new_upper_constraint_type))
        {
            simplify_lower_constraint(state, new_upper_constraint_type, ctx.nullable_nothing_type(), is_no_infer, true);
        }
        return supertype_is_type_variable || AbstractTypeChecker::is_subtype_of(state, ctx.nullable_nothing_type(), new_upper_constraint_type);
    }
    true
}

fn simplify_constraint_for_possible_intersection_sub_type(state: &mut InjectorState<'_, '_, '_>, sub_type: TypeId, super_type: TypeId, is_no_infer: bool) -> Option<bool> {
    let ctx = state.ctx;
    // An intersection type is never a type alias: no expansion is needed to rule others out.
    let tc = ctx.non_class_type_constructor(sub_type);
    if !ctx.is_intersection(tc) {
        return None;
    }
    // TODO: may be we lose flexibility here
    let sub_intersection_types: SmallVec<[TypeId; 4]> = ctx.supertypes(tc).iter().map(|t| ctx.lower_bound_if_flexible(*t)).collect();

    let type_variables: SmallVec<[TypeId; 4]> = sub_intersection_types.iter().copied().filter(|t| is_my_type_variable(state, *t)).collect();
    if type_variables.is_empty() {
        return None;
    }
    let not_type_variables: SmallVec<[TypeId; 4]> = sub_intersection_types.iter().copied().filter(|t| !is_my_type_variable(state, *t)).collect();

    // todo: may be we can do better then that.
    if !not_type_variables.is_empty() && AbstractTypeChecker::is_subtype_of_ctx(ctx, ctx.intersect_types(&not_type_variables), super_type, true) {
        return Some(true);
    }

    // Consider `fun <T> id(x: T): T`, `fun <S> id2(x: S?, y: S): S` and `id2(id(a), 3)` with `a: Int?`:
    // here we try to add constraint {Any & T} <: S. Previously we thought that if `Any` isn't a
    // subtype of S => T <: S, which is wrong, now we use weaker upper constraint.
    if not_type_variables.iter().any(|t| AbstractNullabilityChecker::is_subtype_of_any_ctx(ctx, *t)) {
        let nullable_super = ctx.with_nullability(super_type, true);
        return Some(type_variables.iter().all(|t| simplify_upper_constraint(state, *t, nullable_super, is_no_infer)));
    }
    Some(type_variables.iter().all(|t| simplify_upper_constraint(state, *t, super_type, is_no_infer)))
}
