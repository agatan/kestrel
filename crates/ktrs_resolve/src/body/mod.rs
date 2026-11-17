//! Body resolution: IMPLICIT_TYPES_BODY_RESOLVE and BODY_RESOLVE.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/**
//! (`FirBodyResolveTransformer` family, `BodyResolveContext`, `FirImplicitBodyResolve`),
//! transformers/{FirSyntheticCallGenerator, FirWhenExhaustivenessComputer,
//! IntegerLiteralAndOperatorApproximationTransformer}.kt and the error-node diagnostic collector
//! of compiler/fir/checkers (`ErrorNodeDiagnosticCollectorComponent`,
//! `coneDiagnosticToFirDiagnostic.kt`) from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! # Module map (upstream → module)
//!
//! - BodyResolveContext.kt, FirRegularTowerDataContexts.kt, ImplicitReceiverUtils.kt
//!   (`collectTowerDataElementsForClass`) → [`context`]
//! - FirAbstractBodyResolveTransformer(Dispatcher).kt, BodyResolveComponents.kt → [`transformer`]
//!   ([`BodyResolver`]: the transformer, its components and its state)
//! - FirExpressionsResolveTransformer.kt → [`expressions`]
//! - FirDeclarationsResolveTransformer.kt → [`declarations`]
//! - FirControlFlowStatementsResolveTransformer.kt → [`control_flow`]
//! - FirImplicitBodyResolve.kt, ReturnTypeCalculator.kt → [`implicit`]
//! - ConeDiagnostics.kt, ConeSimpleDiagnostic.kt → [`cone`]
//! - ErrorNodeDiagnosticCollectorComponent.kt, coneDiagnosticToFirDiagnostic.kt → [`errors`]
//! - ControlFlowAnalysisDiagnosticComponent.kt, analysis/cfa/** (checkers) → [`cfa`]
//! - (lint API) → [`model`]
//!
//! # Resolved bodies
//!
//! Raw HIR is immutable and shared. Every executable body (`Body` arena: a function body, a
//! property initializer, a default value, ...) is resolved on a private clone, which becomes the
//! FIR-equivalent resolved tree (see `ktrs_sema::hir` "Resolved state"). The result, a
//! [`ResolvedBody`], is published once into the [`BodyPhase`] store and never changes.
//!
//! # Implicit types and concurrency
//!
//! Like `FirImplicitAwareBodyResolveTransformer`, the IMPLICIT_TYPES phase resolves the bodies
//! of declarations without explicit return type, file by file in parallel; a declaration of any
//! file can be resolved on demand from any thread when its type is needed
//! ([`implicit::return_type`], the `ReturnTypeCalculatorWithJump`), by resolving it along its
//! designation (file → outer classes → declaration).
//!
//! No locks are held while resolving: computations of the same declaration on different threads
//! race and the first published result wins (`OnceLock::set`), as for the header phases (see
//! `session.rs`). Recursion is detected per thread (`ImplicitBodyResolveComputationSession`
//! status `Computing` is thread-local): a declaration that is re-entered while its own type is
//! being computed on the same thread gets the `RecursionInImplicitTypes` error type, exactly
//! like upstream. A cycle spread over two threads (thread A computes `f`, which needs `g`, while
//! thread B computes `g`, which needs `f`) cannot deadlock: each thread computes the missing
//! declaration itself and detects the cycle on its own stack. Results of racing computations are
//! identical except inside such cycles (erroneous code), where, as upstream, they depend on the
//! order in which declarations are visited.
//!
//! Diagnostics are part of the published [`ResolvedBody`] and collected after BODY_RESOLVE, so a
//! body resolved twice by racing threads reports once.

pub mod calls_bridge;
pub mod cfa;
pub mod cone;
pub mod context;
pub mod control_flow;
pub mod declarations;
pub mod dfa_host;
pub mod errors;
pub mod exhaustiveness;
pub mod expressions;
pub mod implicit;
pub mod locals;
pub mod mode;
pub mod model;
pub mod pipeline;
pub mod synthetic_calls;
pub mod transformer;
pub mod tree;
pub mod types;
pub mod unreachable;

use std::sync::{Arc, OnceLock};

