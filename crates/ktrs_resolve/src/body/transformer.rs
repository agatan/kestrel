//! The body resolve transformer: its state, components and the dispatcher.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/
//! {FirAbstractBodyResolveTransformer, FirAbstractBodyResolveTransformerDispatcher}.kt and
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/BodyResolveComponents.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! [`BodyResolver`] is the transformer, its components and its context at once (upstream they
//! are three objects pointing at each other). It resolves one file; `transform_*` functions take
//! the id of a node of the current arena and return the id of its replacement (FIR's
//! `transformSingle`), the caller stores it in the parent.

use std::sync::Arc;

use ktrs_sema::hir::{Body, BodyId, Code, ConeDiagnosticId, Decl, DeclId, DeclRef, Expr, ExprId, ExprKind, HirFile, Source, Stmt, TypeRef, TypeRefId};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, SessionId};
use ktrs_sema::types::{ErrorKind, TypeId};
use ktrs_sema::typesystem::type_utils::{standard_types, StandardTypes};
use ktrs_sema::typesystem::TypeContext;

use super::mode::ResolutionMode;
use crate::member_scopes::ScopeSession;
use crate::session::Resolver;
use crate::source_provider::{DeclSymbol, FileSymbols};

use super::cone::ConeDiagnostic;
use super::context::BodyResolveContext;
use super::{BodyPhase, LocalSymbol, ResolvedBody};

/// The arena being resolved and its side tables.
struct ArenaState {
    body: Option<BodyId>,
    arena: Body,
    local_symbols: Vec<Option<LocalSymbol>>,
    cone_diagnostics: Vec<ConeDiagnostic>,
    diagnostics: Vec<crate::diagnostics::Diagnostic>,
    type_ref_errors: Vec<(TypeRefId, ConeDiagnosticId)>,
    unit_coerced_blocks: rustc_hash::FxHashSet<ExprId>,
    synthetic_callees: rustc_hash::FxHashMap<ExprId, ktrs_sema::hir::Reference>,
}

