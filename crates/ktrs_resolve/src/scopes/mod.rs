//! Scopes for classifier (and top-level callable) lookup.
//!
//! [`Scope`] is the closed set of FIR scope kinds used by header resolution: importing scopes,
//! the package member scope, nested classifier scopes (`FirNestedClassifierScopeImpl`,
//! `FirNestedClassifierScopeWithSubstitution`) and type parameter scopes
//! (`FirMemberTypeParameterScope`). Lookups go through
//! [`Scope::process_classifiers_by_name_with_substitution`]; callable lookups for body
//! resolution go through [`Scope::process_callables_by_name`] (member scopes of classes will be
//! added as new variants by body resolution).
//!
//! Ports of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! {FirNestedClassifierScope, FirNestedClassifierScopeWithSubstitution,
//! FirMemberTypeParameterScope}.kt and `lookupSuperTypes`/`createSubstitutionForSupertype` of
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/SupertypeUtils.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

pub mod importing;

use std::sync::Arc;

use smallvec::SmallVec;

use ktrs_sema::hir::ClassKind;
use ktrs_sema::name::{FqName, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassLikeKind, ClassSymbol, SessionId};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use ktrs_sema::typesystem::TypeContext;

use crate::providers::{Callables, SymbolProvider};
use crate::session::Resolver;

pub use importing::{default_importing_scopes, file_scopes, DefaultImportingScopes, SimpleImportingScope, StarImportingScope};

/// Importing scopes of a file, innermost first.
pub struct FileScopes {
    pub scopes: Vec<Scope>,
}

/// A classifier found in a scope.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScopeClassifier {
    Class(ClassSymbol),
    TypeParameter(TypeParamId),
}

/// The `ConeSubstitutor` a classifier scope attaches to its results: `Empty`, or a chain of
/// type parameter maps applied in order (`ChainedSubstitutor`).
#[derive(Clone, Default, Debug)]
pub struct ScopeSubstitution {
    maps: SmallVec<[Arc<ConeSubstitutorByMap>; 1]>,
}

impl ScopeSubstitution {
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    fn of(map: ConeSubstitutorByMap) -> ScopeSubstitution {
        ScopeSubstitution { maps: smallvec::smallvec![Arc::new(map)] }
    }

    /// `first.chain(self)`: apply `first`, then `self`.
    fn chained_after(&self, first: Option<ConeSubstitutorByMap>) -> ScopeSubstitution {
        let mut maps: SmallVec<[Arc<ConeSubstitutorByMap>; 1]> = SmallVec::new();
        if let Some(f) = first {
            maps.push(Arc::new(f));
        }
        maps.extend(self.maps.iter().cloned());
        ScopeSubstitution { maps }
    }

    /// The same substitutor in the form member scopes are keyed by.
    pub fn to_scope_substitutor(&self) -> crate::member_scopes::ScopeSubstitutor {
        crate::member_scopes::ScopeSubstitutor::chain_of_maps(self.maps.iter().map(|m| (**m).clone()))
    }

    /// `substituteOrNull`.
    pub fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        let mut changed = None;
        for m in &self.maps {
            if let Some(n) = m.substitute_or_null(ctx, changed.unwrap_or(t)) {
                changed = Some(n);
            }
        }
        changed
    }
}

#[derive(Clone)]
pub enum Scope {
    /// `FirExplicitSimpleImportingScope`.
    ExplicitSimpleImporting(Arc<SimpleImportingScope>),
    /// `FirExplicitStarImportingScope`.
    ExplicitStarImporting(Arc<StarImportingScope>),
    /// `FirDefaultSimpleImportingScope` (one priority).
    DefaultSimpleImporting(Arc<SimpleImportingScope>),
    /// `FirDefaultStarImportingScope(first = HIGH, second = LOW)`.
    DefaultStarImporting(Arc<StarImportingScope>, Arc<StarImportingScope>),
    /// `FirPackageMemberScope`.
    PackageMember { package: FqName, excluded: Arc<[Name]> },
    /// `FirNestedClassifierScopeImpl` of a class.
    NestedClassifier(ClassSymbol),
    /// `FirNestedClassifierScopeWithSubstitution` for a supertype.
    NestedClassifierWithSubstitution(ClassSymbol, ScopeSubstitution),
    /// `FirMemberTypeParameterScope`.
    TypeParameters(Arc<[TypeParamId]>),
    /// The classifiers of a `FirLocalScope` (local classes and type aliases of a body), last
    /// declared first.
    LocalClassifiers(Arc<[(Name, ClassSymbol)]>),
}

