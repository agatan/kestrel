//! The resolve pipeline after the header phases: STATUS → IMPLICIT_TYPES_BODY_RESOLVE →
//! BODY_RESOLVE over all files (parallel per file, threads with 64 MiB stacks), then the
//! diagnostics of the resolved bodies in deterministic order.
//!
//! Scope sessions are created over [`BodyScopeEnv`], the use-site session view that forces
//! implicit return types through the body phase (`ScopeEnv::resolve_implicit_return_type`), so
//! that member scopes (fake overrides of members with implicit types) and body resolution share
//! one implicit type computation.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rayon::prelude::*;

use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, SessionId};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::diagnostics::Diagnostic;
use crate::member_scopes::concurrent::leak;
use crate::member_scopes::{ModuleKey, ScopeEnv, ScopeSession};
use crate::session::{Resolver, SessionEnv};
use crate::status_phase::{StatusPhase, StatusSession};

use super::BodyPhase;

/// The use-site session `s` for scopes and the type system, with implicit types computed by
/// the body phase.
pub struct BodyScopeEnv {
    env: SessionEnv<'static>,
    phase: OnceLock<&'static BodyPhase>,
}

impl TypeEnv for BodyScopeEnv {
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

impl ScopeEnv for BodyScopeEnv {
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
    fn is_friend_module(&self, other: ModuleKey) -> bool {
        match other {
            ModuleKey::Session(o) => self.env.r.session(self.env.s).friends.contains(&o),
            ModuleKey::Library(root) => self.env.r.session(self.env.s).providers.friend_roots.contains(&root),
            _ => false,
        }
    }
    fn transform_status(&self, declaration: crate::plugins::StatusTarget, status: crate::plugins::DeclarationStatus) -> crate::plugins::DeclarationStatus {
        crate::plugins::transform_status(self.env.r, self.env.s, declaration, status)
    }
    fn body_phase(&self) -> Option<&'static BodyPhase> {
        self.phase.get().copied()
    }
    fn resolve_implicit_return_type(&self, symbol: CallableSymbol) -> Option<TypeId> {
        let phase = self.phase.get()?;
        Some(super::implicit::return_type(phase, symbol))
    }
}

#[derive(Debug, Default, Clone)]
pub struct BodyTimings {
    pub status: Duration,
    pub implicit_types: Duration,
    pub body_resolve: Duration,
    pub diagnostics: Duration,
    /// Files whose resolution panicked (internal errors), with the panic message.
    pub failures: Vec<(FileId, String)>,
}

/// Resolves one file; a panic is turned into an internal error of that file (the other files
/// are still resolved, the failure is reported by the caller). A file whose BODY_RESOLVE task
/// succeeded releases its dead raw arenas (`BodyPhase::release_raw_bodies`).
fn resolve_file_guarded(phase: &'static BodyPhase, s: SessionId, i: u32, implicit: bool) -> Option<(FileId, String)> {
    let file = phase.r.session(s).file(i).id;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::declarations::resolve_file(phase, s, i, implicit))) {
        Ok(()) => {
            if !implicit {
                phase.release_raw_bodies(phase.r.session(s).file(i));
            }
            None
        }
        Err(e) => {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "panic".into());
            Some((file, msg))
        }
    }
}

/// Creates the body phase over a resolver (after the header phases).
pub fn create_phase(r: &'static Resolver) -> &'static BodyPhase {
    let envs: Vec<&'static BodyScopeEnv> = r.sessions.iter().map(|s| leak(BodyScopeEnv { env: r.env(s.id), phase: OnceLock::new() })).collect();
    let scope_sessions: Vec<&'static ScopeSession> = envs.iter().map(|e| ScopeSession::new(*e as &'static dyn ScopeEnv)).collect();
    let phase: &'static BodyPhase = leak(BodyPhase::new(r, scope_sessions));
    for e in envs {
        let _ = e.phase.set(phase);
    }
    phase
}

/// Runs `f` on a thread pool whose threads have 64 MiB stacks (deep expressions and implicit
/// type chains recurse deeply).
pub fn with_big_stacks<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    // One pool for the process: building it spawns a thread per core with its stack.
    static POOL: std::sync::LazyLock<rayon::ThreadPool> =
        std::sync::LazyLock::new(|| rayon::ThreadPoolBuilder::new().stack_size(64 << 20).build().expect("thread pool"));
    POOL.install(f)
}

