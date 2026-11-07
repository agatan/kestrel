//! Port of core/compiler.common/src/org/jetbrains/kotlin/types/AbstractStrictEqualityTypeChecker.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use crate::types::TypeId;

use super::context::TypeContext;
use super::type_utils::flexible_bounds;

/// `AbstractStrictEqualityTypeChecker.strictEqualTypes`.
///
/// - `String!` != `String`
/// - `A<String!>` != `A<String>`
/// - `A<in Nothing>` != `A<out Any?>`
/// - `A<*>` != `A<out Any?>`
///
/// Different error types are not equal even if errorTypeEqualToAnything is true.
pub fn strict_equal_types(ctx: TypeContext<'_>, a: TypeId, b: TypeId) -> bool {
    strict_equal_types_internal(ctx, a, b)
}

fn strict_equal_types_internal(ctx: TypeContext<'_>, a: TypeId, b: TypeId) -> bool {
    if a == b {
        return true;
    }
    let simple_a = ctx.as_rigid_type(a);
    let simple_b = ctx.as_rigid_type(b);
    if let (Some(sa), Some(sb)) = (simple_a, simple_b) {
        return strict_equal_rigid_types(ctx, sa, sb);
    }
    if let (Some((la, ua)), Some((lb, ub))) = (flexible_bounds(a), flexible_bounds(b)) {
        return strict_equal_rigid_types(ctx, la, lb) && strict_equal_rigid_types(ctx, ua, ub);
    }
    false
}

fn strict_equal_rigid_types(ctx: TypeContext<'_>, a: TypeId, b: TypeId) -> bool {
    if ctx.arguments_count(a) != ctx.arguments_count(b)
        || ctx.is_marked_nullable(a) != ctx.is_marked_nullable(b)
        || ctx.as_definitely_not_null_type(a).is_some() != ctx.as_definitely_not_null_type(b).is_some()
        || !ctx.are_equal_type_constructors(ctx.type_constructor_rigid(a), ctx.type_constructor_rigid(b))
    {
        return false;
    }
    if ctx.identical_arguments(a, b) {
        return true;
    }
    for i in 0..ctx.arguments_count(a) {
        let a_arg = ctx.get_argument(a, i);
        let b_arg = ctx.get_argument(b, i);
        match (a_arg.type_or_none(), b_arg.type_or_none()) {
            (None, None) => {}
            (Some(at), Some(bt)) => {
                if ctx.projection_variance(a_arg) != ctx.projection_variance(b_arg) {
                    return false;
                }
                if !strict_equal_types_internal(ctx, at, bt) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}
