//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/ConeTypeIntersector.kt
//! and ConeIntegerLiteralIntersector.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.

use smallvec::SmallVec;

use crate::types::{TypeId, TypeKind};

use super::checker::AbstractTypeChecker;
use super::context::TypeContext;
use super::env::LanguageFeature;
use super::integer_literals;
use super::type_utils::{self as tu, flexible_bounds};

/// `ConeTypeIntersector.intersectTypes(context, types, upperBoundForApproximation)`.
pub fn intersect_types(ctx: TypeContext<'_>, types: &[TypeId], upper_bound_for_approximation: Option<TypeId>) -> TypeId {
    match types.len() {
        0 => panic!("Expected some types"),
        1 => return types[0],
        _ => {}
    }

    let mut input_types: SmallVec<[TypeId; 4]> = SmallVec::new();
    for &input_type in types {
        match input_type.kind() {
            TypeKind::Intersection { types: inner, .. } => input_types.extend(inner.iter().copied()),
            _ => input_types.push(input_type),
        }
    }

    // Note: we aren't sure how to intersect raw & dynamic types properly (see KT-55762)
    if input_types.iter().any(|t| flexible_bounds(*t).is_some()) && !input_types.iter().any(|t| tu::is_raw(*t) || tu::is_dynamic(*t)) {
        // (A..B) & C = (A & C)..(B & C)
        let lowers: SmallVec<[TypeId; 4]> = input_types.iter().map(|t| t.lower_bound_if_flexible()).collect();
        let uppers: SmallVec<[TypeId; 4]> = input_types.iter().map(|t| t.upper_bound_if_flexible()).collect();
        let lower_bound = intersect_types(ctx, &lowers, upper_bound_for_approximation);
        let upper_bound = intersect_types(ctx, &uppers, upper_bound_for_approximation);
        // Special case - if C is `Nothing?`, then the result is `Nothing!`; but if it is non-null,
        // then this code is unreachable, so it's more useful to do resolution/diagnostics
        // under the assumption that it is purely nullable.
        return if tu::is_nothing(lower_bound) { upper_bound } else { ctx.cone_flexible_or_simple_type(lower_bound, upper_bound, false) };
    }

    let is_result_not_nullable = input_types.iter().any(|t| !ctx.can_be_null(*t, true));
    // `mapTo(LinkedHashSet())`
    let mut result_list: SmallVec<[TypeId; 4]> = SmallVec::new();
    for &t in &input_types {
        let x = if is_result_not_nullable { ctx.make_cone_type_definitely_not_null_or_not_null(t, false, false) } else { t };
        if !result_list.contains(&x) {
            result_list.push(x);
        }
    }
    if result_list.len() == 1 {
        return result_list[0];
    }

    // Drop types like A from (A & B) where B <: A, unless they came from different sources.
    remove_if_non_single_error_or_in_relation(ctx, &mut result_list, |candidate, other| is_strict_subtype_of(ctx, other, candidate));
    assert!(!result_list.is_empty(), "no types left after removing strict supertypes: {:?}", input_types);

    if let Some(r) = integer_literals::find_common_intersection_type(&result_list) {
        return r;
    }

    remove_if_non_single_error_or_in_relation(ctx, &mut result_list, |candidate, other| {
        AbstractTypeChecker::equal_types_ctx(ctx, candidate, other, true, false)
    });
    assert!(!result_list.is_empty(), "no types left after removing equal types: {:?}", input_types);

    if result_list.len() == 1 {
        return result_list[0];
    }
    tu::new_intersection(result_list, upper_bound_for_approximation)
}

/// `removeIfNonSingleErrorOrInRelation`: iterates with removal, so later candidates are
/// compared against the already-filtered collection, exactly like the upstream iterator.
fn remove_if_non_single_error_or_in_relation(ctx: TypeContext<'_>, list: &mut SmallVec<[TypeId; 4]>, mut predicate: impl FnMut(TypeId, TypeId) -> bool) {
    let check_recursive = ctx.supports(LanguageFeature::ChangedIntersectionWithRecursiveCapturedType);
    // We skip captured types with recursive supertypes because they can lead to infinite recursion
    // through AbstractTypeChecker.isSubtypeOfForSingleClassifierType calling intersectTypes (KT-82633).
    let should_be_skipped = |t: TypeId| -> bool {
        if !check_recursive {
            return false;
        }
        let simple = tu::unwrap_to_simple_type_using_lower_bound(t);
        let TypeKind::Captured { constructor, .. } = *simple.kind() else { return false };
        constructor.data().supertypes.get().is_some_and(|supers| {
            supers.iter().any(|super_type| {
                super_type.type_arguments().iter().any(|a| {
                    a.type_or_none().is_some_and(|x| tu::unwrap_to_simple_type_using_lower_bound(tu::unwrap_to_simple_type_using_lower_bound(x)) == simple)
                })
            })
        })
    };

    let mut i = 0;
    while i < list.len() {
        let candidate = list[i];
        let remove = (candidate.is_error() && list.len() > 1)
            || (!should_be_skipped(candidate)
                && list.iter().enumerate().any(|(j, &other)| j != i && !should_be_skipped(other) && predicate(candidate, other)));
        if remove {
            list.remove(i);
        } else {
            i += 1;
        }
    }
}

fn is_strict_subtype_of(ctx: TypeContext<'_>, t: TypeId, supertype: TypeId) -> bool {
    AbstractTypeChecker::is_subtype_of_ctx(ctx, t, supertype, true) && !AbstractTypeChecker::is_subtype_of_ctx(ctx, supertype, t, true)
}
