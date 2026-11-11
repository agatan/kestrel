//! Ports of FirDataClassPrimaryConstructorChecker, FirConstructorAllowedChecker,
//! FirManyCompanionObjectsChecker, FirNestedClassChecker, FirLocalEntityNotAllowedChecker,
//! FirEnumClassSimpleChecker and FirTypeParametersInObjectChecker from compiler/fir/checkers/
//! checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration of the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
use ktrs_sema::hir::{ClassKind, DeclKind, Modality, Modifiers, Visibility};
use ktrs_syntax::{NodeId, SyntaxKind as K};
use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::class_symbol;

pub fn class_kind_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let named = matches!(d.decl.kind, DeclKind::Class(_));
    if named && k.class_kind == ClassKind::Class && d.decl.modifiers.has(Modifiers::DATA) {
        let primary = k.declarations.iter().find_map(|&id| match &d.arena.decl(id).kind {
            DeclKind::Constructor(c) if c.is_primary && !c.is_error => Some((d.arena.decl(id), c)), _ => None,
        });
        if let Some((decl, primary)) = primary {
            if primary.value_parameters.is_empty() { reporter.report(decl.source, "DATA_CLASS_WITHOUT_PARAMETERS", vec![]); }
            for &id in &primary.value_parameters {
                let p = d.arena.decl(id);
                let DeclKind::ValueParameter(v) = &p.kind else { continue };
                if v.is_vararg { reporter.report(p.source, "DATA_CLASS_VARARG_PARAMETER", vec![]); }
                if v.val_or_var.is_none() { reporter.report(p.source, "DATA_CLASS_NOT_PROPERTY_PARAMETER", vec![]); }
            }
        } else { reporter.report(d.decl.source, "DATA_CLASS_WITHOUT_PARAMETERS", vec![]); }
    }
    if named {
        let mut companion = false;
        for &id in &k.declarations {
            let member = d.arena.decl(id);
            if matches!(member.kind, DeclKind::Class(_)) && member.modifiers.has(Modifiers::COMPANION) {
                if companion { reporter.report(member.source, "MANY_COMPANION_OBJECTS", vec![]); }
                companion = true;
            }
        }
        if k.is_local && k.class_kind == ClassKind::Object && !d.decl.modifiers.has(Modifiers::COMPANION) {
            reporter.report(d.decl.source, "LOCAL_OBJECT_NOT_ALLOWED", vec![d.decl.name.as_str().into()]);
        }
        if k.is_local && k.class_kind == ClassKind::Interface && !ctx.containing_declarations.last().is_some_and(|c| matches!(c.symbol, Some(Sym::Class(_)))) {
            reporter.report(d.decl.source, "LOCAL_INTERFACE_NOT_ALLOWED", vec![d.decl.name.as_str().into()]);
        }
        if k.class_kind == ClassKind::EnumClass {
            if let Some(&p) = k.type_parameters.first() { reporter.report(d.arena.decl(p).source, "TYPE_PARAMETERS_IN_ENUM", vec![]); }
            if let Some(types) = d.class().and_then(|s| s.data().supertypes.get()).filter(|ts| ts.len() == k.super_types.len()) {
                for (&r, &t) in k.super_types.iter().zip(types) {
                    let Some(c) = class_symbol(ctx, t) else { continue };
                    if ctx.r.class_kind(c) != Some(ClassKind::Interface) {
                        if c.class_id().as_fq_name().as_string() != "kotlin.Enum" { reporter.report(d.arena.type_ref(r).source, "CLASS_IN_SUPERTYPE_FOR_ENUM", vec![]); }
                        break;
                    }
                }
            }
        }
        check_nested(ctx, d, k, reporter);
    }
    if (k.class_kind == ClassKind::Object || !named) && !d.decl.source.node.is_none() && ctx.tree.first_child_of_kind(NodeId(d.decl.source.node.0), K::TYPE_PARAMETER_LIST).is_some() {
        reporter.report(d.decl.source, "TYPE_PARAMETERS_IN_OBJECT", vec![]);
    }
}

fn check_nested(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, k: &ktrs_sema::hir::ClassDecl, reporter: &mut Reporter<'_>) {
    let companion = d.decl.modifiers.has(Modifiers::COMPANION);
    if !companion && k.is_local && matches!(k.class_kind, ClassKind::Object | ClassKind::EnumClass | ClassKind::EnumEntry) { return; }
    let Some(owner) = ctx.containing_declarations.last() else { return };
    let (DeclKind::Class(parent) | DeclKind::AnonymousObject(parent)) = &owner.decl.kind else { return };
    if companion && !owner.decl.modifiers.has(Modifiers::INNER) { return; }
    let inner = d.decl.modifiers.has(Modifiers::INNER);
    let anonymous = ctx.containing_declarations.iter().any(|c| matches!(c.decl.kind, DeclKind::AnonymousObject(_)));
    if !inner && (parent.class_kind == ClassKind::EnumEntry && !companion || owner.decl.modifiers.has(Modifiers::INNER) || parent.is_local || anonymous) {
        let description = match k.class_kind { ClassKind::Class => "Class", ClassKind::Interface => "Interface", ClassKind::Object if companion => "Companion object", ClassKind::Object => "Object", ClassKind::EnumClass => "Enum class", ClassKind::EnumEntry => "Enum entry", ClassKind::AnnotationClass => "Annotation class" };
        if k.is_local && companion {
            reporter.report_deprecation(d.decl.source, "NESTED_CLASS_NOT_ALLOWED_IN_LOCAL", vec![description.into()], ctx.language());
        } else { reporter.report(d.decl.source, "NESTED_CLASS_NOT_ALLOWED", vec![description.into()]); }
    }
}

pub fn constructor_allowed_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Constructor(_) = &d.decl.kind else { return };
    if !d.decl.source.is_real() || d.decl.source.node.is_none() { return; }
    if !matches!(ctx.tree.kind(NodeId(d.decl.source.node.0)), K::PRIMARY_CONSTRUCTOR | K::SECONDARY_CONSTRUCTOR) { return; }
    let Some(owner) = ctx.containing_declarations.last() else { return };
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &owner.decl.kind else { return };
    match k.class_kind {
        ClassKind::Object | ClassKind::EnumEntry => reporter.report(d.decl.source, "CONSTRUCTOR_IN_OBJECT", vec![]),
        ClassKind::Interface => reporter.report(d.decl.source, "CONSTRUCTOR_IN_INTERFACE", vec![]),
        ClassKind::EnumClass if d.callable().and_then(|c| c.data().status.get()).is_some_and(|s| s.visibility != Visibility::Private) => reporter.report(d.decl.source, "NON_PRIVATE_CONSTRUCTOR_IN_ENUM", vec![]),
        ClassKind::Class if matches!(owner.decl.kind, DeclKind::AnonymousObject(_)) => reporter.report(d.decl.source, "CONSTRUCTOR_IN_OBJECT", vec![]),
        ClassKind::Class if owner.symbol.is_some_and(|s| matches!(s, Sym::Class(c) if ctx.r.class_status(c).modality == Modality::Sealed)) && d.decl.modifiers.has(Modifiers::PUBLIC | Modifiers::INTERNAL) => reporter.report(d.decl.source, "NON_PRIVATE_OR_PROTECTED_CONSTRUCTOR_IN_SEALED", vec![]),
        _ => {},
    }
}
