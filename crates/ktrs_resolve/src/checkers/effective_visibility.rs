//! Port of core/compiler.common/src/org/jetbrains/kotlin/descriptors/EffectiveVisibility.kt and
//! the effective visibility computation of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/
//! resolve/transformers/FirStatusResolver.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. The protected container is a class id instead of a type constructor, and
//! the effective visibility of a declaration is computed on demand by folding its containing
//! classes (FIR stores it in the resolved status).

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};
use ktrs_sema::types::{Projection, TypeId};

use super::context::CheckerContext;
use super::helpers::is_subtype_of;

/// `EffectiveVisibility`: visibility from the binary artifact standpoint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EffectiveVisibility {
    PrivateInClass,
    Local,
    Unknown,
    PrivateInFile,
    Public,
    Internal,
    PackagePrivate,
    /// `Protected(containerTypeConstructor)`.
    Protected(Option<ClassId>),
    ProtectedBound,
    InternalProtected(Option<ClassId>),
    InternalProtectedBound,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Permissiveness {
    Less,
    Same,
    More,
    Unknown,
}

/// Decides `AbstractTypeChecker.isSubtypeOfClass(first, second)` for protected containers.
pub type IsSubclass<'a> = &'a dyn Fn(ClassId, ClassId) -> bool;

use EffectiveVisibility as EV;
use Permissiveness as P;

impl EffectiveVisibility {
    /// `relation`: whether `self` is more or less visible than `other`.
    pub fn relation(self, other: EV, sub: IsSubclass<'_>) -> Permissiveness {
        match self {
            EV::PrivateInClass | EV::Local => {
                if self == other || matches!(other, EV::PrivateInClass | EV::Local) {
                    P::Same
                } else {
                    P::Less
                }
            }
            EV::Unknown => {
                if other == EV::Unknown {
                    P::Same
                } else {
                    P::Unknown
                }
            }
            EV::PrivateInFile => match other {
                EV::PrivateInFile => P::Same,
                EV::PrivateInClass | EV::Local => P::More,
                _ => P::Less,
            },
            EV::Public => match other {
                EV::Public => P::Same,
                EV::Unknown => P::Unknown,
                _ => P::More,
            },
            EV::Internal | EV::PackagePrivate => match other {
                EV::Public => P::Less,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::InternalProtectedBound | EV::InternalProtected(_) => P::More,
                _ if other == self => P::Same,
                _ => P::Unknown,
            },
            EV::Protected(c) => match other {
                EV::Public => P::Less,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::ProtectedBound | EV::InternalProtectedBound => P::More,
                EV::Protected(o) => container_relation(c, o, sub),
                // Protected never can be less permissive than internal & protected.
                EV::InternalProtected(o) => match container_relation(c, o, sub) {
                    P::Same | P::More => P::More,
                    P::Unknown | P::Less => P::Unknown,
                },
                EV::Internal | EV::PackagePrivate | EV::Unknown => P::Unknown,
            },
            EV::ProtectedBound => match other {
                EV::Public | EV::Protected(_) => P::Less,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::InternalProtectedBound => P::More,
                EV::ProtectedBound => P::Same,
                EV::Internal | EV::PackagePrivate | EV::InternalProtected(_) | EV::Unknown => P::Unknown,
            },
            EV::InternalProtected(c) => match other {
                EV::Public | EV::Internal | EV::PackagePrivate => P::Less,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::InternalProtectedBound => P::More,
                EV::InternalProtected(o) => container_relation(c, o, sub),
                // Internal & protected never can be more permissive than just protected.
                EV::Protected(o) => match container_relation(c, o, sub) {
                    P::Same | P::Less => P::Less,
                    P::Unknown | P::More => P::Unknown,
                },
                EV::ProtectedBound | EV::Unknown => P::Unknown,
            },
            EV::InternalProtectedBound => match other {
                EV::Public | EV::Protected(_) | EV::InternalProtected(_) | EV::ProtectedBound | EV::Internal | EV::PackagePrivate => P::Less,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local => P::More,
                EV::InternalProtectedBound => P::Same,
                EV::Unknown => P::Unknown,
            },
        }
    }

