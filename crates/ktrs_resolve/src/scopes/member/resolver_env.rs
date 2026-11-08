//! [`ScopeEnv`] over the resolve sessions (`session::Resolver`), and the STATUS phase over all
//! sessions of a resolver.

use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{ClassSymbol, SessionId};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::session::{Resolver, SessionEnv};
use crate::status_phase::{StatusPhase, StatusSession};

use super::concurrent::leak;
use super::{ModuleKey, ScopeEnv, ScopeSession};

/// The use-site session `s` of a process-lifetime resolver.
pub struct ResolverScopeEnv {
    env: SessionEnv<'static>,
}

impl TypeEnv for ResolverScopeEnv {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.env.class_info(class)
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.env.class_type_parameters(class)
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        self.env.class_supertypes(class)
    }
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        self.env.expand_type_alias(ty)
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        self.env.type_parameter_bounds(param)
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.env.supports_feature(feature)
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        self.env.corresponding_supertypes_cache()
    }
}

impl ScopeEnv for ResolverScopeEnv {
    fn session_id(&self) -> SessionId {
        self.env.s
    }
    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.env.r.class_like(self.env.s, id)
    }
    fn hir_file(&self, _session: SessionId, file: FileId) -> Option<&HirFile> {
        Some(self.env.r.hir_file(file))
    }
    fn language_version(&self) -> LanguageVersion {
        self.env.r.language(self.env.s).language_version
    }
    fn transform_status(&self, declaration: crate::plugins::StatusTarget, status: crate::plugins::DeclarationStatus) -> crate::plugins::DeclarationStatus {
        crate::plugins::transform_status(self.env.r, self.env.s, declaration, status)
    }
    fn is_friend_module(&self, other: ModuleKey) -> bool {
        match other {
            ModuleKey::Session(o) => self.env.r.session(self.env.s).friends.contains(&o),
            ModuleKey::Library(root) => self.env.r.session(self.env.s).providers.friend_roots.contains(&root),
            _ => false,
        }
    }
}

/// One scope session per resolve session (indexed by session id).
pub fn scope_sessions(r: &'static Resolver) -> Vec<&'static ScopeSession> {
    r.sessions.iter().map(|s| ScopeSession::new(leak(ResolverScopeEnv { env: r.env(s.id) }))).collect()
}

/// The STATUS phase over every file of every session (after the header phases).
pub fn run_status(r: &'static Resolver, scope_sessions: &[&'static ScopeSession]) {
    let phase = StatusPhase::new(r.sessions.iter().map(|s| (s.id, StatusSession { scope_session: scope_sessions[s.id.0 as usize], sources: &s.sources })));
    crate::status_phase::run_status_phase(&phase);
}
