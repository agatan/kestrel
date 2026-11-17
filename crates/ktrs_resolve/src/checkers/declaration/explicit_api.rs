//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/syntax/
//! FirExplicitApiDeclarationChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. `isFullValueClass` is false (full value classes are experimental).

use ktrs_sema::hir::{ClassKind, DeclKind, Desugaring, SrcKind, TypeRefKind};
use ktrs_sema::symbols::status_flags as sf;
use ktrs_sema::symbols::{AnnotationValue, CallableSymbol, ClassSymbol};
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::effective_visibility::{EffectiveVisibility as EV, Visibilities};
use crate::session::ExplicitApiMode;

/// `FirExplicitApiDeclarationChecker`.
pub fn explicit_api_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let language = ctx.language();
    let state = (language.explicit_api_mode != ExplicitApiMode::Disabled).then_some(language.explicit_api_mode);
    let return_types_state = (language.explicit_return_types != ExplicitApiMode::Disabled).then_some(language.explicit_return_types);
    if state.is_none() && return_types_state.is_none() {
        return;
    }
    let source = d.decl.source;
    let source_kind_is_real = source.kind == SrcKind::Real;
    if !source_kind_is_real && source.kind != SrcKind::Desugared(Desugaring::PropertyFromParameter) {
        return;
    }
    // `element !is FirMemberDeclaration`; enum entries do not have visibilities.
    match &d.decl.kind {
        DeclKind::Class(_) | DeclKind::AnonymousObject(_) | DeclKind::TypeAlias { .. } | DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::Property(_) | DeclKind::PropertyAccessor(_) | DeclKind::ValueParameter(_) | DeclKind::AnonymousFunction(_) => {}
        _ => return,
    }
    let vis = Visibilities::new(ctx);
    let effective = match d.symbol {
        Some(Sym::Class(c)) => vis.of_class(c),
        Some(Sym::Callable(c)) => vis.of_callable(c),
        _ => None,
    };
    let Some(effective) = effective else { return };
    if !public_api(effective) && !published_api(ctx, d.symbol) {
        return;
    }
    let container = ctx.containing_declarations.last();
    let container_effective = container.and_then(|c| match c.symbol {
        Some(Sym::Class(c)) => vis.of_class(c),
        Some(Sym::Callable(c)) => vis.of_callable(c),
        _ => None,
    });
    if container_effective.is_some_and(|v| !public_api(v)) {
        return;
    }
    if let Some(state) = state {
        check_visibility_modifier(ctx, state, d, reporter);
    }
    if source_kind_is_real {
        check_explicit_return_type(state.or(return_types_state).expect("one mode is enabled"), d, reporter);
    }
}

/// `EffectiveVisibility.publicApi`.
fn public_api(v: EV) -> bool {
    matches!(v, EV::Public | EV::Protected(_) | EV::ProtectedBound)
}

/// `publishedApiEffectiveVisibility != null`: the declaration or one of its containing classes
/// is annotated with `@PublishedApi`.
fn published_api(ctx: &CheckerContext<'_>, symbol: Option<Sym>) -> bool {
    let id = ktrs_sema::standard::standard_class_ids().annotations.published_api;
    let has = |a: Option<&Box<[AnnotationValue]>>| a.is_some_and(|a| a.iter().any(|x| x.class_id == id));
    let class_chain = |c: Option<ktrs_sema::name::ClassId>| {
        let mut next = c;
        while let Some(id) = next {
            let Some(class) = ctx.r.class_like(ctx.session, id) else { return false };
            if has(class.data().annotations.get()) {
                return true;
            }
            next = id.outer();
        }
        false
    };
    match symbol {
        Some(Sym::Class(c)) => class_chain(Some(c.class_id())),
        Some(Sym::Callable(c)) => has(c.data().annotations.get()) || class_chain(c.data().dispatch_class),
        _ => false,
    }
}

/// `checkVisibilityModifier`.
fn check_visibility_modifier(ctx: &CheckerContext<'_>, state: ExplicitApiMode, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let node = NodeId(d.decl.source.node.0);
    let has_visibility = ctx.tree.first_child_of_kind(node, K::MODIFIER_LIST).is_some_and(|list| {
        ctx.tree.children(list).any(|m| matches!(ctx.tree.kind(m), K::PUBLIC_KEYWORD | K::PRIVATE_KEYWORD | K::PROTECTED_KEYWORD | K::INTERNAL_KEYWORD))
    });
    if has_visibility || explicit_visibility_is_not_required(ctx, d) {
        return;
    }
    let factory = if state == ExplicitApiMode::Strict { "NO_EXPLICIT_VISIBILITY_IN_API_MODE" } else { "NO_EXPLICIT_VISIBILITY_IN_API_MODE_WARNING" };
    reporter.report(d.decl.source, factory, vec![]);
}

/// `explicitVisibilityIsNotRequired`: primary constructors, accessors, value parameters,
/// anonymous functions; properties of data and annotation classes; overrides and local
/// declarations.
fn explicit_visibility_is_not_required(ctx: &CheckerContext<'_>, d: &DeclNode<'_>) -> bool {
    match &d.decl.kind {
        DeclKind::Constructor(c) if c.is_primary => true,
        DeclKind::PropertyAccessor(_) | DeclKind::ValueParameter(_) | DeclKind::AnonymousFunction(_) => true,
        DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::Property(_) => {
            if matches!(d.decl.kind, DeclKind::Property(_)) {
                let containing_class = ctx.containing_declarations.last().and_then(|c| match (c.symbol, &c.decl.kind) {
                    (Some(Sym::Class(s)), DeclKind::Class(cd)) => Some((s, cd.class_kind)),
                    _ => None,
                });
                if let Some((class, kind)) = containing_class {
                    if is_data(class) || kind == ClassKind::AnnotationClass {
                        return true;
                    }
                }
            }
            let Some(c) = d.callable() else { return false };
            is_override(c) || is_local_declared_in_block(d)
        }
        _ => false,
    }
}

fn is_data(class: ClassSymbol) -> bool {
    class.data().status.get().is_some_and(|s| s.has(sf::DATA))
}

fn is_override(c: CallableSymbol) -> bool {
    c.data().status.get().is_some_and(|s| s.has(sf::OVERRIDE))
}

/// `isLocalDeclaredInBlock`.
fn is_local_declared_in_block(d: &DeclNode<'_>) -> bool {
    match &d.decl.kind {
        DeclKind::Function(f) => f.is_local,
        DeclKind::Property(p) => p.is_local,
        DeclKind::Constructor(c) => c.is_local,
        _ => false,
    }
}

/// `checkExplicitReturnType`.
fn check_explicit_return_type(state: ExplicitApiMode, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // `returnTypeCheckIsApplicable`: properties and single-expression functions (not accessors)
    // without an explicit return type.
    let return_type = match &d.decl.kind {
        DeclKind::Property(p) => p.return_type,
        DeclKind::Function(f) if f.has_expression_body => f.return_type,
        _ => return,
    };
    let type_ref = d.arena.type_ref(return_type);
    if type_ref.source.kind == SrcKind::Real && !type_ref.source.node.is_none() && !matches!(type_ref.kind, TypeRefKind::Implicit) {
        return;
    }
    let factory = if state == ExplicitApiMode::Strict { "NO_EXPLICIT_RETURN_TYPE_IN_API_MODE" } else { "NO_EXPLICIT_RETURN_TYPE_IN_API_MODE_WARNING" };
    reporter.report(d.decl.source, factory, vec![]);
}
