//! Port of compiler/fir/tree/src/org/jetbrains/kotlin/fir/resolve/ScopeSession.kt and of the
//! session-level scope caches of compiler/fir/semantics.api (`FirDeclaredMemberScopeProvider`,
//! `FirIntersectionOverrideStorage`, `FirSubstitutionOverrideStorage`, `FirSynthesizedStorage`)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! One `ScopeSession` per use-site session, shared by all files and threads of that session.
//! Upstream keys scopes by `(useSiteSession, symbol)`; the session part is implicit here.

use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeParamId};

use super::concurrent::{leak, ShardedMap};
use super::copy_type::CallableCopyTypeCalculator;
use super::declared::{ClassDeclaredMemberScope, NestedClassifierScope};
use super::override_checker::{IntersectionScopeOverrideChecker, StandardOverrideChecker};
use super::subst::ScopeSubstitutor;
use super::{MemberWithBaseScope, NamesAwareRef, ScopeEnv, ScopeRef};

/// `ConeSubstitutionScopeKey` (`DefaultConeSubstitutionScopeKey` + the class the scope is for).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct SubstitutionScopeKey {
    /// The class whose unsubstituted scope is substituted.
    pub class: ClassSymbol,
    /// `lookupTag`: the dispatch receiver class (`classFirDispatchReceiver`).
    pub dispatch_receiver_class: ClassId,
    pub is_from_expect_class: bool,
    pub substitutor: ScopeSubstitutor,
    /// `derivedClassLookupTag` (`memberOwnerLookupTag`).
    pub derived_class: ClassId,
}

pub struct ScopeSession {
    pub env: &'static dyn ScopeEnv,
    /// `session.firOverrideChecker`.
    pub override_checker: StandardOverrideChecker,
    /// `FirIntersectionScopeOverrideChecker(session)`.
    pub intersection_override_checker: IntersectionScopeOverrideChecker,
    pub(crate) use_site: ShardedMap<ClassSymbol, ScopeRef>,
    pub(crate) declared: ShardedMap<ClassSymbol, &'static ClassDeclaredMemberScope>,
    pub(crate) nested: ShardedMap<ClassSymbol, Option<&'static NestedClassifierScope>>,
    pub(crate) statics: ShardedMap<ClassSymbol, Option<NamesAwareRef>>,
    pub(crate) substitution: ShardedMap<SubstitutionScopeKey, ScopeRef>,
    pub(crate) type_parameter: ShardedMap<TypeParamId, ScopeRef>,
    /// Scopes of intersection types (not cached upstream; cached here so that intersection
    /// scopes and their results are created once).
    pub(crate) intersection_type: ShardedMap<TypeId, ScopeRef>,
    /// `FirIntersectionOverrideStorage`: (dispatch receiver type, key symbol) → override.
    pub(crate) intersection_overrides: ShardedMap<(TypeId, CallableSymbol), MemberWithBaseScope>,
    /// `FirSynthesizedStorage`: (class, name) → synthesized `equals`/`hashCode`/`toString`.
    pub(crate) synthesized: ShardedMap<(ClassSymbol, Name), CallableSymbol>,
    /// `scope(type)` of class-like types whose substitution has no captured types.
    pub(crate) class_type: ShardedMap<TypeId, Option<ScopeRef>>,
    /// `FirScopeWithCallableCopyReturnTypeUpdater` wrappers by (scope address, calculator).
    pub(crate) updaters: ShardedMap<(usize, CallableCopyTypeCalculator), ScopeRef>,
}

impl ScopeSession {
    /// Creates the scope session of a use-site session. It lives for the whole process, like
    /// the scopes it caches.
    pub fn new(env: &'static dyn ScopeEnv) -> &'static ScopeSession {
        leak(ScopeSession {
            env,
            override_checker: StandardOverrideChecker::new(env),
            intersection_override_checker: IntersectionScopeOverrideChecker::new(env),
            use_site: ShardedMap::new(),
            declared: ShardedMap::new(),
            nested: ShardedMap::new(),
            statics: ShardedMap::new(),
            substitution: ShardedMap::new(),
            type_parameter: ShardedMap::new(),
            intersection_type: ShardedMap::new(),
            intersection_overrides: ShardedMap::new(),
            synthesized: ShardedMap::new(),
            class_type: ShardedMap::new(),
            updaters: ShardedMap::new(),
        })
    }
}