    /// `lowerBound`: the most permissive visibility not more visible than both.
    pub fn lower_bound(self, other: EV, sub: IsSubclass<'_>) -> EV {
        match self {
            EV::Internal | EV::PackagePrivate => match other {
                EV::Public => self,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::InternalProtectedBound | EV::Internal | EV::PackagePrivate | EV::InternalProtected(_) => other,
                EV::Protected(c) => EV::InternalProtected(c),
                EV::Unknown => EV::Local,
                EV::ProtectedBound => EV::InternalProtectedBound,
            },
            EV::Protected(c) => match other {
                EV::Public => self,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::ProtectedBound | EV::InternalProtectedBound => other,
                EV::Protected(_) => match self.relation(other, sub) {
                    P::Same | P::Less => self,
                    P::More => other,
                    P::Unknown => EV::ProtectedBound,
                },
                EV::InternalProtected(_) => match self.relation(other, sub) {
                    P::More => other,
                    _ => EV::InternalProtectedBound,
                },
                EV::Internal | EV::PackagePrivate => EV::InternalProtected(c),
                EV::Unknown => EV::Local,
            },
            EV::ProtectedBound => match other {
                EV::Public | EV::Protected(_) => self,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::ProtectedBound | EV::InternalProtectedBound => other,
                EV::Internal | EV::PackagePrivate | EV::InternalProtected(_) => EV::InternalProtectedBound,
                EV::Unknown => EV::Local,
            },
            EV::InternalProtected(_) => match other {
                EV::Public | EV::Internal | EV::PackagePrivate => self,
                EV::PrivateInClass | EV::PrivateInFile | EV::Local | EV::InternalProtectedBound => other,
                EV::Protected(_) | EV::InternalProtected(_) => match self.relation(other, sub) {
                    P::Same | P::Less => self,
                    P::More => other,
                    P::Unknown => EV::InternalProtectedBound,
                },
                EV::ProtectedBound => EV::InternalProtectedBound,
                EV::Unknown => EV::Local,
            },
            _ => match self.relation(other, sub) {
                P::Same | P::Less => self,
                P::More => other,
                P::Unknown => EV::PrivateInClass,
            },
        }
    }

    /// `toVisibility`.
    pub fn to_visibility(self) -> Visibility {
        match self {
            EV::PrivateInClass | EV::PrivateInFile | EV::PackagePrivate | EV::InternalProtected(_) | EV::InternalProtectedBound => Visibility::Private,
            EV::Local => Visibility::Local,
            EV::Unknown => Visibility::Unknown,
            EV::Public => Visibility::Public,
            EV::Internal => Visibility::Internal,
            EV::Protected(_) | EV::ProtectedBound => Visibility::Protected,
        }
    }

    /// `toString` (diagnostic arguments).
    pub fn render(self) -> String {
        let container = |c: Option<ClassId>| c.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
        match self {
            EV::PrivateInClass => "private-in-class".into(),
            EV::Local => "local".into(),
            EV::Unknown => "unknown".into(),
            EV::PrivateInFile => "private-in-file".into(),
            EV::Public => "public".into(),
            EV::Internal => "internal".into(),
            EV::PackagePrivate => "public/*package*/".into(),
            EV::Protected(c) => format!("protected (in {})", container(c)),
            EV::ProtectedBound => "protected (in different classes)".into(),
            EV::InternalProtected(c) => format!("internal & protected (in {})", container(c)),
            EV::InternalProtectedBound => "internal & protected (in different classes)".into(),
        }
    }
}

/// `containerRelation`.
fn container_relation(first: Option<ClassId>, second: Option<ClassId>, sub: IsSubclass<'_>) -> Permissiveness {
    match (first, second) {
        (Some(f), Some(s)) if f == s => P::Same,
        (Some(f), Some(s)) if sub(f, s) => P::Less,
        (Some(f), Some(s)) if sub(s, f) => P::More,
        _ => P::Unknown,
    }
}

