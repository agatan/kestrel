//! `FirJvmSuspensionPointInsideMutexLockChecker`.
//!
//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJvmSuspensionPointInsideMutexLockChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; `containingElements` is walked as the enclosing expressions of
//! the call's arena, then the enclosing declarations.

use ktrs_sema::hir::{DeclKind, ExprKind, Modifiers, Reference, ResolvedSymbol};
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::symbols::{status_flags, CallableSymbol};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::{fully_expanded, resolved_callable};
use crate::checkers::symbol_renderer;

/// SUSPENSION_POINT_INSIDE_CRITICAL_SECTION: a suspend call in the `block` of `synchronized` or
/// in `withLock`, inside a suspend function or suspend lambda.
pub fn suspension_point_inside_mutex_lock_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(e.expr.kind, ExprKind::Call { .. }) {
        return;
    }
    let Some(symbol) = resolved_callable(e) else { return };
    if !is_suspend(symbol) {
        return;
    }
    let mut anonymous_function_arg = None;
    let mut is_mutex_lock_found = false;
    let mut is_suspend_function_found = false;
    // The enclosing expressions of the call's arena, innermost first (the call itself is last),
    // interleaved with the named functions of the arena they lie in (local functions, members of
    // local classes and objects): a function is passed when the walk leaves its body root.
    let enclosing = ctx.containing_exprs.split_last().map(|(_, rest)| rest).unwrap_or_default();
    let functions: Vec<(ktrs_sema::hir::ExprId, bool)> = ctx
        .containing_declarations
        .iter()
        .filter(|d| d.arena.body_id().is_some() && d.arena.body_id() == e.arena.body_id())
        .filter_map(|d| match &d.decl.kind {
            DeclKind::Function(f) => f.body.map(|b| (b.root, d.decl.modifiers.has(Modifiers::SUSPEND))),
            _ => None,
        })
        .collect();
    for &id in enclosing.iter().rev() {
        if let Some((_, true)) = functions.iter().find(|(root, _)| *root == id) {
            is_suspend_function_found = true;
            break;
        }
        let element = e.at(id);
        match &element.expr.kind {
            ExprKind::AnonymousFunction(d) => {
                // For an anonymous function argument `isSuspend` comes from the parameter.
                if e.arena.decl(*d).modifiers.has(Modifiers::SUSPEND) {
                    is_suspend_function_found = true;
                    break;
                }
                anonymous_function_arg = Some(*d);
            }
            ExprKind::Call { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(callable), .. }, resolved: Some(resolved), .. } => {
                let parameter = anonymous_function_arg.and_then(|lambda| {
                    let mapping = resolved.argument_mapping.as_ref()?;
                    let argument = mapping.iter().find(|m| is_anonymous_function(e, m.expr, lambda))?;
                    callable.data().signature.get()?.value_parameters.get(argument.parameter as usize).cloned()
                });
                if parameter.as_ref().is_some_and(|p| is_suspend_function_type(ctx, p.ty)) {
                    is_suspend_function_found = true;
                    break;
                }
                let id = &callable.data().id;
                let is_synchronized = id.class.is_none() && id.package.as_str() == "kotlin" && id.name.as_str() == "synchronized";
                let is_with_lock = id.class.is_none() && id.package.as_str() == "kotlin.concurrent" && id.name.as_str() == "withLock";
                if (is_synchronized && parameter.as_ref().is_some_and(|p| p.name.as_str() == "block")) || is_with_lock {
                    is_mutex_lock_found = true;
                }
            }
            _ => {}
        }
    }
    if !is_suspend_function_found {
        // The enclosing declarations outside the call's arena, innermost first.
        for d in ctx.containing_declarations.iter().rev() {
            if matches!(d.decl.kind, DeclKind::Function(_) | DeclKind::AnonymousFunction(_)) && d.decl.modifiers.has(Modifiers::SUSPEND) {
                is_suspend_function_found = true;
                break;
            }
        }
    }
    // Without an enclosing suspend function ILLEGAL_SUSPEND_FUNCTION_CALL is reported instead.
    if is_mutex_lock_found && is_suspend_function_found {
        reporter.report(e.expr.source, "SUSPENSION_POINT_INSIDE_CRITICAL_SECTION", vec![symbol_renderer::declaration_name(crate::checkers::context::Sym::Callable(symbol))]);
    }
}

fn is_suspend(symbol: CallableSymbol) -> bool {
    symbol.data().status.get().is_some_and(|s| s.has(status_flags::SUSPEND))
}

/// `unwrapAnonymousFunctionExpression() == lambda`.
fn is_anonymous_function(e: &ExprNode<'_>, argument: ktrs_sema::hir::ExprId, lambda: ktrs_sema::hir::DeclId) -> bool {
    match &e.at(argument).expr.kind {
        ExprKind::AnonymousFunction(d) => *d == lambda,
        _ => false,
    }
}

/// `isSuspendOrKSuspendFunctionType`.
pub(crate) fn is_suspend_function_type(ctx: &CheckerContext<'_>, t: ktrs_sema::types::TypeId) -> bool {
    let t = fully_expanded(ctx, t);
    matches!(t.lower_bound_if_flexible().class_id().and_then(FunctionTypeKind::of_class_id), Some(FunctionTypeKind::SuspendFunction | FunctionTypeKind::KSuspendFunction))
}
