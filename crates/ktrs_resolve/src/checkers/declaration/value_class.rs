//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirValueClassDeclarationChecker.kt, `getValueClassTypeRecursionType` of
//! checkers/FirHelpers.kt and checkers.jvm/.../FirJvmInlineApplicabilityChecker.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Not ported: the rules of full value classes (`FullValueClasses`, experimental: the checker
//! reports nothing when it is enabled), typed `equals` (`CustomEqualsInValueClasses`,
//! experimental), VALUE_CLASS_CANNOT_HAVE_CONTEXT_RECEIVERS (`ContextReceivers`, experimental).
//! The recursion check follows source classes only (a binary value class cannot contain a
//! source one), and the least upper bound of a type parameter only when it has one bound.

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{ClassKind, DeclKind, DeclOrigin, Modality, Modifiers};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::types::{TypeId, TypeKind};
use ktrs_syntax::{NodeId, SyntaxKind as K};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::declaration::class_kinds::primary_constructor_decl;
use crate::checkers::declaration::supertypes::regular_class;
use crate::checkers::features;
use crate::checkers::helpers::{fully_expanded, has_backing_field};
use crate::member_scopes;

fn jvm_inline() -> ClassId {
    ClassId::from_string("kotlin/jvm/JvmInline")
}

/// `hasAnnotation(JvmInline)` on the class's annotation calls.
fn jvm_inline_annotation(ctx: &CheckerContext<'_>, d: &DeclNode<'_>) -> Option<ktrs_sema::hir::ExprId> {
    let id = jvm_inline();
    d.decl.annotations.iter().copied().find(|&a| crate::checkers::declaration::annotation_target::annotation_class(ctx, d.arena, a).and_then(|t| fully_expanded(ctx, t).class_id()) == Some(id))
}

/// `FirJvmInlineApplicabilityChecker`.
pub fn jvm_inline_applicability_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let is_value = d.decl.modifiers.has(Modifiers::VALUE);
    let annotation = jvm_inline_annotation(ctx, d);
    if let Some(a) = annotation {
        // Also the deprecated `inline class` syntax (no `value` keyword).
        if !is_value {
            reporter.report(d.arena.expr(a).source, "JVM_INLINE_WITHOUT_VALUE_CLASS", vec![]);
        }
        return;
    }
    if !is_value || d.class().is_some_and(|c| ctx.r.class_status(c).has(sf::EXPECT)) || k.class_kind != ClassKind::Class {
        return;
    }
    if features::supports(ctx.language(), features::FullValueClasses) {
        return;
    }
    let parameter_count = primary_constructor_decl(d, k).and_then(|id| match &d.arena.decl(id).kind {
        DeclKind::Constructor(c) => Some(c.value_parameters.len()),
        _ => None,
    });
    // More parameters are reported by FirValueClassDeclarationChecker.
    if parameter_count == Some(1) {
        reporter.report(d.decl.source, "VALUE_CLASS_WITHOUT_JVM_INLINE_ANNOTATION", vec![]);
    }
}

