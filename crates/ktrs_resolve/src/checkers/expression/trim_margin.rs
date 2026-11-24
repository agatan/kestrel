//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirTrimMarginBlankPrefixChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, LiteralValue, Reference, ResolvedSymbol};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FirTrimMarginBlankPrefixChecker`: `kotlin.text.trimMargin` with a blank string literal as
/// its only argument.
pub fn trim_margin_blank_prefix_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(callee), .. }, arguments, .. } = &e.expr.kind else { return };
    let id = &crate::member_scopes::original_or_self(*callee).data().id;
    if id.name.as_str() != "trimMargin" || id.package.as_str() != "kotlin.text" || id.class.is_some() {
        return;
    }
    let [argument] = arguments.as_slice() else { return };
    let ExprKind::Literal { value: LiteralValue::String(s), .. } = &e.at(argument.expr).expr.kind else { return };
    if s.trim().is_empty() {
        reporter.report(e.expr.source, "TRIM_MARGIN_BLANK_PREFIX", vec![]);
    }
}
