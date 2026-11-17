//! Port of the declaration part of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/
//! checkers/declaration/FirTailrecFunctionChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; the calls are checked on the control flow graph (`body::cfa::tailrec`).

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::symbols::status_flags as sf;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};

/// `FirTailrecFunctionChecker`: TAILREC_ON_VIRTUAL_MEMBER_ERROR.
pub fn tailrec_function_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(c) = d.callable() else { return };
    let Some(status) = c.data().status.get() else { return };
    if !status.has(sf::TAILREC) {
        return;
    }
    if !(is_effectively_final(ctx, c, status.modality) || status.visibility == Visibility::Private) {
        reporter.report(d.decl.source, "TAILREC_ON_VIRTUAL_MEMBER_ERROR", vec![]);
    }
}

/// `FirCallableSymbol.isEffectivelyFinal()`: final, or a member of a final class that is not an
/// enum class.
fn is_effectively_final(ctx: &CheckerContext<'_>, c: ktrs_sema::symbols::CallableSymbol, modality: Modality) -> bool {
    if modality == Modality::Final {
        return true;
    }
    let Some(class) = c.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id)) else { return true };
    if ctx.r.class_kind(class) == Some(ClassKind::EnumClass) {
        return false;
    }
    ctx.r.class_status(class).modality == Modality::Final
}