/// `FirBodyResolveTransformer` + `BodyResolveTransformerComponents` + `BodyResolveContext`.
pub struct BodyResolver {
    pub phase: &'static BodyPhase,
    pub r: &'static Resolver,
    pub session: SessionId,
    /// `phase.call_session(session)` (asked for by every step of call resolution).
    pub(super) call_session: &'static crate::calls::CallResolutionSession,
    pub ss: &'static ScopeSession,
    pub ctx: TypeContext<'static>,
    pub file: &'static HirFile,
    pub file_idx: u32,
    pub file_symbols: &'static FileSymbols,
    /// The arena being resolved (empty while visiting declarations of the file arena).
    pub arena: Body,
    /// `None` while visiting the file arena.
    pub body_id: Option<BodyId>,
    /// Symbols of local declarations of the current arena, by `DeclId`.
    pub local_symbols: Vec<Option<LocalSymbol>>,
    /// `ConeDiagnosticId` storage of the current arena.
    pub cone_diagnostics: Vec<ConeDiagnostic>,
    /// Diagnostics created directly in the current arena (type refs).
    pub diagnostics: Vec<crate::diagnostics::Diagnostic>,
    /// Error type refs of the current arena (`FirErrorTypeRef` with a cone diagnostic).
    pub body_type_ref_errors: Vec<(TypeRefId, ConeDiagnosticId)>,
    /// Blocks with `isUnitCoerced`.
    pub unit_coerced_blocks: rustc_hash::FxHashSet<ExprId>,
    /// `calleeReference` of synthetic calls of the current arena ([`ResolvedBody::synthetic_callees`]).
    pub synthetic_callees: rustc_hash::FxHashMap<ExprId, ktrs_sema::hir::Reference>,
    /// Written synthetic calls whose system has a contradiction (their type is recomputed
    /// once their arguments are written).
    pub synthetic_calls_with_contradiction: rustc_hash::FxHashSet<ExprId>,
    /// Written synthetic calls whose candidate got the expected type as an equality constraint
    /// (`wasExpectedTypeAddedAsEqualityForSyntheticCall`), refined once their blocks are written.
    pub synthetic_calls_with_equality_expected_type: rustc_hash::FxHashSet<ExprId>,
    saved_arenas: Vec<ArenaState>,
    /// Expression identities for data flow analysis.
    pub expr_refs: super::dfa_host::ExprRefs,
    /// Call resolution state (candidates, qualifiers, containing declarations).
    pub calls: super::calls_bridge::CallState,
    /// Additional diagnostics of call errors that map to several FIR diagnostics.
    pub extra_diagnostics: Vec<ConeDiagnosticId>,
    /// The implicit value of materialized implicit receivers.
    pub implicit_values_of: rustc_hash::FxHashMap<crate::calls::ExprRef, crate::tower_data::ImplicitValueRef>,
    /// `BodyResolveContext.inferenceSession` (`None`: `FirInferenceSession.DEFAULT`).
    pub inference_session: Option<crate::calls::completion::InferenceSession>,
    /// Lambda expressions entered in dependent mode whose body is not analyzed yet.
    pub pending_lambdas: rustc_hash::FxHashSet<(Option<BodyId>, DeclId)>,
    /// Anonymous functions whose body was analyzed.
    pub analyzed_lambdas: rustc_hash::FxHashSet<(Option<BodyId>, DeclId)>,
    /// The context parameters a lambda takes from its expected function type
    /// (`replaceContextParameters` of `FirCallCompleter.LambdaAnalyzerImpl`), with their types:
    /// synthetic `_` parameters, not part of the lambda's declaration.
    pub lambda_context_parameters: rustc_hash::FxHashMap<(Option<BodyId>, DeclId), Vec<(CallableSymbol, TypeId)>>,
    /// `matchingParameterFunctionType` of the lambdas analyzed so far, by anonymous function.
    pub matching_parameter_function_types: rustc_hash::FxHashMap<CallableSymbol, TypeId>,
    /// Trailing lambda arguments (`isTrailingLambda`), identified within their body arena.
    pub trailing_lambdas: rustc_hash::FxHashSet<(Option<BodyId>, ExprId)>,
    /// Local classes by the `ClassId` the HIR builder gave them (`<local>/Name`, not unique),
    /// in creation order: generated type refs (self types of data class members) name them so.
    pub local_classes_by_hir_id: rustc_hash::FxHashMap<ktrs_sema::name::ClassId, Vec<ktrs_sema::symbols::ClassSymbol>>,
    /// `FirDataFlowAnalyzer` + `DataFlowAnalyzerContext` of the file.
    pub dfa: crate::dfa::analyzer::DataFlowAnalyzer,
    pub context: BodyResolveContext,
    /// `implicitTypeOnly`: IMPLICIT_TYPES_BODY_RESOLVE mode.
    pub implicit_type_only: bool,
    /// Set while the header of a local class or the signature of a local callable is prepared:
    /// the annotations of the type refs resolved meanwhile are resolved with the declaration's
    /// own annotations (`transform_declaration_annotations`), when the members are in scope.
    pub defer_type_annotations: bool,
    /// Set while the accessors of a delegated variable are resolved inside its delegate inference
    /// session: an implicit getter type is only known once the session is completed.
    pub defer_getter_return_type: bool,
    /// While set, bodies resolved through `resolve_code` are collected here instead of being
    /// published (the accessors of a delegated property, written by its inference session).
    pub deferred_publication: Option<Vec<ResolvedBody>>,
    /// `FirExpressionsResolveTransformer.containingSafeCallExpression`.
    pub containing_safe_call_expression: Option<ExprId>,
    /// `FirAbstractContractResolveTransformerDispatcher.insideContractDescription`.
    pub inside_contract_description: bool,
    /// `designationMapForLocalClasses`: the members (and their accessors) of the local classes
    /// whose bodies are being transformed, with the context of their class body.
    pub local_class_members: rustc_hash::FxHashMap<DeclId, super::implicit::LocalClassMember>,
    /// Local class members already transformed by a jump of the return type calculator; the
    /// class body skips them.
    pub jumped_local_members: rustc_hash::FxHashSet<(Option<BodyId>, DeclId)>,
    /// State of the control-flow analyses (`cfa`).
    pub cfa: super::cfa::CfaState,
}