/// `Visibility.toEffectiveVisibility(container, forClass)` (with Java's
/// `customEffectiveVisibility`; `@PublishedApi` is not consulted, as in `FirStatusResolver`).
pub fn to_effective_visibility(v: Visibility, container: Option<ClassId>, for_class: bool) -> EV {
    match v {
        Visibility::PrivateToThis => EV::PrivateInClass,
        Visibility::Private if container.is_none() && for_class => EV::PrivateInFile,
        Visibility::Private => EV::PrivateInClass,
        Visibility::Protected | Visibility::ProtectedAndPackage => EV::Protected(container),
        Visibility::PackagePrivate => EV::PackagePrivate,
        Visibility::Internal => EV::Internal,
        Visibility::Public => EV::Public,
        Visibility::Local => EV::Local,
        Visibility::Unknown => EV::Unknown,
    }
}

/// `Visibility.compareTo` (`Visibilities.compareLocal` and the Java visibilities' overrides).
pub fn compare_visibility(a: Visibility, b: Visibility) -> Option<i32> {
    let is_private = |v: Visibility| matches!(v, Visibility::Private | Visibility::PrivateToThis);
    match a {
        _ if a == b => Some(0),
        Visibility::PackagePrivate => Some(if is_private(b) { 1 } else { -1 }),
        Visibility::ProtectedAndPackage if b == Visibility::Internal => None,
        Visibility::ProtectedAndPackage => Some(if is_private(b) { 1 } else { -1 }),
        _ => {
            let rank = |v: Visibility| match v {
                Visibility::PrivateToThis | Visibility::Private => Some(0),
                Visibility::Internal | Visibility::Protected => Some(1),
                Visibility::Public => Some(2),
                _ => None,
            };
            match (rank(a), rank(b)) {
                (Some(x), Some(y)) if x != y => Some(x - y),
                _ => None,
            }
        }
    }
}

/// Effective visibility queries over the session's symbols.
pub struct Visibilities<'c, 'a> {
    ctx: &'c CheckerContext<'a>,
}

impl<'c, 'a> Visibilities<'c, 'a> {
    pub fn new(ctx: &'c CheckerContext<'a>) -> Self {
        Visibilities { ctx }
    }

    /// `isSubtypeOfClass` on the star-projected class types.
    pub fn is_subclass(&self, sub: ClassId, sup: ClassId) -> bool {
        let star = |id: ClassId| {
            let sym = self.ctx.r.class_like(self.ctx.session, id)?;
            let args: ktrs_sema::types::Args = sym.data().type_parameters.iter().map(|_| Projection::Star).collect();
            Some(TypeId::class(id, args, false))
        };
        match (star(sub), star(sup)) {
            (Some(a), Some(b)) => is_subtype_of(self.ctx, a, b),
            _ => false,
        }
    }

    pub fn relation(&self, a: EV, b: EV) -> Permissiveness {
        a.relation(b, &|x, y| self.is_subclass(x, y))
    }

    fn lower_bound(&self, a: EV, b: EV) -> EV {
        a.lower_bound(b, &|x, y| self.is_subclass(x, y))
    }

    /// `FirClassLikeSymbol.effectiveVisibility`; `None` when the status is not resolved.
    pub fn of_class(&self, class: ClassSymbol) -> Option<EV> {
        let id = class.class_id();
        if id.is_local() {
            return Some(EV::Local);
        }
        let status = class.data().status.get()?;
        let outer = id.outer();
        let parent = match outer {
            Some(o) => self.of_class(self.ctx.r.class_like(self.ctx.session, o)?)?,
            None => EV::Public,
        };
        Some(self.lower_bound(parent, to_effective_visibility(status.visibility, outer, true)))
    }

    /// `FirCallableSymbol.effectiveVisibility`; `None` when the status is not resolved.
    pub fn of_callable(&self, callable: CallableSymbol) -> Option<EV> {
        let data = callable.data();
        if crate::calls::symbol_utils::is_local(callable) {
            return Some(EV::Local);
        }
        let status = data.status.get()?;
        let parent = match data.dispatch_class {
            Some(c) if c.is_local() => EV::Local,
            Some(c) => self.of_class(self.ctx.r.class_like(self.ctx.session, c)?)?,
            None => EV::Public,
        };
        Some(self.lower_bound(parent, to_effective_visibility(status.visibility, data.dispatch_class, false)))
    }
}
