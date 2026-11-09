//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/InferenceUtils.kt
//! and the top-level functions of
//! compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/VariableFixationFinder.kt
//! (`isProperTypeForFixation`, `extractProjectionsForAllCapturedTypes`, `containsTypeVariable`)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use smallvec::SmallVec;

use ktrs_sema::typesystem::substitution::ConeTypeSubstitutorByTypeConstructor;
use ktrs_sema::typesystem::{TypeConstructor, TypeContext};
use ktrs_sema::types::{TypeId, TypeParamId, TypeVarId};

use crate::inference::model::storage::MutableConstraintStorage;

/// `ConstraintStorage.buildCurrentSubstitutor(context, additionalBindings)`.
pub fn build_current_substitutor(storage: &MutableConstraintStorage, additional_bindings: &[(TypeVarId, TypeId)]) -> ConeTypeSubstitutorByTypeConstructor {
    let mut map: Vec<(TypeConstructor, TypeId)> = Vec::with_capacity(storage.fixed_type_variables.len() + additional_bindings.len());
    for (v, t) in storage.fixed_type_variables.iter() {
        map.push((TypeConstructor::TypeVariable(*v), *t));
    }
    for (v, t) in additional_bindings {
        put(&mut map, TypeConstructor::TypeVariable(*v), *t);
    }
    ConeTypeSubstitutorByTypeConstructor::new(map, false)
}

/// `Map.plus` semantics: later entries replace earlier ones with the same key.
fn put(map: &mut Vec<(TypeConstructor, TypeId)>, k: TypeConstructor, v: TypeId) {
    match map.iter_mut().find(|(x, _)| *x == k) {
        Some(e) => e.1 = v,
        None => map.push((k, v)),
    }
}

/// `ConstraintStorage.buildAbstractResultingSubstitutor(context, transformTypeVariablesToErrorTypes)`.
/// `None` is `createEmptySubstitutor()` (no type variables at all).
pub fn build_abstract_resulting_substitutor(
    ctx: TypeContext<'_>,
    storage: &MutableConstraintStorage,
    transform_type_variables_to_error_types: bool,
) -> Option<ConeTypeSubstitutorByTypeConstructor> {
    if storage.all_type_variables.is_empty() {
        return None;
    }
    let mut map: Vec<(TypeConstructor, TypeId)> = storage.fixed_type_variables.iter().map(|(v, t)| (TypeConstructor::TypeVariable(*v), *t)).collect();
    for v in storage.not_fixed_type_variables.keys() {
        let c = TypeConstructor::TypeVariable(*v);
        let t = if transform_type_variables_to_error_types { ctx.create_uninferred_type(c) } else { ctx.type_variable_default_type(*v) };
        put(&mut map, c, t);
    }
    Some(ConeTypeSubstitutorByTypeConstructor::new(map, false))
}

/// `ConstraintStorage.buildNotFixedVariablesToNonSubtypableTypesSubstitutor(context)`.
pub fn build_not_fixed_variables_to_non_subtypable_types_substitutor(ctx: TypeContext<'_>, storage: &MutableConstraintStorage) -> ConeTypeSubstitutorByTypeConstructor {
    let map = storage
        .not_fixed_type_variables
        .keys()
        .map(|v| (TypeConstructor::TypeVariable(*v), ctx.create_stub_type_for_type_variables_in_subtyping(*v)))
        .collect();
    ConeTypeSubstitutorByTypeConstructor::new(map, false)
}

/// `TypeConstructorMarker.hasRecursionCapturedTypes()`.
pub fn has_recursion_captured_types(ctx: TypeContext<'_>, c: TypeConstructor) -> bool {
    let has_recursive_supertypes = |c: TypeConstructor| ctx.supertypes(c).iter().any(|s| has_recursion_captured_types(ctx, ctx.type_constructor(*s)));
    match c {
        TypeConstructor::Intersection(_) => has_recursive_supertypes(c),
        TypeConstructor::Captured(_) => ctx.supertypes(c).iter().any(|s| has_as_argument(ctx, *s, c)),
        _ => false,
    }
}

fn has_as_argument(ctx: TypeContext<'_>, t: TypeId, constructor: TypeConstructor) -> bool {
    let tc = ctx.type_constructor(t);
    if ctx.is_intersection(tc) {
        return ctx.supertypes(tc).iter().any(|s| has_as_argument(ctx, *s, constructor));
    }
    t.type_arguments().iter().any(|a| a.type_or_none().is_some_and(|x| ctx.type_constructor(x) == constructor))
}

/// `TypeConstructorMarker.hasRecursiveTypeParametersWithGivenSelfType()`.
pub fn has_recursive_type_parameters_with_given_self_type(ctx: TypeContext<'_>, c: TypeConstructor) -> bool {
    if ctx.get_parameters(c).iter().any(|p| ctx.has_recursive_bounds(*p, Some(c))) {
        return true;
    }
    // isK2
    if matches!(c, TypeConstructor::Captured(_) | TypeConstructor::Intersection(_)) {
        return ctx.supertypes(c).iter().any(|s| has_recursive_type_parameters_with_given_self_type(ctx, ctx.type_constructor(*s)));
    }
    false
}

/// `TypeConstructorMarker.isRecursiveTypeParameter()`.
pub fn is_recursive_type_parameter(ctx: TypeContext<'_>, c: TypeConstructor) -> bool {
    ctx.get_type_parameter_classifier(c).is_some_and(|p| ctx.has_recursive_bounds(p, None))
}

