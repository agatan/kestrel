//! `FirVisibilityChecker.isVisible` for call candidates: a port of compiler/fir/semantics.api/src/
//! org/jetbrains/kotlin/fir/FirVisibilityChecker.kt (`isVisible`, `isSpecificDeclarationVisible`,
//! `canSeePrivateMemberOf`, `canSeeProtectedMemberOf`, `doesReceiverFitForProtectedVisibility`)
//! and of compiler/fir/fir-jvm/.../FirJvmVisibilityChecker.kt (`platformVisibilityCheck`: Java
//! package-private and protected-and-package) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! and of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/VisibilityUtils.kt
//! (`isVisible(declaration, candidate)`: constructors, static qualifiers, the retry without a
//! smart cast) and `findClassRepresentation` of compiler/fir/semantics.api/src/org/jetbrains/
//! kotlin/fir/resolve/LookupTagUtils.kt.
//!
//! Not modeled: the
//! replacement of a smart-cast dispatch receiver by a rebuilt not-null smart cast (the receiver
//! is only replaced when the original expression itself can be used).

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::{ClassId, FqName};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin};
use ktrs_sema::types::{Projection, TypeId, TypeKind};

use crate::member_scopes::{self, ModuleKey};
use crate::tower_data::ImplicitBoundSymbol;

use super::atoms::{AtomExpr, AtomRef, ConeResolutionAtom};
use super::candidate::Candidate;
use super::{ContainingDeclaration, ExprKind, ResolutionHost};

/// The declaration whose visibility is checked.
#[derive(Clone, Copy)]
enum Decl {
    Callable(CallableSymbol),
    Class(ClassSymbol),
    /// The setter of a property: its own visibility, everything else as `member` (the property,
    /// or the Java method behind a `FirSyntheticPropertyAccessor`).
    Setter { accessor: CallableSymbol, member: CallableSymbol, is_synthetic: bool },
}

/// What the visibility checks read of the dispatch receiver expression.
#[derive(Clone, Copy)]
struct Receiver {
    /// `resolvedType`.
    ty: TypeId,
    /// For `super`: the type of its own dispatch receiver (`this`), used by the protected check.
    super_this_type: Option<TypeId>,
    /// For a `FirThisReceiverExpression`: the class of `calleeReference.boundSymbol` (`None` for
    /// receivers bound to non-classes).
    this_bound: Option<Option<ClassId>>,
    /// `isExplicitReceiverExpression`.
    is_explicit: bool,
    /// The class of a `FirResolvedQualifier` receiver (`qualifierSymbol`, expanded).
    qualifier_class: Option<ClassSymbol>,
    /// `isCallToPropertySetter`: the candidate is the lhs of an assignment.
    is_call_to_property_setter: bool,
}

fn receiver_of(host: &dyn ResolutionHost, expr: &AtomExpr, ty: TypeId) -> Receiver {
    let mut r = Receiver { ty, super_this_type: None, this_bound: None, is_explicit: false, qualifier_class: None, is_call_to_property_setter: false };
    let bound_class = |b: &ImplicitBoundSymbol| match b {
        ImplicitBoundSymbol::Class(c) => Some(c.class_id()),
        _ => None,
    };
    match expr {
        AtomExpr::Expr(e) => {
            r.is_explicit = true;
            match host.expr_kind(*e) {
                ExprKind::SuperReceiver => {
                    r.super_this_type = host.tower_data_context().implicit_value_storage.last_dispatch_receiver().map(|this| this.ty());
                }
                ExprKind::ThisReceiver { implicit_value, is_implicit, .. } => {
                    r.is_explicit = !is_implicit;
                    r.this_bound = Some(implicit_value.as_ref().and_then(|v| bound_class(&v.bound_symbol)));
                }
                ExprKind::ResolvedQualifier(q) => {
                    r.qualifier_class = q.symbol.and_then(|c| super::candidate_factory::fully_expanded_class(host, c)).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)));
                }
                ExprKind::SmartCast { original, .. } => {
                    if let ExprKind::ResolvedQualifier(q) = host.expr_kind(original) {
                        r.qualifier_class = q.symbol.and_then(|c| super::candidate_factory::fully_expanded_class(host, c)).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)));
                    }
                }
                _ => {}
            }
        }
        // `ImplicitValue.computeExpression()`: an implicit `this`, or a smart cast of it when the
        // value's type was refined.
        AtomExpr::Implicit { value, ty } => {
            if *ty == value.original_type() {
                r.this_bound = Some(bound_class(&value.bound_symbol));
            }
        }
        AtomExpr::Stub { .. } => r.is_explicit = true,
    }
    r
}

