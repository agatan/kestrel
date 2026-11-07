//! `FirVisibilityChecker.isVisible` for call candidates: a port of compiler/fir/semantics.api/src/
//! org/jetbrains/kotlin/fir/FirVisibilityChecker.kt (`isVisible`, `isSpecificDeclarationVisible`,
//! `canSeePrivateMemberOf`, `canSeeProtectedMemberOf`, `doesReceiverFitForProtectedVisibility`)
//! and of compiler/fir/fir-jvm/.../FirJvmVisibilityChecker.kt (`platformVisibilityCheck`: Java
//! package-private and protected-and-package) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! The containing-class check (`parentDeclarationSequence`) walks the declaring classes of the
//! member, ignoring the receiver-based variant used for fake overrides.

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::{ClassId, FqName};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::types::{Projection, TypeId};

use crate::member_scopes::{self, ModuleKey};

use super::atoms::AtomExpr;
use super::candidate::Candidate;
use super::{ContainingDeclaration, ExprKind, ResolutionHost};

/// The declaration whose visibility is checked.
#[derive(Clone, Copy)]
enum Decl {
    Callable(CallableSymbol),
    Class(ClassSymbol),
}

/// `visibilityChecker.isVisible(declaration, candidate)`.
pub fn is_visible(host: &dyn ResolutionHost, symbol: CallableSymbol, candidate: &Candidate) -> bool {
    let dispatch_type = candidate.dispatch_receiver().map(|r| receiver_type_for_visibility(host, &r.expr, r.resolved_type(host)));
    let original = member_scopes::original_or_self(symbol);
    if !is_specific_declaration_visible(host, Decl::Callable(original), dispatch_type) {
        return false;
    }
    // `parentDeclarationSequence(...).all { isSpecificDeclarationVisible(parent) }`.
    let session = host.session();
    let mut parent = original.data().dispatch_class;
    while let Some(c) = parent {
        let Some(cs) = session.resolver.class_like(session.session, c) else { break };
        if !is_specific_declaration_visible(host, Decl::Class(cs), None) {
            return false;
        }
        parent = c.outer();
    }
    true
}

/// The type of a dispatch receiver for protected checks (`super` uses the type of `this`).
fn receiver_type_for_visibility(host: &dyn ResolutionHost, e: &AtomExpr, t: TypeId) -> TypeId {
    if let AtomExpr::Expr(e) = e {
        if matches!(host.expr_kind(*e), ExprKind::SuperReceiver) {
            if let Some(this) = host.tower_data_context().implicit_value_storage.last_dispatch_receiver() {
                return this.ty();
            }
        }
    }
    t
}

fn visibility_of(decl: Decl) -> Visibility {
    match decl {
        Decl::Callable(s) => s.data().status.get().map_or(Visibility::Public, |st| st.visibility),
        Decl::Class(c) => c.data().status.get().map_or(Visibility::Public, |st| st.visibility),
    }
}

fn origin_of(decl: Decl) -> Origin {
    match decl {
        Decl::Callable(s) => s.data().origin,
        Decl::Class(c) => c.data().origin,
    }
}

/// `getOwnerLookupTag()`: the containing class of a member.
fn owner_class(decl: Decl) -> Option<ClassId> {
    match decl {
        Decl::Callable(s) => member_scopes::containing_class_lookup_tag(s),
        Decl::Class(c) => c.class_id().outer(),
    }
}

fn package_of(decl: Decl) -> FqName {
    match decl {
        Decl::Callable(s) => s.data().id.package,
        Decl::Class(c) => c.class_id().package(),
    }
}

fn module_of(decl: Decl) -> ModuleKey {
    ModuleKey::of(origin_of(decl))
}

fn use_site_module(host: &dyn ResolutionHost) -> ModuleKey {
    ModuleKey::Session(host.session().session)
}

fn is_static(decl: Decl) -> bool {
    match decl {
        Decl::Callable(s) => s.data().status.get().is_some_and(|st| st.has(sf::STATIC)),
        Decl::Class(_) => true,
    }
}

fn is_variable_or_named_function(decl: Decl) -> bool {
    matches!(decl, Decl::Callable(s) if matches!(s.kind(), CallableKind::Function | CallableKind::Property | CallableKind::Field | CallableKind::SyntheticProperty))
}

