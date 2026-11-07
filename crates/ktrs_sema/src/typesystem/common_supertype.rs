//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/
//! NewCommonSuperTypeCalculator.kt (and `ConeInferenceContext.commonSuperTypeOrNull` from
//! fir/semantics.api .../types/TypeUtils.kt) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use smallvec::SmallVec;

use crate::types::{CaptureStatus, Projection, TypeId, TypeParamId, Variance};

use super::checker::{AbstractFlexibilityChecker, AbstractNullabilityChecker, AbstractTypeChecker, NoHooks, SupertypesPolicy, TypeCheckerState};
use super::context::{TypeConstructor, TypeContext};
use super::type_utils::flexible_bounds;

type State<'a> = TypeCheckerState<'a, NoHooks>;

/// `ConeInferenceContext.commonSuperTypeOrNull(types)`.
pub fn common_super_type_or_null(c: TypeContext<'_>, types: &[TypeId]) -> Option<TypeId> {
    match types.len() {
        0 => None,
        1 => Some(types[0]),
        _ => Some(common_super_type(c, types)),
    }
}

/// `NewCommonSuperTypeCalculator.commonSuperType(types)`.
pub fn common_super_type(c: TypeContext<'_>, types: &[TypeId]) -> TypeId {
    // Skip computation if the list has only one element (required to not mess up attributes).
    if types.len() == 1 {
        return types[0];
    }
    let max_depth = types.iter().map(|t| c.type_depth(*t)).max().unwrap_or(0) as i64;
    let r = common_super_type_at(c, types, -max_depth, true);
    c.replace_custom_attributes(r, &c.union_type_attributes(types))
}

fn common_super_type_at(c: TypeContext<'_>, types: &[TypeId], depth: i64, is_top_level_type: bool) -> TypeId {
    if types.is_empty() {
        panic!("Empty collection for input");
    }
    if types.len() == 1 {
        return types[0];
    }

    let mut there_is_flexible_types = false;
    let mut lowers: SmallVec<[TypeId; 4]> = SmallVec::with_capacity(types.len());
    for &it in types {
        match flexible_bounds(it) {
            None => {
                if c.is_captured_dynamic(it) {
                    return it;
                }
                lowers.push(it);
            }
            Some((lower, _)) => {
                if c.is_dynamic(it) {
                    return it;
                }
                // raw types are allowed here and will be transformed to FlexibleTypes
                there_is_flexible_types = true;
                lowers.push(lower);
            }
        }
    }

    let mut state_stub_types_equal_to_anything = c.new_type_checker_state(false, true);
    let mut state_stub_types_not_equal = c.new_type_checker_state(false, false);

    let lower_super_type = common_super_type_for_simple_types(c, &lowers, depth, &mut state_stub_types_equal_to_anything, &mut state_stub_types_not_equal);
    if !there_is_flexible_types {
        return lower_super_type;
    }

    let uppers: SmallVec<[TypeId; 4]> = types.iter().map(|t| c.upper_bound_if_flexible(*t)).collect();
    let upper_super_type = common_super_type_for_simple_types(c, &uppers, depth, &mut state_stub_types_equal_to_anything, &mut state_stub_types_not_equal);

    if !is_top_level_type {
        let non_stub_types: SmallVec<[TypeId; 4]> = types
            .iter()
            .copied()
            .filter(|it| !is_type_variable(c, c.lower_bound_if_flexible(*it)) && !is_type_variable(c, c.upper_bound_if_flexible(*it)))
            .collect();
        let equal_to_each_other = non_stub_types
            .iter()
            .copied()
            .find(|&potential| non_stub_types.iter().all(|&it| AbstractTypeChecker::equal_types_ctx(c, it, potential, true, false)));
        if let Some(t) = equal_to_each_other {
            // TODO upstream: merge flexibilities of type arguments instead of select the first suitable type
            return t;
        }
    }

    c.create_flexible_type(lower_super_type, upper_super_type)
}