fn all_files(r: &Resolver) -> Vec<(SessionId, u32)> {
    let mut files: Vec<(SessionId, u32)> = r.sessions.iter().flat_map(|s| (0..s.sources.files.len() as u32).map(move |i| (s.id, i))).collect();
    // Largest bodies first (scheduled one file per task, see `run_for`): a big file started
    // last would leave the other workers idle at the end of a phase. Files are resolved
    // independently, so the order changes no result.
    files.sort_by_cached_key(|&(s, i)| std::cmp::Reverse(r.session(s).sources.files[i as usize].bodies.iter().map(|b| b.exprs.len()).sum::<usize>()));
    files
}

/// STATUS, IMPLICIT_TYPES and BODY_RESOLVE (call inside [`with_big_stacks`]).
pub fn run(phase: &'static BodyPhase, parallel: bool) -> BodyTimings {
    run_for(phase, parallel, &|_| true)
}

/// [`run`] with BODY_RESOLVE only for the files of sessions selected by `body` (an incremental
/// check of some sessions over their dependencies). STATUS and IMPLICIT_TYPES still run over all
/// files, so every non-local declaration has its type as after a full run; bodies of the other
/// sessions are only resolved on demand (implicit types).
pub fn run_for(phase: &'static BodyPhase, parallel: bool, body: &(dyn Fn(SessionId) -> bool + Sync)) -> BodyTimings {
    let r = phase.r;
    let mut t = BodyTimings::default();
    let t0 = Instant::now();
    let status = StatusPhase::new(r.sessions.iter().map(|s| (s.id, StatusSession { scope_session: phase.scope_session(s.id), sources: &s.sources })));
    let files = all_files(r);
    if parallel {
        crate::status_phase::run_status_phase(&status);
    } else {
        for s in &r.sessions {
            for f in &s.sources.files {
                status.resolve_file(s.id, f.id);
            }
        }
    }
    let t1 = Instant::now();
    let run_phase = |files: &[(SessionId, u32)], implicit: bool| -> Vec<(FileId, String)> {
        if parallel {
            files.par_iter().with_max_len(1).filter_map(|(s, i)| resolve_file_guarded(phase, *s, *i, implicit)).collect()
        } else {
            files.iter().filter_map(|(s, i)| resolve_file_guarded(phase, *s, *i, implicit)).collect()
        }
    };
    t.failures.extend(run_phase(&files, true));
    let t2 = Instant::now();
    let body_files: Vec<(SessionId, u32)> = files.iter().copied().filter(|(s, _)| body(*s)).collect();
    t.failures.extend(run_phase(&body_files, false));
    let t3 = Instant::now();
    t.status = t1 - t0;
    t.implicit_types = t2 - t1;
    t.body_resolve = t3 - t2;
    t
}

/// The checker stage after BODY_RESOLVE (`compiler/fir/checkers`): runs the checkers on `files`
/// and finishes every diagnostic of these files (`-Xwarning-level` severities, `@Suppress`); see
/// [`crate::checkers::check_files`].
pub fn run_checkers<'t>(
    phase: &BodyPhase,
    tree: &(dyn Fn(FileId) -> &'t ktrs_syntax::SyntaxTree + Sync),
    files: &[FileId],
    settings: &(dyn Fn(ktrs_sema::symbols::SessionId) -> &'t crate::checkers::factory::DiagnosticSettings + Sync),
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    with_big_stacks(|| crate::checkers::check_files(phase, tree, files, settings, diagnostics))
}

/// The diagnostics of all resolved bodies of the given files.
pub fn collect_diagnostics(phase: &BodyPhase, files: &[FileId]) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = files
        .par_iter()
        .flat_map_iter(|f| {
            let mut v = Vec::new();
            for b in phase.file_results(*f) {
                super::errors::body_diagnostics(*f, b, &mut v);
            }
            v
        })
        .collect();
    out.sort_by(|a, b| (a.file, a.source.node, a.factory, &a.args).cmp(&(b.file, b.source.node, b.factory, &b.args)));
    out.dedup_by(|a, b| a.file == b.file && a.source.node == b.source.node && a.factory == b.factory && a.args == b.args);
    out
}
