//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirNotImplementedOverrideChecker.kt and `getImplementationStatus` of
//! checkers/FirHelpers.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//! Of the delegation diagnostics only MANY_IMPL_MEMBER_NOT_IMPLEMENTED for several delegates
//! with the same signature and ABSTRACT_MEMBER_INCORRECTLY_DELEGATED are ported (not
//! `*_BY_DELEGATION`, `DELEGATED_MEMBER_HIDES_SUPERTYPE_OVERRIDE`);
//! `VAR_IMPLEMENTED_BY_INHERITED_VAL` and invisible abstract members are not ported.

use ktrs_sema::hir::{ClassKind, DeclKind, Desugaring, Modality, SrcKind};
use ktrs_sema::symbols::{status_flags, CallableKind, CallableSymbol, ClassSymbol};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::member_scopes::override_checker::{get_non_subsumed_overridden_symbols, is_method_of_any, is_trivial_intersection};
use crate::member_scopes::{self, is_delegated, is_intersection_override, MemberWithBaseScope, ScopeRef};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    NotImplemented,
    AmbiguouslyInherited,
    Other,
}

fn modality(c: CallableSymbol) -> Modality {
    member_scopes::status(c).modality
}

fn containing_class(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<ClassSymbol> {
    member_scopes::containing_class_lookup_tag(c).and_then(|id| ctx.r.class_like(ctx.session, id))
}

/// `subjectToManyNotImplemented`.
fn subject_to_many_not_implemented(ctx: &CheckerContext<'_>, symbols: &[CallableSymbol]) -> bool {
    let (mut class_impl, mut iface_impl, mut iface_abstract) = (0, 0, 0);
    for s in symbols {
        let iface = containing_class(ctx, *s).is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Interface));
        if modality(*s) != Modality::Abstract {
            if iface {
                iface_impl += 1;
            } else {
                class_impl += 1;
            }
        } else if iface {
            iface_abstract += 1;
        }
        if class_impl + iface_impl > 1 || iface_impl > 0 && iface_abstract > 0 {
            return true;
        }
    }
    false
}

/// `getImplementationStatus`.
fn implementation_status(ctx: &CheckerContext<'_>, s: CallableSymbol, class: ClassSymbol, scope: ScopeRef, env: &dyn crate::member_scopes::ScopeEnv) -> Status {
    let containing = containing_class(ctx, s);
    if member_scopes::delegated::multiple_delegates_with_the_same_signature(s) && containing == Some(class) {
        return Status::AmbiguouslyInherited;
    }
    if is_intersection_override(s) {
        let member = MemberWithBaseScope { member: s, base_scope: scope };
        let non_subsumed = get_non_subsumed_overridden_symbols(member);
        let trivial = is_trivial_intersection(member);
        if containing == Some(class) && !trivial && subject_to_many_not_implemented(ctx, &non_subsumed) {
            return Status::AmbiguouslyInherited;
        }
        let mut abstract_from_class = false;
        let mut interface_delegation = false;
        for i in &non_subsumed {
            let unwrapped = member_scopes::unwrap_fake_overrides(*i);
            let from_class = containing_class(ctx, unwrapped).is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Class));
            if modality(*i) == Modality::Abstract {
                abstract_from_class |= from_class;
            } else if is_delegated(*i) {
                interface_delegation = true;
            }
        }
        if abstract_from_class && !interface_delegation {
            return Status::NotImplemented;
        }
    }
    if s.kind() == CallableKind::Function && ctx.r.class_status(class).has(status_flags::DATA) && is_method_of_any(env, s) {
        return Status::Other;
    }
    match modality(s) {
        Modality::Final => Status::Other,
        _ if containing == Some(class) && s.data().origin.is_source() => Status::Other,
        Modality::Abstract => Status::NotImplemented,
        _ => Status::Other,
    }
}

