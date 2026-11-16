//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/{FirLocalEntityNotAllowedChecker,FirConstructorAllowedChecker,
//! FirTypeParametersInObjectChecker,FirManyCompanionObjectsChecker,FirNestedClassChecker,
//! FirThrowableSubclassChecker,FirEnumClassSimpleChecker,FirDataClassPrimaryConstructorChecker,
//! FirNotImplementedOverrideSimpleEnumEntryChecker,FirEnumEntriesRedeclarationChecker,
//! FirInlineClassDeclarationChecker}.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. REPL snippets do not exist here (`isReplSnippetDeclaration` is always false).

use ktrs_sema::hir::{ClassDecl, ClassKind, DeclId, DeclKind, Modality, Modifiers, Source, Visibility};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::TypeId;
use ktrs_syntax::{NodeId, SyntaxKind as K};

use crate::checkers::context::{CheckerContext, Containing, DeclNode, Reporter, Sym};
use crate::checkers::helpers::{fully_expanded, is_subtype_of};
use crate::member_scopes;

fn class_symbol_of(c: &Containing<'_>) -> Option<ClassSymbol> {
    match c.symbol {
        Some(Sym::Class(k)) => Some(k),
        _ => None,
    }
}

/// `FirLocalEntityNotAllowedChecker`.
pub fn local_entity_not_allowed_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    // `Visibilities.Local` of the raw builder (also classes nested in local ones and in enum
    // entry bodies; the resolved status may say otherwise).
    if !d.decl.modifiers.has(Modifiers::LOCAL) {
        return;
    }
    let container_is_class = ctx.containing_declarations.last().is_some_and(|c| class_symbol_of(c).is_some());
    let name = d.decl.name.as_str().to_string();
    match k.class_kind {
        ClassKind::Object if !ctx.r.is_companion(class) => reporter.report(d.decl.source, "LOCAL_OBJECT_NOT_ALLOWED", vec![name]),
        ClassKind::Interface if !container_is_class => reporter.report(d.decl.source, "LOCAL_INTERFACE_NOT_ALLOWED", vec![name]),
        _ => {}
    }
}

/// `FirConstructorAllowedChecker`.
pub fn constructor_allowed_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(container) = ctx.containing_declarations.last() else { return };
    let Some(containing_class) = class_symbol_of(container) else { return };
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &container.decl.kind else { return };
    let source = d.decl.source;
    if source.node.is_none() {
        return;
    }
    let node = NodeId(source.node.0);
    if !matches!(ctx.tree.kind(node), K::PRIMARY_CONSTRUCTOR | K::SECONDARY_CONSTRUCTOR) {
        return;
    }
    match k.class_kind {
        ClassKind::Object | ClassKind::EnumEntry => reporter.report(source, "CONSTRUCTOR_IN_OBJECT", vec![]),
        ClassKind::Interface => reporter.report(source, "CONSTRUCTOR_IN_INTERFACE", vec![]),
        ClassKind::EnumClass => {
            let Some(c) = d.callable() else { return };
            if crate::checkers::symbol_renderer::callable_status(ctx.r, c).visibility != Visibility::Private {
                reporter.report(source, "NON_PRIVATE_CONSTRUCTOR_IN_ENUM", vec![]);
            }
        }
        ClassKind::Class => {
            if matches!(container.decl.kind, DeclKind::AnonymousObject(_)) {
                reporter.report(source, "CONSTRUCTOR_IN_OBJECT", vec![]);
            } else if ctx.r.class_status(containing_class).modality == Modality::Sealed {
                let Some(list) = ctx.tree.first_child_of_kind(node, K::MODIFIER_LIST) else { return };
                let has_illegal_modifier = ctx.tree.children(list).any(|m| matches!(ctx.tree.kind(m), K::PUBLIC_KEYWORD | K::INTERNAL_KEYWORD));
                if has_illegal_modifier {
                    reporter.report(source, "NON_PRIVATE_OR_PROTECTED_CONSTRUCTOR_IN_SEALED", vec![]);
                }
            }
        }
        ClassKind::AnnotationClass => {}
    }
}

