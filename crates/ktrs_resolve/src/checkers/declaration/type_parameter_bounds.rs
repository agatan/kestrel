//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirTypeParameterBoundsChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust (the final upper bound check).

use ktrs_sema::hir::{DeclKind, Modifiers};
use ktrs_sema::types::TypeKind;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::can_have_subtypes_according_to_k1;
use crate::checkers::renderers::TypeRenderer;

/// `FirTypeParameterBoundsChecker.Regular` / `.ForExpectClass`.
pub fn type_parameter_bounds_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::TypeParameter(tp) = &d.decl.kind else { return };
    let Some(container) = ctx.containing_declarations.last() else { return };
    if matches!(container.decl.kind, DeclKind::Constructor(_)) {
        return;
    }
    let Some(Sym::TypeParameter(param)) = d.symbol else { return };
    let Some(bounds) = param.data().bounds.get() else { return };
    // `resolvedBounds` pair with the declared bound refs (an undeclared bound is the implicit
    // `Any?`, which has no source).
    if bounds.len() != tp.bounds.len() {
        return;
    }
    check_final_upper_bounds(ctx, container, &tp.bounds, bounds, d, reporter);
}

/// `checkFinalUpperBounds`.
fn check_final_upper_bounds(
    ctx: &CheckerContext<'_>,
    container: &crate::checkers::context::Containing<'_>,
    bound_refs: &[ktrs_sema::hir::TypeRefId],
    bounds: &[ktrs_sema::types::TypeId],
    d: &DeclNode<'_>,
    reporter: &mut Reporter<'_>,
) {
    let is_override = match container.symbol {
        Some(Sym::Callable(c)) => c.data().status.get().map(|s| s.has(ktrs_sema::symbols::status_flags::OVERRIDE)).unwrap_or(container.decl.modifiers.has(Modifiers::OVERRIDE)),
        _ => false,
    };
    if is_override && matches!(container.decl.kind, DeclKind::Function(_) | DeclKind::Property(_)) {
        return;
    }
    for (r, b) in bound_refs.iter().zip(bounds) {
        if matches!(b.kind(), TypeKind::Dynamic { .. }) {
            continue;
        }
        if !can_have_subtypes_according_to_k1(ctx, *b) {
            let source = d.arena.type_ref(*r).source;
            reporter.report(source, "FINAL_UPPER_BOUND", vec![TypeRenderer::new(&[*b]).render(*b)]);
        }
    }
}
