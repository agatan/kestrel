//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! declaration/FirRepeatableAnnotationChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. The container of `@java.lang.annotation.Repeatable` is read from the
//! resolved annotation of the class symbol.

use ktrs_sema::hir::{AnnotationUseSiteTarget, DeclKind, ExprKind};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, ConstValue};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::declaration::annotation_target::{annotation_class, class_allowed_targets, is_repeatable};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::targets::KotlinTarget;
use crate::member_scopes::{default_type, fir_class_id_string};

const JAVA_REPEATABLE: &str = "java/lang/annotation/Repeatable";

/// `getAnnotationRetention`: kotlinc's `AnnotationRetention` order (`SOURCE < BINARY < RUNTIME`).
fn retention(class: ClassSymbol) -> (u8, &'static str) {
    let name = super::annotation_class::retention(class).or_else(|| {
        // `java.lang.annotation.Retention` of a Java annotation (`CLASS` when absent).
        if !class.data().origin.is_java() {
            return None;
        }
        let java = class.data().annotations.get()?.iter().find(|a| a.class_id.as_string() == "java/lang/annotation/Retention");
        Some(match java.and_then(|a| a.arguments.first()).map(|(_, v)| v) {
            Some(ConstValue::Enum(_, entry)) if entry.as_str() == "SOURCE" => "SOURCE",
            Some(ConstValue::Enum(_, entry)) if entry.as_str() == "RUNTIME" => "RUNTIME",
            _ => "BINARY",
        })
    });
    match name.unwrap_or("RUNTIME") {
        "SOURCE" => (0, "SOURCE"),
        "BINARY" => (1, "BINARY"),
        _ => (2, "RUNTIME"),
    }
}

/// `resolveContainerAnnotation` of an annotation class: the class of `value` of its
/// `@kotlin.annotation.Repeatable` (which has none), else of `@java.lang.annotation.Repeatable`.
fn container_of(class: ClassSymbol) -> Option<ClassId> {
    let annotations = class.data().annotations.get()?;
    let repeatable = annotations.iter().find(|a| a.class_id == standard_class_ids().annotations.repeatable).or_else(|| annotations.iter().find(|a| a.class_id.as_string() == JAVA_REPEATABLE))?;
    match repeatable.arguments.iter().find(|(n, _)| n.as_str() == "value").map(|(_, v)| v)? {
        ConstValue::Class(t) => t.lower_bound_if_flexible().class_id(),
        _ => None,
    }
}

/// `FirRepeatableAnnotationChecker`.
pub fn repeatable_annotation_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let annotations = &d.decl.annotations;
    if annotations.is_empty() {
        return;
    }
    let class_id_of = |a: ktrs_sema::hir::ExprId| annotation_class(ctx, d.arena, a).filter(|t| !t.is_error()).and_then(|t| fully_expanded(ctx, t).class_id());
    let mut seen: Vec<(TypeId, Vec<Option<AnnotationUseSiteTarget>>)> = Vec::new();
    for &a in annotations.iter() {
        let call = d.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target, .. } = &call.kind else { continue };
        let Some(ty) = annotation_class(ctx, d.arena, a).filter(|t| !t.is_error()) else { continue };
        let Some(unexpanded) = ty.attrs().abbreviation.unwrap_or(ty).class_id() else { continue };
        let expanded = fully_expanded(ctx, ty);
        let Some(class) = expanded.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { continue };
        if class.class_id().is_local() {
            continue;
        }
        let index = match seen.iter().position(|(t, _)| *t == expanded) {
            Some(i) => i,
            None => {
                seen.push((expanded, Vec::new()));
                seen.len() - 1
            }
        };
        let existing = &seen[index].1;
        let duplicate = existing.contains(use_site_target) || existing.iter().any(|t| t.is_none() != use_site_target.is_none());
        if duplicate && is_repeatable(ctx, expanded) && retention(class).1 != "SOURCE" {
            // A repeated annotation and its container on the same element (JLS 9.7.5).
            if let Some(container) = container_of(class) {
                if annotations.iter().any(|&x| class_id_of(x) == Some(container)) {
                    reporter.report(call.source, "REPEATED_ANNOTATION_WITH_CONTAINER", vec![fir_class_id_string(unexpanded), fir_class_id_string(container)]);
                }
            }
        }
        seen[index].1.push(*use_site_target);
    }
    let DeclKind::Class(_) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    let call_of = |id: &dyn Fn(ClassId) -> bool| annotations.iter().copied().find(|&a| class_id_of(a).is_some_and(id));
    if let Some(java_repeatable) = call_of(&|id| id.as_string() == JAVA_REPEATABLE) {
        // `checkJavaRepeatableAnnotationDeclaration`.
        let Some(container) = class.data().annotations.get().and_then(|a| a.iter().find(|x| x.class_id.as_string() == JAVA_REPEATABLE)).and_then(|a| match a.arguments.iter().find(|(n, _)| n.as_str() == "value").map(|(_, v)| v) {
            Some(ConstValue::Class(t)) => t.lower_bound_if_flexible().class_id(),
            _ => None,
        }) else {
            return;
        };
        let Some(container) = ctx.r.class_like(ctx.session, container).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))) else { return };
        check_container(ctx, class, container, d.arena.expr(java_repeatable).source, reporter);
    } else if let Some(kotlin_repeatable) = call_of(&|id| id == standard_class_ids().annotations.repeatable) {
        // `checkKotlinRepeatableAnnotationDeclaration`.
        if class.data().members.get().is_some_and(|m| m.classifiers.keys().any(|n| n.as_str() == "Container")) {
            reporter.report(d.arena.expr(kotlin_repeatable).source, "REPEATABLE_ANNOTATION_HAS_NESTED_CLASS_NAMED_CONTAINER_ERROR", vec![]);
        }
    }
}