impl BodyResolver {
    pub fn new(phase: &'static BodyPhase, session: SessionId, file_idx: u32, implicit_type_only: bool) -> BodyResolver {
        let r = phase.r;
        let s = r.session(session);
        let file: &'static HirFile = s.file(file_idx);
        let ss = phase.scope_session(session);
        let env: &'static dyn ktrs_sema::typesystem::TypeEnv = ss.env;
        BodyResolver {
            phase,
            r,
            session,
            call_session: phase.call_session(session),
            ss,
            ctx: TypeContext::new(env),
            file,
            file_idx,
            file_symbols: &s.sources.file_symbols[file_idx as usize],
            arena: Body::default(),
            body_id: None,
            local_symbols: Vec::new(),
            cone_diagnostics: Vec::new(),
            diagnostics: Vec::new(),
            body_type_ref_errors: Vec::new(),
            unit_coerced_blocks: Default::default(),
            synthetic_callees: Default::default(),
            synthetic_calls_with_contradiction: Default::default(),
            synthetic_calls_with_equality_expected_type: Default::default(),
            saved_arenas: Vec::new(),
            expr_refs: Default::default(),
            calls: Default::default(),
            extra_diagnostics: Vec::new(),
            implicit_values_of: Default::default(),
            trailing_lambdas: Default::default(),
            local_classes_by_hir_id: Default::default(),
            analyzed_lambdas: Default::default(),
            lambda_context_parameters: Default::default(),
            matching_parameter_function_types: Default::default(),
            pending_lambdas: Default::default(),
            inference_session: None,
            defer_getter_return_type: false,
            deferred_publication: None,
            dfa: Default::default(),
            context: BodyResolveContext::new(),
            implicit_type_only,
            defer_type_annotations: false,
            containing_safe_call_expression: None,
            inside_contract_description: false,
            local_class_members: Default::default(),
            jumped_local_members: Default::default(),
            cfa: super::cfa::CfaState::new(implicit_type_only),
        }
    }