use ktrs_sema::hir::{Body, BodyId, ExprId, FileId};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, SessionId};
use ktrs_sema::types::TypeParamId;

use crate::member_scopes::concurrent::ShardedMap;
use crate::member_scopes::{NamesAwareRef, ScopeSession};
use crate::session::Resolver;

pub use cone::ConeDiagnostic;
pub use transformer::BodyResolver;

/// Symbol of a declaration created by body resolution (local declarations of a body arena).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LocalSymbol {
    Callable(CallableSymbol),
    Class(ClassSymbol),
    TypeParameter(TypeParamId),
}

/// A resolved body arena.
pub struct ResolvedBody {
    pub body: BodyId,
    /// The resolved arena (raw nodes, replaced nodes and nodes created by resolution).
    pub arena: Body,
    /// The root expression after resolution (`Code::root` or its replacement).
    pub root: ExprId,
    /// Symbols of the local declarations of the arena, by `DeclId`.
    pub decl_symbols: Vec<Option<LocalSymbol>>,
    /// Storage of the `ConeDiagnosticId`s of the arena.
    pub cone_diagnostics: Vec<ConeDiagnostic>,
    /// Diagnostics created directly (type resolution of the arena's type refs).
    pub diagnostics: Vec<crate::diagnostics::Diagnostic>,
    /// Error type refs created by resolution (`FirErrorTypeRef` replacing a type ref).
    pub type_ref_errors: Vec<(ktrs_sema::hir::TypeRefId, ktrs_sema::hir::ConeDiagnosticId)>,
    /// `calleeReference` of the synthetic calls of the arena (`when`, `try`, `?:`, `!!`, `==`
    /// and the fake calls of callable references outside call arguments), which have no callee
    /// in HIR: see `synthetic_calls`.
    pub synthetic_callees: rustc_hash::FxHashMap<ExprId, ktrs_sema::hir::Reference>,
    /// FIR block.isUnitCoerced, retained for expression usage checking.
    pub unit_coerced_blocks: rustc_hash::FxHashSet<ExprId>,
    /// In the argument arena of an annotation call of the file arena: the resolved copy of the
    /// call (its callee reference and argument mapping; it is not reachable from `root`).
    pub annotation_call: Option<ExprId>,
}

impl ResolvedBody {
    #[inline]
    pub fn cone(&self, id: ktrs_sema::hir::ConeDiagnosticId) -> &ConeDiagnostic {
        &self.cone_diagnostics[id.idx()]
    }
}

/// Resolved bodies of one file, by `BodyId`.
pub struct FileBodies {
    pub bodies: Box<[OnceLock<Arc<ResolvedBody>>]>,
    /// Sources of the dead elements found by `UnreachableCodeChecker` (an extended checker, see
    /// `unreachable`), in recording order.
    unreachable_code: parking_lot::Mutex<Vec<ktrs_sema::hir::Source>>,
    /// Output of the JVM checkers that no diagnostic setting influenced (see
    /// `checkers::check_file_settings_independent`), shared by every consumer of the file.
    checker_diagnostics: OnceLock<Vec<crate::diagnostics::Diagnostic>>,
    /// Results of the control-flow analyses run while the bodies were resolved (see `cfa`).
    cfa: parking_lot::Mutex<cfa::CfaResults>,
}

/// The body resolution phases over all sessions of a resolver: scope sessions and the store of
/// resolved bodies. Process lifetime.
pub struct BodyPhase {
    pub r: &'static Resolver,
    /// One scope session per resolve session (by session id).
    pub scope_sessions: Vec<&'static ScopeSession>,
    /// By `FileId`.
    files: Vec<Option<FileBodies>>,
    /// `FirClass.staticScope` per use-site session.
    pub(crate) static_scopes: ShardedMap<(SessionId, ClassSymbol), Option<NamesAwareRef>>,
    /// `FirNestedClassifierScopeWithSubstitution` of the static scope of a generic super class
    /// with nested classifiers, per use-site session and supertype substitution.
    pub(crate) super_type_static_scopes: ShardedMap<(SessionId, ClassSymbol, crate::member_scopes::ScopeSubstitutor), NamesAwareRef>,
    call_sessions: Vec<OnceLock<&'static crate::calls::CallResolutionSession>>,
    /// The synthetic functions of `FirSyntheticCallGenerator`, per use-site session.
    synthetic_functions: Vec<OnceLock<synthetic_calls::SyntheticFunctions>>,
}