/// `checkRepeatableAnnotationContainer`.
fn check_container(ctx: &CheckerContext<'_>, annotation: ClassSymbol, container: ClassSymbol, source: ktrs_sema::hir::Source, reporter: &mut Reporter<'_>) {
    let (container_id, annotation_id) = (fir_class_id_string(container.class_id()), fir_class_id_string(annotation.class_id()));
    // `checkContainerParameters`.
    let constructor = container.data().members.get().and_then(|m| m.constructors.first().copied());
    if let Some(signature) = constructor.and_then(|c| c.data().signature.get()) {
        let value = signature.value_parameters.iter().find(|p| p.name.as_str() == "value");
        let element = value.map(|p| fully_expanded(ctx, p.ty)).and_then(|t| match t.kind() {
            TypeKind::Class { class, .. } if *class == standard_class_ids().array => t.type_arguments().first().and_then(|p| p.type_or_none()),
            _ => None,
        });
        if element != Some(default_type(annotation)) {
            reporter.report(source, "REPEATABLE_CONTAINER_MUST_HAVE_VALUE_ARRAY_ERROR", vec![container_id.clone(), annotation_id.clone()]);
        } else if let Some(other) = signature.value_parameters.iter().find(|p| p.name.as_str() != "value" && !p.has_default) {
            reporter.report(source, "REPEATABLE_CONTAINER_HAS_NON_DEFAULT_PARAMETER_ERROR", vec![container_id.clone(), other.name.to_string()]);
        }
    }
    // `checkContainerRetention`.
    let (annotation_retention, container_retention) = (retention(annotation), retention(container));
    if container_retention.0 < annotation_retention.0 {
        reporter.report(
            source,
            "REPEATABLE_CONTAINER_HAS_SHORTER_RETENTION_ERROR",
            vec![container_id.clone(), container_retention.1.into(), annotation_id.clone(), annotation_retention.1.into()],
        );
    }
    // `checkContainerTarget` (JLS 9.6.3).
    let defaults = || KotlinTarget::ALL.into_iter().filter(|t| t.is_default()).collect::<Vec<_>>();
    let annotation_targets = class_allowed_targets(annotation, defaults);
    for target in class_allowed_targets(container, defaults) {
        let ok = annotation_targets.contains(&target)
            || match target {
                KotlinTarget::AnnotationClass => annotation_targets.contains(&KotlinTarget::Class) || annotation_targets.contains(&KotlinTarget::Type),
                KotlinTarget::Class | KotlinTarget::TypeParameter => annotation_targets.contains(&KotlinTarget::Type),
                _ => false,
            };
        if !ok {
            reporter.report(source, "REPEATABLE_CONTAINER_TARGET_SET_NOT_A_SUBSET_ERROR", vec![container_id, annotation_id]);
            return;
        }
    }
}
