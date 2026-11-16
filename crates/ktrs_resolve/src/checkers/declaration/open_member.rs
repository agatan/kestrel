//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirOpenMemberChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. `processAllDeclaredCallables` is the class's declaration list (generated members carry
//! no `open` modifier and are not open).

use ktrs_sema::hir::{ClassKind, DeclKind, Desugaring, Modality, Modifiers, SrcKind};
use ktrs_sema::symbols::status_flags as sf;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::symbol_renderer::callable_status;

/// `FirOpenMemberChecker`.
pub fn open_member_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    // `canHaveOpenMembers`
    if ctx.r.modality(class) != Modality::Final || k.class_kind == ClassKind::EnumClass {
        return;
    }
    for &m in &k.declarations {
        let member = d.arena.decl(m);
        // Marking a constructor `open` is WRONG_MODIFIER_TARGET; nested classes are no callables.
        if !matches!(member.kind, DeclKind::Function(_) | DeclKind::Property(_) | DeclKind::EnumEntry { .. }) {
            continue;
        }
        let Some(Sym::Callable(symbol)) = ctx.symbol_of(d.arena, m) else { continue };
        // `shouldReportOpenFromSource`
        let from_source = matches!(member.source.kind, SrcKind::Real | SrcKind::Desugared(Desugaring::PropertyFromParameter));
        let report = if k.class_kind == ClassKind::AnnotationClass {
            let status = callable_status(ctx.r, symbol);
            status.modality == Modality::Open && !status.has(sf::OVERRIDE)
        } else {
            false
        } || member.modifiers.has(Modifiers::OPEN) && from_source;
        if report {
            let factory = if k.class_kind == ClassKind::Object { "NON_FINAL_MEMBER_IN_OBJECT" } else { "NON_FINAL_MEMBER_IN_FINAL_CLASS" };
            reporter.report(member.source, factory, vec![]);
        }
    }
}
