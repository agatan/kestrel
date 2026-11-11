//! Port of the repeated-annotation checks of FirAnnotationChecker, FirTypeAnnotationChecker
//! and FirExpressionAnnotationChecker, and FirAnnotationHelpers.kt from compiler/fir/checkers/
//! checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers of the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; only resolved, undistributed annotations
//! are checked. Use-site distribution across properties/fields/accessors is not ported.
use std::collections::HashSet;
use ktrs_sema::hir::{DeclKind, DeclOrigin, Desugaring, ExprId, ExprKind, SrcKind};
use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter, TypeRefNode};
use crate::checkers::helpers::{class_symbol, fully_expanded};
use crate::checkers::declaration::annotation_target::{annotation_class, allowed_targets_of_call};
use crate::checkers::targets::{actual_target_list, DeclPosition, KotlinTarget};

fn check(ctx: &CheckerContext<'_>, arena: Arena<'_>, annotations: &[ExprId], fits: impl Fn(&[KotlinTarget]) -> bool, reporter: &mut Reporter<'_>) {
    if annotations.len() < 2 { return; }
    let mut seen = HashSet::new();
    for &a in annotations {
        let call = arena.expr(a);
        if !call.source.is_real() || !matches!(call.kind, ExprKind::AnnotationCall { use_site_target: None, .. }) { continue; }
        let Some(ty) = annotation_class(ctx, arena, a).map(|t| fully_expanded(ctx, t)) else { continue };
        if ty.is_error() { continue; }
        if allowed_targets_of_call(ctx, arena, a).is_some_and(|targets| !fits(&targets)) { continue; }
        if !seen.insert(ty) {
            let Some(class) = class_symbol(ctx, ty) else { continue };
            let repeatable = class.data().annotations.get().is_some_and(|annotations| annotations.iter().any(|a| matches!(a.class_id.as_fq_name().as_string().as_str(), "kotlin.annotation.Repeatable" | "java.lang.annotation.Repeatable" | "kotlin.jvm.JvmRepeatable")));
            if !repeatable { reporter.report(call.source, "REPEATED_ANNOTATION", vec![]); }
        }
    }
}

pub fn declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if d.decl.origin == DeclOrigin::DataClassMember || ctx.containing_declarations.last().is_some_and(|c| c.decl.origin == DeclOrigin::DataClassMember) || d.decl.source.kind == SrcKind::Desugared(Desugaring::PropertyFromParameter) || matches!(d.decl.kind, DeclKind::DanglingModifierList { .. }) { return; }
    let kind = ctx.containing_declarations.last().and_then(|c| match &c.decl.kind { DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind), _ => None });
    let actual = actual_target_list(ctx.tree, ctx.language(), d.arena, d.decl, &DeclPosition { is_member: kind.is_some(), in_annotation_class: kind == Some(ktrs_sema::hir::ClassKind::AnnotationClass) });
    check(ctx, d.arena, &d.decl.annotations, |allowed| actual.default_targets.iter().chain(&actual.can_be_substituted).any(|t| allowed.contains(t)), reporter);
}

pub fn type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    check(ctx, t.arena, &t.type_ref.annotations, |allowed| allowed.contains(&KotlinTarget::Type), reporter);
}

pub fn expression_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(e.expr.kind, ExprKind::Error { .. } | ExprKind::Block { .. }) { return; }
    check(ctx, e.arena, e.arena.expr_annotations(e.id), |allowed| allowed.contains(&KotlinTarget::Expression), reporter);
}