/// `visibilityChecker.isVisible(declaration, candidate)` (VisibilityUtils.kt), which also
/// records `candidate.hasVisibleBackingField` for a property with an explicit backing field.
pub fn is_visible(host: &dyn ResolutionHost, symbol: CallableSymbol, candidate: &Candidate) -> bool {
    if !is_visible_declaration(host, symbol, candidate) {
        return false;
    }
    if let Some(field) = explicit_backing_field(host, symbol) {
        let receiver = candidate.dispatch_receiver().map(|d| receiver_of(host, &d.expr, d.resolved_type(host)));
        candidate.has_visible_backing_field.set(is_visible_with(host, field, receiver, false));
    }
    true
}

/// `visibilityChecker.isVisible(typeAlias.fir, candidate)` for the type alias of a type alias
/// constructor (`CheckVisibility`): a class-like declaration is checked without a dispatch
/// receiver, with its containing classes.
pub fn is_type_alias_of_constructor_visible(host: &dyn ResolutionHost, constructor: CallableSymbol) -> bool {
    match super::typealias_constructors::type_alias_of_constructor(constructor) {
        Some(alias) => is_class_like_visible(host, alias),
        None => true,
    }
}

fn is_class_like_visible(host: &dyn ResolutionHost, class: ClassSymbol) -> bool {
    let session = host.session();
    let mut current = Some(class);
    while let Some(c) = current {
        if !is_specific_declaration_visible(host, Decl::Class(c), None) {
            return false;
        }
        current = if c.class_id().is_local() { None } else { c.class_id().outer().and_then(|o| session.resolver.class_like(session.session, o)) };
    }
    true
}

/// The symbol of `ConeVisibilityError` for an invisible candidate
/// (`createConeDiagnosticForCandidateWithError`): the invisible type alias of a type alias
/// constructor; for a declaration that is visible by itself the nearest invisible containing
/// class (not "Cannot access 'foo': it is public in 'Bar'"); else the candidate's symbol.
pub fn invisible_symbol(host: &dyn ResolutionHost, symbol: CallableSymbol, candidate: &Candidate) -> crate::checkers::context::Sym {
    use crate::checkers::context::Sym;
    if let Some(alias) = super::typealias_constructors::type_alias_of_constructor(symbol).filter(|a| !is_class_like_visible(host, *a)) {
        return Sym::Class(alias);
    }
    let receiver = if symbol.kind() == CallableKind::Constructor { None } else { candidate.dispatch_receiver().map(|d| receiver_of(host, &d.expr, d.resolved_type(host))) };
    if is_visible_with(host, symbol, receiver, true) {
        let session = host.session();
        let mut parent = containing_non_local_class_of_callable(host, symbol, receiver.as_ref());
        while let Some(c) = parent {
            if !is_specific_declaration_visible(host, Decl::Class(c), None) {
                return Sym::Class(c);
            }
            parent = if c.class_id().is_local() { None } else { c.class_id().outer().and_then(|o| session.resolver.class_like(session.session, o)) };
        }
    }
    Sym::Callable(symbol)
}

/// `shouldInvisibleSetterBeReported` of FirReassignmentAndInvisibleSetterChecker, negated:
/// `visibilityChecker.isVisible(symbol.unwrapFakeOverrides().setterSymbol, ..., dispatchReceiver)`
/// for the property a resolved assignment writes, with the dispatch receiver of its candidate.
pub fn is_setter_visible(host: &dyn ResolutionHost, property: CallableSymbol, candidate: &Candidate) -> bool {
    let property = member_scopes::unwrap_fake_overrides(property);
    let Some(accessor) = property.data().accessors.get().and_then(|a| a.setter) else { return true };
    // The setter of a synthetic property is the Java method (`FirSyntheticPropertyAccessor`).
    let is_synthetic = property.kind() == CallableKind::SyntheticProperty;
    let member = if is_synthetic { accessor } else { property };
    let receiver = candidate.dispatch_receiver().map(|d| receiver_of(host, &d.expr, d.resolved_type(host)));
    if !is_specific_declaration_visible(host, Decl::Setter { accessor, member, is_synthetic }, receiver.as_ref()) {
        return false;
    }
    let session = host.session();
    let mut parent = containing_non_local_class_of_callable(host, member, receiver.as_ref());
    while let Some(c) = parent {
        if !is_specific_declaration_visible(host, Decl::Class(c), None) {
            return false;
        }
        parent = if c.class_id().is_local() { None } else { c.class_id().outer().and_then(|o| session.resolver.class_like(session.session, o)) };
    }
    true
}

