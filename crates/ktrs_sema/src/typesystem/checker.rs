//! Port of core/compiler.common/src/org/jetbrains/kotlin/types/AbstractTypeChecker.kt
//! (`TypeCheckerState`, `AbstractTypeChecker`, `AbstractNullabilityChecker`,
//! `AbstractFlexibilityChecker`) and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! types/ConeTypePreparator.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `TypeCheckerState`'s open methods (overridden by the constraint system's
//! `TypeCheckerStateForConstraintSystem`) are the `TypeCheckerHooks` trait; its functions
//! receive the whole state so that an implementation can recurse into the checker with its
//! overrides still active, as upstream does.

use std::collections::VecDeque;

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::types::{attr_flags, CaptureStatus, CapturedConstructorData, Projection, TypeId, TypeKind, TypeParamId, Variance};

use super::attrs;
use super::context::{TypeConstructor, TypeContext};
use super::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use super::type_utils as tu;

/// `TypeCheckerState.LowerCapturedTypePolicy`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LowerCapturedTypePolicy {
    CheckOnlyLower,
    CheckSubtypeAndLower,
    SkipLower,
}

/// `TypeCheckerState.SupertypesPolicy`. The only `DoCustomTransform` in FIR is the one built by
/// `substitutionSupertypePolicy`, represented by `Substitute` (`None` = `ConeSubstitutor.Empty`).
#[derive(Clone, Debug)]
pub enum SupertypesPolicy {
    None,
    UpperIfFlexible,
    LowerIfFlexible,
    Substitute(Option<ConeSubstitutorByMap>),
}

impl SupertypesPolicy {
    /// `SupertypesPolicy.transformType(state, type)`.
    pub fn transform_type(&self, ctx: TypeContext<'_>, t: TypeId) -> TypeId {
        match self {
            SupertypesPolicy::None => panic!("SupertypesPolicy.None.transformType should not be called"),
            SupertypesPolicy::UpperIfFlexible => ctx.upper_bound_if_flexible(t),
            SupertypesPolicy::LowerIfFlexible => ctx.lower_bound_if_flexible(t),
            SupertypesPolicy::Substitute(substitutor) => {
                let lower = ctx.lower_bound_if_flexible(t);
                match substitutor {
                    Some(s) => s.substitute_or_self(ctx, lower),
                    None => lower,
                }
            }
        }
    }
}

/// The open members of `TypeCheckerState` that the constraint system overrides.
pub trait TypeCheckerHooks: Sized {
    /// `getLowerCapturedTypePolicy(subType, superType)`.
    fn get_lower_captured_type_policy(_state: &mut TypeCheckerState<'_, Self>, _sub: TypeId, _super_captured: TypeId) -> LowerCapturedTypePolicy {
        LowerCapturedTypePolicy::CheckSubtypeAndLower
    }

    /// `addSubtypeConstraint(subType, superType, isFromNullabilityConstraint)`.
    fn add_subtype_constraint(_state: &mut TypeCheckerState<'_, Self>, _sub: TypeId, _sup: TypeId, _is_from_nullability_constraint: bool) -> Option<bool> {
        None
    }

    /// `runForEquality(a, b, block)`.
    fn run_for_equality(state: &mut TypeCheckerState<'_, Self>, _a: TypeId, _b: TypeId, block: &mut dyn FnMut(&mut TypeCheckerState<'_, Self>) -> bool) -> bool {
        block(state)
    }

    /// `runForkingPoint { fork { ... } }`: `forks` is called with the index of each fork.
    /// The default (`ForkPointContext.Default`) runs forks in order until one succeeds.
    fn run_forking_point(state: &mut TypeCheckerState<'_, Self>, count: usize, fork: &mut dyn FnMut(&mut TypeCheckerState<'_, Self>, usize) -> bool) -> bool {
        (0..count).any(|i| fork(state, i))
    }

    /// `customIsSubtypeOf(subType, superType)` (`TypeSystemContext.customSubtypingCallback`).
    fn custom_is_subtype_of(_state: &mut TypeCheckerState<'_, Self>, _sub: TypeId, _sup: TypeId) -> Option<bool> {
        None
    }
}

/// The plain `TypeCheckerState` behavior.
pub struct NoHooks;
impl TypeCheckerHooks for NoHooks {}

/// `TypeCheckerState`. Stateful; create a fresh one per top-level type-checker operation.
pub struct TypeCheckerState<'a, H: TypeCheckerHooks = NoHooks> {
    pub ctx: TypeContext<'a>,
    pub is_error_type_equals_to_anything: bool,
    pub is_stub_type_equals_to_anything: bool,
    /// See upstream: makes `T & Any = T .. T?` hold (override matching against Java).
    pub is_dnn_types_equal_to_flexible: bool,
    pub allowed_type_variable: bool,
    pub hooks: H,
    arguments_depth: u32,
    supertypes_deque: VecDeque<TypeId>,
    supertypes_set: FxHashSet<TypeId>,
}

