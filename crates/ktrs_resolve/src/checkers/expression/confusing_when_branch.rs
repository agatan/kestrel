//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/syntax/
//! FirConfusingWhenBranchSyntaxChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; the light-tree variant (kotlinc's default).

use ktrs_sema::hir::{DeclKind, ExprKind, Source, Src};
use ktrs_sema::standard::standard_class_ids;
use ktrs_syntax::ast::is_expression_kind;
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::fully_expanded;

/// `FirConfusingWhenBranchSyntaxChecker`.
pub fn confusing_when_branch_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::When { subject_variable: Some(subject), .. } = &e.expr.kind else { return };
    let DeclKind::Property(p) = &e.arena.decl(*subject).kind else { return };
    let Some(subject_type) = e.arena.type_ref(p.return_type).ty else { return };
    let boolean_subject = fully_expanded(ctx, subject_type).lower_bound_if_flexible().class_id() == Some(standard_class_ids().boolean);
    if e.expr.source.node.is_none() {
        return;
    }
    let tree = ctx.tree;
    let when = NodeId(e.expr.source.node.0);
    if tree.kind(when) != K::WHEN {
        return;
    }
    for entry in tree.children(when).filter(|&n| tree.kind(n) == K::WHEN_ENTRY) {
        for condition in tree.children(entry) {
            let expression = match tree.kind(condition) {
                K::WHEN_CONDITION_EXPRESSION => tree.children(condition).find(|&c| is_expression_kind(tree.kind(c))),
                K::WHEN_CONDITION_IN_RANGE => tree.children(condition).find(|&c| tree.kind(c) != K::OPERATION_REFERENCE && is_expression_kind(tree.kind(c))),
                _ => None,
            };
            let Some(expression) = expression else { continue };
            let factory = match tree.kind(expression) {
                K::IS_EXPRESSION => "CONFUSING_BRANCH_CONDITION_ERROR",
                K::BINARY_EXPRESSION => {
                    let Some(operation) = ktrs_syntax::ast::KtBinaryExpression(expression).operation_token(tree) else { continue };
                    match operation {
                        K::ANDAND if !boolean_subject => "WRONG_CONDITION_SUGGEST_GUARD",
                        K::IN_KEYWORD | K::NOT_IN | K::LT | K::LTEQ | K::GT | K::GTEQ | K::EQEQ | K::EXCLEQ | K::EQEQEQ | K::EXCLEQEQEQ | K::ANDAND | K::OROR => "CONFUSING_BRANCH_CONDITION_ERROR",
                        _ => continue,
                    }
                }
                _ => continue,
            };
            reporter.report(Source::real(Src(expression.0)), factory, vec![]);
        }
    }
}