/// `getBackingFieldIfApplicable`: the explicit backing field (`field = ...`) of a source property
/// (`unwrapFakeOverridesAccountingForExplicitBackingFields`).
pub fn explicit_backing_field(host: &dyn ResolutionHost, symbol: CallableSymbol) -> Option<CallableSymbol> {
    // `unwrapFakeOverridesAccountingForExplicitBackingFields`: explicit fields of intersection
    // overrides point to the proper bases themselves, unlike other fake overrides.
    let mut property = symbol;
    while member_scopes::is_substitution_override(property) {
        match property.data().original {
            Some(o) => property = o,
            None => break,
        }
    }
    member_scopes::explicit_backing_field_of(host.session().scope_session.env, property)
}

fn is_visible_declaration(host: &dyn ResolutionHost, symbol: CallableSymbol, candidate: &Candidate) -> bool {
    // Dispatch receivers are not considered for constructors (and type alias constructors).
    if symbol.kind() == CallableKind::Constructor {
        return is_visible_with(host, symbol, None, false);
    }
    let Some(dispatch) = candidate.dispatch_receiver() else { return is_visible_with(host, symbol, None, false) };
    let mut receiver = receiver_of(host, &dispatch.expr, dispatch.resolved_type(host));
    receiver.is_call_to_property_setter = matches!(candidate.call_info.call_site, super::call_info::CallSite::VariableAssignment { .. });
    if is_visible_with(host, symbol, Some(receiver), false) {
        return true;
    }
    // Applying a smart cast can make a callable invisible (a private member of the original
    // type, or a protected override in the smart-cast type): retry without the smart cast.
    let Some((without_smart_cast, replacement)) = remove_smart_cast_type_for_attempt_to_fit_visibility(host, &dispatch.expr, receiver.ty) else { return false };
    if !is_visible_with(host, symbol, Some(without_smart_cast), false) {
        return false;
    }
    if !is_visible_with(host, symbol, Some(receiver), true) {
        if let Some(r) = replacement {
            candidate.set_dispatch_receiver(Some(r));
        }
    }
    true
}

/// `removeSmartCastTypeForAttemptToFitVisibility`: the receiver without its stable smart cast,
/// with the atom to use as the new dispatch receiver when the original expression itself is it.
fn remove_smart_cast_type_for_attempt_to_fit_visibility(host: &dyn ResolutionHost, expr: &AtomExpr, receiver_type: TypeId) -> Option<(Receiver, Option<AtomRef>)> {
    let ctx = host.session().ctx;
    let (original_type, original_atom) = match expr {
        AtomExpr::Expr(e) => match host.expr_kind(*e) {
            ExprKind::SmartCast { original, is_stable: true, .. } => (host.resolved_type(original), AtomExpr::Expr(original)),
            _ => return None,
        },
        AtomExpr::Implicit { value, ty } if *ty != value.original_type() => (value.original_type(), AtomExpr::Implicit { value: value.clone(), ty: value.original_type() }),
        _ => return None,
    };
    if ktrs_sema::typesystem::type_utils::is_nullable_nothing(receiver_type) {
        return None;
    }
    let original_not_nullable = ctx.make_definitely_not_null_or_not_null(original_type, false);
    if original_not_nullable == receiver_type {
        return None;
    }
    if ctx.is_nullable_type(original_type) && !ctx.is_nullable_type(receiver_type) {
        // A not-null smart cast of the original expression (`buildSmartCastExpression`).
        let mut r = receiver_of(host, expr, original_not_nullable);
        r.this_bound = None;
        return Some((r, None));
    }
    let r = receiver_of(host, &original_atom, original_type);
    let atom = match original_atom {
        AtomExpr::Expr(x) => super::atoms::create_raw_atom_for_expr(host, x),
        other => ConeResolutionAtom::leaf(other),
    };
    Some((r, Some(atom)))
}

