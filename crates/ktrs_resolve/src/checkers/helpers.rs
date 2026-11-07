//! Shared helpers of checkers.
//!
//! Ports of helpers from compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/FirHelpers.kt and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! types/TypeUtils.kt (`canHaveSubtypesAccordingToK1`) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, Modality};
use ktrs_sema::symbols::{status_flags, ClassSymbol};
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::{Projection, TypeId, Variance};

use super::context::CheckerContext;

/// `ConeKotlinType.fullyExpandedType(session)`.
pub fn fully_expanded(ctx: &CheckerContext<'_>, t: TypeId) -> TypeId {
    ctx.with_types(|c| c.fully_expanded_type(t))
}

/// `ConeKotlinType.toClassSymbol(session)` (regular classes and anonymous objects, after type
/// alias expansion).
pub fn class_symbol(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ClassSymbol> {
    let id = fully_expanded(ctx, t).lower_bound_if_flexible().class_id()?;
    let sym = ctx.r.class_like(ctx.session, id)?;
    match sym.data().like {
        ktrs_sema::symbols::ClassLikeKind::TypeAlias => None,
        _ => Some(sym),
    }
}

/// `AbstractTypeChecker.isSubtypeOf(session.typeContext, sub, sup)` (stub types equal to
/// anything, the default).
pub fn is_subtype_of(ctx: &CheckerContext<'_>, sub: TypeId, sup: TypeId) -> bool {
    ctx.with_types(|c: TypeContext<'_>| AbstractTypeChecker::is_subtype_of_ctx(c, sub, sup, true))
}

/// `ConeKotlinType.canHaveSubtypesAccordingToK1(session)`.
pub fn can_have_subtypes_according_to_k1(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let expanded = fully_expanded(ctx, t);
    if expanded.is_marked_nullable() {
        return true;
    }
    let Some(class) = class_symbol(ctx, expanded) else { return true };
    let status = ctx.r.class_status(class);
    if ctx.r.class_kind(class) == Some(ClassKind::EnumClass) || status.has(status_flags::EXPECT) || status.modality != Modality::Final {
        return true;
    }
    let params = &class.data().type_parameters;
    for (idx, p) in expanded.type_arguments().iter().enumerate() {
        let Some(param) = params.get(idx).copied() else { break };
        let (argument, variance) = match *p {
            Projection::Star => return true,
            Projection::Invariant(t) | Projection::Conflicting(t) => (t, Variance::Invariant),
            Projection::In(t) => (t, Variance::In),
            Projection::Out(t) => (t, Variance::Out),
        };
        let can = match (variance, param.variance()) {
            (Variance::Out, _) | (Variance::Invariant, Variance::Out) => can_have_subtypes_according_to_k1(ctx, argument),
            (Variance::In, _) | (Variance::Invariant, Variance::In) => has_supertypes_below_parameter_bounds(ctx, argument, param),
            (Variance::Invariant, Variance::Invariant) => {
                can_have_subtypes_according_to_k1(ctx, argument) || has_supertypes_below_parameter_bounds(ctx, argument, param)
            }
        };
        if can {
            return true;
        }
    }
    false
}

/// `hasSupertypesBelowParameterBoundsAccordingToK1`.
fn has_supertypes_below_parameter_bounds(ctx: &CheckerContext<'_>, t: TypeId, param: ktrs_sema::types::TypeParamId) -> bool {
    let bounds = ctx.with_types(|c| c.get_upper_bounds(param));
    bounds.iter().any(|b| t != *b && is_subtype_of(ctx, t, *b))
}

/// `FirExpression.toResolvedCallableSymbol()`: the callable a resolved access or call refers to
/// (smart casts unwrapped).
pub fn resolved_callable(e: &super::context::ExprNode<'_>) -> Option<ktrs_sema::symbols::CallableSymbol> {
    use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol};
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. }
        | ExprKind::Call { callee, .. }
        | ExprKind::ComponentCall { callee, .. }
        | ExprKind::CallableReference { callee, .. }
        | ExprKind::DelegatedConstructorCall { callee, .. } => callee,
        ExprKind::SmartCast { original, .. } => return resolved_callable(&e.at(*original)),
        _ => return None,
    };
    match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } | Reference::ResolvedError { symbol: ResolvedSymbol::Callable(c), .. } => Some(*c),
        _ => None,
    }
}

/// `unwrapSmartcastExpression()`.
pub fn unwrap_smartcast<'a>(e: super::context::ExprNode<'a>) -> super::context::ExprNode<'a> {
    match &e.expr.kind {
        ktrs_sema::hir::ExprKind::SmartCast { original, .. } => unwrap_smartcast(e.at(*original)),
        _ => e,
    }
}

/// `FirExpression.isNullLiteral`.
pub fn is_null_literal(e: &super::context::ExprNode<'_>) -> bool {
    matches!(e.expr.kind, ktrs_sema::hir::ExprKind::Literal { kind: ktrs_sema::hir::LiteralKind::Null, .. })
}
