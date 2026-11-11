//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirStandaloneQualifierChecker.kt (`isStandalone` of checkers/FirHelpers.kt) and of
//! the `DiagnosticKind.ExpressionExpected` branch of `ConeSimpleDiagnostic.getFactory`
//! (analysis/diagnostics/coneDiagnosticToFirDiagnostic.kt) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! A class name or package name used as a value (`Scheduler(Clock)`, `throw IllegalStateException`,
//! `when (x) { Success -> }`) is NO_COMPANION_OBJECT / EXPRESSION_EXPECTED_PACKAGE_FOUND; a
//! statement where a value is needed (`val x = (y = 1)`, `if (a = b)`) is
//! ASSIGNMENT_IN_EXPRESSION_CONTEXT / EXPRESSION_EXPECTED / EXPECTED_CONDITION /
//! ANONYMOUS_FUNCTION_WITH_NAME, by the element the raw builder put the error expression on (the
//! error-node collector has no syntax tree, so this part runs as a checker).
//!
//! Not ported: EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS on standalone qualifiers with type
//! arguments.

use ktrs_sema::hir::{ClassKind, Desugaring, DiagnosticKind, ExprKind, SrcKind};
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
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

/// `FirStandaloneQualifierChecker`.
pub fn standalone_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    if q.error.is_some() || !is_standalone(ctx, e) {
        return;
    }
    let Some(symbol) = q.symbol else {
        reporter.report(e.expr.source, "EXPRESSION_EXPECTED_PACKAGE_FOUND", vec![]);
        return;
    };
    // `isNotResolvedToObject && !isTypeAliasToClassWithCompanion`
    let Some(t) = e.ty() else { return };
    if !ktrs_sema::typesystem::type_utils::is_unit(t) {
        return;
    }
    // `qualifierSymbol?.fullyExpandedClass()`
    let expanded = match symbol.data().like {
        ktrs_sema::symbols::ClassLikeKind::TypeAlias => ctx.r.alias_expansion(symbol).and_then(|t| crate::checkers::helpers::class_symbol(ctx, t)),
        _ => Some(symbol),
    };
    if expanded.is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Object)) {
        return;
    }
    let has_companion = |c: ktrs_sema::symbols::ClassSymbol| c.data().companion_name().is_some_and(|name| crate::scopes::nested_classifier(ctx.r, ctx.session, c, name).is_some());
    if expanded.is_some_and(has_companion) {
        return;
    }
    reporter.report(e.expr.source, "NO_COMPANION_OBJECT", vec![symbol_renderer::symbol(ctx.r, ctx.session, Sym::Class(symbol))]);
}

/// `ConeSimpleDiagnostic.getFactory` for `DiagnosticKind.ExpressionExpected` of an error
/// expression: the factory depends on the element.
pub fn expression_expected_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Error { diagnostic, .. } = &e.expr.kind else { return };
    if diagnostic.kind != DiagnosticKind::ExpressionExpected {
        return;
    }
    let source = if diagnostic.source.node.is_none() { e.expr.source } else { diagnostic.source };
    // `reportFirDiagnostic`: nothing on a desugared `for`.
    if source.node.is_none() || source.kind == SrcKind::Desugared(Desugaring::DesugaredForLoop) {
        return;
    }
    let factory = match ctx.tree.kind(NodeId(source.node.0)) {
        SyntaxKind::BINARY_EXPRESSION => "ASSIGNMENT_IN_EXPRESSION_CONTEXT",
        SyntaxKind::FUN => "ANONYMOUS_FUNCTION_WITH_NAME",
        SyntaxKind::WHEN_CONDITION_IN_RANGE | SyntaxKind::WHEN_CONDITION_IS_PATTERN | SyntaxKind::WHEN_CONDITION_EXPRESSION => "EXPECTED_CONDITION",
        _ => "EXPRESSION_EXPECTED",
    };
    reporter.report(source, factory, vec![]);
}