/// `FirVisibilityChecker.isVisible(declaration, ..., dispatchReceiver, staticQualifierClassForCallable,
/// skipCheckForContainingClassVisibility)`.
fn is_visible_with(host: &dyn ResolutionHost, symbol: CallableSymbol, receiver: Option<Receiver>, skip_check_for_containing_class_visibility: bool) -> bool {
    let original = member_scopes::original_or_self(symbol);
    if !is_specific_declaration_visible(host, Decl::Callable(original), receiver.as_ref()) {
        return false;
    }
    if skip_check_for_containing_class_visibility {
        return true;
    }
    let is_static = is_static(Decl::Callable(symbol));
    if let Some(q) = receiver.filter(|r| is_static && r.is_explicit).and_then(|r| r.qualifier_class) {
        return is_specific_declaration_visible(host, Decl::Class(q), None);
    }
    let session = host.session();
    let mut parent = containing_non_local_class_of_callable(host, symbol, receiver.as_ref());
    while let Some(c) = parent {
        if !is_specific_declaration_visible(host, Decl::Class(c), None) {
            return false;
        }
        parent = if c.class_id().is_local() { None } else { c.class_id().outer().and_then(|o| session.resolver.class_like(session.session, o)) };
    }
    true
}

/// The class of `FirCallableDeclaration.dispatchReceiverClassTypeOrNull()` (source members keep
/// the dispatch receiver type implicit as their `dispatch_class`).
fn dispatch_receiver_class_or_null(s: CallableSymbol) -> Option<ClassId> {
    let d = s.data();
    match d.dispatch_receiver_type.map(|t| (t, t.kind())) {
        Some((_, TypeKind::Intersection { .. })) if member_scopes::is_intersection_override(s) => d.original.and_then(dispatch_receiver_class_or_null),
        Some((t, TypeKind::Class { .. })) => t.class_id(),
        Some(_) => None,
        None if is_static(Decl::Callable(s)) => None,
        None => d.dispatch_class,
    }
}

/// `containingNonLocalClass` of a callable (the head of `parentDeclarationSequence`): the class
/// that represents the member's dispatch receiver class in the receiver's type, the use-site
/// subclass for statics, or the containing class.
fn containing_non_local_class_of_callable(host: &dyn ResolutionHost, s: CallableSymbol, receiver: Option<&Receiver>) -> Option<ClassSymbol> {
    let session = host.session();
    if let Some(r) = receiver {
        if let Some(base) = dispatch_receiver_class_or_null(s).and_then(|c| star_projected(host, c, false)) {
            if let Some(c) = find_class_representation(host, r.ty, base).and_then(|id| session.resolver.class_like(session.session, id)) {
                return Some(c);
            }
        }
    }
    let containing_tag = member_scopes::containing_class_lookup_tag(s)?;
    let containing_class = session.resolver.class_like(session.session, containing_tag);
    if containing_class.is_some() && is_static(Decl::Callable(s)) {
        if let Some(c) = containing_classes(host).into_iter().find(|c| is_subclass_of(host, *c, containing_tag)) {
            return Some(c);
        }
    }
    containing_class
}

/// `ConeKotlinType.findClassRepresentation(dispatchReceiverParameterType, session)`.
fn find_class_representation(host: &dyn ResolutionHost, t: TypeId, dispatch_receiver_parameter_type: TypeId) -> Option<ClassId> {
    let s = host.session();
    let ctx = s.ctx;
    let among = |types: &[TypeId]| -> Option<ClassId> {
        let sup = dispatch_receiver_parameter_type.lower_bound_if_flexible();
        let compatible = types.iter().copied().find(|x| ctx.is_subtype_of_types(*x, sup, false))?;
        find_class_representation(host, compatible, sup)
    };
    match t.kind() {
        TypeKind::Class { .. } => ctx.fully_expanded_type(t).class_id(),
        TypeKind::Dynamic { upper, .. } => find_class_representation(host, *upper, dispatch_receiver_parameter_type),
        TypeKind::Flexible { lower, .. } => find_class_representation(host, *lower, dispatch_receiver_parameter_type),
        TypeKind::Captured { constructor, .. } => among(constructor.supertypes()),
        TypeKind::DefinitelyNotNull { original } => find_class_representation(host, *original, dispatch_receiver_parameter_type),
        TypeKind::IntegerLiteral { lit, .. } => among(&ktrs_sema::typesystem::integer_literals::possible_types(lit.possible)),
        TypeKind::Intersection { types, .. } => among(types),
        TypeKind::TypeParameter { param, .. } => among(ctx.get_upper_bounds(*param)),
        // Type variables and stub types of non-type-parameter origin have no class.
        TypeKind::TypeVariable { .. } | TypeKind::Stub { .. } | TypeKind::Error { .. } => None,
    }
}

