//! Port of FirSupertypesChecker and FirPrimaryConstructorSuperTypeChecker from
//! compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration of the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust;
//! explicit supertype refs are paired with their resolved symbol types.

use std::collections::HashSet;
use ktrs_sema::hir::{ClassKind, DeclKind, Modality, Modifiers, Source, TypeRefKind};
use ktrs_syntax::SyntaxKind as K;
use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::{class_symbol, fully_expanded};

pub fn supertypes_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    if !d.decl.source.is_real() { return; }
    let Some(symbol) = d.class() else { return };
    let Some(types) = symbol.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len()) else { return };
    let mut seen = HashSet::new();
    let mut class_appeared = false;
    for (index, (&r, &ty)) in k.super_types.iter().zip(types).enumerate() {
        let t = d.arena.type_ref(r);
        if !t.source.is_real() { continue; }
        let expanded = fully_expanded(ctx, ty);
        if matches!(&t.kind, TypeRefKind::User { nullable: true, .. } | TypeRefKind::Function { nullable: true, .. }) {
            reporter.report(t.source, "NULLABLE_SUPERTYPE", vec![]);
        } else if expanded.is_marked_nullable() {
            reporter.report_deprecation(t.source, "NULLABLE_SUPERTYPE_THROUGH_TYPEALIAS", vec![], ctx.language());
        }
        let Some(superclass) = class_symbol(ctx, expanded) else { continue };
        let Some(kind) = ctx.r.class_kind(superclass) else { continue };
        if !seen.insert(superclass) {
            reporter.report(t.source, "SUPERTYPE_APPEARS_TWICE", vec![]);
        }
        if kind != ClassKind::Interface {
            if class_appeared { reporter.report(t.source, "MANY_CLASSES_IN_SUPERTYPE_LIST", vec![]); }
            class_appeared = true;
            if k.class_kind == ClassKind::Interface { reporter.report(t.source, "INTERFACE_WITH_SUPERCLASS", vec![]); }
        }
        if kind == ClassKind::Object {
            reporter.report(t.source, "SINGLETON_IN_SUPERTYPE", vec![]);
        } else if ctx.r.class_status(superclass).modality == Modality::Final {
            reporter.report(t.source, "FINAL_SUPERTYPE", vec![]);
        }
        if k.delegate_fields.iter().any(|(i, _)| *i as usize == index) && kind != ClassKind::Interface {
            reporter.report(t.source, "DELEGATION_NOT_TO_INTERFACE", vec![]);
        }
    }
}

/// SourceNavigator.isInConstructorCallee: the type ref is below CONSTRUCTOR_CALLEE.
fn is_constructor_callee(ctx: &CheckerContext<'_>, source: Source) -> bool {
    if source.node.is_none() { return false; }
    let node = ktrs_syntax::NodeId(source.node.0);
    ctx.tree.parent(node).is_some_and(|p| ctx.tree.kind(p) == K::CONSTRUCTOR_CALLEE)
}

pub fn primary_constructor_supertype_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    if k.class_kind == ClassKind::EnumEntry { return; }
    let primary = k.declarations.iter().find_map(|&id| match &d.arena.decl(id).kind {
        DeclKind::Constructor(c) if c.is_primary && !c.is_error => Some(c), _ => None,
    });
    if k.class_kind == ClassKind::Interface || primary.is_none() {
        for &r in &k.super_types {
            let source = d.arena.type_ref(r).source;
            if source.is_real() && is_constructor_callee(ctx, source) {
                reporter.report(source, if k.class_kind == ClassKind::Interface { "SUPERTYPE_INITIALIZED_IN_INTERFACE" } else { "SUPERTYPE_INITIALIZED_WITHOUT_PRIMARY_CONSTRUCTOR" }, vec![]);
            }
        }
        return;
    }
    if d.decl.modifiers.has(Modifiers::EXPECT | Modifiers::EXTERNAL) || ctx.containing_declarations.iter().any(|c| c.decl.modifiers.has(Modifiers::EXPECT | Modifiers::EXTERNAL)) { return; }
    let Some(call) = primary.and_then(|p| p.delegated_call).and_then(|code| crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, code)) else { return };
    if call.expr.source.is_real() || matches!(call.expr.kind, ktrs_sema::hir::ExprKind::MultiDelegatedConstructorCall { .. }) { return; }
    // FirExpressionsResolveTransformer.transformDelegatedConstructorCall selects the first
    // CLASS supertype for an implicit super call (not enums, annotations or singletons).
    // ktrs keeps the raw implicit constructed ref, so perform that selection on header types.
    let Some(symbol) = d.class() else { return };
    let Some(types) = symbol.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len()) else { return };
    for (&r, &ty) in k.super_types.iter().zip(types) {
        let Some(superclass) = class_symbol(ctx, ty) else { continue };
        if ctx.r.class_kind(superclass) != Some(ClassKind::Class) { continue; }
        let source = d.arena.type_ref(r).source;
        let name = superclass.class_id().as_fq_name().as_string();
        // FirJvmPrimaryConstructorSuperTypeCheckerPlatformComponent.
        if !source.is_real() || matches!(name.as_str(), "kotlin.Any" | "kotlin.Enum" | "java.lang.Record") { return; }
        reporter.report(source, "SUPERTYPE_NOT_INITIALIZED", vec![]);
        return;
    }
}
