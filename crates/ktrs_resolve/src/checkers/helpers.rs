//! Shared helpers of checkers.
//!
//! Ports of helpers from compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/FirHelpers.kt and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! types/TypeUtils.kt (`canHaveSubtypesAccordingToK1`) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, Modality};
use ktrs_sema::symbols::{status_flags, ClassSymbol};
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::{Projection, TypeId, Variance};

use super::context::CheckerContext;

/// `ConeKotlinType.fullyExpandedType(session)`.
pub fn fully_expanded(ctx: &CheckerContext<'_>, t: TypeId) -> TypeId {
    ctx.with_types(|c| c.fully_expanded_type(t))
}

/// `ConeKotlinType.toClassSymbol(session)` (regular classes and anonymous objects, after type
/// alias expansion).
pub fn class_symbol(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ClassSymbol> {
    let id = fully_expanded(ctx, t).lower_bound_if_flexible().class_id()?;
    let sym = ctx.r.class_like(ctx.session, id)?;
    match sym.data().like {
        ktrs_sema::symbols::ClassLikeKind::TypeAlias => None,
        _ => Some(sym),
    }
}

/// `AbstractTypeChecker.isSubtypeOf(session.typeContext, sub, sup)` (stub types equal to
/// anything, the default).
pub fn is_subtype_of(ctx: &CheckerContext<'_>, sub: TypeId, sup: TypeId) -> bool {
    ctx.with_types(|c: TypeContext<'_>| AbstractTypeChecker::is_subtype_of_ctx(c, sub, sup, true))
}

/// `ConeKotlinType.canHaveSubtypesAccordingToK1(session)`.
pub fn can_have_subtypes_according_to_k1(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let expanded = fully_expanded(ctx, t);
    if expanded.is_marked_nullable() {
        return true;
    }
    let Some(class) = class_symbol(ctx, expanded) else { return true };
    let status = ctx.r.class_status(class);
    if ctx.r.class_kind(class) == Some(ClassKind::EnumClass) || status.has(status_flags::EXPECT) || status.modality != Modality::Final {
        return true;
    }
    let params = &class.data().type_parameters;
    for (idx, p) in expanded.type_arguments().iter().enumerate() {
        let Some(param) = params.get(idx).copied() else { break };
        let (argument, variance) = match *p {
            Projection::Star => return true,
            Projection::Invariant(t) | Projection::Conflicting(t) => (t, Variance::Invariant),
            Projection::In(t) => (t, Variance::In),
            Projection::Out(t) => (t, Variance::Out),
        };
        let can = match (variance, param.variance()) {
            (Variance::Out, _) | (Variance::Invariant, Variance::Out) => can_have_subtypes_according_to_k1(ctx, argument),
            (Variance::In, _) | (Variance::Invariant, Variance::In) => has_supertypes_below_parameter_bounds(ctx, argument, param),
            (Variance::Invariant, Variance::Invariant) => {
                can_have_subtypes_according_to_k1(ctx, argument) || has_supertypes_below_parameter_bounds(ctx, argument, param)
            }
        };
        if can {
            return true;
        }
    }
    false
}

/// `hasSupertypesBelowParameterBoundsAccordingToK1`.
fn has_supertypes_below_parameter_bounds(ctx: &CheckerContext<'_>, t: TypeId, param: ktrs_sema::types::TypeParamId) -> bool {
    let bounds = ctx.with_types(|c| c.get_upper_bounds(param));
    bounds.iter().any(|b| t != *b && is_subtype_of(ctx, t, *b))
}

/// `FirExpression.toResolvedCallableSymbol()`: the callable a resolved access or call refers to
/// (smart casts unwrapped).
pub fn resolved_callable(e: &super::context::ExprNode<'_>) -> Option<ktrs_sema::symbols::CallableSymbol> {
    use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol};
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. }
        | ExprKind::Call { callee, .. }
        | ExprKind::ComponentCall { callee, .. }
        | ExprKind::CallableReference { callee, .. }
        | ExprKind::DelegatedConstructorCall { callee, .. } => callee,
        ExprKind::SmartCast { original, .. } => return resolved_callable(&e.at(*original)),
        _ => return None,
    };
    match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => Some(*c),
        Reference::ResolvedError(e) => e.symbol.callable(),
        _ => None,
    }
}

/// `unwrapSmartcastExpression()`.
pub fn unwrap_smartcast<'a>(e: super::context::ExprNode<'a>) -> super::context::ExprNode<'a> {
    match &e.expr.kind {
        ktrs_sema::hir::ExprKind::SmartCast { original, .. } => unwrap_smartcast(e.at(*original)),
        _ => e,
    }
}

/// `FirExpression.isNullLiteral`.
pub fn is_null_literal(e: &super::context::ExprNode<'_>) -> bool {
    matches!(e.expr.kind, ktrs_sema::hir::ExprKind::Literal { kind: ktrs_sema::hir::LiteralKind::Null, .. })
}

