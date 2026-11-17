//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirRecursiveProblemChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! An expression typed by the error type of implicit-type recursion detection (`val a = b;
//! val b = a`): TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM.

use ktrs_sema::hir::{ExprKind, SrcKind};
use ktrs_sema::types::{ErrorKind, TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FirRecursiveProblemChecker`.
pub fn recursive_problem_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    // Only `FirExpression`s with a real source.
    if e.expr.source.kind != SrcKind::Real || is_statement(&e.expr.kind) {
        return;
    }
    if e.ty().is_some_and(has_recursion) {
        reporter.report(e.expr.source, "TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM", vec![]);
    }
}

/// `FirStatement`s that are not `FirExpression`s.
fn is_statement(kind: &ExprKind) -> bool {
    matches!(kind, ExprKind::Assignment { .. } | ExprKind::AugmentedAssignment { .. } | ExprKind::IndexedAccessAugmentedAssignment { .. } | ExprKind::While { .. } | ExprKind::DoWhile { .. })
}

/// `checkConeType`: the type, or a type argument of a class-like type (recursively), is the
/// recursion error.
fn has_recursion(t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Error { kind, .. } => matches!(**kind, ErrorKind::RecursionInImplicitTypes),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).any(has_recursion),
        _ => false,
    }
}
