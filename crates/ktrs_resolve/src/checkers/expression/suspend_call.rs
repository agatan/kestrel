//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirSuspendCallChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Suspend modifier syntax and default-value restrictions are
//! not checked here; receiver identity is checked by restricted_suspension.rs.

use ktrs_sema::hir::{DeclKind, ExprKind, InlineStatus, Modifiers};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{status_flags, CallableKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::{fully_expanded, resolved_callable};
use crate::checkers::symbol_renderer;

pub fn suspend_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    // Taking a reference does not invoke the suspend function.
    if matches!(e.expr.kind, ExprKind::CallableReference { .. }) {
        return;
    }
    let Some(symbol) = resolved_callable(e) else { return };
    let factory = match symbol.kind() {
        CallableKind::Function if symbol.data().status.get().is_some_and(|s| s.has(status_flags::SUSPEND)) => "ILLEGAL_SUSPEND_FUNCTION_CALL",
        CallableKind::Property if symbol.data().id.class.is_none()
            && symbol.data().id.package == standard_class_ids().base_coroutines_package
            && symbol.name().as_str() == "coroutineContext" => "ILLEGAL_SUSPEND_PROPERTY_ACCESS",
        _ => return,
    };
    let mut enclosing = None;
    for (i, d) in ctx.containing_declarations.iter().enumerate().rev() {
        let is_suspend = match &d.decl.kind {
            DeclKind::AnonymousFunction(f) if f.is_lambda => {
                let Some(resolved) = &f.resolved else { return };
                let ty = fully_expanded(ctx, resolved.function_type);
                // An incomplete lambda type cannot establish a non-suspend context.
                if ty.is_error() { return; }
                matches!(ty.class_id().and_then(FunctionTypeKind::of_class_id), Some(FunctionTypeKind::SuspendFunction | FunctionTypeKind::KSuspendFunction))
            }
            DeclKind::AnonymousFunction(_) | DeclKind::Function(_) => d.decl.modifiers.has(Modifiers::SUSPEND),
            _ => false,
        };
        if is_suspend {
            enclosing = Some(i);
            break;
        }
    }
    let Some(enclosing) = enclosing else {
        reporter.report(e.expr.source, factory, vec![symbol_renderer::callable(ctx.r, ctx.session, symbol)]);
        return;
    };
    for d in ctx.containing_declarations[enclosing + 1..].iter().rev() {
        match &d.decl.kind {
            DeclKind::Property(p) if p.is_local => {}
            DeclKind::AnonymousFunction(f) if f.resolved.as_ref().is_some_and(|r| r.inline_status == InlineStatus::Inline) => {}
            // Default values have a separate upstream UNSUPPORTED diagnostic.
            DeclKind::ValueParameter(_) => {}
            _ => {
                reporter.report(e.expr.source, "NON_LOCAL_SUSPENSION_POINT", vec![]);
                break;
            }
        }
    }
    if super::restricted_suspension::allowed(ctx, e, &ctx.containing_declarations[enclosing], symbol) == Some(false) {
        reporter.report(e.expr.source, "ILLEGAL_RESTRICTED_SUSPENDING_FUNCTION_CALL", vec![]);
    }
}