/// `FirNotImplementedOverrideChecker`.
pub fn not_implemented_override_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let source = d.decl.source;
    if source.node.is_none() || !(source.is_real() || source.kind == SrcKind::Desugared(Desugaring::EnumInitializer)) {
        return;
    }
    if matches!(k.class_kind, ClassKind::AnnotationClass | ClassKind::EnumClass) {
        return;
    }
    let Some(class) = d.class() else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    let status = ctx.r.class_status(class);
    if status.has(status_flags::EXPECT) {
        return;
    }
    let can_have_abstract = matches!(status.modality, Modality::Abstract | Modality::Sealed) || k.class_kind == ClassKind::Interface && status.modality == Modality::Open;
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let ss = phase.scope_session(ctx.session);
    let scope = ss.unsubstituted_scope(class);
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    let mut not_implemented = Vec::new();
    let mut invisible = Vec::new();
    let mut ambiguous = Vec::new();
    // `manyImplementationsDelegationSymbols`.
    let mut many_delegates = Vec::new();
    // `isIncorrectlyDelegated`: an object whose delegate is the object itself (`object B : A by B`).
    // The supertypes delegated to the object itself; a delegated member belongs to such a
    // delegate when every delegate is one, or when it is declared by that supertype.
    let mut self_delegated_supertypes: Vec<ktrs_sema::name::ClassId> = Vec::new();
    let mut all_delegates_are_self = false;
    if k.class_kind == ClassKind::Object && !k.delegate_fields.is_empty() {
        let supertypes = class.data().supertypes.get();
        for &(index, field) in &k.delegate_fields {
            let DeclKind::Field { initializer, .. } = &d.arena.decl(field).kind else { continue };
            let ty = crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, *initializer).and_then(|root| root.ty());
            if ty.map(|t| crate::checkers::helpers::fully_expanded(ctx, t)).and_then(|t| t.class_id()) == Some(class.class_id()) {
                if let Some(id) = supertypes.and_then(|s| s.get(index as usize)).and_then(|t| crate::checkers::helpers::fully_expanded(ctx, *t).class_id()) {
                    self_delegated_supertypes.push(id);
                }
            }
        }
        all_delegates_are_self = self_delegated_supertypes.len() == k.delegate_fields.len();
    }
    let mut incorrectly_delegated: Vec<CallableSymbol> = Vec::new();
    for name in names {
        let mut collect = |s: CallableSymbol| {
            if is_delegated(s) && !is_intersection_override(s) {
                if member_scopes::delegated::multiple_delegates_with_the_same_signature(s) {
                    many_delegates.push(s);
                }
                // `isIncorrectlyDelegated`.
                // `delegatedWrapperData.wrapped`: the member of the delegated supertype's scope.
                let wrapped = s.data().original;
                let owners = [wrapped.and_then(|w| w.data().dispatch_class), Some(member_scopes::original_or_self(s)).and_then(|o| o.data().dispatch_class)];
                if all_delegates_are_self || owners.iter().flatten().any(|o| self_delegated_supertypes.contains(o)) {
                    incorrectly_delegated.push(s);
                }
                return;
            }
            match implementation_status(ctx, s, class, scope, ss.env) {
                Status::NotImplemented if super::implementation_mismatch::is_visible_in_class(ctx, class, s) => not_implemented.push(s),
                Status::NotImplemented => invisible.push(s),
                Status::AmbiguouslyInherited => ambiguous.push(s),
                Status::Other => {}
            }
        };
        scope.process_callables_by_name_once(name, &mut collect);
    }
    // `RENDER_CLASS_OR_OBJECT_QUOTED`.
    let class_name = crate::checkers::symbol_renderer::class_or_object_quoted(class);
    if !can_have_abstract {
        let from_interface_or_enum = |s: &CallableSymbol| {
            containing_class(ctx, member_scopes::unwrap_fake_overrides(*s)).is_some_and(|c| matches!(ctx.r.class_kind(c), Some(ClassKind::Interface | ClassKind::EnumClass)))
        };
        let (iface, other): (Vec<CallableSymbol>, Vec<CallableSymbol>) = not_implemented.iter().partition(|s| from_interface_or_enum(s));
        let containing = ctx.containing_declarations.last();
        let is_enum_entry_initializer = matches!(containing.map(|c| &c.decl.kind), Some(DeclKind::EnumEntry { .. })) && source.kind == SrcKind::Desugared(Desugaring::EnumInitializer);
        // `prefix("member:", "members:", SYMBOLS_ON_NEXT_LINES)` of the unwrapped symbols.
        let names = |v: &[CallableSymbol]| {
            let prefix = if v.len() == 1 { "member:" } else { "members:" };
            let symbols: String = v.iter().map(|s| format!("\n{}", crate::checkers::symbol_renderer::callable(ctx.r, ctx.session, member_scopes::unwrap_fake_overrides(*s)))).collect();
            format!("{prefix}{symbols}")
        };
        if is_enum_entry_initializer && !iface.is_empty() {
            // `RENDER_ENUM_ENTRY_QUOTED`: `Enum entry 'E.A'`.
            let enum_class = ctx.containing_declarations.iter().rev().skip(1).find_map(|c| match c.symbol {
                Some(crate::checkers::context::Sym::Class(e)) => Some(e.class_id().short_name().as_str().to_string()),
                _ => None,
            });
            let entry_name = containing.map(|c| c.decl.name.as_str().to_string()).unwrap_or_default();
            let entry = match enum_class {
                Some(e) => format!("Enum entry '{e}.{entry_name}'"),
                None => format!("Enum entry '{entry_name}'"),
            };
            reporter.report(source, "ABSTRACT_MEMBER_NOT_IMPLEMENTED_BY_ENUM_ENTRY", vec![entry, names(&iface)]);
        } else if !iface.is_empty() {
            reporter.report(source, "ABSTRACT_MEMBER_NOT_IMPLEMENTED", vec![class_name.clone(), names(&iface)]);
        }
        if !other.is_empty() {
            reporter.report(source, "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED", vec![class_name.clone(), names(&other)]);
        }
        if !incorrectly_delegated.is_empty() {
            reporter.report_deprecation(source, "ABSTRACT_MEMBER_INCORRECTLY_DELEGATED", vec![class_name.clone(), names(&incorrectly_delegated)], ctx.language());
        }
    }
    if !can_have_abstract && !invisible.is_empty() {
        let prefix = if invisible.len() == 1 { "member:" } else { "members:" };
        let symbols: String = invisible.iter().map(|s| format!("\n{}", crate::checkers::symbol_renderer::callable(ctx.r, ctx.session, *s))).collect();
        reporter.report(source, "INVISIBLE_ABSTRACT_MEMBER_FROM_SUPER_ERROR", vec![class.class_id().short_name().as_str().to_string(), format!("{prefix}{symbols}")]);
    }
    for s in &many_delegates {
        reporter.report(source, "MANY_IMPL_MEMBER_NOT_IMPLEMENTED", vec![class_name.clone(), s.name().as_str().into()]);
    }
    if !many_delegates.is_empty() {
        return;
    }
    for s in ambiguous {
        let intersections = get_non_subsumed_overridden_symbols(MemberWithBaseScope { member: s, base_scope: scope });
        let (abstract_ones, impl_ones): (Vec<CallableSymbol>, Vec<CallableSymbol>) = intersections.iter().partition(|i| modality(**i) == Modality::Abstract);
        let from_class = |v: &[CallableSymbol]| v.iter().any(|i| containing_class(ctx, *i).is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Class)));
        if from_class(&impl_ones) {
            reporter.report(source, "MANY_IMPL_MEMBER_NOT_IMPLEMENTED", vec![class_name.clone(), s.name().as_str().into()]);
        } else {
            if can_have_abstract && from_class(&abstract_ones) {
                return;
            }
            reporter.report(source, "MANY_INTERFACES_MEMBER_NOT_IMPLEMENTED", vec![class_name.clone(), s.name().as_str().into()]);
        }
    }
}