/// `FirValueClassDeclarationChecker` (`Regular` and `ForExpectClass` together cover every
/// class).
pub fn value_class_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    let status = ctx.r.class_status(class);
    // `isInlineOrValue` (local classes have `INLINE` for the `inline` keyword).
    if k.class_kind != ClassKind::Class || !(status.has(sf::VALUE_CLASS) || status.has(sf::INLINE)) {
        return;
    }
    if features::supports(ctx.language(), features::FullValueClasses) {
        return;
    }
    let prefix = "Value";
    let source = d.decl.source;
    if status.has(sf::INNER) || k.class_id.is_local() {
        reporter.report(source, "VALUE_CLASS_NOT_TOP_LEVEL", vec![]);
    }
    if status.modality != Modality::Final {
        reporter.report(source, "VALUE_CLASS_NOT_FINAL", vec![prefix.into()]);
    }
    if let Some(types) = class.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len()) {
        for (&r, &ty) in k.super_types.iter().zip(types.iter()) {
            let type_ref = d.arena.type_ref(r);
            if matches!(type_ref.kind, ktrs_sema::hir::TypeRefKind::ImplicitBuiltin(_)) || ty.is_error() {
                continue;
            }
            let Some(symbol) = regular_class(ctx, fully_expanded(ctx, ty)) else { continue };
            if ctx.r.class_kind(symbol) == Some(ClassKind::Interface) {
                continue;
            }
            reporter.report(type_ref.source, "VALUE_CLASS_CANNOT_EXTEND_CLASSES", vec![prefix.into()]);
        }
    }
    if is_subtype_of_cloneable(ctx, class) {
        reporter.report(source, "VALUE_CLASS_CANNOT_BE_CLONEABLE", vec![]);
    }

    let primary = primary_constructor_decl(d, k);
    let primary_parameters: Vec<(Name, ktrs_sema::hir::DeclId)> = match primary.map(|id| &d.arena.decl(id).kind) {
        Some(DeclKind::Constructor(c)) => c.value_parameters.iter().map(|&p| (d.arena.decl(p).name, p)).collect(),
        _ => Vec::new(),
    };
    // `primaryConstructorParametersByName` (a map: the last parameter of a name wins).
    let parameter_named = |name: Name| primary_parameters.iter().rev().find(|(n, _)| *n == name).map(|(_, p)| *p);
    let mut primary_properties: Vec<(Name, ktrs_sema::hir::DeclId)> = Vec::new();
    for &m in &k.declarations {
        let member = d.arena.decl(m);
        match &member.kind {
            DeclKind::Class(_) => {
                if member.modifiers.has(Modifiers::INNER) {
                    reporter.report(member.source, "INNER_CLASS_INSIDE_VALUE_CLASS", vec![prefix.into()]);
                }
            }
            DeclKind::Property(p) => {
                let is_fake = !member.source.is_real();
                if parameter_named(member.name).is_some() && is_fake {
                    primary_properties.push((member.name, m));
                } else if let Some(delegate) = p.delegate {
                    let delegate_source = crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, delegate).map(|e| e.expr.source);
                    if let Some(s) = delegate_source {
                        reporter.report(s, "DELEGATED_PROPERTY_INSIDE_VALUE_CLASS", vec![]);
                    }
                } else if !is_fake {
                    let Some(Sym::Callable(symbol)) = ctx.symbol_of(d.arena, m) else { continue };
                    let property_status = crate::checkers::symbol_renderer::callable_status(ctx.r, symbol);
                    if has_backing_field(ctx, d.arena, p, symbol, &property_status) {
                        reporter.report(member.source, "PROPERTY_WITH_BACKING_FIELD_INSIDE_VALUE_CLASS", vec![]);
                    }
                }
            }
            _ => {}
        }
    }
    check_delegate_fields(ctx, d, k, &primary_parameters, reporter);
    check_reserved_members(ctx, d, class, reporter);

    let primary_decl = primary.map(|id| d.arena.decl(id));
    let primary_is_real = primary_decl.is_some_and(|p| p.source.is_real() && !p.source.node.is_none());
    if primary_is_real {
        let primary_decl = primary_decl.expect("checked above");
        // `primaryConstructorParametersByName.size`.
        let mut names: Vec<Name> = primary_parameters.iter().map(|(n, _)| *n).collect();
        names.sort_by_key(|n| n.as_str());
        names.dedup();
        if names.len() != 1 {
            let value_modifier = value_modifier(ctx, source);
            if names.len() > 1 && jvm_inline_annotation(ctx, d).is_none() && value_modifier.is_some() {
                let message = "The feature \"full value classes\" is experimental and should be enabled explicitly. This can be done by supplying the compiler argument '-XXLanguage:+FullValueClasses', but note that no stability guarantees are provided.";
                reporter.report(value_modifier.expect("checked above"), "UNSUPPORTED_FEATURE", vec![message.into()]);
            } else {
                let prefix = if ctx.settings.compiler_before(2, 4) { "Inline" } else { prefix };
                reporter.report(primary_decl.source, "INLINE_CLASS_CONSTRUCTOR_WRONG_PARAMETERS_SIZE", vec![prefix.into()]);
            }
            return;
        }
    } else {
        // `AllowExpectValueClassesWithNoPrimaryConstructor` is experimental.
        reporter.report(source, "ABSENCE_OF_PRIMARY_CONSTRUCTOR_FOR_VALUE_CLASS", vec!["value".into()]);
        return;
    }

    let is_final = status.modality == Modality::Final;
    let mut seen: FxHashSet<Name> = FxHashSet::default();
    for &(name, p) in primary_parameters.iter().rev() {
        if !seen.insert(name) {
            continue;
        }
        let parameter = d.arena.decl(p);
        let DeclKind::ValueParameter(vp) = &parameter.kind else { continue };
        let property = primary_properties.iter().rev().find(|(n, _)| *n == name).map(|(_, id)| d.arena.decl(*id));
        let type_ref_source = d.arena.type_ref(vp.type_ref).source;
        let ty = match ctx.symbol_of(d.arena, p) {
            Some(Sym::Callable(c)) => c.data().return_type.get().copied(),
            _ => None,
        };
        // `isNotFinalReadOnly`.
        let is_not_final_read_only = match property {
            None => true,
            Some(property) => {
                let is_val = matches!(&property.kind, DeclKind::Property(pp) if !pp.is_var);
                vp.is_vararg || !is_val || has_open_modifier(ctx, parameter.source)
            }
        };
        if is_final && is_not_final_read_only {
            reporter.report(parameter.source, "VALUE_CLASS_CONSTRUCTOR_NOT_FINAL_READ_ONLY_PARAMETER", vec![prefix.into()]);
            continue;
        }
        let Some(ty) = ty.filter(|t| !t.is_error()) else { continue };
        let expanded = fully_expanded(ctx, ty);
        let is_unit_or_nothing = !expanded.is_marked_nullable() && matches!(expanded.class_id(), Some(id) if id == ktrs_sema::standard::standard_class_ids().unit || id == ktrs_sema::standard::standard_class_ids().nothing);
        if is_unit_or_nothing {
            reporter.report(type_ref_source, "VALUE_CLASS_HAS_INAPPLICABLE_PARAMETER_TYPE", vec![expanded.class_id().expect("checked above").as_string(), prefix.into()]);
            continue;
        }
        match recursion_type(ctx, ty, &mut FxHashSet::default()) {
            Some(Recursion::Plain) => reporter.report(type_ref_source, "VALUE_CLASS_CANNOT_BE_RECURSIVE", vec![]),
            Some(Recursion::ViaTypeParameters) => reporter.report_deprecation(type_ref_source, "VALUE_CLASS_CANNOT_BE_RECURSIVE_VIA_TYPE_PARAMETERS", vec![], ctx.language()),
            None => {}
        }
    }
}