impl Scope {
    /// `processClassifiersByNameWithSubstitution`.
    pub fn process_classifiers_by_name_with_substitution(
        &self,
        r: &Resolver,
        session: SessionId,
        name: Name,
        f: &mut dyn FnMut(ScopeClassifier, &ScopeSubstitution),
    ) {
        let empty = ScopeSubstitution::default();
        match self {
            Scope::ExplicitSimpleImporting(s) | Scope::DefaultSimpleImporting(s) => {
                s.process_classifiers_by_name(r, session, name, &mut |c| f(ScopeClassifier::Class(c), &empty))
            }
            Scope::ExplicitStarImporting(s) => s.process_classifiers_by_name(r, session, name, &mut |c| f(ScopeClassifier::Class(c), &empty)),
            Scope::DefaultStarImporting(high, low) => {
                // `processClassifiersByNameWithSubstitutionFromBothLevelsConditionally` with a
                // processor that always returns true.
                let mut found = false;
                high.process_classifiers_by_name(r, session, name, &mut |c| {
                    found = true;
                    f(ScopeClassifier::Class(c), &empty)
                });
                if !found {
                    low.process_classifiers_by_name(r, session, name, &mut |c| f(ScopeClassifier::Class(c), &empty));
                }
            }
            Scope::PackageMember { package, excluded } => {
                if name.as_str().is_empty() || excluded.contains(&name) {
                    return;
                }
                if let Some(c) = r.class_like(session, ktrs_sema::name::ClassId::top_level(*package, name)) {
                    f(ScopeClassifier::Class(c), &empty);
                }
            }
            Scope::NestedClassifier(klass) => {
                let Some(matched) = nested_classifier(r, session, *klass, name) else { return };
                let params = &klass.data().type_parameters;
                if params.is_empty() {
                    f(ScopeClassifier::Class(matched), &empty);
                } else {
                    let substitution = params.iter().map(|p| (*p, TypeId::type_parameter(*p, false))).collect();
                    let map = ConeSubstitutorByMap::create(substitution, true).expect("non-empty");
                    f(ScopeClassifier::Class(matched), &ScopeSubstitution::of(map));
                }
            }
            Scope::NestedClassifierWithSubstitution(klass, substitution) => {
                let Some(matched) = nested_classifier(r, session, *klass, name) else { return };
                if r.is_inner(matched) {
                    f(ScopeClassifier::Class(matched), substitution);
                } else {
                    f(ScopeClassifier::Class(matched), &empty);
                }
            }
            Scope::TypeParameters(params) => {
                for p in params.iter() {
                    if p.name() == name {
                        f(ScopeClassifier::TypeParameter(*p), &empty);
                    }
                }
            }
            Scope::LocalClassifiers(classes) => {
                if let Some((_, c)) = classes.iter().find(|(n, _)| *n == name) {
                    // `FirLocalScope`: every type parameter of the class (the outer ones of the
                    // enclosing function included) maps to itself, `allowIdenticalSubstitution`.
                    let identity = c.data().type_parameters.iter().map(|p| (*p, TypeId::type_parameter(*p, false))).collect();
                    match ConeSubstitutorByMap::create(identity, true) {
                        Some(map) => f(ScopeClassifier::Class(*c), &ScopeSubstitution::of(map)),
                        None => f(ScopeClassifier::Class(*c), &empty),
                    }
                }
            }
        }
    }

    /// `processFunctionsByName` + `processPropertiesByName` for the scopes that contain
    /// callables at header level (importing and package scopes). Members imported from objects
    /// come from their use-site member scope (`scope_session`; before the member scopes exist,
    /// from their declared members). `f` also gets the class a member of an object or a static
    /// was imported through (`importedFromObjectOrStaticData.objectClassId`).
    pub fn process_callables_by_name(&self, r: &Resolver, session: SessionId, scope_session: Option<&'static crate::member_scopes::ScopeSession>, name: Name, f: &mut dyn FnMut(CallableSymbol, Option<ClassSymbol>)) {
        match self {
            Scope::ExplicitSimpleImporting(s) | Scope::DefaultSimpleImporting(s) => s.process_callables_by_name(r, session, scope_session, name, f),
            Scope::ExplicitStarImporting(s) => s.process_callables_by_name(r, session, scope_session, name, f),
            Scope::DefaultStarImporting(high, low) => {
                let mut found = false;
                importing::process_default_star_callables(r, session, high, name, &mut |c| {
                    found = true;
                    f(c, None)
                });
                if !found {
                    importing::process_default_star_callables(r, session, low, name, &mut |c| f(c, None));
                }
            }
            Scope::PackageMember { package, excluded } => {
                if excluded.contains(&name) {
                    return;
                }
                let mut out = Callables::new();
                r.top_level_callables(session, *package, name, &mut out);
                out.into_iter().for_each(|c| f(c, None));
            }
            Scope::NestedClassifier(_) | Scope::NestedClassifierWithSubstitution(..) | Scope::TypeParameters(_) | Scope::LocalClassifiers(_) => {}
        }
    }
}

/// Nested class-like `name` declared in `klass` (`FirNestedClassifierScopeImpl.classIndex`),
/// then the one a compiler plugin generated (`FirCompositeNestedClassifierScope` of the declared
/// and the `FirGeneratedClassNestedClassifierScope`).
pub fn nested_classifier(r: &Resolver, session: SessionId, klass: ClassSymbol, name: Name) -> Option<ClassSymbol> {
    // Java class members are built on demand.
    let members = crate::java::facade::class_members(klass)?;
    if let Some(id) = members.classifiers.get(&name) {
        if let Some((s, _)) = r.source_class(klass) {
            return s.sources.class_like(*id);
        }
        return r.class_like(session, *id);
    }
    klass.data().generated.get()?.class(name)
}

