//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirExtensionShadowedByMemberChecker.kt and `isExtensionShadowedByMember` of
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/overloads/
//! FirDeclarationOverloadabilityHelperImpl.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! The visibility of a member is decided without a dispatch receiver (as upstream) but only for
//! public members and internal members of this or a friend source module; protected, private,
//! package-private members and internal members of libraries count as invisible, so the
//! warning is not reported for them. A member with context parameters shadows only an
//! extension without context parameters when it has none either (`isShadowingContextParameters`
//! for non-empty lists is not ported).

use ktrs_sema::hir::{DeclKind, Visibility};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::declaration::annotation_target::annotation_class;
use crate::checkers::declaration::conflicts::{flat_signature, flat_signature_for_possibly_shadowed_extension, is_equally_or_more_specific};
use crate::checkers::expression::deprecation::{callable_deprecation, Level};
use crate::checkers::helpers::class_symbol;
use crate::checkers::symbol_renderer::{callable_status, symbol_with_containing_declaration};

/// `FirExtensionShadowedByMemberChecker` (`Regular` and `ForExpectDeclaration` together).
pub fn extension_shadowed_by_member_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let is_function = match &d.decl.kind {
        DeclKind::Function(_) => true,
        DeclKind::Property(_) => false,
        _ => return,
    };
    let Some(declaration) = d.callable() else { return };
    let status = callable_status(ctx.r, declaration);
    let Some(receiver) = declaration.data().signature.get().and_then(|s| s.receiver) else { return };
    if has_hides_members(ctx, d, declaration)
        || ctx.with_types(|c| c.is_nullable_type(receiver))
        || declaration.name().is_special()
        || status.has(sf::ACTUAL)
        || status.has(sf::OVERRIDE)
    {
        return;
    }
    // `isCompanionExtension` needs CompanionBlocksAndExtensions, which no released version enables.
    let Some(receiver_class) = class_symbol(ctx, receiver) else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(receiver_class);
    let name = declaration.name();

    let shadowing_member = if is_function {
        first(|f| scope.process_functions_by_name(name, f), |m| is_visible(ctx, m) && shadows(ctx, m, declaration))
    } else {
        first(|f| scope.process_properties_by_name(name, f), |m| is_visible(ctx, m) && !is_extension(m))
    };
    if let Some(member) = shadowing_member {
        if callable_deprecation(ctx, member).map(|d| d.level) != Some(Level::Hidden) && !is_hidden_jdk_member(member) {
            reporter.report(d.decl.source, "EXTENSION_SHADOWED_BY_MEMBER", vec![symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(member))]);
            return;
        }
    }
    if !is_function {
        return;
    }
    let mut properties = Vec::new();
    scope.process_properties_by_name(name, &mut |p| properties.push(p));
    for property in properties {
        if !is_visible(ctx, property) || is_extension(property) || has_context_parameters(property) {
            continue;
        }
        let Some(return_type) = property.data().return_type.get().copied() else { continue };
        let Some(return_class) = class_symbol(ctx, return_type) else { continue };
        let return_scope = phase.scope_session(ctx.session).unsubstituted_scope(return_class);
        let invoke = first(
            |f| return_scope.process_functions_by_name(Name::new("invoke"), f),
            |m| is_visible(ctx, m) && callable_status(ctx.r, m).has(sf::OPERATOR) && shadows(ctx, m, declaration),
        );
        if let Some(invoke) = invoke {
            let render = |s| symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(s));
            reporter.report(d.decl.source, "EXTENSION_FUNCTION_SHADOWED_BY_MEMBER_PROPERTY_WITH_INVOKE", vec![render(property), render(invoke)]);
            return;
        }
    }
}

/// The first member `process` yields that satisfies `condition`.
fn first(process: impl FnOnce(&mut dyn FnMut(CallableSymbol)), condition: impl Fn(CallableSymbol) -> bool) -> Option<CallableSymbol> {
    let mut found = None;
    process(&mut |m| {
        if found.is_none() && condition(m) {
            found = Some(m);
        }
    });
    found
}

/// `hasAnnotation(HidesMembers)`: the symbol's annotations, or for local declarations (whose
/// symbols get no annotations) the resolved annotation calls of the declaration.
fn has_hides_members(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, c: CallableSymbol) -> bool {
    let id = "kotlin/internal/HidesMembers";
    c.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id.as_string() == id))
        || d.decl.annotations.iter().any(|&a| annotation_class(ctx, d.arena, a).and_then(|t| t.class_id()).is_some_and(|c| c.as_string() == id))
}

/// A JDK member that a JVM-mapped scope hides from calls (`isEmpty` of `java.lang.String` on
/// `kotlin.String`): `getDeprecation` is `HIDDEN` for it.
fn is_hidden_jdk_member(c: CallableSymbol) -> bool {
    crate::java::mapped::hidden_everywhere_beside_super_calls_status(crate::member_scopes::original_or_self(c)).is_some()
}

fn is_extension(c: CallableSymbol) -> bool {
    c.data().signature.get().is_some_and(|s| s.receiver.is_some())
}

fn has_context_parameters(c: CallableSymbol) -> bool {
    c.data().signature.get().is_some_and(|s| !s.context_parameters.is_empty())
}

/// `isVisible` with `dispatchReceiver = null`, for the visibilities this port decides (see the
/// module documentation).
fn is_visible(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    match callable_status(ctx.r, c).visibility {
        Visibility::Public => true,
        Visibility::Internal => match crate::member_scopes::unwrap_fake_overrides(c).data().origin.session() {
            Some(s) => s == ctx.session || ctx.r.session(ctx.session).friends.contains(&s),
            None => false,
        },
        _ => false,
    }
}

/// `FirFunctionSymbol.shadows(extension)` (`isExtensionFunctionShadowedByMemberFunction`).
fn shadows(ctx: &CheckerContext<'_>, member: CallableSymbol, extension: CallableSymbol) -> bool {
    if is_extension(member) {
        return false;
    }
    let (Some(m), Some(e)) = (member.data().signature.get(), extension.data().signature.get()) else { return false };
    if e.value_parameters.len() != m.value_parameters.len() {
        return false;
    }
    let vararg_position = |s: &ktrs_sema::symbols::Signature| s.value_parameters.iter().position(|p| p.vararg_element.is_some());
    if vararg_position(e) != vararg_position(m) {
        return false;
    }
    let (member_status, extension_status) = (callable_status(ctx.r, member), callable_status(ctx.r, extension));
    if extension_status.has(sf::OPERATOR) && !member_status.has(sf::OPERATOR) {
        return false;
    }
    if extension_status.has(sf::INFIX) && !member_status.has(sf::INFIX) {
        return false;
    }
    if extension.data().type_parameters.len() != member.data().type_parameters.len() {
        return false;
    }
    let extension_has_stable_names = extension_status.has(sf::HAS_STABLE_PARAMETER_NAMES);
    let member_has_stable_names = member_status.has(sf::HAS_STABLE_PARAMETER_NAMES);
    for (ep, mp) in e.value_parameters.iter().zip(&m.value_parameters) {
        if ep.has_default && !mp.has_default {
            return false;
        }
        if extension_has_stable_names && (!member_has_stable_names || ep.name != mp.name) {
            return false;
        }
    }
    // `isExtensionShadowedByMember`.
    if !is_equally_or_more_specific(ctx, &flat_signature_for_possibly_shadowed_extension(extension), &flat_signature(member, true)) {
        return false;
    }
    m.context_parameters.is_empty()
}