/// `hasModifier(OPEN_KEYWORD)` of a parameter (its source's modifier list).
fn has_open_modifier(ctx: &CheckerContext<'_>, source: ktrs_sema::hir::Source) -> bool {
    !source.node.is_none()
        && ctx.tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST).is_some_and(|list| ctx.tree.children(list).any(|m| ctx.tree.kind(m) == K::OPEN_KEYWORD))
}

/// `getModifier(VALUE_KEYWORD)` of the class.
fn value_modifier(ctx: &CheckerContext<'_>, source: ktrs_sema::hir::Source) -> Option<ktrs_sema::hir::Source> {
    if source.node.is_none() {
        return None;
    }
    let list = ctx.tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST)?;
    let keyword = ctx.tree.children(list).find(|&m| ctx.tree.kind(m) == K::VALUE_KEYWORD)?;
    Some(ktrs_sema::hir::Source::real(ktrs_sema::hir::Src(keyword.0)))
}

/// `ClassId.isCloneableId()`.
fn is_cloneable_id(id: ClassId) -> bool {
    let s = id.as_fq_name().as_string();
    s == "kotlin.Cloneable" || s == "java.lang.Cloneable"
}

/// `isSubtypeOfCloneable`: the class or one of its (transitive) supertypes is `Cloneable`.
fn is_subtype_of_cloneable(ctx: &CheckerContext<'_>, class: ClassSymbol) -> bool {
    let mut visited: FxHashSet<ClassId> = FxHashSet::default();
    let mut stack = vec![class];
    while let Some(c) = stack.pop() {
        if !visited.insert(c.class_id()) {
            continue;
        }
        if is_cloneable_id(c.class_id()) {
            return true;
        }
        let Some(supertypes) = c.data().supertypes.get() else { continue };
        for &t in supertypes.iter() {
            if t.is_error() {
                continue;
            }
            let Some(id) = fully_expanded(ctx, t).lower_bound_if_flexible().class_id() else { continue };
            if is_cloneable_id(id) {
                return true;
            }
            if let Some(s) = ctx.r.class_like(ctx.session, id) {
                stack.push(s);
            }
        }
    }
    false
}

