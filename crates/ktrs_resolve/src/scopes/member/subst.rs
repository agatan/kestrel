//! Substitutors used by member scopes: `ConeSubstitutor.Empty`, `ConeSubstitutorByMap` and
//! their `ChainedSubstitutor`s, in a hashable form (scope cache keys contain the substitutor,
//! like upstream's `ConeSubstitutionScopeKey` data class).
//!
//! `ChainedSubstitutor(a, ChainedSubstitutor(b, c))` and `ChainedSubstitutor(ChainedSubstitutor(a,
//! b), c)` behave identically (both apply `a`, `b`, `c` in order), so a chain is a flat list.

use std::hash::{Hash, Hasher};

use smallvec::SmallVec;

use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::{Projection, TypeId, TypeParamId};

/// One `ConeSubstitutorByMap` link of a chain.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SubstitutionMap(pub ConeSubstitutorByMap);

impl Hash for SubstitutionMap {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.substitution.len().hash(state);
        for (p, t) in &self.0.substitution {
            p.hash(state);
            t.hash(state);
        }
    }
}

/// One link of a chain: a `ConeSubstitutorByMap` or the `ConeRawScopeSubstitutor` of a raw type's
/// member scope.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Link {
    Map(SubstitutionMap),
    Raw,
}

impl Link {
    fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        match self {
            Link::Map(m) => m.0.substitute_or_null(ctx, t),
            Link::Raw => crate::java::raw_scope::ConeRawScopeSubstitutor.substitute_or_null(ctx, t),
        }
    }

    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection, index: usize) -> Option<Projection> {
        match self {
            Link::Map(m) => m.0.substitute_argument(ctx, projection, index),
            Link::Raw => crate::java::raw_scope::ConeRawScopeSubstitutor.substitute_argument(ctx, projection, index),
        }
    }
}

/// `ConeSubstitutor.Empty` (empty chain), a `ConeSubstitutorByMap`, `ConeRawScopeSubstitutor`, or
/// a `ChainedSubstitutor` of those.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct ScopeSubstitutor {
    chain: Vec<Link>,
}

impl ScopeSubstitutor {
    pub const EMPTY: ScopeSubstitutor = ScopeSubstitutor { chain: Vec::new() };

    /// `substitutorByMap(substitution, session, allowIdenticalSubstitution)`.
    pub fn by_map(substitution: SmallVec<[(TypeParamId, TypeId); 4]>, allow_identical_substitution: bool) -> ScopeSubstitutor {
        match ConeSubstitutorByMap::create(substitution, allow_identical_substitution) {
            Some(s) => ScopeSubstitutor { chain: vec![Link::Map(SubstitutionMap(s))] },
            None => ScopeSubstitutor::EMPTY,
        }
    }

    /// A `ChainedSubstitutor` of `ConeSubstitutorByMap`s applied in order (`Empty` without maps).
    pub fn chain_of_maps(maps: impl IntoIterator<Item = ConeSubstitutorByMap>) -> ScopeSubstitutor {
        ScopeSubstitutor { chain: maps.into_iter().map(|m| Link::Map(SubstitutionMap(m))).collect() }
    }

    /// `ConeRawScopeSubstitutor(useSiteSession)`.
    pub fn raw() -> ScopeSubstitutor {
        ScopeSubstitutor { chain: vec![Link::Raw] }
    }

    /// `this == ConeSubstitutor.Empty`.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.chain.is_empty()
    }

    /// `first.chain(second)`: `first` is applied first.
    pub fn chain(&self, second: &ScopeSubstitutor) -> ScopeSubstitutor {
        let mut chain = self.chain.clone();
        chain.extend(second.chain.iter().cloned());
        ScopeSubstitutor { chain }
    }

    /// Whether any substituted type contains a captured type. Such substitutors come from
    /// capturing a type with projections (`createSubstitutionForScope`); every capture is a fresh
    /// type, so the resulting scopes are never shared between call sites (as upstream, where
    /// the cache key contains the fresh captured types).
    pub fn has_captured_types(&self) -> bool {
        self.chain.iter().any(|m| matches!(m, Link::Map(m) if m.0.substitution.iter().any(|(_, t)| tu::has_capture(*t))))
    }

    /// `substituteOrSelf(type)`.
    #[inline]
    pub fn substitute_or_self(&self, ctx: TypeContext<'_>, t: TypeId) -> TypeId {
        ConeSubstitutor::substitute_or_self(self, ctx, t)
    }

    /// `substituteOrNull(type)`.
    #[inline]
    pub fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        ConeSubstitutor::substitute_or_null(self, ctx, t)
    }
}

impl ConeSubstitutor for ScopeSubstitutor {
    fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        // `ChainedSubstitutor.substituteOrNull`: `first.substituteOrNull(t)?.let(second::substituteOrSelf)
        // ?: second.substituteOrNull(t)`, folded over the chain.
        let mut current: Option<TypeId> = None;
        for link in &self.chain {
            let input = current.unwrap_or(t);
            if let Some(r) = link.substitute_or_null(ctx, input) {
                current = Some(r);
            }
        }
        current
    }

    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection, index: usize) -> Option<Projection> {
        let mut current: Option<Projection> = None;
        for link in &self.chain {
            let input = current.unwrap_or(projection);
            if let Some(r) = link.substitute_argument(ctx, input, index) {
                current = Some(r);
            }
        }
        current
    }

    fn is_empty(&self) -> bool {
        self.chain.is_empty()
    }
}
