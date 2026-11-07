//! Port of core/compiler.common/src/org/jetbrains/kotlin/resolve/checkers/EmptyIntersectionTypeChecker.kt
//! and core/compiler.common/src/org/jetbrains/kotlin/types/EmptyIntersectionTypeKind.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use smallvec::SmallVec;

use crate::types::TypeId;

use super::checker::AbstractTypeChecker;
use super::context::TypeContext;
use super::env::LanguageFeature;

/// `EmptyIntersectionTypeKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EmptyIntersectionTypeKind {
    MultipleClasses,
    FinalClassAndInterface,
}

impl EmptyIntersectionTypeKind {
    pub fn description(self) -> &'static str {
        match self {
            EmptyIntersectionTypeKind::MultipleClasses => "multiple incompatible classes",
            EmptyIntersectionTypeKind::FinalClassAndInterface => "final class and interface",
        }
    }

    pub fn is_definitely_empty(self) -> bool {
        matches!(self, EmptyIntersectionTypeKind::MultipleClasses)
    }

    /// `EmptyIntersectionTypeKind.isError(settings)` (InferenceUtils.kt).
    pub fn is_error(self, ctx: TypeContext<'_>) -> bool {
        self.is_definitely_empty() && ctx.supports(LanguageFeature::ForbidInferringTypeVariablesIntoEmptyIntersection)
    }
}

/// `EmptyIntersectionTypeInfo`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct EmptyIntersectionTypeInfo {
    pub kind: EmptyIntersectionTypeKind,
    pub casing_types: SmallVec<[TypeId; 2]>,
}

/// `computeEmptyIntersectionTypeKind(types)` (`EmptyIntersectionTypeChecker.computeEmptyIntersectionEmptiness`).
pub fn compute_empty_intersection_type_kind(c: TypeContext<'_>, types: &[TypeId]) -> Option<EmptyIntersectionTypeInfo> {
    if types.is_empty() {
        return None;
    }
    let mut possible_empty_intersection_type_info = None;

    for i in 0..types.len() {
        let first_type = types[i];
        if !may_cause_empty_intersection(c, first_type) {
            continue;
        }
        let mut first_substituted_type: Option<TypeId> = None;

        for &second_type in &types[i + 1..] {
            if !may_cause_empty_intersection(c, second_type) {
                continue;
            }
            let second_substituted_type = c.erase_containing_type_parameters(second_type);
            let first_substituted = *first_substituted_type.get_or_insert_with(|| c.erase_containing_type_parameters(first_type));

            if !may_cause_empty_intersection(c, second_substituted_type) && !may_cause_empty_intersection(c, first_substituted) {
                continue;
            }

            let Some(type_info) = compute_by_having_common_subtype(c, first_substituted, second_substituted_type) else { continue };

            if type_info.kind.is_definitely_empty() {
                return Some(type_info);
            }
            possible_empty_intersection_type_info = Some(type_info);
        }
    }
    possible_empty_intersection_type_info
}

fn compute_by_having_common_subtype(c: TypeContext<'_>, first: TypeId, second: TypeId) -> Option<EmptyIntersectionTypeInfo> {
    let extract_intersection_components_if_needed = |t: TypeId, out: &mut SmallVec<[TypeId; 4]>| {
        let tc = c.type_constructor(t);
        if c.is_intersection(tc) {
            out.extend(c.supertypes(tc).iter().copied());
        } else {
            out.push(t);
        }
    };
    let mut expanded_types: SmallVec<[TypeId; 4]> = SmallVec::new();
    extract_intersection_components_if_needed(first, &mut expanded_types);
    extract_intersection_components_if_needed(second, &mut expanded_types);

    let mut type_checker_state = None;
    let mut possible_empty_intersection_kind = None;

    for i in 0..expanded_types.len() {
        let first_type = c.with_nullability(expanded_types[i], false);
        let first_type_constructor = c.type_constructor(first_type);

        if !may_cause_empty_intersection(c, first_type) {
            continue;
        }

        for &second in &expanded_types[i + 1..] {
            let second_type = c.with_nullability(second, false);
            let second_type_constructor = c.type_constructor(second_type);

            if !may_cause_empty_intersection(c, second_type) || c.are_equal_type_constructors(first_type_constructor, second_type_constructor) {
                continue;
            }
            let state = type_checker_state.get_or_insert_with(|| c.new_type_checker_state(true, true));
            let related = !AbstractTypeChecker::find_corresponding_supertypes(state, c.lower_bound_if_flexible(first_type), second_type_constructor)
                .is_empty()
                || !AbstractTypeChecker::find_corresponding_supertypes(state, c.lower_bound_if_flexible(second_type), first_type_constructor)
                    .is_empty();
            if related {
                continue;
            }
            if !c.is_interface(first_type_constructor) && !c.is_interface(second_type_constructor) {
                // Two classes can't have a common subtype if neither is a subtype of another
                return Some(EmptyIntersectionTypeInfo {
                    kind: EmptyIntersectionTypeKind::MultipleClasses,
                    casing_types: smallvec::smallvec![first_type, second_type],
                });
            }
            if c.is_final_class_constructor(first_type_constructor) || c.is_final_class_constructor(second_type_constructor) {
                // don't have incompatible supertypes so can have a common subtype only if all types are interfaces
                possible_empty_intersection_kind = Some(EmptyIntersectionTypeInfo {
                    kind: EmptyIntersectionTypeKind::FinalClassAndInterface,
                    casing_types: smallvec::smallvec![first_type, second_type],
                });
            }
        }
    }
    possible_empty_intersection_kind
}

fn may_cause_empty_intersection(c: TypeContext<'_>, t: TypeId) -> bool {
    if c.is_stub_type(c.lower_bound_if_flexible(t)) || c.is_error(t) {
        return false;
    }
    let tc = c.type_constructor(t);
    if !c.is_class_type_constructor(tc) && !c.is_type_parameter_type_constructor(tc) {
        return false;
    }
    // Even two interfaces may be an empty intersection type:
    // interface Inv<K>
    // interface B : Inv<Int>
    // `Inv<String> & B` or `Inv<String> & Inv<Int>` are empty
    // So we don't filter out interfaces here
    !c.is_any_constructor(tc) && !c.is_nothing_constructor(tc)
}