/// The delegate fields (`FirField.isSynthetic`) of `: I by e` where `e` is not a primary
/// constructor parameter. Unresolved initializers are not reported.
fn check_delegate_fields(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, k: &ktrs_sema::hir::ClassDecl, primary_parameters: &[(Name, ktrs_sema::hir::DeclId)], reporter: &mut Reporter<'_>) {
    let parameter_symbols: Vec<CallableSymbol> = primary_parameters
        .iter()
        .filter_map(|(_, p)| match ctx.symbol_of(d.arena, *p) {
            Some(Sym::Callable(c)) => Some(c),
            _ => None,
        })
        .collect();
    for &m in &k.declarations {
        let field = d.arena.decl(m);
        if field.origin != DeclOrigin::DelegateField {
            continue;
        }
        let DeclKind::Field { type_ref, initializer } = &field.kind else { continue };
        let Some(root) = crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, *initializer) else { continue };
        if let Some(symbol) = crate::checkers::helpers::resolved_callable(&root) {
            if parameter_symbols.contains(&symbol) {
                continue;
            }
        }
        reporter.report(d.arena.type_ref(*type_ref).source, "VALUE_CLASS_CANNOT_IMPLEMENT_INTERFACE_BY_DELEGATION", vec![]);
    }
}

/// The reserved names (`box`, `unbox`, and without `CustomEqualsInValueClasses` `equals`,
/// `hashCode`) among the functions of the class's scope.
fn check_reserved_members(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class: ClassSymbol, reporter: &mut Reporter<'_>) {
    let Some(phase) = ctx.bodies.phase() else { return };
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    for reserved in ["box", "unbox", "equals", "hashCode"] {
        let mut found: Vec<CallableSymbol> = Vec::new();
        scope.process_functions_by_name(Name::new(reserved), &mut |f| found.push(f));
        for f in found {
            let function = member_scopes::unwrap_fake_overrides(f);
            if member_scopes::status(function).modality == Modality::Abstract {
                continue;
            }
            let Some(containing) = member_scopes::containing_class_lookup_tag(function) else { continue };
            if containing == class.class_id() {
                let Origin::Source { file, decl, .. } = function.data().origin else { continue };
                let function_source = ctx.r.hir_file(file).decl(decl).source;
                if function_source.is_real() && file == ctx.file_id() {
                    reporter.report(function_source, "RESERVED_MEMBER_INSIDE_VALUE_CLASS", vec![reserved.into()]);
                }
            } else if let Some(containing) = ctx.r.class_like(ctx.session, containing) {
                if ctx.r.class_kind(containing) == Some(ClassKind::Interface) {
                    reporter.report(d.decl.source, "RESERVED_MEMBER_FROM_INTERFACE_INSIDE_VALUE_CLASS", vec![containing.class_id().short_name().as_str().into(), reserved.into()]);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Recursion {
    Plain,
    ViaTypeParameters,
}

/// The primary constructor parameter types of a source value class with an inline
/// representation (one parameter); `None` for other classes.
fn inline_class_parameter_types(ctx: &CheckerContext<'_>, class: ClassSymbol) -> Option<Vec<TypeId>> {
    if !ctx.r.class_status(class).has(sf::VALUE_CLASS) {
        return None;
    }
    let Origin::Source { file, .. } = class.data().origin else { return None };
    let hir = ctx.r.hir_file(file);
    let members = class.data().members.get()?;
    let primary = members.constructors.iter().find(|ctor| match ctor.data().origin {
        Origin::Source { decl, .. } => matches!(&hir.decl(decl).kind, DeclKind::Constructor(c) if c.is_primary),
        _ => false,
    })?;
    let parameters = &primary.data().signature.get()?.value_parameters;
    (parameters.len() == 1).then(|| parameters.iter().map(|p| p.ty).collect())
}

/// `getValueClassTypeRecursionType`.
fn recursion_type(ctx: &CheckerContext<'_>, t: TypeId, visited: &mut FxHashSet<TypeId>) -> Option<Recursion> {
    if t.is_error() {
        return None;
    }
    let expanded = fully_expanded(ctx, t);
    let (class, expected) = match regular_class(ctx, expanded) {
        Some(c) => (c, Recursion::Plain),
        None => {
            // `leastUpperBound` of a type parameter type with a single bound.
            let TypeKind::TypeParameter { param, .. } = expanded.lower_bound_if_flexible().kind() else { return None };
            let [bound] = param.bounds() else { return None };
            (regular_class(ctx, fully_expanded(ctx, *bound))?, Recursion::ViaTypeParameters)
        }
    };
    let parameter_types = inline_class_parameter_types(ctx, class)?;
    if !visited.insert(t) {
        return Some(expected);
    }
    let has_recursion = parameter_types.iter().any(|&p| recursion_type(ctx, p, visited).is_some());
    visited.remove(&t);
    has_recursion.then_some(expected)
}