impl BodyPhase {
    pub fn new(r: &'static Resolver, scope_sessions: Vec<&'static ScopeSession>) -> BodyPhase {
        let max = r.sessions.iter().flat_map(|s| s.sources.files.iter().map(|f| f.id.raw() + 1)).max().unwrap_or(0);
        let mut files: Vec<Option<FileBodies>> = (0..max).map(|_| None).collect();
        for s in &r.sessions {
            for f in &s.sources.files {
                files[f.id.idx()] = Some(FileBodies { bodies: f.bodies.iter().map(|_| OnceLock::new()).collect(), unreachable_code: Default::default(), checker_diagnostics: OnceLock::new(), cfa: Default::default() });
            }
        }
        let call_sessions = r.sessions.iter().map(|_| OnceLock::new()).collect();
        let synthetic_functions = r.sessions.iter().map(|_| OnceLock::new()).collect();
        BodyPhase { r, scope_sessions, files, static_scopes: ShardedMap::new(), super_type_static_scopes: ShardedMap::new(), call_sessions, synthetic_functions }
    }

    /// The call resolution session (inference components) of a use-site session.
    pub fn call_session(&self, session: SessionId) -> &'static crate::calls::CallResolutionSession {
        let cell = &self.call_sessions[session.0 as usize];
        if let Some(s) = cell.get() {
            return s;
        }
        let created = crate::calls::CallResolutionSession::new(self.r, self.scope_session(session));
        let _ = cell.set(created);
        cell.get().expect("set")
    }

    /// The synthetic functions of synthetic calls in bodies of a use-site session.
    pub fn synthetic_functions(&self, session: SessionId) -> &synthetic_calls::SyntheticFunctions {
        self.synthetic_functions[session.0 as usize].get_or_init(|| synthetic_calls::SyntheticFunctions::new(session))
    }

    pub fn scope_session(&self, session: SessionId) -> &'static ScopeSession {
        self.scope_sessions[session.0 as usize]
    }

    fn file_bodies(&self, file: FileId) -> &FileBodies {
        match &self.files[file.idx()] {
            Some(f) => f,
            None => panic!("file {file:?} is not part of the body phase"),
        }
    }

    /// The published resolution of a body, if any.
    pub fn resolved(&self, file: FileId, body: BodyId) -> Option<&Arc<ResolvedBody>> {
        self.file_bodies(file).bodies[body.idx()].get()
    }

    /// Publishes a resolved body; returns the published one (a racing computation may have
    /// published first).
    pub fn publish(&self, file: FileId, resolved: ResolvedBody) -> &Arc<ResolvedBody> {
        let cell = &self.file_bodies(file).bodies[resolved.body.idx()];
        if cell.get().is_none() {
            // Published bodies live for the whole process: drop the growth slack of the arena
            // that resolution appended to.
            let mut resolved = resolved;
            resolved.arena.shrink_to_fit();
            let _ = cell.set(Arc::new(resolved));
        }
        cell.get().expect("published")
    }

    /// Releases the raw arenas of `file`'s published bodies once its BODY_RESOLVE task has
    /// ended (see `ktrs_sema::hir::RawBodies`), keeping those that raw HIR is read from on
    /// demand afterwards: annotation arguments (of non-local declarations: own arenas; of local
    /// ones: the enclosing arena) and `const val` initializers for the constant evaluator,
    /// parameter defaults (annotation parameter defaults are evaluated too), and the bodies of
    /// functions with a contract description (resolved on demand by their callers).
    ///
    /// Other bodies are only read by their file's task: implicit types are all computed before
    /// BODY_RESOLVE starts, and a published body is never resolved again.
    pub(crate) fn release_raw_bodies(&self, hir: &ktrs_sema::hir::HirFile) {
        use ktrs_sema::hir::{DeclKind, ExprKind, Modifiers};
        let n = hir.bodies.len();
        let mut keep = vec![false; n];
        for e in &hir.exprs {
            if let ExprKind::AnnotationCall { arguments_body, .. } = &e.kind {
                keep[arguments_body.idx()] = true;
            }
        }
        for d in &hir.decls {
            let code = match &d.kind {
                DeclKind::Property(p) if d.modifiers.has(Modifiers::CONST) => p.initializer,
                DeclKind::ValueParameter(p) => p.default_value,
                // Contracts are resolved on demand from the raw body (`contracts::source`),
                // also from other files: keep the bodies of every declaration with one.
                DeclKind::Function(f) if f.contract.is_some() => f.body,
                DeclKind::Constructor(c) if c.contract.is_some() => c.body,
                DeclKind::PropertyAccessor(a) if a.contract.is_some() => a.body,
                _ => None,
            };
            if let Some(code) = code {
                keep[code.body.idx()] = true;
            }
        }
        for (i, keep) in keep.into_iter().enumerate() {
            let id = BodyId::new(i as u32);
            if keep || self.resolved(hir.id, id).is_none() || hir.bodies.is_released(id) {
                continue;
            }
            if hir.body(id).exprs.iter().any(|e| matches!(e.kind, ExprKind::AnnotationCall { .. })) {
                continue;
            }
            // SAFETY: see above; the reference of the annotation scan is dead.
            unsafe { hir.bodies.release(id) };
        }
    }

    /// Records dead elements of a file found by `UnreachableCodeChecker`.
    pub(crate) fn record_unreachable_code(&self, file: FileId, sources: Vec<ktrs_sema::hir::Source>) {
        self.file_bodies(file).unreachable_code.lock().extend(sources);
    }

    /// The dead elements recorded for a file (duplicates possible: a graph can be analyzed as a
    /// subgraph of several declarations' graphs).
    pub fn unreachable_code(&self, file: FileId) -> Vec<ktrs_sema::hir::Source> {
        self.file_bodies(file).unreachable_code.lock().clone()
    }

    /// Records the diagnostics of a control-flow analysis unit of `file` (the first result of a
    /// unit wins: a declaration can be resolved by racing computations).
    pub(crate) fn record_cfa_diagnostics(&self, file: FileId, unit: cfa::CfaUnit, diagnostics: Vec<crate::diagnostics::Diagnostic>) {
        self.file_bodies(file).cfa.lock().record_diagnostics(unit, diagnostics);
    }

    /// Records what the initialization graph of `owner` says about its properties.
    pub(crate) fn record_property_initialization(&self, file: FileId, owner: cfa::InitializationOwner, facts: cfa::PropertyInitialization) {
        self.file_bodies(file).cfa.lock().record_initialization(owner, facts);
    }

    /// The diagnostics of the control-flow analyses of a file, in no particular order.
    pub fn cfa_diagnostics(&self, file: FileId) -> Vec<crate::diagnostics::Diagnostic> {
        self.file_bodies(file).cfa.lock().diagnostics().cloned().collect()
    }

    /// The initialization facts of a class of `file`, or of the file's top-level properties
    /// (`None`); `None` when its initialization was not analyzed.
    pub fn property_initialization(&self, file: FileId, owner: cfa::InitializationOwner) -> Option<cfa::PropertyInitialization> {
        self.file_bodies(file).cfa.lock().initialization(owner).cloned()
    }

    /// The settings-independent checker output of a file, if recorded.
    pub(crate) fn checker_diagnostics(&self, file: FileId) -> Option<&[crate::diagnostics::Diagnostic]> {
        self.file_bodies(file).checker_diagnostics.get().map(|v| v.as_slice())
    }

    pub(crate) fn record_checker_diagnostics(&self, file: FileId, diagnostics: Vec<crate::diagnostics::Diagnostic>) {
        let _ = self.file_bodies(file).checker_diagnostics.set(diagnostics);
    }

    /// All published bodies of a file, in `BodyId` order.
    pub fn file_results(&self, file: FileId) -> impl Iterator<Item = &Arc<ResolvedBody>> {
        self.file_bodies(file).bodies.iter().filter_map(|c| c.get())
    }
}