    #[inline]
    pub fn builtin_types(&self) -> &'static StandardTypes {
        standard_types()
    }

    // ------------------------------------------------------------------ arenas

    /// Resolves `code` on a private clone of its body arena with `f` and publishes the result.
    /// Returns the published body; when another computation already published it, `f` is not
    /// run (the IMPLICIT_TYPES phase resolved it, or a racing thread).
    pub fn with_body(&mut self, code: Code, f: impl FnOnce(&mut Self, ExprId) -> ExprId) -> Arc<ResolvedBody> {
        if let Some(done) = self.phase.resolved(self.file.id, code.body) {
            return done.clone();
        }
        let (root, resolved) = self.with_private_body(code, f);
        let resolved = ResolvedBody { root, ..resolved };
        self.phase.publish(self.file.id, resolved).clone()
    }

    /// `with_body` for the argument arena of an annotation call of the file arena: `f` returns
    /// the root and the resolved copy of the call (`ResolvedBody::annotation_call`).
    pub fn with_annotation_arguments_body(&mut self, code: Code, f: impl FnOnce(&mut Self, ExprId) -> (ExprId, Option<ExprId>)) {
        if self.phase.resolved(self.file.id, code.body).is_some() {
            return;
        }
        let ((root, annotation_call), resolved) = self.with_private_body(code, f);
        self.phase.publish(self.file.id, ResolvedBody { root, annotation_call, ..resolved });
    }

    /// Runs `f` on a private clone of the body arena of `code` (current while `f` runs) and
    /// returns its result with the resolved arena, without publishing it (`root` of the
    /// returned body is `code.root`; `with_body` sets it).
    pub fn with_private_body<R>(&mut self, code: Code, f: impl FnOnce(&mut Self, ExprId) -> R) -> (R, ResolvedBody) {
        let arena = self.file.body(code.body).clone();
        let mut resolved = ResolvedBody {
            body: code.body,
            decl_symbols: vec![None; arena.decls.len()],
            arena,
            root: code.root,
            cone_diagnostics: Vec::new(),
            diagnostics: Vec::new(),
            type_ref_errors: Vec::new(),
            synthetic_callees: Default::default(),
            unit_coerced_blocks: Default::default(),
            annotation_call: None,
        };
        let r = self.with_resolved_body_as_current(&mut resolved, |this| f(this, code.root));
        (r, resolved)
    }

    /// Runs `f` with the resolved (not yet published) body `rb` as the current arena.
    pub(crate) fn with_resolved_body_as_current<R>(&mut self, rb: &mut ResolvedBody, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = ArenaState {
            body: self.body_id.replace(rb.body),
            arena: std::mem::replace(&mut self.arena, std::mem::take(&mut rb.arena)),
            local_symbols: std::mem::replace(&mut self.local_symbols, std::mem::take(&mut rb.decl_symbols)),
            cone_diagnostics: std::mem::replace(&mut self.cone_diagnostics, std::mem::take(&mut rb.cone_diagnostics)),
            diagnostics: std::mem::replace(&mut self.diagnostics, std::mem::take(&mut rb.diagnostics)),
            type_ref_errors: std::mem::replace(&mut self.body_type_ref_errors, std::mem::take(&mut rb.type_ref_errors)),
            unit_coerced_blocks: std::mem::replace(&mut self.unit_coerced_blocks, std::mem::take(&mut rb.unit_coerced_blocks)),
            synthetic_callees: std::mem::replace(&mut self.synthetic_callees, std::mem::take(&mut rb.synthetic_callees)),
        };
        self.saved_arenas.push(saved);
        let r = f(self);
        self.rerender_error_reference_diagnostics();
        let saved = self.saved_arenas.pop().expect("arena stack");
        rb.arena = std::mem::replace(&mut self.arena, saved.arena);
        rb.decl_symbols = std::mem::replace(&mut self.local_symbols, saved.local_symbols);
        rb.cone_diagnostics = std::mem::replace(&mut self.cone_diagnostics, saved.cone_diagnostics);
        rb.diagnostics = std::mem::replace(&mut self.diagnostics, saved.diagnostics);
        rb.type_ref_errors = std::mem::replace(&mut self.body_type_ref_errors, saved.type_ref_errors);
        rb.synthetic_callees = std::mem::replace(&mut self.synthetic_callees, saved.synthetic_callees);
        rb.unit_coerced_blocks = std::mem::replace(&mut self.unit_coerced_blocks, saved.unit_coerced_blocks);
        self.body_id = saved.body;
        r
    }

    /// Read an arena without losing its identity: delegate completion visits both the
    /// initializer and the unpublished accessor bodies.
    pub(crate) fn arena_of(&self, body: Option<BodyId>) -> Option<&Body> {
        if body == self.body_id { return Some(&self.arena); }
        if let Some(a) = self.saved_arena(body) { return Some(a); }
        let body = body?;
        if let Some(b) = self.deferred_publication.as_ref().and_then(|bs| bs.iter().find(|b| b.body == body)) {
            return Some(&b.arena);
        }
        if let Some(arena) = self.cfa.replayed_arena(body) {
            return Some(arena);
        }
        self.phase.resolved(self.file.id, body).map(|b| &b.arena)
    }

    /// The symbols of the local declarations of the arena [`Self::arena_of`] gives for `body`.
    pub(crate) fn decl_symbols_of(&self, body: BodyId) -> Option<&[Option<LocalSymbol>]> {
        if Some(body) == self.body_id {
            return Some(&self.local_symbols);
        }
        if let Some(s) = self.saved_arenas.iter().rev().find(|s| s.body == Some(body)) {
            return Some(&s.local_symbols);
        }
        if let Some(b) = self.deferred_publication.as_ref().and_then(|bs| bs.iter().find(|b| b.body == body)) {
            return Some(&b.decl_symbols);
        }
        if let Some(symbols) = self.cfa.replayed_symbols(body) {
            return Some(symbols);
        }
        self.phase.resolved(self.file.id, body).map(|b| &b.decl_symbols[..])
    }

    /// The arena of `body` when it is being resolved further out on the stack.
    pub fn saved_arena(&self, body: Option<BodyId>) -> Option<&Body> {
        let mut cur = self.body_id;
        for s in self.saved_arenas.iter().rev() {
            // `s` holds the arena that was current before `cur` was entered.
            let _ = cur;
            if s.body == body {
                return Some(&s.arena);
            }
            cur = s.body;
        }
        None
    }

    /// Runs `f` with the data flow analyzer and this transformer as its host.
    pub fn with_dfa<R>(&mut self, f: impl FnOnce(&mut crate::dfa::analyzer::DataFlowAnalyzer, &mut Self) -> R) -> R {
        let mut dfa = std::mem::take(&mut self.dfa);
        let r = f(&mut dfa, self);
        self.dfa = dfa;
        r
    }

    #[inline]
    pub fn e(&self, id: ExprId) -> &Expr {
        &self.arena.exprs[id.idx()]
    }
    #[inline]
    pub fn e_mut(&mut self, id: ExprId) -> &mut Expr {
        &mut self.arena.exprs[id.idx()]
    }
    #[inline]
    pub fn kind(&self, id: ExprId) -> &ExprKind {
        &self.arena.exprs[id.idx()].kind
    }

    /// Allocates a node created by resolution.
    pub fn alloc(&mut self, source: Source, kind: ExprKind, ty: Option<TypeId>) -> ExprId {
        let id = ExprId::new(self.arena.exprs.len() as u32);
        self.arena.exprs.push(Expr { source, kind, ty });
        id
    }

    /// Allocates a type ref created by resolution.
    pub fn alloc_type_ref(&mut self, tr: TypeRef) -> TypeRefId {
        let id = TypeRefId::new(self.arena.type_refs.len() as u32);
        self.arena.type_refs.push(tr);
        id
    }

    /// Allocates a declaration created by resolution (e.g. `it`).
    pub fn alloc_decl(&mut self, d: Decl) -> DeclId {
        let id = DeclId::new(self.arena.decls.len() as u32);
        self.arena.decls.push(d);
        self.local_symbols.push(None);
        id
    }

    /// The declaration in the current arena (`Local`) or in the file arena (`File`).
    pub fn decl(&self, r: DeclRef) -> &Decl {
        match r {
            DeclRef::Local(d) => &self.arena.decls[d.idx()],
            DeclRef::File(d) => self.file.decl(d),
        }
    }

    /// `resultType = t`.
    #[inline]
    pub fn set_ty(&mut self, id: ExprId, t: TypeId) {
        self.arena.exprs[id.idx()].ty = Some(t);
    }

    /// `coneTypeOrNull`.
    #[inline]
    pub fn ty(&self, id: ExprId) -> Option<TypeId> {
        self.arena.exprs[id.idx()].ty
    }

    /// `resolvedType`: an error type for expressions that were not resolved (upstream throws).
    pub fn resolved_type(&self, id: ExprId) -> TypeId {
        match self.ty(id) {
            Some(t) => t,
            None => TypeId::error(ErrorKind::Other(format!("unresolved expression {:?}", self.kind(id)).into())),
        }
    }

    pub fn has_resolved_type(&self, id: ExprId) -> bool {
        self.ty(id).is_some()
    }

    /// Stores a `ConeDiagnostic` of the current arena.
    pub fn cone(&mut self, d: ConeDiagnostic) -> ConeDiagnosticId {
        let id = ConeDiagnosticId::new(self.cone_diagnostics.len());
        self.cone_diagnostics.push(d);
        id
    }

    /// `ConeErrorType(diagnostic)`.
    pub fn error_type(&self, d: &ConeDiagnostic) -> TypeId {
        let kind = match d.simple_kind() {
            Some(super::cone::DiagnosticKind::RecursionInImplicitTypes) => ErrorKind::RecursionInImplicitTypes,
            _ if d.makes_receiver_unresolvable() => ErrorKind::CannotBeResolved(d.reason().into()),
            _ => ErrorKind::Other(d.reason().into()),
        };
        TypeId::error(kind)
    }

    // ------------------------------------------------------------------ symbols

    /// Symbol of a declaration of the file arena.
    pub fn file_decl_symbol(&self, d: DeclId) -> Option<DeclSymbol> {
        self.file_symbols.get(d)
    }

    pub fn file_callable(&self, d: DeclId) -> CallableSymbol {
        match self.file_symbols.get(d) {
            Some(DeclSymbol::Callable(c)) => c,
            other => panic!("declaration {d:?} of {:?} has symbol {other:?}", self.file.id),
        }
    }

    pub fn file_class(&self, d: DeclId) -> ClassSymbol {
        match self.file_symbols.get(d) {
            Some(DeclSymbol::Class(c)) => c,
            other => panic!("declaration {d:?} of {:?} has symbol {other:?}", self.file.id),
        }
    }

    /// Symbol of a local declaration of the current arena (`None` before it was visited).
    pub fn local_symbol(&self, d: DeclId) -> Option<LocalSymbol> {
        self.local_symbols.get(d.idx()).copied().flatten()
    }

    /// Symbol of the declaration referenced by a `DeclRef` (`None` for local declarations that
    /// were not visited yet).
    pub fn decl_ref_symbol(&self, r: DeclRef) -> Option<LocalSymbol> {
        match r {
            DeclRef::Local(d) => self.local_symbol(d),
            DeclRef::File(d) => self.file_decl_symbol(d).map(|s| match s {
                DeclSymbol::Callable(c) => LocalSymbol::Callable(c),
                DeclSymbol::Class(c) => LocalSymbol::Class(c),
                DeclSymbol::TypeParameter(p) => LocalSymbol::TypeParameter(p),
            }),
        }
    }

    pub fn supports(&self, feature: ktrs_sema::typesystem::LanguageFeature) -> bool {
        self.r.language(self.session).supports(feature)
    }

    // ------------------------------------------------------------------ dispatcher

    /// `transformStatement`: expressions are transformed, declarations are visited in place.
    pub fn transform_stmt(&mut self, s: Stmt, mode: ResolutionMode) -> Stmt {
        match s {
            Stmt::Expr(e) => Stmt::Expr(self.transform_expr(e, mode)),
            Stmt::Decl(d) => {
                self.transform_local_declaration(d, mode);
                Stmt::Decl(d)
            }
        }
    }

    /// The dispatcher (`FirAbstractBodyResolveTransformerDispatcher.transform*` for
    /// expressions).
    pub fn transform_expr(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        match self.kind(id) {
            ExprKind::Literal { .. } => self.transform_literal_expression(id, mode),
            ExprKind::StringConcatenation { .. } => self.transform_string_concatenation_call(id, mode),
            ExprKind::QualifiedAccess { .. } => self.transform_qualified_access_expression(id, mode),
            ExprKind::Call { .. } => self.transform_function_call(id, mode),
            ExprKind::ComponentCall { .. } => self.transform_component_call(id, mode),
            ExprKind::Block { .. } => self.transform_block(id, mode),
            ExprKind::When { .. } => self.transform_when_expression(id, mode),
            ExprKind::WhenSubject { .. } => self.transform_when_subject_expression(id, mode),
            ExprKind::ElseIfTrue => {
                let t = self.builtin_types().boolean;
                self.set_ty(id, t);
                id
            }
            ExprKind::Try { .. } => self.transform_try_expression(id, mode),
            ExprKind::While { .. } => self.transform_while_loop(id, mode),
            ExprKind::DoWhile { .. } => self.transform_do_while_loop(id, mode),
            ExprKind::Break { .. } | ExprKind::Continue { .. } => self.transform_loop_jump(id, mode),
            ExprKind::Return { .. } => self.transform_return_expression(id, mode),
            ExprKind::Throw { .. } => self.transform_throw_expression(id, mode),
            ExprKind::Assignment { .. } => self.transform_variable_assignment(id, mode),
            ExprKind::AugmentedAssignment { .. } => self.transform_augmented_assignment(id, mode),
            ExprKind::IndexedAccessAugmentedAssignment { .. } => self.transform_indexed_access_augmented_assignment(id, mode),
            ExprKind::IncrementDecrement { .. } => self.transform_increment_decrement_expression(id, mode),
            ExprKind::TypeOperator { .. } => self.transform_type_operator_call(id, mode),
            ExprKind::Equality { .. } => self.transform_equality_operator_call(id, mode),
            ExprKind::Comparison { .. } => self.transform_comparison_expression(id, mode),
            ExprKind::BooleanOperator { .. } => self.transform_boolean_operator_expression(id, mode),
            ExprKind::Elvis { .. } => self.transform_elvis_expression(id, mode),
            ExprKind::SafeCall { .. } => self.transform_safe_call_expression(id, mode),
            ExprKind::CheckedSafeCallSubject { .. } => id,
            ExprKind::CheckNotNull { .. } => self.transform_check_not_null_call(id, mode),
            ExprKind::AnonymousFunction(_) => self.transform_anonymous_function_expression(id, mode),
            ExprKind::AnonymousObject(_) => self.transform_anonymous_object_expression(id, mode),
            ExprKind::CallableReference { .. } => self.transform_callable_reference_access(id, mode),
            ExprKind::GetClass { .. } => self.transform_get_class_call(id, mode),
            ExprKind::CollectionLiteral { .. } => self.transform_collection_literal(id, mode),
            ExprKind::DelegatedConstructorCall { .. } => self.transform_delegated_constructor_call(id, mode),
            ExprKind::MultiDelegatedConstructorCall { .. } => self.transform_multi_delegated_constructor_call(id, mode),
            ExprKind::AnnotationCall { .. } => self.transform_annotation_call(id, mode),
            ExprKind::WrappedDelegate { .. } => self.transform_wrapped_delegate_expression(id, mode),
            ExprKind::DesugaredAssignmentValueReference { .. } => self.transform_desugared_assignment_value_reference(id, mode),
            ExprKind::Unit => {
                let t = self.builtin_types().unit;
                self.set_ty(id, t);
                id
            }
            ExprKind::Stub => {
                let t = TypeId::error(ErrorKind::Other("stub".into()));
                self.set_ty(id, t);
                id
            }
            ExprKind::QualifiedErrorAccess { .. } => self.transform_qualified_error_access_expression(id, mode),
            ExprKind::Error { .. } => self.transform_error_expression(id, mode),
            ExprKind::ResolvedQualifier(_)
            | ExprKind::SmartCast { .. }
            | ExprKind::VarargArguments { .. }
            | ExprKind::FunctionTypeConversion { .. }
            | ExprKind::ResolvedReifiedParameterReference { .. }
            | ExprKind::InaccessibleReceiver { .. }
            | ExprKind::IntegerLiteralOperatorCall { .. } => id,
        }
    }

    /// Resolves the annotations of a node (`transformAnnotations`).
    pub fn transform_annotations_of(&mut self, id: ExprId) {
        let Some(annotations) = self.arena.expr_annotations.remove(&id) else { return };
        let mut out = Vec::with_capacity(annotations.len());
        for a in annotations {
            out.push(self.transform_expr(a, ResolutionMode::ContextIndependent));
        }
        self.arena.expr_annotations.insert(id, out.into());
    }
}