fn common_super_type_for_simple_types(c: TypeContext<'_>, types: &[TypeId], depth: i64, state_eq: &mut State<'_>, state_not_eq: &mut State<'_>) -> TypeId {
    if types.iter().any(|t| c.is_error(*t)) {
        return c.create_error_type(&format!("CST({:?}", types), None);
    }

    // i.e. result type also should be marked nullable
    let all_not_null = types.iter().all(|&it| {
        is_type_variable(c, it) || is_not_null_stub_type_for_builder_inference(c, it) || AbstractNullabilityChecker::is_subtype_of_any(state_eq, it)
    });
    let not_null_types: SmallVec<[TypeId; 4]> =
        if !all_not_null { types.iter().map(|t| c.with_nullability_rigid(*t, false)).collect() } else { types.iter().copied().collect() };

    let common_super_type = common_super_type_for_not_null_types(c, &not_null_types, depth, state_eq, state_not_eq);
    if !all_not_null {
        refine_nullability_for_undefined_nullability(c, types, common_super_type).unwrap_or_else(|| c.with_nullability_rigid(common_super_type, true))
    } else {
        common_super_type
    }
}

fn refine_nullability_for_undefined_nullability(c: TypeContext<'_>, types: &[TypeId], common_super_type: TypeId) -> Option<TypeId> {
    if !c.can_have_undefined_nullability(common_super_type) {
        return None;
    }
    let tc = c.type_constructor_rigid(common_super_type);
    let actually_not_null = types.iter().all(|it| AbstractNullabilityChecker::has_path_by_not_marked_nullable_nodes_ctx(c, *it, tc));
    if actually_not_null {
        Some(common_super_type)
    } else {
        None
    }
}

/// `uniquify`: makes a representative sample, i.e. (A, B, A) -> (A, B).
fn uniquify(c: TypeContext<'_>, types: &[TypeId], state_not_eq: &mut State<'_>) -> SmallVec<[TypeId; 4]> {
    let mut unique_types: SmallVec<[TypeId; 4]> = SmallVec::new();
    for &t in types {
        let is_new_unique_type = unique_types.iter().all(|&it| {
            let equals_modulo_flexibility = AbstractTypeChecker::equal_types(state_not_eq, it, t)
                && !c.is_integer_literal_type_constructor(c.type_constructor_rigid(it));
            !equals_modulo_flexibility || AbstractFlexibilityChecker::has_different_flexibility_at_depth(c, &[it, t])
        });
        if is_new_unique_type {
            unique_types.push(t);
        }
    }
    unique_types
}

/// `filterSupertypes`: leaves only supertypes, i.e. A0 is a strong supertype for A iff A != A0 && A <: A0.
fn filter_supertypes(c: TypeContext<'_>, list: &[TypeId], state_not_eq: &mut State<'_>) -> SmallVec<[TypeId; 4]> {
    let mut supertypes: SmallVec<[TypeId; 4]> = list.iter().copied().collect();
    let mut i = 0;
    while i < supertypes.len() {
        let potential_subtype = supertypes[i];
        let is_subtype = supertypes.iter().enumerate().any(|(j, &supertype)| {
            j != i
                && AbstractTypeChecker::is_subtype_of(state_not_eq, potential_subtype, supertype)
                && !AbstractFlexibilityChecker::has_different_flexibility_at_depth(c, &[potential_subtype, supertype])
        });
        if is_subtype {
            supertypes.remove(i);
        } else {
            i += 1;
        }
    }
    supertypes
}

/// `commonSuperTypeForNotNullTypes`.
fn common_super_type_for_not_null_types(c: TypeContext<'_>, types: &[TypeId], depth: i64, state_eq: &mut State<'_>, state_not_eq: &mut State<'_>) -> TypeId {
    if types.len() == 1 {
        return types[0];
    }

    let non_type_variables: SmallVec<[TypeId; 4]> = types.iter().copied().filter(|it| !is_type_variable(c, *it)).collect();
    assert!(!non_type_variables.is_empty(), "There should be at least one non-stub type to compute common supertype but there are: {:?}", types);

    // Builder inference stub types do not exist in K2 (PCLA): the partition is always empty,
    // so `commonSuperTypeForBuilderInferenceStubTypes` is never reached.
    let non_stub_types = non_type_variables;

    let unique_types = uniquify(c, &non_stub_types, state_not_eq);
    if unique_types.len() == 1 {
        return unique_types[0];
    }

    let explicit_supertypes = filter_supertypes(c, &unique_types, state_not_eq);
    if explicit_supertypes.len() == 1 {
        return explicit_supertypes[0];
    }
    if let Some(e) = find_error_type_in_supertypes(c, &explicit_supertypes, state_eq) {
        return e;
    }

    if let Some(r) = c.find_common_integer_literal_types_super_type(&explicit_supertypes) {
        return r;
    }

    find_super_type_constructors_and_intersect_result(c, &explicit_supertypes, depth, state_eq)
}

