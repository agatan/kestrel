//! Visibility of classifiers and callables for header resolution: the subset of
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/FirVisibilityChecker.kt (Kotlin
//! project, Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0) needed without receivers. Modified: translated to Rust; `protected` is
//! checked against the containing classes' supertypes when those are already known and is
//! otherwise considered visible (no diagnostic rather than a false one).

use ktrs_sema::hir::{FileId, Modifiers, Visibility};
use ktrs_sema::name::FqName;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, Origin, SessionId};

use crate::session::Resolver;

/// Declared or resolved visibility of a callable.
pub fn callable_visibility(r: &Resolver, c: CallableSymbol) -> Visibility {
    let d = c.data();
    if let Some(st) = d.status.get() {
        return st.visibility;
    }
    match d.origin {
        Origin::Source { file, decl, .. } => {
            let m = r.hir_file(file).decl(decl).modifiers;
            if m.has(Modifiers::PRIVATE) {
                Visibility::Private
            } else if m.has(Modifiers::PROTECTED) {
                Visibility::Protected
            } else if m.has(Modifiers::INTERNAL) {
                Visibility::Internal
            } else {
                Visibility::Public
            }
        }
        _ => Visibility::Public,
    }
}

fn declaration_file(origin: Origin) -> Option<FileId> {
    match origin {
        Origin::Source { file, .. } | Origin::Local { file, .. } => Some(file),
        _ => None,
    }
}

/// `internal`: same module or a friend module (`isInFriendModule`).
fn internal_visible(r: &Resolver, use_session: SessionId, origin: Origin) -> bool {
    match origin {
        Origin::Library { root } | Origin::Java { root } => r.session(use_session).providers.friend_roots.contains(&root),
        _ => match origin.session() {
            Some(s) => s == use_session || r.session(use_session).friends.contains(&s),
            None => false,
        },
    }
}

fn package_of(origin_class: Option<ktrs_sema::name::ClassId>, fallback: FqName) -> FqName {
    origin_class.map(|c| c.package()).unwrap_or(fallback)
}

/// `FirVisibilityChecker.isVisible` for a classifier referenced from `use_file` inside
/// `containing` classes (outermost first).
pub fn is_class_visible(r: &Resolver, use_session: SessionId, use_file: FileId, containing: &[ClassSymbol], target: ClassSymbol) -> bool {
    let d = target.data();
    match r.class_status(target).visibility {
        Visibility::Public | Visibility::Unknown | Visibility::Local => true,
        Visibility::Internal => internal_visible(r, use_session, d.origin),
        Visibility::Private | Visibility::PrivateToThis => match d.class_id.outer() {
            // Top-level private: visible in the same file.
            None => declaration_file(d.origin) == Some(use_file),
            // Private member classifier: visible inside the containing class; a member of a
            // companion object inside the companion's owner (`ownerIfCompanion`).
            Some(outer) => {
                let owner = r
                    .class_like(use_session, outer)
                    .filter(|c| r.is_companion(*c))
                    .and_then(|_| outer.outer())
                    .unwrap_or(outer);
                containing.iter().any(|c| c.class_id() == owner || c.class_id() == outer)
            }
        },
        Visibility::Protected => match d.class_id.outer() {
            None => true,
            Some(outer) => containing.iter().any(|c| is_subclass_or_unknown(r, use_session, *c, outer)),
        },
        Visibility::PackagePrivate => package_of(Some(d.class_id), FqName::ROOT) == r.hir_file(use_file).package,
        Visibility::ProtectedAndPackage => {
            package_of(Some(d.class_id), FqName::ROOT) == r.hir_file(use_file).package
                || d.class_id.outer().is_none_or(|outer| containing.iter().any(|c| is_subclass_or_unknown(r, use_session, *c, outer)))
        }
    }
}

/// Whether `c` is `owner` or a subclass of it, `true` when `c`'s supertypes are not known yet.
fn is_subclass_or_unknown(r: &Resolver, session: SessionId, c: ClassSymbol, owner: ktrs_sema::name::ClassId) -> bool {
    let mut stack = vec![c];
    let mut visited: Vec<ClassSymbol> = Vec::new();
    while let Some(cur) = stack.pop() {
        if cur.class_id() == owner {
            return true;
        }
        if visited.contains(&cur) {
            continue;
        }
        visited.push(cur);
        let Some(sts) = r.published_supertypes(cur) else { return true };
        for st in sts {
            if let Some(s) = st.class_id().and_then(|id| r.class_like(session, id)) {
                stack.push(s);
            }
        }
    }
    false
}

/// `FirImportsChecker.isVisible` for classifiers.
pub fn is_class_visible_in_import(r: &Resolver, use_session: SessionId, use_file: FileId, target: ClassSymbol) -> bool {
    let d = target.data();
    match r.class_status(target).visibility {
        // `!visibility.mustCheckInImports()`: public, protected and Java protected.
        Visibility::Public | Visibility::Protected | Visibility::ProtectedAndPackage | Visibility::Unknown => true,
        Visibility::Private | Visibility::PrivateToThis | Visibility::Local => declaration_file(d.origin) == Some(use_file),
        Visibility::Internal => internal_visible(r, use_session, d.origin),
        Visibility::PackagePrivate => d.class_id.package() == r.hir_file(use_file).package,
    }
}

/// `FirImportsChecker.isVisible` for callables.
pub fn is_callable_visible_in_import(r: &Resolver, use_session: SessionId, use_file: FileId, target: CallableSymbol) -> bool {
    let d = target.data();
    match callable_visibility(r, target) {
        // `!visibility.mustCheckInImports()`: public, protected and Java protected.
        Visibility::Public | Visibility::Protected | Visibility::ProtectedAndPackage | Visibility::Unknown => true,
        Visibility::Private | Visibility::PrivateToThis | Visibility::Local => declaration_file(d.origin) == Some(use_file),
        Visibility::Internal => internal_visible(r, use_session, d.origin),
        Visibility::PackagePrivate => d.id.package == r.hir_file(use_file).package,
    }
}
