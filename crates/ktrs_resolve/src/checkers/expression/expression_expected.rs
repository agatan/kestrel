//! Port of the `ConeSimpleDiagnostic(ExpressionExpected)` path of compiler/fir/checkers/
//! checkers.common/src/org/jetbrains/kotlin/fir/analysis/collectors/components/
//! ErrorNodeDiagnosticCollectorComponent.kt (`visitErrorExpression`) and of
//! .../analysis/diagnostics/coneDiagnosticToFirDiagnostic.kt (`ConeSimpleDiagnostic.getFactory`)
//! and of .../analysis/checkers/expression/FirForLoopStatementAssignmentChecker.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; the first is a checker here
//! because the factory depends on the kind of the syntax element, which the body diagnostics
//! do not see.
//!
//! Business concept: where a value is needed, only an expression may stand. A statement there
//! (`if (state = "running")`, `while ((line = read()) != null)`, a named function, a loop, a
//! declaration) is wrapped in an error expression by the tree builder and reported here. A
//! `for` loop is desugared to a block, which is an expression: its use as a value is found by
//! looking at what contains it.

use ktrs_sema::hir::{Desugaring, DiagnosticKind, ExprKind, SrcKind, Stmt};
use ktrs_syntax::kind::SyntaxKind;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `visitErrorExpression` for `DiagnosticKind.ExpressionExpected`.
pub fn expression_expected_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Error { diagnostic, .. } = &e.expr.kind else { return };
    if diagnostic.kind != DiagnosticKind::ExpressionExpected {
        return;
    }
    let source = e.expr.source;
    // `reportFirDiagnostic`: nothing on the parts of a desugared `for` (FirForLoopChecker).
    if source.node.is_none() || source.kind == SrcKind::Desugared(Desugaring::DesugaredForLoop) {
        return;
    }
    let factory = match ctx.tree.kind(ktrs_syntax::NodeId(source.node.0)) {
        SyntaxKind::BINARY_EXPRESSION => "ASSIGNMENT_IN_EXPRESSION_CONTEXT",
        SyntaxKind::FUN => "ANONYMOUS_FUNCTION_WITH_NAME",
        SyntaxKind::WHEN_CONDITION_IN_RANGE | SyntaxKind::WHEN_CONDITION_IS_PATTERN | SyntaxKind::WHEN_CONDITION_EXPRESSION => "EXPECTED_CONDITION",
        _ => "EXPRESSION_EXPECTED",
    };
    reporter.report(source, factory, Vec::new());
}

/// `FirForLoopStatementAssignmentChecker`: a `for` loop used as a value.
pub fn for_loop_statement_assignment_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    // The containing elements of this arena, the loop itself last: the desugared `for` is a
    // block around the loop.
    let containing = &ctx.containing_exprs;
    let Some(parent) = containing.len().checked_sub(2).map(|i| containing[i]) else { return };
    if e.at(parent).expr.source.kind != SrcKind::Desugared(Desugaring::DesugaredForLoop) {
        return;
    }
    let used_as_statement = match containing.len().checked_sub(3).map(|i| e.at(containing[i])) {
        // The root of an initializer or a default value.
        None => false,
        Some(grand_parent) => match &grand_parent.expr.kind {
            // A statement of the block; anything else inside the block is the value of a local
            // declaration (the declaration is the grandparent upstream).
            ExprKind::Block { statements } => statements.iter().any(|s| matches!(s, Stmt::Expr(x) if *x == parent)),
            // There was a failure before (for example, two labels before the loop).
            ExprKind::Error { .. } => true,
            _ => false,
        },
    };
    if !used_as_statement {
        reporter.report(e.expr.source, "EXPRESSION_EXPECTED", Vec::new());
    }
}