/// `FirVisibilityChecker.isVisible(member, ..., dispatchReceiver = null)` for a class member
/// used from the checked position: `private` inside the owner (or its nested classes),
/// `protected` inside a subclass, `internal` in the same or a friend module.
pub fn is_member_visible(ctx: &CheckerContext<'_>, member: ktrs_sema::symbols::CallableSymbol) -> bool {
    use ktrs_sema::hir::Visibility::*;
    let owner = member.data().dispatch_class;
    let containing: Vec<ktrs_sema::name::ClassId> =
        ctx.containing_declarations.iter().filter_map(|c| match c.symbol { Some(super::context::Sym::Class(k)) => Some(k.class_id()), _ => None }).collect();
    match crate::visibility::callable_visibility(ctx.r, member) {
        Public | Unknown | Local => true,
        Internal => match member.data().origin.session() {
            Some(s) => s == ctx.session || ctx.r.session(ctx.session).friends.contains(&s),
            None => false,
        },
        Private | PrivateToThis => match owner {
            Some(o) => containing.iter().any(|c| std::iter::successors(Some(*c), |x| x.outer()).any(|x| x == o)),
            None => matches!(member.data().origin, ktrs_sema::symbols::Origin::Source { file, .. } if file == ctx.file.id),
        },
        Protected | ProtectedAndPackage | PackagePrivate => match owner {
            Some(o) => {
                let star = |id: ktrs_sema::name::ClassId| {
                    let n = ctx.r.class_like(ctx.session, id).map(|s| s.data().type_parameters.len()).unwrap_or(0);
                    TypeId::class(id, std::iter::repeat_n(ktrs_sema::types::Projection::Star, n).collect::<smallvec::SmallVec<_>>(), false)
                };
                containing.iter().any(|c| *c == o || is_subtype_of(ctx, star(*c), star(o)))
            }
            None => true,
        },
    }
}

/// `FirProperty.hasBackingField` of a property declared in `arena` (`isReferredViaField` is read
/// from the resolved accessor bodies: without resolved bodies an accessor is taken not to refer
/// to the field).
pub fn has_backing_field(ctx: &CheckerContext<'_>, arena: super::context::Arena<'_>, p: &ktrs_sema::hir::PropertyDecl, symbol: ktrs_sema::symbols::CallableSymbol, status: &ktrs_sema::symbols::Status) -> bool {
    let field = symbol.data().accessors.get().and_then(|a| a.backing_field);
    crate::body::cfa::has_backing_field(
        p,
        status,
        |d| arena.decl(d),
        |code| {
            let Some(field) = field else { return false };
            match arena {
                super::context::Arena::File(_) => ctx.bodies.resolved(code.body).is_some_and(|(body, _)| crate::body::cfa::arena_refers_to(body, field)),
                super::context::Arena::Body(_, body) => crate::body::cfa::arena_refers_to(body, field),
            }
        },
    )
}

/// `isInsideSpecificClass`: a containing regular class has the status flag `flag`.
pub(crate) fn is_inside_class_with(ctx: &CheckerContext<'_>, flag: u32) -> bool {
    ctx.containing_declarations.iter().any(|c| match (&c.decl.kind, c.symbol) {
        (ktrs_sema::hir::DeclKind::Class(_), Some(super::context::Sym::Class(k))) => ctx.r.class_status(k).has(flag),
        _ => false,
    })
}

/// The resolved status flags of a class or callable declaration (`None` for declarations
/// without status).
fn status_flags_of(ctx: &CheckerContext<'_>, d: &super::context::DeclNode<'_>) -> Option<u32> {
    match d.symbol? {
        super::context::Sym::Class(c) => Some(ctx.r.class_status(c).flags),
        super::context::Sym::Callable(c) => c.data().status.get().map(|s| s.flags),
        super::context::Sym::TypeParameter(_) => None,
    }
}

/// `FirMemberDeclaration.isEffectivelyExpect(containingClass)` (declarationUtils.kt): the
/// declaration or a containing class is `expect`.
pub fn is_effectively_expect(ctx: &CheckerContext<'_>, d: &super::context::DeclNode<'_>) -> bool {
    status_flags_of(ctx, d).is_some_and(|f| f & status_flags::EXPECT != 0) || is_inside_class_with(ctx, status_flags::EXPECT)
}

/// `FirMemberDeclaration.isEffectivelyExternal(containingClass)` (declarationUtils.kt) for
/// classes, functions and constructors: the declaration or a containing class is `external`.
pub fn is_effectively_external(ctx: &CheckerContext<'_>, d: &super::context::DeclNode<'_>) -> bool {
    debug_assert!(!matches!(d.decl.kind, ktrs_sema::hir::DeclKind::Property(_) | ktrs_sema::hir::DeclKind::PropertyAccessor(_)), "properties and accessors have rules of their own");
    status_flags_of(ctx, d).is_some_and(|f| f & status_flags::EXTERNAL != 0) || is_inside_class_with(ctx, status_flags::EXTERNAL)
}

/// `symbol.source` of a declaration of the checked file (non-local declarations of the file
/// arena); `None` for declarations of other files and binaries, which cannot be reported here.
pub fn source_in_file(ctx: &CheckerContext<'_>, origin: ktrs_sema::symbols::Origin) -> Option<ktrs_sema::hir::Source> {
    match origin {
        ktrs_sema::symbols::Origin::Source { file, decl, .. } if file == ctx.file.id => Some(ctx.file.decl(decl).source),
        _ => None,
    }
}

/// [`source_in_file`], and local declarations of `arena`.
pub fn source_in_arena(ctx: &CheckerContext<'_>, arena: super::context::Arena<'_>, origin: ktrs_sema::symbols::Origin) -> Option<ktrs_sema::hir::Source> {
    match origin {
        ktrs_sema::symbols::Origin::Local { file, body, decl, .. } if file == ctx.file.id && arena.body_id() == Some(body) => Some(arena.decl(decl).source),
        _ => source_in_file(ctx, origin),
    }
}
