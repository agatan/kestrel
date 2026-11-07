//! Port of the target check (`checkAnnotationTarget`) of compiler/fir/checkers/checkers.common/
//! src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/FirAnnotationChecker.kt and
//! `getAllowedAnnotationTargets` of FirAnnotationHelpers.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Only annotations without a use-site target are checked:
//! `checkAnnotationUseSiteTarget` and the distribution of use-site targeted annotations to
//! accessors and fields are not ported.

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{ClassSymbol, ConstValue};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::targets::{actual_target_list, DeclPosition, KotlinTarget};

/// `FirAnnotationChecker` (WRONG_ANNOTATION_TARGET for annotations without a use-site target).
pub fn annotation_target_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::DanglingModifierList { .. }) || d.decl.annotations.is_empty() {
        return;
    }
    // Parameters of generated `copy` functions carry the annotations of the constructor
    // parameters; upstream keeps only those applicable to them.
    let generated = |o: ktrs_sema::hir::DeclOrigin| o == ktrs_sema::hir::DeclOrigin::DataClassMember;
    if generated(d.decl.origin) || ctx.containing_declarations.last().is_some_and(|c| generated(c.decl.origin)) {
        return;
    }
    let owner = ctx.containing_declarations.last();
    let class_kind = owner.and_then(|c| match &c.decl.kind {
        DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
        _ => None,
    });
    let pos = DeclPosition { is_member: class_kind.is_some(), in_annotation_class: class_kind == Some(ktrs_sema::hir::ClassKind::AnnotationClass) };
    let actual = actual_target_list(ctx.tree, ctx.language(), d.arena, d.decl, &pos);
    for &a in &d.decl.annotations {
        let call = d.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target: None, resolved, .. } = &call.kind else { continue };
        let Some(applicable) = annotation_class(ctx, d, a, resolved.as_deref()).and_then(|t| allowed_targets(ctx, t)) else { continue };
        let fits = |targets: &[KotlinTarget]| targets.iter().any(|t| applicable.contains(t));
        if fits(&actual.default_targets) || fits(&actual.can_be_substituted) {
            continue;
        }
        let description = actual.default_targets.first().map_or("unidentified target", |t| t.description());
        let rendered: Vec<&str> = applicable.iter().map(|t| t.description()).collect();
        reporter.report(call.source, "WRONG_ANNOTATION_TARGET", vec![description.into(), rendered.join(", ")]);
    }
}

/// The annotation type: resolved by body resolution in body arenas, by the TYPES phase
/// (`annotation_classes`) for non-local declarations; `None` when unresolved.
fn annotation_class(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, a: ktrs_sema::hir::ExprId, resolved: Option<&ktrs_sema::hir::ResolvedAnnotation>) -> Option<ktrs_sema::types::TypeId> {
    if let Some(r) = resolved {
        return Some(r.ty);
    }
    if !d.arena.is_file() {
        return None;
    }
    let class = *ctx.r.session(ctx.session).annotation_classes[ctx.file_idx as usize].get()?.get(&a)?;
    Some(ktrs_sema::types::TypeId::class(class, ktrs_sema::types::Args::new(), false))
}

/// `FirAnnotation.getAllowedAnnotationTargets`: `None` for an unresolved annotation type (all
/// targets).
fn allowed_targets(ctx: &CheckerContext<'_>, ty: ktrs_sema::types::TypeId) -> Option<Vec<KotlinTarget>> {
    if ty.is_error() {
        return None;
    }
    let defaults = || KotlinTarget::ALL.into_iter().filter(|t| t.is_default()).collect();
    let Some(class) = fully_expanded(ctx, ty).class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return Some(defaults()) };
    Some(class_allowed_targets(class, defaults))
}

/// `FirClassLikeSymbol.getAllowedAnnotationTargets` (Java annotations also allow `EXPRESSION`,
/// KT-67014).
fn class_allowed_targets(class: ClassSymbol, defaults: impl FnOnce() -> Vec<KotlinTarget>) -> Vec<KotlinTarget> {
    let is_java = class.data().origin.is_java();
    let target = standard_class_ids().annotations.target;
    let annotation = class.data().annotations.get().and_then(|a| a.iter().find(|x| x.class_id == target));
    let mut targets: Vec<KotlinTarget> = match annotation {
        None => defaults(),
        Some(a) => {
            let mut out = Vec::new();
            for (_, v) in &a.arguments {
                collect_enum_targets(v, &mut out);
            }
            out
        }
    };
    if is_java && !targets.contains(&KotlinTarget::Expression) {
        targets.push(KotlinTarget::Expression);
    }
    targets
}

fn collect_enum_targets(v: &ConstValue, out: &mut Vec<KotlinTarget>) {
    match v {
        ConstValue::Array(items) => items.iter().for_each(|i| collect_enum_targets(i, out)),
        ConstValue::Enum(_, entry) => {
            if let Some(t) = KotlinTarget::from_name(entry.as_str()) {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        _ => {}
    }
}
