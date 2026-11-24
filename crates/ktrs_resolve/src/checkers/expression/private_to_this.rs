//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirPrivateToThisAccessChecker.kt and compiler/fir/semantics/src/org/jetbrains/kotlin/fir/
//! PrivateToThisUtils.kt (`getSymbolAndQualifierIfInvisibleAccess`, `isPrivateToThis`,
//! `contradictsWith`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! A private member of a class with variant type parameters whose signature uses them against
//! their variance is private to `this`: it may only be used on the `this` of its own class.

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol, ThisOwner, Visibility};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol};
use ktrs_sema::types::{Projection, TypeId, TypeKind, Variance};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, ForbidPrivateToThisUnboundCallableReferences};
use crate::checkers::helpers::unwrap_smartcast;

/// `FirPrivateToThisAccessChecker`.
pub fn private_to_this_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some((symbol, unbound_reference)) = symbol_if_invisible_access(ctx, e) else { return };
    let factory = if !unbound_reference || supports(ctx.language(), ForbidPrivateToThisUnboundCallableReferences) {
        "INVISIBLE_REFERENCE"
    } else {
        "INVISIBLE_REFERENCE_WARNING"
    };
    let class = symbol.data().id.class;
    reporter.report(
        e.expr.source,
        factory,
        vec![
            crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(symbol)),
            crate::checkers::renderers::visibility(Visibility::PrivateToThis).to_string(),
            crate::checkers::symbol_renderer::name_of_declaration_or_file(class),
        ],
    );
}

/// `getSymbolAndQualifierIfInvisibleAccess`: the accessed symbol, and whether the access is an
/// unbound callable reference (`A<T>::member`, whose qualifier stands for the dispatch receiver).
fn symbol_if_invisible_access(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> Option<(CallableSymbol, bool)> {
    let (callee, explicit_receiver, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, explicit_receiver, resolved, .. } | ExprKind::Call { callee, explicit_receiver, resolved, .. } => (callee, *explicit_receiver, resolved),
        ExprKind::CallableReference { callee, explicit_receiver, resolved, .. } => (callee, *explicit_receiver, resolved),
        ExprKind::ComponentCall { callee, resolved, .. } => (callee, None, resolved),
        _ => return None,
    };
    let symbol = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
        // `toResolvedCallableSymbol(discardErrorReference = true)`.
        Reference::ResolvedError(_) => return None,
        _ => return None,
    };
    let dispatch_receiver = resolved.as_ref().and_then(|r| r.dispatch_receiver);
    let unbound_reference = matches!(e.expr.kind, ExprKind::CallableReference { .. })
        && explicit_receiver.is_some_and(|r| matches!(unwrap_smartcast(e.at(r)).expr.kind, ExprKind::ResolvedQualifier(_)));
    if dispatch_receiver.is_none() && !unbound_reference {
        return None;
    }
    if crate::visibility::callable_visibility(ctx.r, symbol) != Visibility::Private {
        return None;
    }
    let containing_class = crate::member_scopes::containing_class_lookup_tag(symbol).and_then(|id| ctx.r.class_like(ctx.session, id))?;
    if !is_private_to_this(ctx, crate::member_scopes::unwrap_fake_overrides(symbol), containing_class) {
        return None;
    }
    let invisible = match dispatch_receiver.map(|r| unwrap_smartcast(e.at(r))) {
        Some(receiver) => match &receiver.expr.kind {
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(this), .. } => this.bound != Some(ThisOwner::Class(containing_class)),
            _ => true,
        },
        None => true,
    };
    invisible.then_some((symbol, unbound_reference))
}

/// `isPrivateToThis`.
fn is_private_to_this(ctx: &CheckerContext<'_>, symbol: CallableSymbol, class: ClassSymbol) -> bool {
    // KT-68636: the generated `copy` of a data class is never private to this.
    if crate::checkers::expression::data_class_copy::is_data_class_copy_of(ctx, symbol, class) {
        return false;
    }
    is_private_to_this_by_signature(ctx.r, ctx.session, symbol, class)
}