impl<'a, H: TypeCheckerHooks> TypeCheckerState<'a, H> {
    /// `ConeInferenceContext.newTypeCheckerState(...)`: FIR always allows type variables.
    pub fn new(ctx: TypeContext<'a>, error_types_equal_to_anything: bool, stub_types_equal_to_anything: bool, dnn_types_equal_to_flexible: bool, hooks: H) -> Self {
        TypeCheckerState {
            ctx,
            is_error_type_equals_to_anything: error_types_equal_to_anything,
            is_stub_type_equals_to_anything: stub_types_equal_to_anything,
            is_dnn_types_equal_to_flexible: dnn_types_equal_to_flexible,
            allowed_type_variable: true,
            hooks,
            arguments_depth: 0,
            supertypes_deque: VecDeque::new(),
            supertypes_set: FxHashSet::default(),
        }
    }

    /// `refineType` (`AbstractTypeRefiner.Default`: identity).
    #[inline]
    pub fn refine_type(&self, t: TypeId) -> TypeId {
        t
    }

    /// `prepareType` (`ConeTypePreparator.prepareType`).
    pub fn prepare_type(&self, t: TypeId) -> TypeId {
        prepare_type(self.ctx, t)
    }

    /// `runWithArgumentsSettings(subArgument, f)`.
    fn run_with_arguments_settings(&mut self, sub_argument: TypeId, f: impl FnOnce(&mut Self) -> bool) -> bool {
        if self.arguments_depth > 100 {
            panic!("Arguments depth is too high. Some related argument: {:?}", sub_argument);
        }
        self.arguments_depth += 1;
        let result = f(self);
        self.arguments_depth -= 1;
        result
    }

    /// `anySupertype(start, predicate, supertypesPolicy)`: breadth-first walk over supertypes.
    pub fn any_supertype(&mut self, start: TypeId, mut predicate: impl FnMut(TypeId) -> bool, mut supertypes_policy: impl FnMut(TypeId) -> SupertypesPolicy) -> bool {
        if predicate(start) {
            return true;
        }
        // `initialize()`: the buffers are reused across calls; take them so that nested
        // checker calls made by the policy (through substitution) get their own.
        let mut deque = std::mem::take(&mut self.supertypes_deque);
        let mut visited = std::mem::take(&mut self.supertypes_set);
        let ctx = self.ctx;

        deque.push_front(start);
        let mut found = false;
        'outer: while let Some(current) = deque.pop_front() {
            if !visited.insert(current) {
                continue;
            }
            let policy = supertypes_policy(current);
            if matches!(policy, SupertypesPolicy::None) {
                continue;
            }
            let supertypes = ctx.supertypes(ctx.type_constructor_rigid(current));
            for &supertype in supertypes.iter() {
                let new_type = policy.transform_type(ctx, supertype);
                if predicate(new_type) {
                    found = true;
                    break 'outer;
                }
                deque.push_back(new_type);
            }
        }
        // `clear()`
        deque.clear();
        visited.clear();
        self.supertypes_deque = deque;
        self.supertypes_set = visited;
        found
    }

    /// `isAllowedTypeVariable(type)`.
    pub fn is_allowed_type_variable(&self, t: TypeId) -> bool {
        self.allowed_type_variable && self.ctx.is_type_variable_type(t)
    }
}

/// `ConeTypePreparator.prepareType`.
pub fn prepare_type(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    match t.kind() {
        TypeKind::Flexible { .. } | TypeKind::Dynamic { .. } => ctx.map_types_or_self(t, true, |b| Some(prepare_rigid(ctx, b))),
        _ => prepare_rigid(ctx, t),
    }
}

fn prepare_rigid(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    match *t.kind() {
        TypeKind::Class { .. } => ctx.fully_expanded_type(t),
        TypeKind::DefinitelyNotNull { original } => TypeId::definitely_not_null(prepare_rigid(ctx, original)),
        _ => t,
    }
}

/// `ConeTypePreparator.clearTypeFromUnnecessaryAttributes` (`dropEnhancedNullability`).
pub fn clear_type_from_unnecessary_attributes(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    drop_enhanced_nullability(ctx, t)
}

fn drop_enhanced_nullability(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            let l = drop_enhanced_nullability(ctx, *lower);
            let u = drop_enhanced_nullability(ctx, *upper);
            if l == *lower && u == *upper {
                return t;
            }
            if tu::is_raw_flexible(t) {
                return tu::new_raw(l, u);
            }
            tu::new_flexible(l, u)
        }
        TypeKind::Intersection { types, upper_bound_for_approximation } => {
            let new: SmallVec<[TypeId; 2]> = types.iter().map(|x| drop_enhanced_nullability(ctx, *x)).collect();
            if new.iter().zip(types.iter()).all(|(a, b)| a == b) {
                return t;
            }
            tu::new_intersection(new, upper_bound_for_approximation.map(|u| drop_enhanced_nullability(ctx, u)))
        }
        TypeKind::Captured { constructor, nullable } => {
            let data = constructor.data();
            let lower_type = data.lower_type.map(|l| drop_enhanced_nullability(ctx, l));
            let projection = drop_projection(ctx, data.projection);
            let result = if lower_type == data.lower_type && projection == data.projection {
                t
            } else {
                let c = super::capturing::new_captured_constructor(CapturedConstructorData {
                    projection,
                    lower_type,
                    capture_status: data.capture_status,
                    supertypes: std::sync::OnceLock::new(),
                    type_parameter: None,
                });
                TypeId::intern(crate::types::TypeData { kind: TypeKind::Captured { constructor: c, nullable: *nullable }, attrs: t.attrs().clone() })
            };
            drop_enhanced_nullability_rigid(ctx, result)
        }
        _ => drop_enhanced_nullability_rigid(ctx, t),
    }
}

