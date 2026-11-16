//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirTypeParameterInQualifiedAccessChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. The `ConeTypeParameterInQualifiedAccess` of an access's error
//! type is the diagnostic of its error callee reference.

use ktrs_sema::hir::{ExprKind, Reference};
use ktrs_sema::types::TypeParamId;

use crate::body::cone::ConeDiagnostic;
use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::symbol_renderer;

/// `resolvedType.coneTypeParameterInQualifiedAccess`.
fn type_parameter_in_qualified_access(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> Option<TypeParamId> {
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => callee,
        _ => return None,
    };
    let diagnostic = match callee {
        Reference::ResolvedError(r) => r.diagnostic,
        Reference::ConeError { diagnostic, .. } => *diagnostic,
        _ => return None,
    };
    match ctx.bodies.cone(e.arena.body_id()?, diagnostic)? {
        ConeDiagnostic::TypeParameterInQualifiedAccess(p) => Some(*p),
        _ => None,
    }
}

fn callee_source(e: &ExprNode<'_>) -> Option<ktrs_sema::hir::Source> {
    match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => match callee {
            Reference::ResolvedError(r) => Some(r.source),
            Reference::ConeError { source, .. } => Some(*source),
            _ => None,
        },
        _ => None,
    }
}

/// `FirTypeParameterInQualifiedAccessChecker`.
pub fn type_parameter_in_qualified_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let render = |p: TypeParamId| symbol_renderer::symbol(ctx.r, ctx.session, Sym::TypeParameter(p));
    // `checkExplicitReceiver`
    let explicit_receiver = match &e.expr.kind {
        ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } | ExprKind::CallableReference { explicit_receiver, .. } => *explicit_receiver,
        _ => return,
    };
    if let Some(receiver) = explicit_receiver.map(|r| e.at(r)) {
        let parameter = match &receiver.expr.kind {
            ExprKind::ResolvedReifiedParameterReference { param } => Some(*param),
            _ => type_parameter_in_qualified_access(ctx, &receiver),
        };
        if let Some(p) = parameter {
            if matches!(e.expr.kind, ExprKind::CallableReference { .. }) {
                reporter.report(e.expr.source, "CALLABLE_REFERENCE_LHS_NOT_A_CLASS", vec![]);
            } else {
                reporter.report(receiver.expr.source, "TYPE_PARAMETER_ON_LHS_OF_DOT", vec![render(p)]);
            }
        }
    }
    // `checkExpressionItself`: not `T` of `T::class`, not the receiver of the enclosing access.
    let parent = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i]));
    if parent.is_some_and(|p| matches!(p.expr.kind, ExprKind::GetClass { argument } if argument == e.id)) {
        return;
    }
    if let Some(&(_, last)) = ctx.calls_or_assignments.last().filter(|(arena, _)| *arena == e.arena.body_id()) {
        let receiver = match &e.at(last).expr.kind {
            ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } | ExprKind::CallableReference { explicit_receiver, .. } => *explicit_receiver,
            _ => None,
        };
        if receiver == Some(e.id) {
            return;
        }
    }
    let Some(p) = type_parameter_in_qualified_access(ctx, e) else { return };
    let Some(source) = callee_source(e) else { return };
    reporter.report(source, "TYPE_PARAMETER_IS_NOT_AN_EXPRESSION", vec![render(p)]);
}
