//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirAnonymousFunctionTypeParametersChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::DeclKind;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};

/// `FirAnonymousFunctionTypeParametersChecker`: `fun <T> (t: T) {}`.
pub fn anonymous_function_type_parameters_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::AnonymousFunction(f) = &d.decl.kind else { return };
    if !f.type_parameters.is_empty() {
        reporter.report(d.decl.source, "TYPE_PARAMETERS_NOT_ALLOWED", vec![]);
    }
}
