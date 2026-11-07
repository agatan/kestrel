//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirUnnecessarySafeCallChecker,FirNotNullAssertionChecker,FirUselessElvisChecker}.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, SafeCallKind};
use ktrs_sema::typesystem::type_utils::is_unit;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::features::{self, supports};
use crate::checkers::helpers::{fully_expanded, is_null_literal, unwrap_smartcast};
use crate::checkers::renderers::TypeRenderer;

/// `FirUnnecessarySafeCallChecker`.
pub fn unnecessary_safe_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::SafeCall { receiver, kind, .. } = &e.expr.kind else { return };
    let receiver = e.at(*receiver);
    let Some(receiver_type) = receiver.ty() else { return };
    let receiver_type = fully_expanded(ctx, receiver_type);
    let src = receiver.expr.source.node;
    if !src.is_none() && ctx.tree.kind(NodeId(src.0)) == SyntaxKind::SUPER_EXPRESSION {
        reporter.report(e.expr.source, "UNEXPECTED_SAFE_CALL", vec![]);
        return;
    }
    match kind {
        SafeCallKind::NullSafe => {
            if !ctx.with_types(|c| c.can_be_null(receiver_type, false)) && supports(ctx.language(), features::EnableDfaWarningsInK2) {
                reporter.report(e.expr.source, "UNNECESSARY_SAFE_CALL", vec!["non-null".into(), TypeRenderer::new(&[receiver_type]).render(receiver_type)]);
            }
        }
        // Rich errors (`!.`) are not supported.
        SafeCallKind::ErrorSafe => {}
    }
}

/// `FirNotNullAssertionChecker`.
pub fn not_null_assertion_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::CheckNotNull { argument } = &e.expr.kind else { return };
    let argument = e.at(*argument);
    let without_smartcast = unwrap_smartcast(argument);
    match &without_smartcast.expr.kind {
        ExprKind::AnonymousFunction(d) => {
            if let ktrs_sema::hir::DeclKind::AnonymousFunction(f) = &without_smartcast.arena.decl(*d).kind {
                if f.is_lambda {
                    reporter.report(e.expr.source, "NOT_NULL_ASSERTION_ON_LAMBDA_EXPRESSION", vec![]);
                    return;
                }
            }
        }
        ExprKind::CallableReference { .. } => {
            reporter.report(e.expr.source, "NOT_NULL_ASSERTION_ON_CALLABLE_REFERENCE", vec![]);
            return;
        }
        _ => {}
    }
    let Some(resolved_type) = argument.ty() else { return };
    if matches!(without_smartcast.expr.kind, ExprKind::ResolvedQualifier(_)) && is_unit(resolved_type) {
        return;
    }
    let ty = fully_expanded(ctx, resolved_type);
    if !ctx.with_types(|c| c.can_be_null(ty, false)) && supports(ctx.language(), features::EnableDfaWarningsInK2) {
        reporter.report(e.expr.source, "UNNECESSARY_NOT_NULL_ASSERTION", vec![TypeRenderer::new(&[ty]).render(ty)]);
    }
}

/// `FirUselessElvisChecker`.
pub fn useless_elvis_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Elvis { lhs, rhs } = &e.expr.kind else { return };
    if e.ty().is_none_or(|t| t.is_error()) {
        return;
    }
    let dfa_warnings = supports(ctx.language(), features::EnableDfaWarningsInK2);
    let lhs = e.at(*lhs);
    if is_null_literal(&lhs) {
        if dfa_warnings {
            reporter.report(e.expr.source, "USELESS_ELVIS_LEFT_IS_NULL", vec![]);
        }
        return;
    }
    let Some(lhs_type) = lhs.ty() else { return };
    if lhs_type.is_error() {
        return;
    }
    if !ctx.with_types(|c| c.can_be_null(lhs_type, false)) {
        if dfa_warnings {
            reporter.report(e.expr.source, "USELESS_ELVIS", vec![TypeRenderer::new(&[lhs_type]).render(lhs_type)]);
        }
        return;
    }
    if is_null_literal(&e.at(*rhs)) && dfa_warnings {
        reporter.report(e.expr.source, "USELESS_ELVIS_RIGHT_IS_NULL", vec![]);
    }
}