/// `RigidTypeMarker.isTypeVariable()` (= `isStubTypeForVariableInSubtypingOrCaptured`).
fn is_type_variable(c: TypeContext<'_>, t: TypeId) -> bool {
    c.is_stub_type_for_variable_in_subtyping(t) || is_captured_type_variable(c, t)
}

fn is_not_null_stub_type_for_builder_inference(c: TypeContext<'_>, t: TypeId) -> bool {
    c.is_stub_type_for_builder_inference(t) && !c.is_marked_nullable(t)
}

fn is_captured_type_variable(c: TypeContext<'_>, t: TypeId) -> bool {
    let Some(cc) = c.as_captured_type_unwrapping_dnn(t) else { return false };
    let Some(projected) = c.projection(cc).type_or_none() else { return false };
    c.as_rigid_type(projected).is_some_and(|r| c.is_stub_type_for_variable_in_subtyping(r))
}

fn find_error_type_in_supertypes(c: TypeContext<'_>, types: &[TypeId], state_eq: &mut State<'_>) -> Option<TypeId> {
    for &t in types {
        // `TypeConstructorMarker.isError()` is always false for cone types.
        if let Some(e) = collect_all_supertypes(c, t, state_eq).into_iter().find(|x| c.is_error_constructor(*x)) {
            return Some(c.to_error_type(e));
        }
    }
    None
}

fn find_super_type_constructors_and_intersect_result(c: TypeContext<'_>, types: &[TypeId], depth: i64, state_eq: &mut State<'_>) -> TypeId {
    let constructors = all_common_super_type_constructors(c, types, state_eq);
    let supertypes: SmallVec<[TypeId; 4]> = constructors.into_iter().map(|it| super_type_with_given_constructor(c, types, it, depth)).collect();
    c.intersect_types(&supertypes)
}

/// `allCommonSuperTypeConstructors`. If there is a captured type C, then nothing else is a
/// subtype of C, so its lower type cannot help here.
fn all_common_super_type_constructors(c: TypeContext<'_>, types: &[TypeId], state_eq: &mut State<'_>) -> Vec<TypeConstructor> {
    let mut result = collect_all_supertypes(c, types[0], state_eq);
    // retain all super constructors of the first type that are present in the supertypes of all other types
    for &t in &types[1..] {
        let other = collect_all_supertypes(c, t, state_eq);
        result.retain(|x| other.contains(x));
    }
    // remove all constructors that have subtype(s) with constructors from the resulting set - they are less precise
    result
        .iter()
        .copied()
        .filter(|&target| !result.iter().any(|&other| other != target && c.supertypes(other).iter().any(|it| c.type_constructor(*it) == target)))
        .collect()
}

/// `collectAllSupertypes` (insertion-ordered set of constructors).
fn collect_all_supertypes(c: TypeContext<'_>, t: TypeId, state_eq: &mut State<'_>) -> Vec<TypeConstructor> {
    let mut set: Vec<TypeConstructor> = Vec::new();
    state_eq.any_supertype(
        t,
        |it| {
            let tc = c.type_constructor_rigid(it);
            if !set.contains(&tc) {
                set.push(tc);
            }
            false
        },
        |_| SupertypesPolicy::LowerIfFlexible,
    );
    set
}