fn drop_enhanced_nullability_rigid(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    let a = attrs::remove_flags(&tu::attributes(t), attr_flags::ENHANCED_NULLABILITY);
    let x = tu::with_attributes(t, a);
    tu::with_arguments_by(x, |p| drop_projection(ctx, p))
}

fn drop_projection(ctx: TypeContext<'_>, p: Projection) -> Projection {
    match p.type_or_none() {
        None => p,
        Some(t) => tu::replace_projection_type(p, drop_enhanced_nullability(ctx, t)),
    }
}

/// `AbstractTypeChecker`.
pub struct AbstractTypeChecker;

impl AbstractTypeChecker {
    /// `prepareType(context, type, stubTypesEqualToAnything)`.
    pub fn prepare_type(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
        prepare_type(ctx, t)
    }

    /// `isSubtypeOf(context, subType, superType, stubTypesEqualToAnything = true)`: uses a
    /// fresh state with error types equal to anything.
    pub fn is_subtype_of_ctx(ctx: TypeContext<'_>, sub: TypeId, sup: TypeId, stub_types_equal_to_anything: bool) -> bool {
        let mut state = TypeCheckerState::new(ctx, true, stub_types_equal_to_anything, false, NoHooks);
        Self::is_subtype_of(&mut state, sub, sup)
    }

    /// `equalTypes(context, a, b, stubTypesEqualToAnything = true, dnnTypesEqualToFlexible = false)`.
    pub fn equal_types_ctx(ctx: TypeContext<'_>, a: TypeId, b: TypeId, stub_types_equal_to_anything: bool, dnn_types_equal_to_flexible: bool) -> bool {
        let mut state = TypeCheckerState::new(ctx, false, stub_types_equal_to_anything, dnn_types_equal_to_flexible, NoHooks);
        Self::equal_types(&mut state, a, b)
    }

    /// `isSubtypeOfClass(typeConstructor, superConstructor)`: matches class types ignoring
    /// their type arguments.
    pub fn is_subtype_of_class(ctx: TypeContext<'_>, c: TypeConstructor, super_constructor: TypeConstructor) -> bool {
        if c == super_constructor {
            return true;
        }
        for super_type in ctx.supertypes(c).iter() {
            if Self::is_subtype_of_class(ctx, ctx.type_constructor(*super_type), super_constructor) {
                return true;
            }
        }
        false
    }