/// `KotlinTypeMarker.extractTypeForGivenRecursiveTypeParameter(typeParameter)`.
pub fn extract_type_for_given_recursive_type_parameter(ctx: TypeContext<'_>, t: TypeId, type_parameter: TypeParamId) -> Option<TypeId> {
    for argument in t.type_arguments() {
        let Some(argument_type) = argument.type_or_none() else { continue };
        let type_constructor = ctx.type_constructor(argument_type);
        if let TypeConstructor::TypeVariable(v) = type_constructor {
            if ctx.type_variable_type_parameter(v) == Some(type_parameter) && ctx.has_recursive_bounds(type_parameter, Some(ctx.type_constructor(t))) {
                return Some(t);
            }
        }
        if let Some(r) = extract_type_for_given_recursive_type_parameter(ctx, argument_type, type_parameter) {
            return Some(r);
        }
    }
    None
}

/// `KotlinTypeMarker.extractAllContainingTypeVariables()` (insertion ordered set).
pub fn extract_all_containing_type_variables(ctx: TypeContext<'_>, t: TypeId) -> SmallVec<[TypeVarId; 4]> {
    let mut result: SmallVec<[TypeVarId; 4]> = SmallVec::new();
    extract_all_containing_type_variables_no_capture_type_processing(ctx, t, &mut result);
    for projection_type in extract_projections_for_all_captured_types(ctx, t) {
        extract_all_containing_type_variables_no_capture_type_processing(ctx, projection_type, &mut result);
    }
    result
}

fn extract_all_containing_type_variables_no_capture_type_processing(ctx: TypeContext<'_>, t: TypeId, result: &mut SmallVec<[TypeVarId; 4]>) {
    ctx.contains(t, &mut |nested| {
        if let TypeConstructor::TypeVariable(v) = ctx.unwrap_stub_type_variable_constructor(ctx.non_class_type_constructor(nested)) {
            if !result.contains(&v) {
                result.push(v);
            }
        }
        false
    });
}

/// `KotlinTypeMarker.isProperTypeForFixation(notFixedTypeVariables, isProper)`: `false` for
/// top-level not fixed type variables (unless semi-fixation to other type variables is allowed).
pub fn is_proper_type_for_fixation(
    ctx: TypeContext<'_>,
    t: TypeId,
    allow_semi_fixation_to_other_type_variables: bool,
    is_not_fixed: impl Fn(TypeVarId) -> bool,
    mut is_proper: impl FnMut(TypeId) -> bool,
) -> bool {
    // We don't allow fixing T into any top-level TV type, like T := F or T := F & Any
    // Even if F is considered as a proper by `isProper` (e.g., it belongs to an outer CS)
    // But at the same time, we don't forbid fixing into T := MutableList<F>
    // Exception: semi-fixing to other type variables is allowed during overload resolution by lambda return type
    if !allow_semi_fixation_to_other_type_variables {
        if let TypeConstructor::TypeVariable(v) = ctx.non_class_type_constructor(t) {
            if is_not_fixed(v) {
                return false;
            }
        }
    }
    is_proper(t) && extract_projections_for_all_captured_types(ctx, t).into_iter().all(is_proper)
}

/// `KotlinTypeMarker.extractProjectionsForAllCapturedTypes()` (insertion ordered set).
pub fn extract_projections_for_all_captured_types(ctx: TypeContext<'_>, t: TypeId) -> SmallVec<[TypeId; 2]> {
    let mut result = SmallVec::new();
    extract_projections_for_all_captured_types_internal(ctx, t, &mut result);
    result
}

fn extract_projections_for_all_captured_types_internal(ctx: TypeContext<'_>, t: TypeId, result: &mut SmallVec<[TypeId; 2]>) {
    if ctx.is_flexible(t) {
        extract_projections_for_all_captured_types_internal(ctx, ctx.lower_bound(t), result);
        if !ctx.is_trivially_flexible(t) {
            extract_projections_for_all_captured_types_internal(ctx, ctx.upper_bound(t), result);
        }
        return;
    }
    let simple_base_type = ctx.rigid_as_captured_type_unwrapping_dnn(t);
    let projection_type = match simple_base_type {
        Some(cc) => {
            let Some(argument_type) = ctx.projection(cc).type_or_none() else { return };
            if result.contains(&argument_type) {
                return;
            }
            result.push(argument_type);
            argument_type
        }
        None => t,
    };
    let arguments_count = ctx.arguments_count(projection_type);
    for i in 0..arguments_count {
        let Some(argument_type) = ctx.get_argument(projection_type, i).type_or_none() else { continue };
        extract_projections_for_all_captured_types_internal(ctx, argument_type, result);
    }
}

/// `KotlinTypeMarker.containsTypeVariable(typeVariable)`.
pub fn contains_type_variable(ctx: TypeContext<'_>, t: TypeId, type_variable: TypeVarId) -> bool {
    let target = TypeConstructor::TypeVariable(type_variable);
    if ctx.contains(t, &mut |x| ctx.unwrap_stub_type_variable_constructor(ctx.non_class_type_constructor(x)) == target) {
        return true;
    }
    extract_projections_for_all_captured_types(ctx, t)
        .into_iter()
        .any(|p| ctx.contains(p, &mut |x| ctx.unwrap_stub_type_variable_constructor(ctx.type_constructor(x)) == target))
}

/// The type variable of a type constructor (`as? TypeVariableTypeConstructorMarker`).
#[inline]
pub fn as_type_variable(c: TypeConstructor) -> Option<TypeVarId> {
    match c {
        TypeConstructor::TypeVariable(v) => Some(v),
        _ => None,
    }
}