/// `isPrivateToThis` of a symbol that is no data class `copy`: a member of a class with variant
/// type parameters whose signature uses them against their variance.
pub(crate) fn is_private_to_this_by_signature(r: &crate::session::Resolver, session: ktrs_sema::symbols::SessionId, symbol: CallableSymbol, class: ClassSymbol) -> bool {
    if symbol.kind() == CallableKind::Constructor {
        return false;
    }
    if class.data().type_parameters.iter().all(|p| p.variance() == Variance::Invariant) {
        return false;
    }
    let ctx = (r, session);
    let signature = crate::calls::symbol_utils::signature(symbol);
    if signature.receiver.is_some_and(|t| contradicts_with(ctx, t, Variance::In)) {
        return true;
    }
    let is_var = symbol.kind() == CallableKind::Property && crate::calls::symbol_utils::status(symbol).has(ktrs_sema::symbols::status_flags::IS_VAR);
    let return_position = if is_var { Variance::Invariant } else { Variance::Out };
    if symbol.data().return_type.get().is_some_and(|t| contradicts_with(ctx, *t, return_position)) {
        return true;
    }
    if symbol.kind() != CallableKind::Property && signature.value_parameters.iter().any(|p| contradicts_with(ctx, p.ty, Variance::In)) {
        return true;
    }
    signature.context_parameters.iter().any(|p| contradicts_with(ctx, p.ty, Variance::In))
}

/// `Variance.allowsPosition`.
fn allows_position(variance: Variance, position: Variance) -> bool {
    match position {
        Variance::In => variance != Variance::Out,
        Variance::Out => variance != Variance::In,
        Variance::Invariant => variance == Variance::Invariant,
    }
}

fn opposite(v: Variance) -> Variance {
    match v {
        Variance::In => Variance::Out,
        Variance::Out => Variance::In,
        Variance::Invariant => Variance::Invariant,
    }
}

/// `ConeKotlinType.contradictsWith(requiredVariance)`.
fn contradicts_with(ctx: (&crate::session::Resolver, ktrs_sema::symbols::SessionId), t: TypeId, required: Variance) -> bool {
    match t.kind() {
        TypeKind::TypeParameter { param, .. } => !allows_position(param.variance(), required),
        TypeKind::Class { class, args, .. } => {
            let Some(class_like) = ctx.0.class_like(ctx.1, *class) else { return false };
            let params = &class_like.data().type_parameters;
            for (idx, argument) in args.iter().enumerate() {
                let Some(param) = params.get(idx) else { continue };
                let (argument_variance, argument_type) = match *argument {
                    // CONFLICTING_PROJECTION was reported.
                    Projection::Star => continue,
                    Projection::Invariant(t) | Projection::Conflicting(t) => (Variance::Invariant, t),
                    Projection::In(t) => (Variance::In, t),
                    Projection::Out(t) => (Variance::Out, t),
                };
                // `EnrichedProjectionKind.getEffectiveProjectionKind`.
                let effective = match (param.variance(), argument_variance) {
                    (Variance::Invariant, a) => Some(a),
                    (p, Variance::Invariant) => Some(p),
                    (p, a) if p == a => Some(p),
                    _ => None,
                };
                let required_for_argument = match effective {
                    Some(Variance::Out) => required,
                    Some(Variance::In) => opposite(required),
                    Some(Variance::Invariant) => Variance::Invariant,
                    None => continue,
                };
                if contradicts_with(ctx, argument_type, required_for_argument) {
                    return true;
                }
            }
            false
        }
        TypeKind::Flexible { lower, .. } => contradicts_with(ctx, *lower, required),
        TypeKind::DefinitelyNotNull { original } => contradicts_with(ctx, *original, required),
        TypeKind::Intersection { types, .. } => types.iter().any(|t| contradicts_with(ctx, *t, required)),
        _ => false,
    }
}