fn visibility_of(host: &dyn ResolutionHost, decl: Decl) -> Visibility {
    match decl {
        Decl::Setter { accessor, .. } => crate::visibility::callable_visibility(host.session().resolver, accessor),
        Decl::Callable(s) => s.data().status.get().map_or(Visibility::Public, |st| st.visibility),
        Decl::Class(c) => c.data().status.get().map_or(Visibility::Public, |st| st.visibility),
    }
}

fn origin_of(decl: Decl) -> Origin {
    match decl {
        Decl::Callable(s) | Decl::Setter { member: s, .. } => s.data().origin,
        Decl::Class(c) => c.data().origin,
    }
}

/// `getOwnerLookupTag()`: the containing class of a member.
fn owner_class(decl: Decl) -> Option<ClassId> {
    match decl {
        Decl::Callable(s) | Decl::Setter { member: s, .. } => member_scopes::containing_class_lookup_tag(s),
        Decl::Class(c) => c.class_id().outer(),
    }
}

fn package_of(decl: Decl) -> FqName {
    match decl {
        // The setter of a synthetic property (`FirSyntheticPropertyAccessor`) has the package
        // of its property, which is that of the original accessors' class.
        Decl::Setter { member: s, is_synthetic: true, .. } => member_scopes::original_or_self(s).data().id.package,
        Decl::Callable(s) | Decl::Setter { member: s, .. } => s.data().id.package,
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
        Decl::Callable(s) | Decl::Setter { member: s, .. } => s.data().status.get().is_some_and(|st| st.has(sf::STATIC)),
        Decl::Class(_) => true,
    }
}

/// `isVariableOrNamedFunction()` (variables, named functions and property accessors).
fn is_variable_or_named_function(decl: Decl) -> bool {
    matches!(decl, Decl::Setter { .. }) || matches!(decl, Decl::Callable(s) if !matches!(s.kind(), CallableKind::Constructor | CallableKind::AnonymousFunction))
}

fn is_specific_declaration_visible(host: &dyn ResolutionHost, decl: Decl, receiver: Option<&Receiver>) -> bool {
    match visibility_of(host, decl) {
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
                Some(owner) => can_see_private_member_of(host, decl, owner, receiver),
            }
        }
        Visibility::Protected => match owner_class(decl) {
            Some(owner) => can_see_protected_member_of(host, decl, owner, receiver),
            None => false,
        },
        Visibility::PackagePrivate => package_of(decl) == use_site_package(host),
        Visibility::ProtectedAndPackage => {
            package_of(decl) == use_site_package(host)
                || owner_class(decl).is_some_and(|owner| can_see_protected_member_of(host, decl, owner, receiver))
                || is_public_setter_of_protected_synthetic_property_called_from_subclass(host, decl, receiver)
        }
    }
}

/// FirJavaVisibilityChecker: "FE1.0 allows calling public setters with property assignment syntax
/// if the getter is protected", from a subclass of the property's class.
fn is_public_setter_of_protected_synthetic_property_called_from_subclass(host: &dyn ResolutionHost, decl: Decl, receiver: Option<&Receiver>) -> bool {
    if !receiver.is_some_and(|r| r.is_call_to_property_setter) {
        return false;
    }
    let Decl::Callable(property) = decl else { return false };
    if property.kind() != CallableKind::SyntheticProperty {
        return false;
    }
    let Some(setter) = property.data().accessors.get().and_then(|a| a.setter) else { return false };
    if crate::visibility::callable_visibility(host.session().resolver, setter) != Visibility::Public {
        return false;
    }
    let Some(owner) = member_scopes::containing_class_lookup_tag(property) else { return false };
    containing_classes(host).into_iter().any(|class| is_subclass_of(host, class, owner))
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
    if c.is_local() {
        return None;
    }
    let s = host.session();
    let sym = s.resolver.class_like(s.session, c)?;
    s.resolver.is_companion(sym).then_some(outer)
}

/// `propertyIfAccessor.propertyIfBackingField.dispatchReceiverClassLookupTagOrNull()`.
fn dispatch_receiver_parameter_class(s: CallableSymbol) -> Option<ClassId> {
    dispatch_receiver_class_or_null(s)
}