    /// `isSubtypeOf(state, subType, superType, isFromNullabilityConstraint = false)`.
    pub fn is_subtype_of<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId) -> bool {
        Self::is_subtype_of_full(state, sub, sup, false)
    }

    /// `isSubtypeOf(state, subType, superType, isFromNullabilityConstraint)`.
    pub fn is_subtype_of_full<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId, is_from_nullability_constraint: bool) -> bool {
        if sub == sup {
            return true;
        }
        if let Some(r) = H::custom_is_subtype_of(state, sub, sup) {
            return r;
        }
        Self::complete_is_sub_type_of(state, sub, sup, is_from_nullability_constraint)
    }

    /// `equalTypes(state, a, b)`.
    pub fn equal_types<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, a: TypeId, b: TypeId) -> bool {
        let c = state.ctx;
        if a == b {
            return true;
        }
        if is_common_denotable_type(c, a) && is_common_denotable_type(c, b) {
            let refined_a = state.prepare_type(state.refine_type(a));
            let refined_b = state.prepare_type(state.refine_type(b));
            let simple_a = c.lower_bound_if_flexible(refined_a);
            if !c.are_equal_type_constructors(c.type_constructor(refined_a), c.type_constructor(refined_b)) {
                return false;
            }
            if c.arguments_count(simple_a) == 0 {
                if c.has_flexible_nullability(refined_a) || c.has_flexible_nullability(refined_b) {
                    return true;
                }
                return c.is_marked_nullable(simple_a) == c.is_marked_nullable(c.lower_bound_if_flexible(refined_b));
            }
        }
        H::run_for_equality(state, a, b, &mut |s| Self::is_subtype_of(s, a, b) && Self::is_subtype_of(s, b, a))
    }

    fn complete_is_sub_type_of<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId, is_from_nullability_constraint: bool) -> bool {
        let c = state.ctx;
        let prepared_sub = state.prepare_type(state.refine_type(sub));
        let prepared_super = state.prepare_type(state.refine_type(sup));

        // With this flag (true for override matching), `T .. T? <: T & Any` is true.
        if state.is_dnn_types_equal_to_flexible && c.is_flexible(prepared_sub) && c.is_definitely_not_null_type(prepared_super) {
            let rigid_super = c.as_rigid_type(prepared_super).expect("rigid");
            return Self::complete_is_sub_type_of(
                state,
                c.lower_bound(prepared_sub),
                c.original_if_definitely_not_nullable(rigid_super),
                is_from_nullability_constraint,
            );
        }

        // The prepared types are expanded already: their bounds need no further expansion.
        if let Some(r) = Self::check_subtype_for_special_cases(state, prepared_sub.lower_bound_if_flexible(), prepared_super.upper_bound_if_flexible()) {
            H::add_subtype_constraint(state, prepared_sub, prepared_super, is_from_nullability_constraint);
            return r;
        }

        // we should add constraints with flexible types, otherwise we never get flexible type as answer in constraint system
        if let Some(r) = H::add_subtype_constraint(state, prepared_sub, prepared_super, is_from_nullability_constraint) {
            return r;
        }

        Self::is_subtype_of_for_single_classifier_type(state, prepared_sub.lower_bound_if_flexible(), prepared_super.upper_bound_if_flexible())
    }

    fn check_subtype_for_integer_literal_type<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId) -> Option<bool> {
        let c = state.ctx;
        if !c.is_integer_literal_type(sub) && !c.is_integer_literal_type(sup) {
            return None;
        }

        fn is_type_in_integer_literal_type<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, integer_literal_type: TypeId, t: TypeId, check_supertypes: bool) -> bool {
            let c = state.ctx;
            c.possible_integer_types(integer_literal_type).into_iter().any(|possible_type| {
                c.type_constructor(possible_type) == c.type_constructor_rigid(t)
                    || (check_supertypes && AbstractTypeChecker::is_subtype_of(state, t, possible_type))
            })
        }

        let is_integer_literal_type_in_intersection_components = |t: TypeId| -> bool {
            let tc = c.type_constructor_rigid(t);
            c.is_intersection(tc) && c.supertypes(tc).iter().any(|s| c.as_rigid_type(*s).is_some_and(|r| c.is_integer_literal_type(r)))
        };

        let is_captured_integer_literal_type = |t: TypeId| -> bool {
            let Some(cc) = c.as_captured_type(t) else { return false };
            c.projection(cc).type_or_none().is_some_and(|p| c.is_integer_literal_type(c.upper_bound_if_flexible(p)))
        };

        let is_integer_literal_type_or_captured_one = |t: TypeId| c.is_integer_literal_type(t) || is_captured_integer_literal_type(t);

        if is_integer_literal_type_or_captured_one(sub) && is_integer_literal_type_or_captured_one(sup) {
            return Some(true);
        } else if c.is_integer_literal_type(sub) {
            if is_type_in_integer_literal_type(state, sub, sup, false) {
                return Some(true);
            }
        } else if c.is_integer_literal_type(sup) {
            // Here we also have to check supertypes for intersection types: { Int & String } <: IntegerLiteralTypes
            if is_integer_literal_type_in_intersection_components(sub) || is_type_in_integer_literal_type(state, sup, sub, true) {
                return Some(true);
            }
        }
        None
    }

    fn has_nothing_supertype<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, t: TypeId) -> bool {
        let c = state.ctx;
        let tc = c.type_constructor_rigid(t);
        if c.is_class_type_constructor(tc) {
            return c.is_nothing_constructor(tc);
        }
        state.any_supertype(
            t,
            |x| c.is_nothing_constructor(c.type_constructor_rigid(x)),
            |x| if c.is_class_type(x) { SupertypesPolicy::None } else { SupertypesPolicy::LowerIfFlexible },
        )
    }

    fn is_subtype_of_for_single_classifier_type<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId) -> bool {
        let c = state.ctx;
        if !AbstractNullabilityChecker::is_possible_subtype(state, sub, sup) {
            return false;
        }

        if let Some(r) = Self::check_subtype_for_integer_literal_type(state, sub, sup) {
            H::add_subtype_constraint(state, sub, sup, false);
            return r;
        }

        let super_constructor = c.type_constructor_rigid(sup);

        if c.are_equal_type_constructors(c.type_constructor_rigid(sub), super_constructor) && c.parameters_count(super_constructor) == 0 {
            return true;
        }
        if c.is_any_constructor(super_constructor) {
            return true;
        }

        if c.is_non_error_constructor(super_constructor) {
            return state.any_supertype(
                sub,
                |x| {
                    let tc = c.type_constructor_rigid(x);
                    c.is_class_type_constructor(tc) && !c.is_any_constructor(tc) && !c.is_rich_error_constructor(tc) && !c.is_rich_error_class(tc)
                },
                |_| SupertypesPolicy::LowerIfFlexible,
            );
        }

        let corresponding = Self::find_corresponding_supertypes(state, sub, super_constructor);
        let supertypes_with_same_constructor = Self::filter_out_equivalent_supertypes_with_same_constructor(state, corresponding);

        match supertypes_with_same_constructor.len() {
            0 => Self::has_nothing_supertype(state, sub), // todo Nothing & Array<Number> <: Array<String>
            1 => Self::is_subtype_for_same_constructor(state, supertypes_with_same_constructor[0].type_arguments(), sup),
            _ => {
                // at least 2 supertypes with same constructors. Such case is rare
                if Self::is_subtype_for_same_constructor_with_intersected_type_arguments(state, sub, sup, super_constructor, &supertypes_with_same_constructor) {
                    return true;
                }
                H::run_forking_point(state, supertypes_with_same_constructor.len(), &mut |s, i| {
                    Self::is_subtype_for_same_constructor(s, supertypes_with_same_constructor[i].type_arguments(), sup)
                })
            }
        }
    }

    fn filter_out_equivalent_supertypes_with_same_constructor<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, corresponding: SmallVec<[TypeId; 2]>) -> SmallVec<[TypeId; 2]> {
        let c = state.ctx;
        let prepare = |t: TypeId| {
            let p = state.prepare_type(t);
            c.as_rigid_type(p).unwrap_or(t)
        };
        if corresponding.len() > 1 {
            // Here we want to filter out equivalent types to avoid unnecessary forking
            let mut without_equivalent: SmallVec<[TypeId; 2]> = SmallVec::new();
            for t in corresponding {
                let p = prepare(t);
                if !without_equivalent.contains(&p) {
                    without_equivalent.push(p);
                }
            }
            if without_equivalent.len() == 1 {
                return without_equivalent;
            }
            // Additional filtering to drop EnhancedNullability: keep the first of pairs like
            // [Generic<Type> / Generic<@EnhancedNullability Type>].
            let mut result: SmallVec<[TypeId; 2]> = SmallVec::new();
            let mut cleaned_set: SmallVec<[TypeId; 2]> = SmallVec::new();
            for supertype in without_equivalent {
                let cleaned = clear_type_from_unnecessary_attributes(c, supertype);
                if !cleaned_set.contains(&cleaned) {
                    cleaned_set.push(cleaned);
                    result.push(supertype);
                }
            }
            result
        } else {
            corresponding.into_iter().map(prepare).collect()
        }
    }

    fn is_subtype_for_same_constructor_with_intersected_type_arguments<H: TypeCheckerHooks>(
        state: &mut TypeCheckerState<'_, H>,
        sub: TypeId,
        sup: TypeId,
        super_constructor: TypeConstructor,
        supertypes_with_same_constructor: &[TypeId],
    ) -> bool {
        let c = state.ctx;
        let n = c.parameters_count(super_constructor);
        let mut new_arguments: SmallVec<[Projection; 4]> = SmallVec::with_capacity(n);
        for index in 0..n {
            if c.parameter_variance(c.get_parameter(super_constructor, index)) != Variance::Out {
                return false;
            }
            let all_projections: SmallVec<[TypeId; 4]> = supertypes_with_same_constructor
                .iter()
                .map(|it| match c.get_argument_or_null(*it, index) {
                    Some(Projection::Invariant(t)) => t,
                    _ => panic!("Incorrect type: {:?}, subType: {:?}, superType: {:?}", it, sub, sup),
                })
                .collect();
            let intersection = c.intersect_types(&all_projections);
            new_arguments.push(Projection::Invariant(intersection));
        }
        Self::is_subtype_for_same_constructor(state, &new_arguments, sup)
    }

    fn is_type_variable_against_star_projection_for_self_type(c: TypeContext<'_>, sub_argument_type: TypeId, super_argument_type: TypeId, self_constructor: TypeConstructor) -> bool {
        let Some(simple) = c.as_rigid_type(sub_argument_type) else { return false };
        let Some(cc) = c.as_captured_type(simple) else { return false };
        if !matches!(c.projection(cc), Projection::Star) {
            return false;
        }
        // Only 'for subtyping' captured types are approximated before adding constraints
        if c.capture_status(cc) != CaptureStatus::ForSubtyping {
            return false;
        }
        let TypeConstructor::TypeVariable(var) = c.type_constructor(super_argument_type) else { return false };
        c.type_variable_type_parameter(var).is_some_and(|p| c.has_recursive_bounds(p, Some(self_constructor)))
    }

    /// `isSubtypeForSameConstructor(capturedSubArguments, superType)`.
    pub fn is_subtype_for_same_constructor<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, captured_sub_arguments: &[Projection], sup: TypeId) -> bool {
        let c = state.ctx;
        let super_type_constructor = c.type_constructor_rigid(sup);

        // Sometimes we can get two classes from different modules with different counts of type parameters
        let arguments_count = captured_sub_arguments.len();
        let parameters_count = c.parameters_count(super_type_constructor);
        if arguments_count != parameters_count || arguments_count != c.arguments_count(sup) {
            return false;
        }

        for index in 0..parameters_count {
            let super_projection = c.get_argument(sup, index);
            let Some(super_argument_type) = super_projection.type_or_none() else { continue }; // A<B> <: A<*>
            let sub_argument = captured_sub_arguments[index];
            debug_assert!(sub_argument.kind() == Some(Variance::Invariant), "Incorrect sub argument: {:?}", sub_argument);
            let sub_argument_type = sub_argument.type_or_none().expect("Incorrect sub argument: star projection");

            let Some(variance) = effective_variance(c.parameter_variance(c.get_parameter(super_type_constructor, index)), c.projection_variance(super_projection))
            else {
                return state.is_error_type_equals_to_anything;
            };

            let is_type_variable_against_star_projection_for_self_type = variance == Variance::Invariant
                && (Self::is_type_variable_against_star_projection_for_self_type(c, sub_argument_type, super_argument_type, super_type_constructor)
                    || Self::is_type_variable_against_star_projection_for_self_type(c, super_argument_type, sub_argument_type, super_type_constructor));
            if is_type_variable_against_star_projection_for_self_type {
                continue;
            }

            let correct_argument = state.run_with_arguments_settings(sub_argument_type, |s| match variance {
                Variance::Invariant => Self::equal_types(s, sub_argument_type, super_argument_type),
                Variance::Out => Self::is_subtype_of(s, sub_argument_type, super_argument_type),
                Variance::In => Self::is_subtype_of(s, super_argument_type, sub_argument_type),
            });
            if !correct_argument {
                return false;
            }
        }
        true
    }

    fn is_stub_type_subtype_of_another(c: TypeContext<'_>, a: TypeId, b: TypeId) -> bool {
        if c.type_constructor_rigid(a) != c.type_constructor_rigid(b) {
            return false;
        }
        if !c.is_definitely_not_null_type(a) && c.is_definitely_not_null_type(b) {
            return false;
        }
        if c.is_marked_nullable(a) && !c.is_marked_nullable(b) {
            return false;
        }
        true // A!! == B!!, A? == B? or A == B
    }

    fn check_subtype_for_special_cases<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId) -> Option<bool> {
        let c = state.ctx;
        if c.is_error(sub) || c.is_error(sup) {
            if state.is_error_type_equals_to_anything {
                return Some(true);
            }
            if c.is_marked_nullable(sub) && !c.is_marked_nullable(sup) {
                return Some(false);
            }
            return Some(super::strict_equality::strict_equal_types(
                c,
                if c.is_error(sub) { sub } else { c.with_nullability_rigid(sub, false) },
                if c.is_error(sup) { sup } else { c.with_nullability_rigid(sup, false) },
            ));
        }

        if c.is_stub_type_for_builder_inference(sub) && c.is_stub_type_for_builder_inference(sup) {
            return Some(Self::is_stub_type_subtype_of_another(c, sub, sup) || state.is_stub_type_equals_to_anything);
        }

        if c.is_stub_type(sub) || c.is_stub_type(sup) {
            return Some(state.is_stub_type_equals_to_anything);
        }

        // superType might be a definitely notNull type (see KT-42824)
        if let Some(super_type_captured) = c.as_captured_type_unwrapping_dnn(sup) {
            if let Some(lower_type) = c.lower_type(super_type_captured) {
                // If superType is nullable, e.g., to check if Foo? a subtype of Captured<in Foo>?, we check the LHS, Foo?,
                // against the nullable version of the lower type of RHS. See KT-42825
                let nullable_lower_type = if c.is_marked_nullable(sup) {
                    c.with_nullability(lower_type, true)
                } else if c.is_definitely_not_null_type(sup) {
                    c.make_definitely_not_null_or_not_null(lower_type, false)
                } else {
                    lower_type
                };
                let super_captured_type = c.original_if_definitely_not_nullable(sup);
                match H::get_lower_captured_type_policy(state, sub, super_captured_type) {
                    LowerCapturedTypePolicy::CheckOnlyLower => return Some(Self::is_subtype_of(state, sub, nullable_lower_type)),
                    LowerCapturedTypePolicy::CheckSubtypeAndLower => {
                        if Self::is_subtype_of(state, sub, nullable_lower_type) {
                            return Some(true);
                        }
                    }
                    LowerCapturedTypePolicy::SkipLower => {}
                }
            }
        }

        let super_type_constructor = c.type_constructor_rigid(sup);
        if c.is_intersection(super_type_constructor) {
            let supertypes = c.supertypes(super_type_constructor);
            return Some(supertypes.iter().all(|x| Self::is_subtype_of(state, sub, *x)));
        }

        // Union types (rich errors) are not modeled: `isUnion()` is always false.

        let sub_type_constructor = c.type_constructor_rigid(sub);

        // We handle cases like CapturedType(out Bar) <: Foo<CapturedType(out Bar)> separately here.
        let sub_is_captured = matches!(sub.kind(), TypeKind::Captured { .. });
        if sub_is_captured
            || (c.is_intersection(sub_type_constructor)
                && c.supertypes(sub_type_constructor).iter().all(|x| matches!(x.kind(), TypeKind::Captured { .. })))
        {
            let type_parameter = get_type_parameter_for_argument_in_base_if_it_equal_to_target(c, sup, sub);
            if let Some(tp) = type_parameter {
                if c.has_recursive_bounds(tp, Some(c.type_constructor_rigid(sup))) {
                    return Some(true);
                }
            }
        }

        None
    }

    fn collect_all_supertypes_with_given_type_constructor<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, super_constructor: TypeConstructor) -> SmallVec<[TypeId; 2]> {
        let c = state.ctx;
        if let Some(r) = c.fast_corresponding_supertypes(sub, super_constructor) {
            return r;
        }

        if !c.is_class_type_constructor(super_constructor) && c.is_class_type(sub) {
            return SmallVec::new();
        }

        if c.is_common_final_class_constructor(super_constructor) {
            return if c.are_equal_type_constructors(c.type_constructor_rigid(sub), super_constructor) {
                smallvec::smallvec![c.capture_from_arguments(sub, CaptureStatus::ForSubtyping).unwrap_or(sub)]
            } else {
                SmallVec::new()
            };
        }

        let mut result: SmallVec<[TypeId; 2]> = SmallVec::new();
        state.any_supertype(
            sub,
            |_| false,
            |it| {
                let current = c.capture_from_arguments(it, CaptureStatus::ForSubtyping).unwrap_or(it);
                if c.are_equal_type_constructors(c.type_constructor_rigid(current), super_constructor) {
                    result.push(current);
                    SupertypesPolicy::None
                } else if c.arguments_count(current) == 0 {
                    SupertypesPolicy::LowerIfFlexible
                } else {
                    c.substitution_supertype_policy(current)
                }
            },
        );
        result
    }

    fn collect_and_filter<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, class_type: TypeId, constructor: TypeConstructor) -> SmallVec<[TypeId; 2]> {
        let all = Self::collect_all_supertypes_with_given_type_constructor(state, class_type, constructor);
        select_only_pure_kotlin_supertypes(state.ctx, all)
    }

    /// `findCorrespondingSupertypes(state, subType, superConstructor)`. Nullability is
    /// expected to have been checked already (via the nullability checker).
    pub fn find_corresponding_supertypes<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, super_constructor: TypeConstructor) -> SmallVec<[TypeId; 2]> {
        let c = state.ctx;
        if c.is_class_type(sub) {
            return Self::collect_and_filter(state, sub, super_constructor);
        }

        // i.e. superType is not a classType
        if !c.is_class_type_constructor(super_constructor) && !c.is_integer_literal_type_constructor(super_constructor) {
            return Self::collect_all_supertypes_with_given_type_constructor(state, sub, super_constructor);
        }

        let mut class_type_supertypes: SmallVec<[TypeId; 2]> = SmallVec::new();
        state.any_supertype(
            sub,
            |_| false,
            |it| {
                if c.is_class_type(it) {
                    class_type_supertypes.push(it);
                    SupertypesPolicy::None
                } else {
                    SupertypesPolicy::LowerIfFlexible
                }
            },
        );

        let mut result = SmallVec::new();
        for t in class_type_supertypes {
            result.extend(Self::collect_and_filter(state, t, super_constructor));
        }
        result
    }
}