fn is_specific_declaration_visible(host: &dyn ResolutionHost, decl: Decl, dispatch_type: Option<TypeId>) -> bool {
    match visibility_of(decl) {
        Visibility::Public | Visibility::Unknown | Visibility::Local => true,
        Visibility::Internal => {
            let m = module_of(decl);
            m == use_site_module(host) || host.session().scope_session.env.is_friend_module(m)
        }
        Visibility::Private | Visibility::PrivateToThis => {
            if module_of(decl) != use_site_module(host) {
                return false;
            }
            match owner_class(decl) {
                None => match origin_of(decl) {
                    Origin::Source { file, .. } | Origin::Local { file, .. } => file == host.file(),
                    _ => true,
                },
                Some(owner) => can_see_private_member_of(host, decl, owner, dispatch_type),
            }
        }
        Visibility::Protected => match owner_class(decl) {
            Some(owner) => can_see_protected_member_of(host, decl, owner, dispatch_type),
            None => false,
        },
        Visibility::PackagePrivate => package_of(decl) == use_site_package(host),
        Visibility::ProtectedAndPackage => {
            package_of(decl) == use_site_package(host) || owner_class(decl).is_some_and(|owner| can_see_protected_member_of(host, decl, owner, dispatch_type))
        }
    }
}

fn use_site_package(host: &dyn ResolutionHost) -> FqName {
    let s = host.session();
    s.resolver.hir_file(host.file()).package
}

fn containing_classes(host: &dyn ResolutionHost) -> Vec<ClassSymbol> {
    host.containing_declarations()
        .iter()
        .filter_map(|d| match d {
            ContainingDeclaration::Class(c) => Some(*c),
            _ => None,
        })
        .collect()
}

/// `ownerIfCompanion`.
fn owner_if_companion(host: &dyn ResolutionHost, c: ClassId) -> Option<ClassId> {
    let outer = c.outer()?;
    let s = host.session();
    let sym = s.resolver.class_like(s.session, c)?;
    s.resolver.is_companion(sym).then_some(outer)
}

fn can_see_private_member_of(host: &dyn ResolutionHost, decl: Decl, owner: ClassId, dispatch_type: Option<TypeId>) -> bool {
    if let Some(companion_owner) = owner_if_companion(host, owner) {
        return can_see_private_member_of(host, decl, companion_owner, dispatch_type);
    }
    if let (Some(t), false) = (dispatch_type, is_static(decl)) {
        if let Decl::Callable(s) = decl {
            if let Some(receiver_class) = member_scopes::containing_class_lookup_tag(s) {
                let s2 = host.session();
                let star = star_projected(host, receiver_class, true);
                if let Some(star) = star {
                    if !s2.ctx.is_subtype_of_types(t, star, false) {
                        return false;
                    }
                }
            }
        }
    }
    containing_classes(host).iter().any(|c| c.class_id() == owner)
}

fn star_projected(host: &dyn ResolutionHost, class: ClassId, nullable: bool) -> Option<TypeId> {
    let s = host.session();
    let sym = s.resolver.class_like(s.session, class)?;
    let args: ktrs_sema::types::Args = sym.data().type_parameters.iter().map(|_| Projection::Star).collect();
    Some(TypeId::class(class, args, nullable))
}

fn is_subclass_of(host: &dyn ResolutionHost, class: ClassSymbol, owner: ClassId) -> bool {
    if class.class_id() == owner {
        return true;
    }
    let ctx = host.session().ctx;
    let Some(owner_star) = star_projected(host, owner, false) else { return false };
    let Some(class_star) = star_projected(host, class.class_id(), false) else { return false };
    ctx.is_subtype_of_types(class_star, owner_star, false)
}

fn can_see_protected_member_of(host: &dyn ResolutionHost, decl: Decl, owner: ClassId, dispatch_type: Option<TypeId>) -> bool {
    let is_static = matches!(decl, Decl::Callable(s) if s.data().status.get().is_some_and(|st| st.has(sf::STATIC)));
    let dispatch_type = dispatch_type.filter(|_| !is_static);
    if can_see_private_member_of(host, decl, owner, dispatch_type) {
        return true;
    }
    let ctx = host.session().ctx;
    for class in containing_classes(host) {
        if let Some(companion_owner) = dispatch_type.and_then(|t| t.lower_bound_if_flexible().class_id()).and_then(|c| owner_if_companion(host, c)) {
            if is_subclass_of(host, class, companion_owner) {
                return true;
            }
        }
        if !is_subclass_of(host, class, owner) {
            continue;
        }
        if !is_variable_or_named_function(decl) {
            return true;
        }
        let Some(t) = dispatch_type else { return true };
        let Some(class_star) = star_projected(host, class.class_id(), false) else { continue };
        if ctx.is_subtype_of_types(ctx.fully_expanded_type(t), class_star, false) {
            return true;
        }
        if matches!(decl, Decl::Callable(s) if s.kind() == CallableKind::SyntheticProperty) && class.class_id().package() == owner.package() {
            return true;
        }
    }
    false
}
