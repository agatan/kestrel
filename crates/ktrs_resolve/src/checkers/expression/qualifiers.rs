//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirStandaloneQualifierChecker,FirPropertyAccessTypeArgumentsChecker}.kt
//! (`isStandalone` of checkers/FirHelpers.kt) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! A class name or package name used as a value (`Scheduler(Clock)`, `throw IllegalStateException`,
//! `when (x) { Success -> }`) is NO_COMPANION_OBJECT / EXPRESSION_EXPECTED_PACKAGE_FOUND.
//! Statements where a value is needed are reported by `expression_expected.rs`.

use ktrs_sema::hir::{ClassKind, ExprKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, ForbidUselessTypeArgumentsIn25};
use crate::checkers::symbol_renderer;

/// `FirResolvedQualifier.isStandalone()`: not the receiver of the enclosing access, not the
/// argument of `::class`, not the explicit parent of another qualifier.
fn is_standalone(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> bool {
    // An enclosing call of another arena (an annotation call around its arguments) is never a
    // qualified access with this receiver.
    if let Some(&(_, last)) = ctx.calls_or_assignments.last().filter(|(arena, _)| *arena == e.arena.body_id()) {
        let (explicit, resolved) = match &e.at(last).expr.kind {
            ExprKind::QualifiedAccess { explicit_receiver, resolved, .. } | ExprKind::Call { explicit_receiver, resolved, .. } | ExprKind::CallableReference { explicit_receiver, resolved, .. } => {
                (*explicit_receiver, resolved.as_deref())
            }
            ExprKind::ComponentCall { receiver, resolved, .. } => (Some(*receiver), resolved.as_deref()),
            _ => (None, None),
        };
        if explicit == Some(e.id) || resolved.is_some_and(|r| r.dispatch_receiver == Some(e.id) || r.extension_receiver == Some(e.id)) {
            return false;
        }
    }
    // `secondToLastContainer` / the last `::class` call.
    let parent = ctx.containing_exprs.len().checked_sub(2).and_then(|i| ctx.containing_exprs.get(i)).map(|p| &e.at(*p).expr.kind);
    match parent {
        Some(ExprKind::GetClass { argument }) if *argument == e.id => false,
        Some(ExprKind::ResolvedQualifier(q)) if q.explicit_parent == Some(e.id) => false,
        _ => true,
    }
}

/// `FirPackageOnLhsQualifierChecker`: a package on the left of `::` (`foo.bar::test`,
/// `foo.bar::class`).
pub fn package_on_lhs_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    if q.symbol.is_some() {
        return;
    }
    let of_callable_reference = ctx
        .calls_or_assignments
        .last()
        .filter(|(arena, _)| *arena == e.arena.body_id())
        .is_some_and(|&(_, last)| matches!(&e.at(last).expr.kind, ExprKind::CallableReference { explicit_receiver, .. } if *explicit_receiver == Some(e.id)));
    // `getClassCalls.lastOrNull()`
    let of_get_class = ctx.containing_exprs.iter().rev().find_map(|p| match &e.at(*p).expr.kind {
        ExprKind::GetClass { argument } => Some(*argument == e.id),
        _ => None,
    });
    if !of_callable_reference && of_get_class != Some(true) {
        return;
    }
    reporter.report(e.expr.source, "EXPRESSION_EXPECTED_PACKAGE_FOUND", vec![]);
}

/// `FirStandaloneQualifierChecker`.
pub fn standalone_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    if !is_standalone(ctx, e) {
        return;
    }
    let Some(symbol) = q.symbol else {
        reporter.report(e.expr.source, "EXPRESSION_EXPECTED_PACKAGE_FOUND", vec![]);
        return;
    };
    let Some(t) = e.ty() else { return };
    // `qualifierSymbol?.fullyExpandedClass()`
    let expanded = match symbol.data().like {
        ktrs_sema::symbols::ClassLikeKind::TypeAlias => ctx.r.alias_expansion(symbol).and_then(|t| crate::checkers::helpers::class_symbol(ctx, t)),
        _ => Some(symbol),
    };
    let has_companion = |c: ktrs_sema::symbols::ClassSymbol| c.data().companion_name().is_some_and(|name| crate::scopes::nested_classifier(ctx.r, ctx.session, c, name).is_some());
    let is_unit = ktrs_sema::typesystem::type_utils::is_unit(t);
    // `isTypeAliasToClassWithCompanion`
    let with_companion = expanded.is_some_and(has_companion);
    // `isNotResolvedToObject`
    let not_object = is_unit && !expanded.is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Object));
    if not_object && !with_companion {
        reporter.report(e.expr.source, "NO_COMPANION_OBJECT", vec![symbol_renderer::symbol(ctx.r, ctx.session, Sym::Class(symbol))]);
        return;
    }
    // `typeArguments.any { it.isExplicit }`
    if q.type_argument_refs.is_empty() {
        return;
    }
    // `reportTypeArguments`: before ForbidUselessTypeArgumentsIn25 (KT-84280, KT-84281) only
    // objects and companions were reported as errors.
    let factory = if !is_unit || with_companion || supports(ctx.language(), ForbidUselessTypeArgumentsIn25) {
        "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS"
    } else {
        "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS_WARNING"
    };
    reporter.report(e.expr.source, factory, vec!["Object".into()]);
}