/// `effectiveVariance(declared, useSite)`.
pub fn effective_variance(declared: Variance, use_site: Variance) -> Option<Variance> {
    if declared == Variance::Invariant {
        return Some(use_site);
    }
    if use_site == Variance::Invariant {
        return Some(declared);
    }
    // both not INVARIANT
    if declared == use_site {
        return Some(declared);
    }
    // composite In with Out
    None
}

fn is_common_denotable_type(c: TypeContext<'_>, t: TypeId) -> bool {
    c.is_denotable(c.type_constructor(t)) && !c.is_dynamic(t) && !c.is_definitely_not_null_type(t) && !c.is_flexible_with_different_type_constructors(t)
}

fn get_type_parameter_for_argument_in_base_if_it_equal_to_target(c: TypeContext<'_>, base: TypeId, target: TypeId) -> Option<TypeParamId> {
    for i in 0..c.arguments_count(base) {
        let Some(type_argument) = c.get_argument(base, i).type_or_none() else { continue };
        let are_both_types_captured = c.is_captured_type(c.lower_bound_if_flexible(type_argument)) && c.is_captured_type(c.lower_bound_if_flexible(target));
        if type_argument == target || (are_both_types_captured && c.type_constructor(type_argument) == c.type_constructor(target)) {
            return Some(c.get_parameter(c.type_constructor(base), i));
        }
        if let Some(p) = get_type_parameter_for_argument_in_base_if_it_equal_to_target(c, type_argument, target) {
            return Some(p);
        }
    }
    None
}

