//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirDivisionByZeroChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, LiteralValue, Reference, ResolvedSymbol};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FirDivisionByZeroChecker`: `x / 0`, `x.div(0)` of a `kotlin` `div` with a zero literal.
pub fn division_by_zero_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(callee), .. }, arguments, .. } = &e.expr.kind else { return };
    let [argument] = arguments.as_slice() else { return };
    let ExprKind::Literal { value, .. } = &e.at(argument.expr).expr.kind else { return };
    let zero = match value {
        LiteralValue::Integer(i) => *i == 0,
        LiteralValue::Float(f) => *f == 0.0,
        LiteralValue::Double(d) => *d == 0.0,
        _ => false,
    };
    if !zero {
        return;
    }
    let id = &callee.data().id;
    if id.name.as_str() == "div" && id.package.as_str() == "kotlin" {
        reporter.report(e.expr.source, "DIVISION_BY_ZERO", vec![]);
    }
}