/// `FirTypeParametersInObjectChecker`.
pub fn type_parameters_in_object_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let is_object = match &d.decl.kind {
        DeclKind::Class(k) => k.class_kind == ClassKind::Object,
        DeclKind::AnonymousObject(k) => k.class_kind == ClassKind::Class,
        _ => false,
    };
    let source = d.decl.source;
    if !is_object || source.node.is_none() {
        return;
    }
    if ctx.tree.first_child_of_kind(NodeId(source.node.0), K::TYPE_PARAMETER_LIST).is_some() {
        reporter.report(source, "TYPE_PARAMETERS_IN_OBJECT", vec![]);
    }
}

/// `FirManyCompanionObjectsChecker`.
pub fn many_companion_objects_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let mut has_companion = false;
    for &m in &k.declarations {
        let member = d.arena.decl(m);
        if matches!(member.kind, DeclKind::Class(_)) && member.modifiers.has(Modifiers::COMPANION) {
            if has_companion {
                reporter.report(member.source, "MANY_COMPANION_OBJECTS", vec![]);
            }
            has_companion = true;
        }
    }
}

/// `FirNestedClassChecker`.
pub fn nested_class_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    let is_companion = ctx.r.is_companion(class);
    let is_local = k.class_id.is_local();
    // Local enums / objects / companion objects are reported with other diagnostics; the
    // exception is the companion of a local inner class.
    if !is_companion && matches!(k.class_kind, ClassKind::Object | ClassKind::EnumEntry | ClassKind::EnumClass) && is_local {
        return;
    }
    let Some(container) = ctx.containing_declarations.last() else { return };
    let Some(containing) = class_symbol_of(container) else { return };
    let (DeclKind::Class(ck) | DeclKind::AnonymousObject(ck)) = &container.decl.kind else { return };
    let container_is_inner = matches!(container.decl.kind, DeclKind::Class(_)) && ctx.r.is_inner(containing);
    if is_companion && !container_is_inner {
        return;
    }
    let is_inner = ctx.r.is_inner(class);
    let description = description(k, is_companion);
    // Since 1.3, enum entries can contain inner classes only (companion objects are reported as
    // WRONG_MODIFIER_CONTAINING_DECLARATION).
    if ck.class_kind == ClassKind::EnumEntry && !is_inner && !is_companion {
        reporter.report(d.decl.source, "NESTED_CLASS_NOT_ALLOWED", vec![description.into()]);
        return;
    }
    // `effectiveVisibility == Local`: the class id of a local class or of a class nested in one.
    let container_is_local = ck.class_id.is_local();
    let is_inside_anonymous_object = ctx.containing_declarations.iter().any(|c| matches!(c.decl.kind, DeclKind::AnonymousObject(_)));
    if !is_inner && (container_is_inner || container_is_local || is_inside_anonymous_object) {
        if is_local && is_companion {
            reporter.report_deprecation(d.decl.source, "NESTED_CLASS_NOT_ALLOWED_IN_LOCAL", vec![description.into()], ctx.language());
        } else {
            reporter.report(d.decl.source, "NESTED_CLASS_NOT_ALLOWED", vec![description.into()]);
        }
    }
}

/// `FirRegularClass.description` of FirNestedClassChecker.
fn description(k: &ClassDecl, is_companion: bool) -> &'static str {
    match k.class_kind {
        ClassKind::Class => "Class",
        ClassKind::Interface => "Interface",
        ClassKind::EnumClass => "Enum class",
        ClassKind::EnumEntry => "Enum entry",
        ClassKind::AnnotationClass => "Annotation class",
        ClassKind::Object if is_companion => "Companion object",
        ClassKind::Object => "Object",
    }
}

fn throwable() -> TypeId {
    TypeId::class(standard_class_ids().throwable, ktrs_sema::types::Args::new(), false)
}