fn super_type_with_given_constructor(c: TypeContext<'_>, types: &[TypeId], constructor: TypeConstructor, depth: i64) -> TypeId {
    if c.parameters_count(constructor) == 0 {
        return create_simple_type(c, constructor, &[], false);
    }

    let mut type_checker_context = c.new_type_checker_state(false, true);

    // A <: List<Int> and A <: List<Double>, B <: List<String>: we return the less accurate
    // CS(List<Int>, List<Double>, List<String>).
    let mut corresponding_super_types: SmallVec<[TypeId; 4]> = SmallVec::new();
    for &it in types {
        corresponding_super_types.extend(AbstractTypeChecker::find_corresponding_supertypes(&mut type_checker_context, it, constructor));
    }

    let n = c.parameters_count(constructor);
    let mut arguments: SmallVec<[Projection; 4]> = SmallVec::with_capacity(n);
    for index in 0..n {
        let parameter = c.get_parameter(constructor, index);
        let mut there_is_star = false;
        let mut type_projections: SmallVec<[Projection; 4]> = SmallVec::new();
        for &it in &corresponding_super_types {
            let Some(type_argument_from_supertype) = c.get_argument_or_null(it, index) else { continue };
            // Uncapture FOR_SUBTYPING captured types created during `findCorrespondingSupertypes`.
            let type_argument = uncapture_from_subtyping(c, type_argument_from_supertype);
            match type_argument.type_or_none() {
                None => there_is_star = true,
                Some(t) if c.is_stub_type_for_variable_in_subtyping(c.lower_bound_if_flexible(t)) => {}
                Some(_) => type_projections.push(type_argument),
            }
        }

        // This is used for folding recursive types like Inv<Inv<*>> into Inv<*>
        let collapse_recursive_argument_if_possible = |argument: Projection| -> Projection {
            let Some(argument_type) = argument.type_or_none().and_then(|t| c.as_rigid_type(t)) else { return argument };
            let argument_constructor = c.type_constructor_rigid(argument_type);
            if argument.kind() == Some(Variance::Out)
                && argument_constructor == constructor
                && matches!(c.get_argument(argument_type, index), Projection::Star)
            {
                c.create_star_projection()
            } else {
                argument
            }
        };

        let argument = if there_is_star || type_projections.is_empty() || check_recursion(c, types, &type_projections, parameter) {
            c.create_star_projection()
        } else {
            collapse_recursive_argument_if_possible(calculate_argument(c, parameter, &type_projections, depth))
        };
        arguments.push(argument);
    }
    let is_extension_function = types.iter().all(|t| c.is_extension_function(*t));
    create_simple_type(c, constructor, &arguments, is_extension_function)
}

fn create_simple_type(c: TypeContext<'_>, constructor: TypeConstructor, arguments: &[Projection], is_extension_function: bool) -> TypeId {
    match constructor {
        // A class-like error lookup tag yields a class-like (error) type.
        TypeConstructor::Error(_) => c.to_error_type(constructor),
        _ => c.create_simple_type(constructor, arguments, false, is_extension_function, 0, None),
    }
}

fn uncapture_from_subtyping(c: TypeContext<'_>, type_argument: Projection) -> Projection {
    let Some(captured) = type_argument.type_or_none().and_then(|t| c.as_rigid_type(t)).and_then(|r| c.as_captured_type_unwrapping_dnn(r)) else {
        return type_argument;
    };
    if c.capture_status(captured) != CaptureStatus::ForSubtyping {
        return type_argument;
    }
    c.projection(captured)
}

/// `checkRecursion`: true in case of detected recursion in type arguments (self types like
/// `interface Some<T : Some<T>>`, see KT-38544).
fn check_recursion(c: TypeContext<'_>, original_types_for_cst: &[TypeId], type_arguments_for_super_constructor_parameter: &[Projection], parameter: TypeParamId) -> bool {
    if c.parameter_variance(parameter) == Variance::In {
        return false; // arguments for contravariant parameters are intersected, recursion should not be possible
    }

    let mut original_types_set: SmallVec<[TypeId; 4]> = SmallVec::new();
    for t in original_types_for_cst {
        let x = c.original_if_definitely_not_nullable(*t);
        if !original_types_set.contains(&x) {
            original_types_set.push(x);
        }
    }
    let mut type_arguments_type_set: SmallVec<[TypeId; 4]> = SmallVec::new();
    for a in type_arguments_for_super_constructor_parameter {
        // star projections shouldn't happen because we checked in superTypeWithGivenConstructor.
        let x = c.original_if_definitely_not_nullable(c.lower_bound_if_flexible(a.type_or_none().expect("star projection")));
        if !type_arguments_type_set.contains(&x) {
            type_arguments_type_set.push(x);
        }
    }

    if original_types_set.len() != type_arguments_type_set.len() {
        return false;
    }

    // only needed in case of captured star projections in argument types
    let mut original_type_constructor_set: Option<SmallVec<[TypeConstructor; 4]>> = None;

    for &argument_type in &type_arguments_type_set {
        if original_types_set.contains(&argument_type) {
            continue;
        }
        let mut star_projection_found = false;
        for supertype in supertypes_if_captured_star_projection(c, argument_type).unwrap_or_default() {
            let set = original_type_constructor_set.get_or_insert_with(|| type_constructors_with_expanded_star_projections(c, &original_types_set));
            if !set.contains(&c.type_constructor_rigid(c.lower_bound_if_flexible(supertype))) {
                return false;
            } else {
                star_projection_found = true;
            }
        }
        if !star_projection_found {
            return false;
        }
    }
    true
}