fn can_see_private_member_of(host: &dyn ResolutionHost, decl: Decl, owner: ClassId, receiver: Option<&Receiver>) -> bool {
    if let Some(companion_owner) = owner_if_companion(host, owner) {
        return can_see_private_member_of(host, decl, companion_owner, receiver);
    }
    // Private static members are not accessible through a use-site dispatch receiver.
    if let (Some(r), Decl::Callable(s) | Decl::Setter { member: s, .. }, false) = (receiver, decl, is_static(decl)) {
        let Some(parameter_class) = dispatch_receiver_parameter_class(s) else { return true };
        let Some(star) = star_projected(host, parameter_class, true) else { return true };
        if find_class_representation(host, r.ty, star) != Some(parameter_class) {
            return false;
        }
        if visibility_of(host, decl) == Visibility::PrivateToThis && r.this_bound != Some(Some(parameter_class)) {
            return false;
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

/// `isSubclassOf(ownerLookupTag, isStrict = false)`.
/// `class` is a containing class of the use site: its own supertypes are looked up
/// (`lookupSuperTypes` of the symbol), not those of the class its id resolves to, which for a
/// redeclared class is the first declaration.
fn is_subclass_of(host: &dyn ResolutionHost, class: ClassSymbol, owner: ClassId) -> bool {
    if class.class_id() == owner {
        return true;
    }
    let s = host.session();
    let ctx = s.ctx;
    let Some(owner_star) = star_projected(host, owner, false) else { return false };
    s.resolver.supertypes(class).iter().any(|t| {
        let expanded = ctx.fully_expanded_type(*t).lower_bound_if_flexible();
        expanded.class_id().is_some_and(|id| id == owner || star_projected(host, id, false).is_some_and(|sup| ctx.is_subtype_of_types(sup, owner_star, false)))
    })
}

/// `canSeeProtectedMemberOf(usedSymbol, containingDeclarationOfUseSite, dispatchReceiver, ...)`.
fn can_see_protected_member_of(host: &dyn ResolutionHost, decl: Decl, owner: ClassId, receiver: Option<&Receiver>) -> bool {
    // The dispatch receiver is not relevant for protected statics.
    let is_static = !matches!(decl, Decl::Class(_)) && is_static(decl);
    let receiver = receiver.filter(|_| !is_static);
    let is_synthetic_property = matches!(decl, Decl::Callable(s) if s.kind() == CallableKind::SyntheticProperty) || matches!(decl, Decl::Setter { is_synthetic: true, .. });
    if can_see_private_member_of(host, decl, owner, receiver) {
        return true;
    }
    if is_synthetic_property && use_site_package(host) == owner.package() {
        return true;
    }
    containing_classes(host).into_iter().any(|class| can_see_protected_member_of_class(host, class, receiver, owner, is_variable_or_named_function(decl), is_synthetic_property))
}

/// `canSeeProtectedMemberOf(containingUseSiteClass, dispatchReceiver, ownerLookupTag, ...)`.
fn can_see_protected_member_of_class(host: &dyn ResolutionHost, class: ClassSymbol, receiver: Option<&Receiver>, owner: ClassId, is_variable_or_named_function: bool, is_synthetic_property: bool) -> bool {
    if let Some(companion_owner) = receiver.and_then(|r| r.ty.lower_bound_if_flexible().class_id()).and_then(|c| owner_if_companion(host, c)) {
        if is_subclass_of(host, class, companion_owner) {
            return true;
        }
    }
    if !is_subclass_of(host, class, owner) {
        return false;
    }
    if !is_variable_or_named_function {
        return true;
    }
    does_receiver_fit_for_protected_visibility(host, receiver, class, owner, is_synthetic_property)
}

/// `doesReceiverFitForProtectedVisibility`.
fn does_receiver_fit_for_protected_visibility(host: &dyn ResolutionHost, receiver: Option<&Receiver>, class: ClassSymbol, owner: ClassId, is_synthetic_property: bool) -> bool {
    let Some(r) = receiver else { return true };
    // `super`: the type of `this`, not of `super`, is checked.
    let t = r.super_this_type.unwrap_or(r.ty);
    let ctx = host.session().ctx;
    if let Some(class_star) = star_projected(host, class.class_id(), false) {
        if ctx.is_subtype_of_types(ctx.fully_expanded_type(t), class_star, false) {
            return true;
        }
    }
    is_synthetic_property && class.class_id().package() == owner.package()
}