/// `FirThrowableSubclassChecker`.
pub fn throwable_subclass_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    let Some(supertypes) = class.data().supertypes.get() else { return };
    let throwable = throwable();
    if !supertypes.iter().any(|&t| !t.is_error() && is_subtype_of(ctx, fully_expanded(ctx, t), throwable)) {
        return;
    }
    let is_anonymous = matches!(d.decl.kind, DeclKind::AnonymousObject(_));
    let is_local = k.class_id.is_local();
    // `typeParameters`: the declared ones, then the outer ones (which have no source).
    if !k.type_parameters.is_empty() || !k.outer_type_parameters.is_empty() {
        if let Some(&first) = k.type_parameters.first() {
            reporter.report(d.arena.decl(first).source, "GENERIC_THROWABLE_SUBCLASS", vec![]);
        }
        let should_report = is_anonymous || ctx.r.is_inner(class) || is_local;
        if should_report {
            reporter.report(d.decl.source, "INNER_CLASS_OF_GENERIC_THROWABLE_SUBCLASS", vec![]);
        }
    } else if is_local && has_generic_outer_declaration(ctx) {
        reporter.report(d.decl.source, "INNER_CLASS_OF_GENERIC_THROWABLE_SUBCLASS", vec![]);
    }
}

/// `hasGenericOuterDeclaration` (for a local class). Constructors are skipped: their type
/// parameters are those of their class, which comes next.
fn has_generic_outer_declaration(ctx: &CheckerContext<'_>) -> bool {
    for c in ctx.containing_declarations.iter().rev() {
        let has_type_parameters = match &c.decl.kind {
            DeclKind::Function(f) => !f.type_parameters.is_empty(),
            DeclKind::Property(p) => !p.type_parameters.is_empty(),
            DeclKind::Class(k) | DeclKind::AnonymousObject(k) => !k.type_parameters.is_empty() || !k.outer_type_parameters.is_empty(),
            DeclKind::TypeAlias { type_parameters, .. } => !type_parameters.is_empty(),
            _ => false,
        };
        if has_type_parameters {
            return true;
        }
        if let (DeclKind::Class(k), Some(Sym::Class(s))) = (&c.decl.kind, c.symbol) {
            if !k.class_id.is_local() && !ctx.r.is_inner(s) {
                return false;
            }
        }
    }
    false
}

/// The class of a check on `FirClass` and the resolved types of its super type refs (one per
/// ref).
fn super_type_refs<'a>(d: &DeclNode<'a>, k: &'a ClassDecl) -> Option<&'static [TypeId]> {
    d.class()?.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len()).map(|ts| &ts[..])
}

/// `FirEnumClassSimpleChecker`.
pub fn enum_class_simple_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind != ClassKind::EnumClass {
        return;
    }
    if let Some(types) = super_type_refs(d, k) {
        // `findNonInterfaceSupertype`: the class of the (unexpanded) type, type aliases skipped.
        let non_interface = k.super_types.iter().zip(types).find(|(_, &t)| {
            !t.is_error()
                && t.lower_bound_if_flexible().class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).is_some_and(|s| !matches!(s.data().like, ClassLikeKind::TypeAlias) && ctx.r.class_kind(s) != Some(ClassKind::Interface))
        });
        // `Enum` itself: explicit, it is CLASS_CANNOT_BE_EXTENDED_DIRECTLY; implicit, it is fine.
        if let Some((&r, &t)) = non_interface {
            if fully_expanded(ctx, t).class_id() != Some(standard_class_ids().enum_) {
                reporter.report(d.arena.type_ref(r).source, "CLASS_IN_SUPERTYPE_FOR_ENUM", vec![]);
            }
        }
    }
    // `typeParameters`: the declared ones, then the outer ones (which have no source).
    if let Some(&first) = k.type_parameters.first() {
        let source = d.arena.decl(first).source;
        reporter.report(if source.node.is_none() { d.decl.source } else { source }, "TYPE_PARAMETERS_IN_ENUM", vec![]);
    } else if !k.outer_type_parameters.is_empty() {
        reporter.report(d.decl.source, "TYPE_PARAMETERS_IN_ENUM", vec![]);
    }
}

/// `primaryConstructorIfAny` with its declaration id.
pub(crate) fn primary_constructor_decl(d: &DeclNode<'_>, k: &ClassDecl) -> Option<DeclId> {
    k.declarations.iter().copied().find(|&id| matches!(&d.arena.decl(id).kind, DeclKind::Constructor(c) if c.is_primary))
}