fn type_constructors_with_expanded_star_projections(c: TypeContext<'_>, types: &[TypeId]) -> SmallVec<[TypeConstructor; 4]> {
    let mut r = SmallVec::new();
    for &t in types {
        if is_captured_star_projection(c, t) {
            for supertype in supertypes_if_captured_star_projection(c, t).unwrap_or_default() {
                r.push(c.type_constructor_rigid(c.lower_bound_if_flexible(supertype)));
            }
        } else {
            r.push(c.type_constructor_rigid(t));
        }
    }
    r
}

fn is_captured_star_projection(c: TypeContext<'_>, t: TypeId) -> bool {
    c.as_captured_type(t).is_some_and(|cc| matches!(c.projection(cc), Projection::Star))
}

fn supertypes_if_captured_star_projection(c: TypeContext<'_>, t: TypeId) -> Option<Vec<TypeId>> {
    let cc = c.as_captured_type(t)?;
    if matches!(c.projection(cc), Projection::Star) {
        Some(c.supertypes(TypeConstructor::Captured(cc)).into_owned())
    } else {
        None
    }
}

/// `calculateArgument` (no star projections in arguments).
fn calculate_argument(c: TypeContext<'_>, parameter: TypeParamId, arguments: &[Projection], depth: i64) -> Projection {
    if depth > 0 {
        return c.create_star_projection();
    }
    let param_variance = c.parameter_variance(parameter);

    // Inv<A>, Inv<A> = Inv<A>
    if param_variance == Variance::Invariant && arguments.iter().all(|a| a.kind() == Some(Variance::Invariant)) {
        let first = arguments[0];
        if arguments.iter().all(|a| a.type_or_none() == first.type_or_none()) {
            return first;
        }
    }

    let as_out = if param_variance != Variance::Invariant {
        param_variance == Variance::Out
    } else {
        let there_is_out = arguments.iter().any(|a| a.kind() == Some(Variance::Out));
        let there_is_in = arguments.iter().any(|a| a.kind() == Some(Variance::In));
        if there_is_out {
            if there_is_in {
                // CS(Inv<out X>, Inv<in Y>) = Inv<*>
                return c.create_star_projection();
            }
            true
        } else {
            !there_is_in
        }
    };

    // CS(Out<X>, Out<Y>) = Out<CS(X, Y)>
    // CS(In<X>, In<Y>) = In<X & Y>
    // CS(Inv<X>, Inv<Y>) = Inv<X> if X == Y (stub types not equal), Inv<CS(X, Y)> if CS(X, Y) == X == Y
    //                      with stub types equal (ImprovedVarianceInCst), Inv<out CS(X, Y)> otherwise
    let argument_types: SmallVec<[TypeId; 4]> = arguments.iter().map(|a| a.type_or_none().unwrap()).collect();
    if as_out {
        let parameter_is_not_inv = param_variance != Variance::Invariant;
        if parameter_is_not_inv {
            return Projection::Invariant(common_super_type_at(c, &argument_types, depth + 1, false));
        }

        let equal_to_each_other_type = arguments.iter().find(|potential| {
            arguments.iter().all(|it| AbstractTypeChecker::equal_types_ctx(c, it.type_or_none().unwrap(), potential.type_or_none().unwrap(), false, false))
        });

        match equal_to_each_other_type {
            None => {
                let cst = common_super_type_at(c, &argument_types, depth + 1, false);
                let variance = if c.supports_improved_variance_in_cst()
                    && argument_types.iter().all(|it| AbstractTypeChecker::equal_types_ctx(c, *it, cst, true, false))
                {
                    Variance::Invariant
                } else {
                    Variance::Out
                };
                c.create_type_argument(cst, variance)
            }
            Some(e) => {
                let there_is_not_inv = arguments.iter().any(|a| a.kind() != Some(Variance::Invariant));
                c.create_type_argument(e.type_or_none().unwrap(), if there_is_not_inv { Variance::Out } else { Variance::Invariant })
            }
        }
    } else {
        let t = c.intersect_types(&argument_types);
        if param_variance != Variance::Invariant {
            Projection::Invariant(t)
        } else {
            c.create_type_argument(t, Variance::In)
        }
    }
}