/// `FirSession.nestedClassifierScope(klass)` (null when the class has no nested classifiers).
pub fn nested_classifier_scope(klass: ClassSymbol) -> Option<Scope> {
    let members = crate::java::facade::class_members(klass)?;
    let generated = klass.data().generated.get().is_some_and(|g| !g.members.classifiers.is_empty());
    (!members.classifiers.is_empty() || generated).then_some(Scope::NestedClassifier(klass))
}

/// `FirMemberTypeParameterScope` of a declaration's own type parameters (null when empty).
pub fn type_parameter_scope(params: &[TypeParamId]) -> Option<Scope> {
    (!params.is_empty()).then(|| Scope::TypeParameters(params.into()))
}

/// `createSubstitutionForSupertype(superType)`.
fn substitution_for_supertype(r: &Resolver, session: SessionId, super_type: TypeId) -> Option<ConeSubstitutorByMap> {
    let class = super_type.class_id()?;
    let klass = r.class_like(session, class).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)))?;
    let args = super_type.type_arguments();
    let mapping = klass
        .data()
        .type_parameters
        .iter()
        .zip(args.iter())
        .map(|(p, a)| {
            let t = match a {
                Projection::Invariant(t) => *t,
                // `illegal projection usage`
                _ => TypeId::error(ktrs_sema::types::ErrorKind::Other("illegal projection usage".into())),
            };
            (*p, t)
        })
        .collect();
    ConeSubstitutorByMap::create(mapping, false)
}

/// `isClassBasedType`: a non-error type whose classifier is a regular class of kind CLASS.
fn is_class_based_type(r: &Resolver, session: SessionId, t: TypeId) -> bool {
    if t.is_error() {
        return false;
    }
    match t.class_id().and_then(|c| r.class_like(session, c)) {
        Some(s) => matches!(s.data().like, ClassLikeKind::AnonymousObject | ClassLikeKind::Class(ClassKind::Class)),
        None => false,
    }
}

/// `lookupSuperTypes(klass, lookupInterfaces = false, deep = true, substituteTypes = true,
/// supertypeSupplier)`: superclasses (deep), each with the substitution from `klass`'s point
/// of view. `supertypes_of` is the `SupertypeSupplier.forClass` (already partially expanded,
/// i.e. type aliases at the top level expanded with `computePartialExpansion`).
pub fn lookup_super_classes(
    r: &Resolver,
    session: SessionId,
    klass: ClassSymbol,
    supertypes_of: &dyn Fn(ClassSymbol) -> Vec<TypeId>,
) -> Vec<(TypeId, ScopeSubstitution)> {
    let mut result = Vec::new();
    let mut visited: Vec<ClassSymbol> = Vec::new();
    let mut stack: Vec<(ClassSymbol, ScopeSubstitution)> = vec![(klass, ScopeSubstitution::default())];
    let ctx_env = r.env(session);
    let ctx = TypeContext::new(&ctx_env);
    while let Some((next, substitution)) = stack.pop() {
        if visited.contains(&next) {
            continue;
        }
        visited.push(next);
        if next.data().like == ClassLikeKind::TypeAlias {
            continue;
        }
        let super_class_types: Vec<TypeId> = supertypes_of(next).into_iter().filter(|t| is_class_based_type(r, session, *t)).collect();
        for t in &super_class_types {
            result.push((substitution.substitute_or_null(ctx, *t).unwrap_or(*t), substitution.clone()));
        }
        for t in super_class_types {
            if t.is_error() {
                continue;
            }
            let Some(sym) = t.class_id().and_then(|c| r.class_like(session, c)) else { continue };
            let sub = substitution.chained_after(substitution_for_supertype(r, session, t));
            stack.push((sym, sub));
        }
    }
    result
}

/// `createSubstitutionForSupertype(superType, session)` as a scope substitution (empty for a
/// supertype without arguments).
pub fn substitution_of_supertype(r: &Resolver, session: SessionId, super_type: TypeId) -> ScopeSubstitution {
    ScopeSubstitution::default().chained_after(substitution_for_supertype(r, session, super_type))
}

/// `superType.lookupTag.getNestedClassifierScope(...)
/// ?.wrapNestedClassifierScopeWithSubstitutionForSuperType(superType)`.
pub fn supertype_nested_classifier_scope(r: &Resolver, session: SessionId, super_type: TypeId) -> Option<Scope> {
    let class = super_type.class_id()?;
    let klass = r.class_like(session, class).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)))?;
    crate::java::facade::class_members(klass)?;
    let substitution = ScopeSubstitution::default().chained_after(substitution_for_supertype(r, session, super_type));
    Some(Scope::NestedClassifierWithSubstitution(klass, substitution))
}

/// Whether a type is a class-like type (for diagnostics on supertypes).
pub fn is_class_like(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { .. })
}