/// `FirDataClassPrimaryConstructorChecker`.
pub fn data_class_primary_constructor_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    if k.class_kind != ClassKind::Class || !ctx.r.class_status(class).has(sf::DATA) {
        return;
    }
    let primary = primary_constructor_decl(d, k).map(|id| d.arena.decl(id));
    let Some(primary) = primary.filter(|p| !p.source.node.is_none()) else {
        reporter.report(d.decl.source, "DATA_CLASS_WITHOUT_PARAMETERS", vec![]);
        return;
    };
    let DeclKind::Constructor(c) = &primary.kind else { return };
    if c.value_parameters.is_empty() {
        reporter.report(primary.source, "DATA_CLASS_WITHOUT_PARAMETERS", vec![]);
    }
    for &p in &c.value_parameters {
        let parameter = d.arena.decl(p);
        let DeclKind::ValueParameter(vp) = &parameter.kind else { continue };
        if vp.is_vararg {
            reporter.report(parameter.source, "DATA_CLASS_VARARG_PARAMETER", vec![]);
        }
        if vp.val_or_var.is_none() {
            reporter.report(parameter.source, "DATA_CLASS_NOT_PROPERTY_PARAMETER", vec![]);
        }
    }
}

/// `FirNotImplementedOverrideSimpleEnumEntryChecker` (`Regular` and `ForExpectClass` together
/// cover every class): entries with an initializer are anonymous objects, checked by
/// FirNotImplementedOverrideChecker.
pub fn not_implemented_override_simple_enum_entry_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind != ClassKind::EnumClass {
        return;
    }
    let entries: Vec<(Source, &str)> = k
        .declarations
        .iter()
        .map(|&id| d.arena.decl(id))
        .filter(|e| matches!(e.kind, DeclKind::EnumEntry { initializer: None, .. }) && !e.source.node.is_none())
        .map(|e| (e.source, e.name.as_str()))
        .collect();
    if entries.is_empty() {
        return;
    }
    let Some(class) = d.class() else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let ss = phase.scope_session(ctx.session);
    let scope = ss.unsubstituted_scope(class);
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    let mut not_implemented = Vec::new();
    for name in names {
        scope.process_callables_by_name_once(name, &mut |s| {
            if s.kind() != CallableKind::Constructor && member_scopes::status(s).modality == Modality::Abstract {
                not_implemented.push(s);
            }
        });
    }
    if not_implemented.is_empty() {
        return;
    }
    // `prefix("member:", "members:", SYMBOLS_ON_NEXT_LINES)` of the unwrapped symbols.
    let prefix = if not_implemented.len() == 1 { "member:" } else { "members:" };
    let symbols: String = not_implemented.iter().map(|s| format!("\n{}", crate::checkers::symbol_renderer::callable(ctx.r, ctx.session, member_scopes::unwrap_fake_overrides(*s)))).collect();
    let members = format!("{prefix}{symbols}");
    let enum_name = k.class_id.short_name().as_str().to_string();
    for (source, name) in entries {
        // `RENDER_ENUM_ENTRY_QUOTED`.
        reporter.report(source, "ABSTRACT_MEMBER_NOT_IMPLEMENTED_BY_ENUM_ENTRY", vec![format!("Enum entry '{enum_name}.{name}'"), members.clone()]);
    }
}

/// `FirEnumEntriesRedeclarationChecker`.
pub fn enum_entries_redeclaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::EnumEntry { .. }) && d.decl.name.as_str() == "entries" {
        reporter.report_deprecation(d.decl.source, "DECLARATION_OF_ENUM_ENTRY_ENTRIES", vec![], ctx.language());
    }
}

/// `FirInlineClassDeclarationChecker`: the deprecated `inline class` syntax.
pub fn inline_class_declaration_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::Class(_)) && d.decl.modifiers.has(Modifiers::INLINE) {
        reporter.report(d.decl.source, "INLINE_CLASS_DEPRECATED", vec![]);
    }
}
