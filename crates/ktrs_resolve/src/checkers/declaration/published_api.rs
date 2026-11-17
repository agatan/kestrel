//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirPublishedApiChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//! `getAnnotationByClassId` sees the annotations FIR leaves on the declaration: those without a
//! use-site target (and `@property:` ones on properties).

use ktrs_sema::hir::{AnnotationUseSiteTarget as U, DeclKind, ExprKind, Visibility};
use ktrs_sema::standard::standard_class_ids;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::declaration::annotation_target::annotation_class;
use crate::checkers::helpers::fully_expanded;

/// `FirPublishedApiChecker`.
pub fn published_api_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // `declaration !is FirMemberDeclaration || declaration is FirValueParameter`
    let targets: &[Option<U>] = match &d.decl.kind {
        DeclKind::Property(_) => &[None, Some(U::Property)],
        DeclKind::Class(_) | DeclKind::AnonymousObject(_) | DeclKind::TypeAlias { .. } | DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_) | DeclKind::EnumEntry { .. } | DeclKind::AnonymousFunction(_) => &[None],
        _ => return,
    };
    let visibility = match d.symbol {
        Some(Sym::Class(c)) => ctx.r.class_status(c).visibility,
        Some(Sym::Callable(c)) => match c.data().status.get() {
            Some(s) => s.visibility,
            None => return,
        },
        _ => return,
    };
    if visibility == Visibility::Internal {
        return;
    }
    let published_api = standard_class_ids().annotations.published_api;
    let annotation = d.decl.annotations.iter().copied().find(|&a| {
        let ExprKind::AnnotationCall { use_site_target, .. } = &d.arena.expr(a).kind else { return false };
        targets.contains(use_site_target) && annotation_class(ctx, d.arena, a).is_some_and(|t| fully_expanded(ctx, t).class_id() == Some(published_api))
    });
    if let Some(a) = annotation {
        reporter.report(d.arena.expr(a).source, "NON_INTERNAL_PUBLISHED_API", vec![]);
    }
}