/// `selectOnlyPureKotlinSupertypes`: if there are several paths to some interface, prefer
/// the pure Kotlin one (no flexible type arguments).
fn select_only_pure_kotlin_supertypes(c: TypeContext<'_>, supertypes: SmallVec<[TypeId; 2]>) -> SmallVec<[TypeId; 2]> {
    if supertypes.len() < 2 {
        return supertypes;
    }
    let all_pure: SmallVec<[TypeId; 2]> =
        supertypes.iter().copied().filter(|it| it.type_arguments().iter().all(|a| a.type_or_none().is_none_or(|t| !c.is_flexible(t)))).collect();
    if !all_pure.is_empty() {
        all_pure
    } else {
        supertypes
    }
}

/// `AbstractNullabilityChecker`.
pub struct AbstractNullabilityChecker;

impl AbstractNullabilityChecker {
    /// `isPossibleSubtype(state, subType, superType)`: checks only nullability.
    pub fn is_possible_subtype<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, sub: TypeId, sup: TypeId) -> bool {
        let c = state.ctx;
        // superType is actually nullable
        if c.is_marked_nullable(sup) {
            return true;
        }
        // i.e. subType is definitely not null
        if c.is_definitely_not_null_type(sub) {
            return true;
        }
        // (K1 only: captured type with not-null projection)
        // i.e. subType is not-nullable
        if Self::has_not_null_supertype(state, sub, SupertypesPolicy::LowerIfFlexible) {
            return true;
        }
        // i.e. subType hasn't not-null supertype and isn't definitely not-null, but superType is definitely not-null
        if c.is_definitely_not_null_type(sup) {
            return false;
        }
        // i.e. subType hasn't not-null supertype, but superType has
        if Self::has_not_null_supertype(state, sup, SupertypesPolicy::UpperIfFlexible) {
            return false;
        }
        // classType cannot have special type in supertype list
        if c.is_class_type(sub) {
            return false;
        }
        Self::has_path_by_not_marked_nullable_nodes(state, sub, c.type_constructor_rigid(sup))
    }

    /// `isSubtypeOfAny(context, type)`: fresh state, stub types equal to anything.
    pub fn is_subtype_of_any_ctx(ctx: TypeContext<'_>, t: TypeId) -> bool {
        let mut state = ctx.new_type_checker_state(false, true);
        Self::is_subtype_of_any(&mut state, t)
    }

    /// `isSubtypeOfAny(state, type)`.
    pub fn is_subtype_of_any<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, t: TypeId) -> bool {
        let l = state.ctx.lower_bound_if_flexible(t);
        Self::has_not_null_supertype(state, l, SupertypesPolicy::LowerIfFlexible)
    }

    /// `TypeCheckerState.hasNotNullSupertype(type, supertypesPolicy)`.
    pub fn has_not_null_supertype<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, t: TypeId, supertypes_policy: SupertypesPolicy) -> bool {
        let c = state.ctx;
        state.any_supertype(
            t,
            |it| (c.is_class_type(it) && !c.is_marked_nullable(it)) || c.is_definitely_not_null_type(it),
            |it| if c.is_marked_nullable(it) { SupertypesPolicy::None } else { supertypes_policy.clone() },
        )
    }

    /// `hasPathByNotMarkedNullableNodes(state, start, end)`.
    pub fn has_path_by_not_marked_nullable_nodes<H: TypeCheckerHooks>(state: &mut TypeCheckerState<'_, H>, start: TypeId, end: TypeConstructor) -> bool {
        let c = state.ctx;
        let stub_eq = state.is_stub_type_equals_to_anything;
        state.any_supertype(
            start,
            |it| is_applicable_as_end_node(c, stub_eq, it, end),
            |it| if c.is_marked_nullable(it) { SupertypesPolicy::None } else { SupertypesPolicy::LowerIfFlexible },
        )
    }

    /// `TypeCheckerProviderContext.hasPathByNotMarkedNullableNodes(start, end)`.
    pub fn has_path_by_not_marked_nullable_nodes_ctx(ctx: TypeContext<'_>, start: TypeId, end: TypeConstructor) -> bool {
        let mut state = ctx.new_type_checker_state(false, true);
        Self::has_path_by_not_marked_nullable_nodes(&mut state, start, end)
    }
}