/// `FirPropertyAccessTypeArgumentsChecker`: property accesses take no type arguments (KT-54978);
/// errors of the callee reference come first (`Collections.emptyList<Int>` without parentheses).
pub fn property_access_type_arguments_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::QualifiedAccess { callee, type_arguments, .. } = &e.expr.kind else { return };
    // Only resolved accesses written as such: `this<X>` is a `FirThisReceiverExpression`, an
    // implicit invoke receiver (`f()()<T>`) is part of a call, a `FirErrorNamedReference` is
    // reported on its own.
    use ktrs_sema::hir::Reference as R;
    let implicit_invoke = |r: &R| matches!(r, R::ResolvedError(x) if x.source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::ImplicitInvokeCall));
    if !matches!(callee, R::ResolvedNamed { .. } | R::ResolvedError(_)) || implicit_invoke(callee) || e.expr.source.kind != ktrs_sema::hir::SrcKind::Real {
        return;
    }
    if !type_arguments.is_empty() {
        reporter.report(e.expr.source, "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS", vec!["Property".into()]);
    }
}

/// `FirVisibilityQualifierChecker`: a qualifier naming a class the use site cannot see, a
/// standalone qualifier whose companion object it cannot see, and the same for the classes a type
/// alias expands to and the outer classes.
pub fn visibility_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    let Some(symbol) = q.symbol else { return };
    // `expression is FirErrorResolvedQualifier && expression.diagnostic is ConeVisibilityError`:
    // reported with the error of the qualifier.
    let has_visibility_error = q.error.is_some_and(|d| {
        e.arena.body_id().is_some_and(|body| matches!(ctx.bodies.cone(body, d), Some(crate::body::cone::ConeDiagnostic::Call(c)) if c.factory == "INVISIBLE_REFERENCE"))
    });
    // Errors on implicit receivers are reported with the call.
    let is_implicit_receiver = e.expr.source.node.is_none() || e.expr.source.kind == ktrs_sema::hir::SrcKind::Implicit;
    let containing: Vec<ktrs_sema::symbols::ClassSymbol> = ctx
        .containing_declarations
        .iter()
        .filter_map(|c| match c.symbol {
            Some(Sym::Class(k)) => Some(k),
            _ => None,
        })
        .collect();
    let is_visible = |c: ktrs_sema::symbols::ClassSymbol| crate::visibility::is_class_visible(ctx.r, ctx.session, ctx.file.id, &containing, c);
    // A qualifier continued from an invisible one keeps that one's `ConeVisibilityError`
    // (`A.Companion.B` after a private `Companion`): reported once, on the first of them.
    let mut parent_is_invisible = false;
    let mut parent = q.explicit_parent;
    while let Some(p) = parent {
        let ExprKind::ResolvedQualifier(pq) = &e.at(p).expr.kind else { break };
        if pq.symbol.is_some_and(|s| !is_visible(s)) {
            parent_is_invisible = true;
            break;
        }
        parent = pq.explicit_parent;
    }
    let report = |c: ktrs_sema::symbols::ClassSymbol, reporter: &mut Reporter<'_>| {
        if !has_visibility_error && !parent_is_invisible {
            reporter.report(e.expr.source, "INVISIBLE_REFERENCE", crate::calls::diagnostics::invisible_reference_args(ctx.r, ctx.session, Sym::Class(c)));
        }
    };
    let mut current = Some((symbol, is_standalone(ctx, e)));
    while let Some((class, standalone)) = current.take() {
        if !is_implicit_receiver && !is_visible(class) {
            report(class, reporter);
            return;
        }
        let is_alias = class.data().like == ktrs_sema::symbols::ClassLikeKind::TypeAlias;
        let expansion = if is_alias { ctx.r.alias_expansion(class).and_then(|t| crate::checkers::helpers::class_symbol(ctx, t)) } else { None };
        if standalone {
            // `qualifierSymbol?.fullyExpandedClass()?.toInvisibleCompanion()`
            let expanded = match symbol.data().like {
                ktrs_sema::symbols::ClassLikeKind::TypeAlias => ctx.r.alias_expansion(symbol).and_then(|t| crate::checkers::helpers::class_symbol(ctx, crate::checkers::helpers::fully_expanded(ctx, t))),
                _ => Some(symbol),
            };
            let companion = expanded.and_then(|x| x.data().companion_name().and_then(|n| ctx.r.class_like(ctx.session, x.class_id().nested(n))));
            if let Some(companion) = companion.filter(|c| !is_visible(*c)) {
                report(companion, reporter);
                return;
            }
        }
        // The expansion of a type alias, else the owner (`getOwnerLookupTag`), not standalone.
        // Upstream checks both; the owner of an alias is its containing class.
        if let Some(x) = expansion {
            current = Some((x, standalone));
        } else {
            current = class.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o)).map(|o| (o, false));
        }
    }
}
