//! Port of FirAnnotationClassDeclarationChecker (member and parameter rules) from
//! compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration of the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
use crate::member_scopes::FirScope;
use ktrs_sema::hir::{ClassKind, DeclKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::types::{Projection, TypeId};
use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::{class_symbol, fully_expanded};

fn allowed_kind(ctx: &CheckerContext<'_>, ty: TypeId) -> bool {
    class_symbol(ctx, ty).is_some_and(|c| matches!(ctx.r.class_kind(c), Some(ClassKind::EnumClass | ClassKind::AnnotationClass)))
}

pub fn annotation_class_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind != ClassKind::AnnotationClass { return; }
    if k.is_local { reporter.report(d.decl.source, "LOCAL_ANNOTATION_CLASS_ERROR", vec![]); }
    if k.super_types.len() != 1 { reporter.report(d.decl.source, "SUPERTYPES_FOR_ANNOTATION_CLASS", vec![]); }
    if let Some(class) = d.class() {
        let targets = super::annotation_target::allowed_targets(ctx, ktrs_sema::types::TypeId::class(class.class_id(), Vec::new(), false));
        let retention = class.data().annotations.get().and_then(|annotations| annotations.iter().find(|a| a.class_id == standard_class_ids().annotations.retention));
        let source_retention = retention.is_some_and(|a| a.arguments.iter().any(|(_, v)| matches!(v, ktrs_sema::symbols::ConstValue::Enum(_, name) if name.as_str() == "SOURCE")));
        if !source_retention && targets.is_some_and(|ts| ts.contains(&crate::checkers::targets::KotlinTarget::Expression)) {
            let annotation = d.decl.annotations.iter().find(|&&a| super::annotation_target::annotation_class(ctx, d.arena, a).is_some_and(|t| t.class_id() == Some(standard_class_ids().annotations.retention)))
                .or_else(|| d.decl.annotations.iter().find(|&&a| super::annotation_target::annotation_class(ctx, d.arena, a).is_some_and(|t| t.class_id() == Some(standard_class_ids().annotations.target))));
            reporter.report(annotation.map_or(d.decl.source, |&a| d.arena.expr(a).source), "RESTRICTED_RETENTION_FOR_EXPRESSION_ANNOTATION_ERROR", vec![]);
        }
    }
    for &id in &k.declarations {
        let member = d.arena.decl(id);
        match &member.kind {
            DeclKind::Class(_) => {},
            DeclKind::Constructor(c) if c.is_primary => {
                let signature = match ctx.symbol_of(d.arena, id) { Some(Sym::Callable(c)) => c.data().signature.get(), _ => None };
                for (index, &pid) in c.value_parameters.iter().enumerate() {
                    let parameter = d.arena.decl(pid);
                    let DeclKind::ValueParameter(p) = &parameter.kind else { continue };
                    match p.val_or_var {
                        None => reporter.report(parameter.source, "MISSING_VAL_ON_ANNOTATION_PARAMETER", vec![]),
                        Some(true) => reporter.report(parameter.source, "VAR_ANNOTATION_PARAMETER", vec![]),
                        Some(false) => {},
                    }
                    let Some(ty) = signature.and_then(|s| s.value_parameters.get(index)).map(|p| fully_expanded(ctx, p.ty)) else { continue };
                    if let Some(class) = d.class() {
                        if !p.is_vararg && annotation_cycle(ctx, class, ty, &mut std::collections::HashSet::new()) {
                            reporter.report(parameter.source, "CYCLE_IN_ANNOTATION_PARAMETER_ERROR", vec![]);
                        }
                    }
                    if ty.is_error() { continue; }
                    let source = d.arena.type_ref(p.type_ref).source;
                    if ty.is_marked_nullable() {
                        reporter.report(source, "NULLABLE_TYPE_OF_ANNOTATION_MEMBER", vec![]);
                        continue;
                    }
                    let ids = standard_class_ids();
                    let Some(cid) = ty.class_id() else {
                        reporter.report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER", vec![]);
                        continue;
                    };
                    if ids.primitive_types.contains(&cid) || ids.unsigned_types.contains(&cid) || cid == ids.string || cid == ids.kclass || ids.primitive_array_type_by_element_type.values().any(|&id| id == cid) || ids.unsigned_array_type_by_element_type.values().any(|&id| id == cid) || allowed_kind(ctx, ty) { continue; }
                    if cid == ids.array {
                        let arg = ty.type_arguments().first().and_then(|p| p.type_or_none()).map(|t| fully_expanded(ctx, t));
                        if arg.is_some_and(|t| !t.is_marked_nullable() && (matches!(t.class_id(), Some(id) if id == ids.string || id == ids.kclass) || allowed_kind(ctx, t))) {
                            if !p.is_vararg && !matches!(ty.type_arguments().first(), Some(Projection::Invariant(_))) { reporter.report_deprecation(source, "PROJECTION_IN_TYPE_OF_ANNOTATION_MEMBER", vec![], ctx.language()); }
                            continue;
                        }
                    }
                    reporter.report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER", vec![]);
                }
            },
            DeclKind::Property(p) if p.from_parameter.is_some() => {},
            DeclKind::Function(_) if !member.source.is_real() => {},
            _ => reporter.report(member.source, "ANNOTATION_CLASS_MEMBER", vec![]),
        }
    }
}

// Non-primitive arrays break annotation cycles, as in CycleChecker.parameterHasCycle.
fn annotation_cycle(ctx: &CheckerContext<'_>, target: ktrs_sema::symbols::ClassSymbol, ty: TypeId, seen: &mut std::collections::HashSet<ktrs_sema::symbols::ClassSymbol>) -> bool {
    let ty = fully_expanded(ctx, ty);
    let ids = standard_class_ids();
    if matches!(ty.class_id(), Some(id) if id == ids.array || id == ids.kclass) { return false; }
    if !ty.type_arguments().is_empty() {
        return ty.type_arguments().iter().filter_map(|p| p.type_or_none()).any(|t| annotation_cycle(ctx, target, t, seen));
    }
    let Some(class) = class_symbol(ctx, ty).filter(|&c| ctx.r.class_kind(c) == Some(ClassKind::AnnotationClass)) else { return false };
    if class == target { return true; }
    if class.data().origin.is_java() || !seen.insert(class) { return false; }
    let Some(phase) = ctx.bodies.phase() else { return false };
    let ss = phase.scope_session(ctx.session);
    let mut constructors = Vec::new();
    ss.declared_member_scope(class).process_declared_constructors(&mut |c| constructors.push(c));
    constructors.into_iter().filter_map(|c| c.data().signature.get()).flat_map(|s| s.value_parameters.iter()).any(|p| p.vararg_element.is_none() && annotation_cycle(ctx, target, p.ty, seen))
}
