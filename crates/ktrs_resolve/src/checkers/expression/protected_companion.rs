//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJvmProtectedInSuperClassCompanionCallChecker.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Business concept: a protected non-static member of a companion object compiles to an instance
//! member of the companion class, which a subclass of the companion's owner cannot reach on the
//! JVM.

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol, Source, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::effective_visibility::Visibilities;
use crate::checkers::features::{self, supports};

fn callee_of(kind: &ExprKind) -> Option<(&Reference, Option<ktrs_sema::hir::ExprId>)> {
    match kind {
        ExprKind::QualifiedAccess { callee, resolved, .. } | ExprKind::Call { callee, resolved, .. } | ExprKind::CallableReference { callee, resolved, .. } => Some((callee, resolved.as_ref().and_then(|r| r.dispatch_receiver))),
        _ => None,
    }
}

fn has_annotation(c: CallableSymbol, class_id: &str) -> bool {
    c.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id.as_string() == class_id))
}

/// `FirJvmProtectedInSuperClassCompanionCallChecker`.
pub fn protected_in_super_class_companion_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    // A variable assignment: the dispatch receiver and reference of its left-hand side.
    let (target, is_assignment) = match &e.expr.kind {
        ExprKind::Assignment { lvalue, .. } => (e.at(*lvalue), true),
        _ => (*e, false),
    };
    let Some((callee, Some(dispatch_receiver))) = callee_of(&target.expr.kind) else { return };
    let (symbol, source): (CallableSymbol, Source) = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), source, .. } => (*c, *source),
        Reference::ResolvedError(r) => match r.symbol {
            ResolvedSymbol::Callable(c) => (c, r.source),
            _ => return,
        },
        _ => return,
    };
    let Some(receiver_type) = target.at(dispatch_receiver).ty() else { return };
    let Some(dispatch_class) = receiver_type.lower_bound_if_flexible().class_id().and_then(|c| ctx.r.class_like(ctx.session, c)) else { return };
    if ctx.r.class_kind(dispatch_class).is_none() {
        return;
    }
    let Some(status) = symbol.data().status.get() else { return };
    let is_property = symbol.kind() == CallableKind::Property;
    if is_property && supports(ctx.language(), features::AllowAccessToProtectedFieldFromSuperCompanion) {
        if status.has(sf::CONST) || has_annotation(symbol, "kotlin/jvm/JvmField") {
            return;
        }
    }
    let visibility = if is_property {
        let accessors = symbol.data().accessors.get();
        let accessor = if is_assignment { accessors.and_then(|a| a.setter) } else { accessors.and_then(|a| a.getter) };
        accessor.and_then(|a| a.data().status.get()).map_or(status.visibility, |s| s.visibility)
    } else {
        status.visibility
    };
    if visibility != Visibility::Protected || has_annotation(symbol, "kotlin/jvm/JvmStatic") {
        return;
    }
    if !ctx.r.is_companion(dispatch_class) {
        return;
    }
    let Some(owner) = dispatch_class.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o)) else { return };
    let enclosing: Vec<_> = ctx.containing_declarations.iter().rev().filter_map(|c| match c.symbol {
        Some(Sym::Class(k)) => Some(k),
        _ => None,
    }).collect();
    let vis = Visibilities::new(ctx);
    // Called from within a derived class ...
    if !enclosing.iter().any(|k| vis.is_subclass(k.class_id(), owner.class_id())) {
        return;
    }
    // ... and not within the companion object or its owner class.
    if !enclosing.iter().any(|k| *k == dispatch_class || *k == owner) {
        reporter.report(source, "SUBCLASS_CANT_CALL_COMPANION_PROTECTED_NON_STATIC", vec![]);
    }
}
