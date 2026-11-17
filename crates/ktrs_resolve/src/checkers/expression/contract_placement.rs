//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirContractNotFirstStatementChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. A correctly placed `contract { }` call is the one the collector visits as the
//! contract of its function (`isContractBody`): the first statement of a block body.

use ktrs_sema::hir::{DeclKind, ExprKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::resolved_callable;

/// `FirContractNotFirstStatementChecker`.
pub fn contract_not_first_statement_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(e.expr.kind, ExprKind::Call { .. }) {
        return;
    }
    let Some(callee) = resolved_callable(e) else { return };
    let id = callee.data().id;
    if id.class.is_some() || id.name.as_str() != "contract" || id.package != ktrs_sema::name::FqName::parse("kotlin.contracts") {
        return;
    }
    // Only the contract call itself is visited as the contract body's root; a nested call in its
    // lambda is not the function's contract either.
    let enclosed_by_call = ctx.containing_exprs.iter().rev().skip(1).any(|x| matches!(e.at(*x).expr.kind, ExprKind::Call { .. }));
    let is_function_contract = ctx.is_contract_body && !enclosed_by_call;
    if is_function_contract {
        return;
    }
    let containing = ctx.containing_declarations.last();
    let in_expression_body = containing.is_some_and(|c| match &c.decl.kind {
        DeclKind::Function(f) => f.has_expression_body,
        DeclKind::AnonymousFunction(f) => f.has_expression_body,
        DeclKind::PropertyAccessor(a) => a.has_expression_body,
        _ => false,
    });
    let message = if in_expression_body { "Contracts are only allowed in function body blocks." } else { "Contract should be the first statement." };
    reporter.report(e.expr.source, "CONTRACT_NOT_ALLOWED", vec![message.into()]);
}
