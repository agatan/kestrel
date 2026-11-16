//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirPropertyFromParameterChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.

use ktrs_sema::hir::{DeclKind, Desugaring, Modifiers, SrcKind};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};

/// `FirPropertyFromParameterChecker`: `class C(abstract val x: Int)`.
pub fn property_from_parameter_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    if p.from_parameter.is_none() || d.decl.source.kind != SrcKind::Desugared(Desugaring::PropertyFromParameter) {
        return;
    }
    if d.decl.modifiers.has(Modifiers::ABSTRACT) {
        reporter.report(d.decl.source, "ABSTRACT_PROPERTY_IN_PRIMARY_CONSTRUCTOR_PARAMETERS", vec![]);
    }
}
