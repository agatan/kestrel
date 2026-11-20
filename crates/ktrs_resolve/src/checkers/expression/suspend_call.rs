//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirSuspendCallChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Receiver identity is checked by restricted_suspension.rs.

use ktrs_sema::hir::{DeclKind, ExprKind, InlineStatus, Modifiers};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{status_flags, CallableKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::{fully_expanded, resolved_callable};
use crate::checkers::symbol_renderer;

pub fn suspend_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    check_suspend_modifier_form(ctx, e, reporter);
    let is_coroutine_context = |symbol: ktrs_sema::symbols::CallableSymbol| {
        symbol.kind() == CallableKind::Property && symbol.data().id.class.is_none() && symbol.data().id.package == standard_class_ids().base_coroutines_package && symbol.name().as_str() == "coroutineContext"
    };
    // `checkCallableReference`: taking a reference does not invoke the suspend function.
    if let ExprKind::CallableReference { callee, .. } = &e.expr.kind {
        use ktrs_sema::hir::{Reference, ResolvedSymbol};
        if let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(symbol), source, .. } = callee {
            if is_coroutine_context(*symbol) {
                reporter.report(*source, "UNSUPPORTED", vec!["Callable reference to suspend property is unsupported.".into()]);
            }
        }
        return;
    }
    let Some(symbol) = resolved_callable(e) else { return };
    let factory = match symbol.kind() {
        CallableKind::Function if symbol.data().status.get().is_some_and(|s| s.has(status_flags::SUSPEND)) => "ILLEGAL_SUSPEND_FUNCTION_CALL",
        CallableKind::Property if is_coroutine_context(symbol) => "ILLEGAL_SUSPEND_PROPERTY_ACCESS",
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
    // `isInScopeForDefaultParameterValues`.
    for (i, d) in ctx.containing_declarations.iter().enumerate().skip(enclosing + 1).rev() {
        match &d.decl.kind {
            DeclKind::ValueParameter(p) if i == enclosing + 1 && p.default_value.is_some() => {
                reporter.report(e.expr.source, "UNSUPPORTED", vec!["Suspend function call in default parameter value is unsupported.".into()]);
                break;
            }
            DeclKind::AnonymousFunction(f) if f.resolved.as_ref().is_some_and(|r| r.inline_status == InlineStatus::Inline) => {}
            DeclKind::AnonymousFunction(_) | DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::Constructor(_) if !d.decl.modifiers.has(Modifiers::INLINE) => break,
            _ => {}
        }
    }
    if super::restricted_suspension::allowed(ctx, e, &ctx.containing_declarations[enclosing], symbol) == Some(false) {
        reporter.report(e.expr.source, "ILLEGAL_RESTRICTED_SUSPENDING_FUNCTION_CALL", vec![]);
    }
}

/// `checkSuspendModifierForm`: `kotlin.suspend` is only called in the modifier form
/// (`suspend { }`); another function named `suspend` must not be called in that form.
fn check_suspend_modifier_form(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::{Reference, ResolvedSymbol};
    let (callee, explicit_receiver) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, explicit_receiver, .. } | ExprKind::Call { callee, explicit_receiver, .. } | ExprKind::CallableReference { callee, explicit_receiver, .. } => {
            (callee, *explicit_receiver)
        }
        ExprKind::ComponentCall { callee, .. } => (callee, None),
        _ => return,
    };
    // `calleeReference.resolved` (error references included)
    let (name, symbol) = match callee {
        Reference::ResolvedNamed { name, symbol: ResolvedSymbol::Callable(c), .. } => (*name, *c),
        Reference::ResolvedError(r) => match r.symbol {
            ResolvedSymbol::Callable(c) => (r.name, c),
            _ => return,
        },
        _ => return,
    };
    let is_builtin = symbol.data().id.class.is_none() && symbol.data().id.package == ktrs_sema::name::FqName::parse("kotlin") && symbol.name().as_str() == "suspend";
    let named_suspend = name.as_str() == "suspend";
    if !named_suspend && !(symbol.kind() == CallableKind::Function && symbol.name().as_str() == "suspend") {
        return;
    }
    if is_builtin {
        if !named_suspend || explicit_receiver.is_some() || form_of_suspend_modifier(ctx, e).is_none() {
            reporter.report(e.expr.source, "NON_MODIFIER_FORM_FOR_BUILT_IN_SUSPEND", vec![]);
        }
    } else if named_suspend {
        match form_of_suspend_modifier(ctx, e) {
            Some(SuspendForm::Fun) => reporter.report(e.expr.source, "MODIFIER_FORM_FOR_NON_BUILT_IN_SUSPEND_FUN_ERROR", vec![]),
            Some(SuspendForm::Lambda) => reporter.report(e.expr.source, "MODIFIER_FORM_FOR_NON_BUILT_IN_SUSPEND", vec![]),
            None => {}
        }
    }
}

/// `SuspendCallArgumentKind`.
enum SuspendForm {
    Fun,
    Lambda,
}

/// `formOfSuspendModifierForLambdaOrFun`: `suspend { }` (a sole trailing lambda without
/// parentheses) or `x suspend fun() {}` / `x suspend { }` (infix, not parenthesized).
fn form_of_suspend_modifier(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> Option<SuspendForm> {
    use ktrs_sema::hir::{ArgumentKind, CallOrigin};
    use ktrs_syntax::{NodeId, SyntaxKind};
    let ExprKind::Call { arguments, type_arguments, explicit_receiver, origin, .. } = &e.expr.kind else { return None };
    if !type_arguments.is_empty() || e.expr.source.node.is_none() {
        return None;
    }
    let tree = ctx.tree;
    let node = NodeId(e.expr.source.node.0);
    if let [a] = &arguments[..] {
        if a.kind == ArgumentKind::TrailingLambda && matches!(e.at(a.expr).expr.kind, ExprKind::AnonymousFunction(_)) {
            // No parentheses in the selector call.
            let call = if explicit_receiver.is_none() { Some(node) } else { tree.child_nodes(node).filter(|c| tree.kind(*c) == SyntaxKind::CALL_EXPRESSION).nth(1) };
            if call.is_none_or(|c| tree.first_child_of_kind(c, SyntaxKind::VALUE_ARGUMENT_LIST).is_none()) {
                return Some(SuspendForm::Lambda);
            }
        }
    }
    if *origin == CallOrigin::Infix {
        let last = arguments.last()?;
        if let ExprKind::AnonymousFunction(d) = e.at(last.expr).expr.kind {
            if tree.first_child_of_kind(node, SyntaxKind::PARENTHESIZED).is_none() {
                let is_lambda = matches!(&e.arena.decl(d).kind, DeclKind::AnonymousFunction(f) if f.is_lambda);
                return Some(if is_lambda { SuspendForm::Lambda } else { SuspendForm::Fun });
            }
        }
    }
    None
}
