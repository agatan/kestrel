//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirThrowExpressionTypeChecker,FirCatchParameterChecker}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Not ported: `AllowReifiedTypeInCatchClause` (a reified type parameter as a catch parameter is
//! accepted, as since language version 2.4). `ProhibitNothingAsCatchParameter` is enabled in
//! every supported language version (2.1).

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::types::{TypeId, TypeKind};
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::helpers::is_subtype_of;
use crate::checkers::renderers::{render_type, render_types};

fn throwable() -> TypeId {
    TypeId::class(standard_class_ids().throwable, ktrs_sema::types::Args::new(), false)
}

/// `isTypeMismatchDueToNullability(expected, actual)`.
fn is_type_mismatch_due_to_nullability(ctx: &CheckerContext<'_>, expected: TypeId, actual: TypeId) -> bool {
    ctx.with_types(|c| {
        c.is_subtype_of_types(actual, c.with_nullability(expected, true), false) || c.is_subtype_of_types(c.with_nullability(actual, false), expected, false)
    })
}

/// `FirThrowExpressionTypeChecker`.
pub fn throw_expression_type_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Throw { exception } = &e.expr.kind else { return };
    let exception = e.at(*exception);
    let Some(actual) = exception.ty() else { return };
    let expected = throwable();
    if is_subtype_of(ctx, actual, expected) {
        return;
    }
    let source = if exception.expr.source.node.is_none() { e.expr.source } else { exception.expr.source };
    let [expected_text, actual_text] = render_types([expected, actual]);
    reporter.report(source, "TYPE_MISMATCH", vec![expected_text, actual_text, is_type_mismatch_due_to_nullability(ctx, expected, actual).to_string()]);
}

/// `FirCatchParameterChecker`.
pub fn catch_parameter_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Try { catches, .. } = &e.expr.kind else { return };
    for catch in catches.iter() {
        let parameter = e.arena.decl(catch.parameter);
        let source = parameter.source;
        if source.node.is_none() {
            continue;
        }
        let node = NodeId(source.node.0);
        // `defaultValueForParameter`: the expression after `=`.
        if ctx.tree.children(node).any(|c| ctx.tree.kind(c) == SyntaxKind::EQ) {
            reporter.report(source, "CATCH_PARAMETER_WITH_DEFAULT_VALUE", vec![]);
        }
        if let Some(keyword) = ctx.tree.children(node).find(|c| matches!(ctx.tree.kind(*c), SyntaxKind::VAL_KEYWORD | SyntaxKind::VAR_KEYWORD)) {
            let text = if ctx.tree.kind(keyword) == SyntaxKind::VAL_KEYWORD { "val" } else { "var" };
            reporter.report(source, "VAL_OR_VAR_ON_CATCH_PARAMETER", vec![text.into()]);
        }
        let DeclKind::Property(_) = &parameter.kind else { continue };
        let Some(Sym::Callable(symbol)) = ctx.symbol_of(e.arena, catch.parameter) else { continue };
        let Some(ty) = symbol.data().return_type.get().copied() else { continue };
        let type_parameter = match ty.kind() {
            TypeKind::TypeParameter { param, .. } => Some(*param),
            TypeKind::DefinitelyNotNull { original } => match original.kind() {
                TypeKind::TypeParameter { param, .. } => Some(*param),
                _ => None,
            },
            _ => None,
        };
        if let Some(param) = type_parameter {
            if !param.data().is_reified {
                reporter.report(source, "TYPE_PARAMETER_IN_CATCH_CLAUSE", vec![]);
            }
        }
        let expected = throwable();
        // `isProhibitedNothing`: `Nothing` is a subtype of `Throwable`, and prohibited.
        if !is_subtype_of(ctx, ty, expected) || ktrs_sema::typesystem::type_utils::is_nothing(ty) {
            reporter.report(source, "THROWABLE_TYPE_MISMATCH", vec![render_type(ty), is_type_mismatch_due_to_nullability(ctx, ty, expected).to_string()]);
        }
    }
}