fn is_applicable_as_end_node(c: TypeContext<'_>, stub_types_equal_to_anything: bool, t: TypeId, end: TypeConstructor) -> bool {
    if c.is_nothing_marker(t) {
        return true;
    }
    if c.is_marked_nullable(t) {
        return false;
    }
    if stub_types_equal_to_anything && c.is_stub_type(t) {
        return true;
    }
    c.are_equal_type_constructors(c.type_constructor_rigid(t), end)
}

/// `AbstractFlexibilityChecker`.
pub struct AbstractFlexibilityChecker;

impl AbstractFlexibilityChecker {
    /// `hasDifferentFlexibilityAtDepth(types)`.
    pub fn has_different_flexibility_at_depth(c: TypeContext<'_>, types: &[TypeId]) -> bool {
        if types.is_empty() {
            return false;
        }
        if Self::has_different_flexibility(c, types) {
            return true;
        }
        for i in 0..c.arguments_count(types[0]) {
            let type_argument_for_other_types: SmallVec<[TypeId; 4]> = types
                .iter()
                .filter_map(|it| if c.arguments_count(*it) > i { c.get_argument(*it, i).type_or_none() } else { None })
                .collect();
            if Self::has_different_flexibility_at_depth(c, &type_argument_for_other_types) {
                return true;
            }
        }
        false
    }

    fn has_different_flexibility(c: TypeContext<'_>, types: &[TypeId]) -> bool {
        let first = types[0];
        if types.iter().all(|t| *t == first) {
            return false;
        }
        !types.iter().all(|t| c.is_flexible(*t)) && !types.iter().all(|t| !c.is_flexible(*t))
    }
}
