//! The boundary between the body transformers and call resolution (`calls`: `FirCallResolver`,
//! `FirCallCompleter`, `FirCallCompletionResultsWriterTransformer`), and the
//! [`ResolutionHost`] implementation call resolution reads expressions through.
//!
//! Every `BodyResolver` function here corresponds to one upstream entry point called by the
//! transformers; results of call resolution (`NamedReference`s, completion writes) are written
//! into the resolved tree.
//!
//! Synthetic calls of `when`/`try`/elvis/`!!` (`FirSyntheticCallGenerator`) are not ported: their
//! type is the common supertype of the branches (the result of completing the synthetic call
//! when no type variable of an outer call is involved).

use std::rc::Rc;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{
    ArgumentKind, CallOrigin, DeclKind, ExprId, ExprKind, MappedArgument, Reference, ResolvedAccess, ResolvedReferenceKind, ResolvedSymbol, Source, Stmt,
    TypeProjectionRef,
};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol};
use ktrs_sema::types::{ErrorKind, Projection, TypeId};
use ktrs_sema::typesystem::common_supertype::common_super_type;
use ktrs_sema::typesystem::type_utils as tu;

use crate::calls::call_info::{CallArgument, CallInfoInit, CallKind, CallSite, ExplicitReceiver, ImplicitInvokeMode, TypeArgument};
use crate::calls::call_resolver::{self, NamedReference, VariableAccessResult};
use crate::calls::candidate::{CandidateRef, CandidateSymbol, ParamRef};
use crate::calls::completion::{self, CompletionWrite, ResolvedCallWrite};
use crate::calls::{AnonymousFunctionInfo, CallResolutionSession, CallableReferenceInfo, ContainingDeclaration, ExprRef, ResolutionHost};
use crate::tower_data::{FirTowerDataContext, ImplicitValueRef};

use super::cone::{CallDiagnostic, ConeDiagnostic};
use super::mode::ResolutionMode;
use super::transformer::BodyResolver;
use super::LocalSymbol;

/// Call resolution state of a transformer.
#[derive(Default)]
pub struct CallState {
    /// `CandidateId` storage.
    pub candidates: Vec<CandidateRef>,
    /// The not yet completed candidate of an expression (`FirNamedReferenceWithCandidate`).
    pub candidate_of: FxHashMap<ExprRef, CandidateRef>,
    /// `FirResolvedQualifier`s as call resolution built them.
    pub qualifiers: FxHashMap<ExprRef, Rc<crate::calls::ResolvedQualifier>>,
    /// `containingDeclarations` for call resolution.
    pub containing_declarations: Vec<ContainingDeclaration>,
}

fn candidate_symbol_to_resolved(s: CandidateSymbol) -> Option<ResolvedSymbol> {
    match s {
        CandidateSymbol::Callable(c) => Some(ResolvedSymbol::Callable(c)),
        CandidateSymbol::Class(c) => Some(ResolvedSymbol::Class(c)),
        CandidateSymbol::TypeParameter(p) => Some(ResolvedSymbol::TypeParameter(p)),
        CandidateSymbol::ErrorFunction | CandidateSymbol::ErrorProperty => None,
    }
}

impl BodyResolver {
    /// The call resolution session of the use-site session.
    pub fn call_session(&self) -> &'static CallResolutionSession {
        self.phase.call_session(self.session)
    }

    fn expr_of_ref(&self, r: ExprRef) -> ExprId {
        let (body, e) = self.deref_xref(r);
        debug_assert_eq!(body, self.body_id, "call resolution refers to another arena");
        e
    }

    /// `ConeDiagnostic` of a call diagnostic on `source`.
    fn call_cone(&mut self, d: &crate::calls::diagnostics::ConeCallDiagnostic, source: Source, call_source: Option<Source>) -> ktrs_sema::hir::ConeDiagnosticId {
        let fir = crate::calls::diagnostics::to_fir_diagnostics(&*self, d, source, call_source);
        let mut ids = fir.into_iter().map(|f| {
            ConeDiagnostic::Call(CallDiagnostic { factory: f.factory, args: f.args, positioning: f.positioning, source: f.source, severity: f.severity })
        });
        let first = ids.next().unwrap_or(ConeDiagnostic::Unsupported { reason: "unreported call diagnostic".into() });
        let id = self.cone(first);
        for extra in ids {
            if let Some(d) = super::errors::cone_to_diagnostic(self.file.id, source, &extra) {
                self.diagnostics.push(d);
            }
        }
        id
    }

    fn type_arguments_of(&self, id: ExprId) -> Rc<[TypeArgument]> {
        let args = match self.kind(id) {
            ExprKind::QualifiedAccess { type_arguments, .. } | ExprKind::Call { type_arguments, .. } | ExprKind::CallableReference { type_arguments, .. } => type_arguments.clone(),
            _ => Vec::new(),
        };
        args.into_iter()
            .map(|a| match a {
                TypeProjectionRef::Star(s) => TypeArgument::Star { source: s },
                TypeProjectionRef::Placeholder(s) => TypeArgument::Placeholder { source: s },
                TypeProjectionRef::Invariant(t, s) | TypeProjectionRef::In(t, s) | TypeProjectionRef::Out(t, s) => TypeArgument::Type {
                    ty: self.arena.type_ref(t).ty.unwrap_or_else(|| TypeId::error(ErrorKind::Other("type argument".into()))),
                    source: s,
                },
            })
            .collect()
    }

    fn callee_name_source(&self, id: ExprId) -> Option<(ktrs_sema::name::Name, Source)> {
        match self.callee_of(id)? {
            Reference::Named { name, source } => Some((*name, *source)),
            _ => None,
        }
    }

    /// Writes a `NamedReference` into the callee of `id` (and its type).
    fn store_named_reference(&mut self, id: ExprId, reference: NamedReference, call_source: Option<Source>) {
        let r = self.xref(id);
        match reference {
            NamedReference::Resolved { name, symbol, source, candidate } => match candidate_symbol_to_resolved(symbol) {
                Some(s) => {
                    self.set_callee(id, Reference::ResolvedNamed { name, symbol: s, kind: ResolvedReferenceKind::Plain, source });
                    self.write_receivers_of_candidate(id, &candidate);
                    self.store_type_from_callee(id, false);
                }
                None => {
                    let d = self.cone(ConeDiagnostic::Unsupported { reason: "error symbol".into() });
                    self.set_callee(id, Reference::ConeError { name, diagnostic: d, source });
                    self.set_ty(id, TypeId::error(ErrorKind::Other("error candidate".into())));
                }
            },
            NamedReference::WithCandidate(c) => {
                let name = c.call_info.name;
                let source = self.callee_name_source(id).map(|(_, s)| s).unwrap_or(Source::NONE);
                let cid = ktrs_sema::hir::CandidateId(self.calls.candidates.len() as u32);
                self.calls.candidates.push(c.clone());
                self.calls.candidate_of.insert(r, c.clone());
                self.set_callee(id, Reference::WithCandidate { name, candidate: cid, error: None, source });
                let t = completion::initial_type_of_candidate(&*self, &c);
                self.set_ty(id, t);
            }
            NamedReference::Error { name, diagnostic, candidate, source } => {
                let d = self.call_cone(&diagnostic, source, call_source);
                let cid = ktrs_sema::hir::CandidateId(self.calls.candidates.len() as u32);
                self.calls.candidates.push(candidate.clone());
                self.calls.candidate_of.insert(r, candidate.clone());
                self.set_callee(id, Reference::WithCandidate { name, candidate: cid, error: Some(d), source });
                let t = TypeId::error(ErrorKind::Other(format!("error call {name}").into()));
                self.set_ty(id, t);
            }
        }
    }

    /// Receivers of a candidate resolved without completion (local variables, simple
    /// properties).
    fn write_receivers_of_candidate(&mut self, id: ExprId, c: &CandidateRef) {
        let dispatch = c.dispatch_receiver().map(|a| self.materialize_atom(&a));
        let extension = c.chosen_extension_receiver().map(|a| self.materialize_atom(&a));
        if dispatch.is_some() || extension.is_some() {
            let a = self.access_mut(id);
            a.dispatch_receiver = dispatch;
            a.extension_receiver = extension;
        }
    }

    fn materialize_atom(&mut self, a: &crate::calls::atoms::AtomRef) -> ExprId {
        match &a.expr {
            crate::calls::atoms::AtomExpr::Expr(e) => self.expr_of_ref(*e),
            crate::calls::atoms::AtomExpr::Implicit { value, .. } => self.implicit_receiver_expression_of(value),
            crate::calls::atoms::AtomExpr::Stub { ty, .. } => self.alloc(Source::NONE, ExprKind::Stub, *ty),
        }
    }

    fn materialize_receiver(&mut self, r: completion::results::ReceiverWrite) -> ExprId {
        match r {
            completion::results::ReceiverWrite::Expr(e) => self.expr_of_ref(e),
            completion::results::ReceiverWrite::Implicit(v) => self.implicit_receiver_expression_of(&v),
            completion::results::ReceiverWrite::Stub(t) => self.alloc(Source::NONE, ExprKind::Stub, t),
        }
    }

    /// `FirCallResolver.resolveVariableAccessAndSelectCandidate`.
    pub fn resolve_variable_access_and_select_candidate(&mut self, id: ExprId, is_used_as_receiver: bool, is_used_as_get_class_receiver: bool, mode: &ResolutionMode) -> ExprId {
        let Some((name, source)) = self.callee_name_source(id) else { return id };
        // `qualifiedAccess.transformExplicitReceiver()`
        self.transform_explicit_receiver_of(id);
        let r = self.xref(id);
        let explicit_receiver = self.explicit_receiver_of(id).map(|e| ExplicitReceiver::Expr(self.xref(e)));
        let call_site = if matches!(mode, ResolutionMode::AssignmentLValue) { CallSite::VariableAssignment { expr: r } } else { CallSite::PropertyAccess { expr: r } };
        let init = CallInfoInit {
            call_site,
            call_kind: CallKind::VariableAccess,
            name,
            explicit_receiver,
            arguments: Rc::new([]),
            type_arguments: self.type_arguments_of(id),
            resolution_mode: mode.clone(),
            origin: CallOrigin::Regular,
            implicit_invoke_mode: ImplicitInvokeMode::None,
            is_used_as_get_class_receiver,
        };
        match call_resolver::resolve_variable_access_and_select_candidate(self, init, source, is_used_as_receiver) {
            VariableAccessResult::Qualifier(q) => {
                let qr = self.build_resolved_qualifier(q);
                self.expr_of_ref(qr)
            }
            VariableAccessResult::ReifiedTypeParameter(p) => {
                let t = TypeId::type_parameter(p, false);
                self.alloc(self.e(id).source, ExprKind::ResolvedReifiedParameterReference { param: p }, Some(t))
            }
            VariableAccessResult::Access(reference) => {
                self.store_named_reference(id, reference, None);
                id
            }
        }
    }

    fn call_arguments(&self, id: ExprId) -> Rc<[CallArgument]> {
        self.raw_arguments_of(id).unwrap_or_default().into_iter().map(|a| CallArgument { expr: self.xref(a.expr), kind: a.kind, source: a.source }).collect()
    }

    /// `FirCallResolver.resolveCallAndSelectCandidate`.
    pub fn resolve_call_and_select_candidate(&mut self, id: ExprId, mode: &ResolutionMode) -> ExprId {
        let r = self.xref(id);
        let (name, source) = match self.kind(id) {
            ExprKind::ComponentCall { callee: Reference::Named { name, source }, .. } => (*name, *source),
            _ => match self.callee_name_source(id) {
                Some(x) => x,
                None => return id,
            },
        };
        let (origin, is_implicit_invoke) = match self.kind(id) {
            ExprKind::Call { origin, is_implicit_invoke, .. } => (*origin, *is_implicit_invoke),
            _ => (CallOrigin::Regular, false),
        };
        let explicit_receiver = self.explicit_receiver_of(id).map(|e| ExplicitReceiver::Expr(self.xref(e)));
        let init = CallInfoInit {
            call_site: CallSite::FunctionCall { expr: r, origin, is_implicit_invoke, is_call_with_explicit_receiver: explicit_receiver.is_some() },
            call_kind: CallKind::Function,
            name,
            explicit_receiver,
            arguments: self.call_arguments(id),
            type_arguments: self.type_arguments_of(id),
            resolution_mode: mode.clone(),
            origin,
            implicit_invoke_mode: if is_implicit_invoke { ImplicitInvokeMode::Regular } else { ImplicitInvokeMode::None },
            is_used_as_get_class_receiver: false,
        };
        let call_source = Some(self.e(id).source);
        let result = call_resolver::resolve_call_and_select_candidate(self, init, source);
        if let Some(info) = &result.implicit_invoke {
            // `f(args)` resolved to `f.invoke(args)`.
            if let Some(ExplicitReceiver::Expr(e)) = info.explicit_receiver {
                let e = self.expr_of_ref(e);
                self.set_explicit_receiver(id, Some(e));
            }
            if let ExprKind::Call { is_implicit_invoke, .. } = &mut self.e_mut(id).kind {
                *is_implicit_invoke = true;
            }
        }
        self.store_named_reference(id, result.reference, call_source);
        id
    }

    /// `FirCallCompleter.completeCall`.
    pub fn complete_call(&mut self, id: ExprId, mode: &ResolutionMode, skip_even_partial_completion: bool) -> ExprId {
        let r = self.xref(id);
        let Some(candidate) = self.calls.candidate_of.get(&r).cloned() else { return id };
        if skip_even_partial_completion {
            return id;
        }
        if matches!(self.kind(id), ExprKind::Call { .. }) {
            self.replace_lambda_argument_effects(&candidate);
        }
        let result = completion::complete_call(self, &candidate, mode);
        if result.writes.is_empty() {
            if !self.ty(id).is_some_and(|t| t.is_error()) {
                self.set_ty(id, result.result_type);
            }
            return id;
        }
        self.calls.candidate_of.remove(&r);
        for w in result.writes {
            self.apply_completion_write(w);
        }
        id
    }

    fn apply_completion_write(&mut self, w: CompletionWrite) {
        match w {
            CompletionWrite::Call(c) => self.apply_call_write(c),
            CompletionWrite::Lambda(l) => {
                let e = self.expr_of_ref(l.expr);
                self.set_ty(e, l.function_type);
                if let ExprKind::AnonymousFunction(d) = self.kind(e).clone() {
                    if let Some(LocalSymbol::Callable(s)) = self.local_symbol(d) {
                        let _ = s.data().return_type.set(l.return_type);
                    }
                    if let DeclKind::AnonymousFunction(af) = &mut self.arena.decls[d.idx()].kind {
                        let resolved = af.resolved.get_or_insert_with(|| {
                            Box::new(ktrs_sema::hir::ResolvedAnonymousFunction {
                                invocation_kind: None,
                                inline_status: ktrs_sema::hir::InlineStatus::Unknown,
                                function_type: l.function_type,
                                implicit_it: None,
                            })
                        });
                        resolved.function_type = l.function_type;
                    }
                }
            }
            CompletionWrite::CallableReference(c) => {
                let e = self.expr_of_ref(c.expr);
                self.set_ty(e, c.resolved_type);
                if let Some(call) = c.call {
                    self.apply_call_write(call);
                }
            }
            CompletionWrite::ExpressionType { expr, ty } => {
                let e = self.expr_of_ref(expr);
                self.set_ty(e, ty);
                if let ExprKind::Literal { .. } = self.kind(e) {
                    self.approximate_integer_literal_and_operator(e, Some(ty));
                }
            }
            CompletionWrite::SubstituteAfterPcla { lambda, substitutor } => {
                // `FirTypeVariablesAfterPCLATransformer`: final types of the lambda's expressions.
                use ktrs_sema::typesystem::substitution::ConeSubstitutor;
                let root = self.expr_of_ref(lambda);
                let mut nodes = Vec::new();
                super::model::walk(&self.arena, root, &mut |x| nodes.push(x));
                for x in nodes {
                    if let Some(t) = self.ty(x) {
                        let n = substitutor.0.substitute_or_self(self.ctx, t);
                        self.set_ty(x, n);
                    }
                }
            }
        }
    }

    fn apply_call_write(&mut self, c: ResolvedCallWrite) {
        let e = self.expr_of_ref(c.expr);
        let name = match self.callee_of(e) {
            Some(Reference::WithCandidate { name, .. }) | Some(Reference::Named { name, .. }) | Some(Reference::ResolvedNamed { name, .. }) => *name,
            _ => c.candidate.call_info.name,
        };
        let source = match self.callee_of(e) {
            Some(Reference::WithCandidate { source, .. }) | Some(Reference::Named { source, .. }) | Some(Reference::ResolvedNamed { source, .. }) => *source,
            _ => Source::NONE,
        };
        let previous_error = match self.callee_of(e) {
            Some(Reference::WithCandidate { error, .. }) => *error,
            _ => None,
        };
        let callee = match c.callee {
            completion::results::CalleeWrite::Resolved(s) => match candidate_symbol_to_resolved(s) {
                Some(symbol) => match previous_error {
                    // `FirErrorReferenceWithCandidate.toResolvedReference()` keeps the diagnostic.
                    Some(d) => Reference::ResolvedError { name, symbol, diagnostic: d, source },
                    None => Reference::ResolvedNamed { name, symbol, kind: ResolvedReferenceKind::Plain, source },
                },
                None if previous_error.is_some() => Reference::ConeError { name, diagnostic: previous_error.expect("error"), source },
                None => {
                    let d = self.cone(ConeDiagnostic::Unsupported { reason: "error symbol".into() });
                    Reference::ConeError { name, diagnostic: d, source }
                }
            },
            completion::results::CalleeWrite::Error { symbol, diagnostic } => {
                let call_source = Some(self.e(e).source);
                let d = self.call_cone(&diagnostic, source, call_source);
                match candidate_symbol_to_resolved(symbol) {
                    Some(symbol) => Reference::ResolvedError { name, symbol, diagnostic: d, source },
                    None => Reference::ConeError { name, diagnostic: d, source },
                }
            }
        };
        if self.callee_of(e).is_some() {
            self.set_callee(e, callee);
        }
        self.set_ty(e, c.result_type);
        let dispatch = c.dispatch_receiver.map(|r| self.materialize_receiver(r));
        let extension = c.extension_receiver.map(|r| self.materialize_receiver(r));
        let context_arguments = c.context_arguments.into_iter().map(|r| self.materialize_receiver(r)).collect();
        let has_raw_arguments = self.raw_arguments_of(e).is_some_and(|a| !a.is_empty());
        let argument_mapping = if c.argument_mapping.is_empty() && (has_raw_arguments || !matches!(self.kind(e), ExprKind::Call { .. } | ExprKind::DelegatedConstructorCall { .. })) {
            None
        } else {
            Some(
                c.argument_mapping
                    .iter()
                    .map(|(a, p)| MappedArgument {
                        expr: self.expr_of_ref(*a),
                        parameter: match p {
                            ParamRef::Value(i) | ParamRef::Context(i) => *i,
                        },
                    })
                    .collect(),
            )
        };
        for (a, t) in c.argument_expected_types {
            let ae = self.expr_of_ref(a);
            if self.is_integer_literal_or_operator_call(ae) {
                self.approximate_integer_literal_and_operator(ae, Some(t));
            }
        }
        if matches!(self.kind(e), ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. } | ExprKind::CallableReference { .. } | ExprKind::ComponentCall { .. } | ExprKind::DelegatedConstructorCall { .. }) {
            *self.access_mut(e) = ResolvedAccess {
                dispatch_receiver: dispatch,
                extension_receiver: extension,
                context_arguments,
                type_arguments: c.type_arguments.into_iter().map(Projection::Invariant).collect(),
                argument_mapping,
                non_fatal_diagnostics: Vec::new(),
            };
        }
    }

    /// `calleeReference is FirNamedReferenceWithCandidate`.
    pub fn has_candidate(&self, id: ExprId) -> bool {
        matches!(self.callee_of(id), Some(Reference::WithCandidate { .. }))
    }

    /// `candidate()?.symbol` of a not yet completed access.
    pub fn candidate_symbol(&self, id: ExprId) -> Option<CallableSymbol> {
        let r = self.xref(id);
        self.calls.candidate_of.get(&r).and_then(|c| c.symbol().callable())
    }

    /// `(calleeReference as? FirNamedReferenceWithCandidate)?.isError == false`.
    pub fn candidate_is_successful(&self, id: ExprId) -> Option<bool> {
        match self.callee_of(id)? {
            Reference::WithCandidate { error, .. } => Some(error.is_none()),
            _ => None,
        }
    }

    /// `diagnostic is ConeUnresolvedNameError` of an error reference with candidate.
    pub fn candidate_is_unresolved_name(&self, id: ExprId) -> bool {
        match self.callee_of(id) {
            Some(Reference::WithCandidate { error: Some(d), .. }) => {
                matches!(&self.cone_diagnostics[d.0 as usize], ConeDiagnostic::Call(c) if c.factory == "UNRESOLVED_REFERENCE")
            }
            _ => false,
        }
    }

    /// `operatorReturnTypeMatches` of `transformAugmentedAssignment`.
    pub fn candidate_return_type_is_subtype_of(&self, id: ExprId, t: TypeId) -> bool {
        let r = self.xref(id);
        let Some(c) = self.calls.candidate_of.get(&r) else { return false };
        let ty = completion::initial_type_of_candidate(self, c);
        use ktrs_sema::typesystem::substitution::ConeSubstitutor;
        let substituted = c.system_ref().build_current_substitutor().substitute_or_self(self.ctx, ty);
        ktrs_sema::typesystem::checker::AbstractTypeChecker::is_subtype_of_ctx(self.ctx, substituted, t, true)
    }

    /// `ConeOperatorAmbiguityError` on an augmented assignment.
    pub fn report_operator_ambiguity(&mut self, call: ExprId, source: Source, _other: ExprId) {
        let d = self.cone(ConeDiagnostic::Call(CallDiagnostic {
            factory: "ASSIGN_OPERATOR_AMBIGUITY",
            args: Vec::new(),
            positioning: crate::diagnostics::Positioning::Default,
            source: Some(source),
            severity: crate::diagnostics::Severity::Error,
        }));
        let name = self.callee_name_source(call).map(|(n, _)| n).unwrap_or_else(|| ktrs_sema::name::Name::new("<operator>"));
        self.set_callee(call, Reference::ConeError { name, diagnostic: d, source });
    }

    /// `FirCallResolver.resolveDelegatingConstructorCall` + completion.
    pub fn resolve_delegated_constructor_call(&mut self, id: ExprId) -> ExprId {
        let ExprKind::DelegatedConstructorCall { arguments, is_this, constructed_type, callee_source, .. } = self.kind(id).clone() else { unreachable!() };
        let mut out = Vec::with_capacity(arguments.len());
        for a in arguments {
            let e = self.transform_expr(a.expr, ResolutionMode::CONTEXT_DEPENDENT);
            out.push(ktrs_sema::hir::Argument { expr: e, ..a });
        }
        self.set_raw_arguments(id, out);
        let class = self.context.containing_class_declarations.last().copied();
        let constructed = if is_this {
            class.map(crate::member_scopes::default_type)
        } else {
            self.arena.type_ref(constructed_type).ty.or_else(|| self.resolve_type_ref_in_body(constructed_type)).filter(|t| !t.is_error()).map(|t| self.fully_expanded_type(t))
        };
        let r = self.xref(id);
        let init = CallInfoInit {
            call_site: CallSite::DelegatedConstructorCall { expr: r },
            call_kind: CallKind::DelegatingConstructorCall,
            name: ktrs_sema::name::Name::new("<init>"),
            explicit_receiver: None,
            arguments: self.call_arguments(id),
            type_arguments: Rc::new([]),
            resolution_mode: ResolutionMode::ContextIndependent,
            origin: CallOrigin::Regular,
            implicit_invoke_mode: ImplicitInvokeMode::None,
            is_used_as_get_class_receiver: false,
        };
        let reference = self.with_tower_data_mode(super::context::TowerDataMode::Regular, |this| {
            call_resolver::resolve_delegating_constructor_call(this, init, constructed, None, callee_source)
        });
        self.store_named_reference(id, reference, Some(self.e(id).source));
        let unit = self.builtin_types().unit;
        let r = self.complete_call(id, &ResolutionMode::ContextIndependent, false);
        self.set_ty(r, unit);
        r
    }

    /// `FirCallResolver.resolveAnnotationCall` + completion + argument mapping.
    pub fn resolve_and_complete_annotation_call(&mut self, id: ExprId, _ty: TypeId) -> ExprId {
        let ExprKind::AnnotationCall { arguments, arguments_body, .. } = self.kind(id).clone() else { unreachable!() };
        // Arguments of annotations of non-local declarations live in their own arena and are
        // resolved with it.
        if Some(arguments_body) == self.body_id {
            let mut out = Vec::with_capacity(arguments.len());
            for a in arguments {
                let e = self.transform_expr(a.expr, ResolutionMode::CONTEXT_DEPENDENT);
                out.push(ktrs_sema::hir::Argument { expr: e, ..a });
            }
            self.set_raw_arguments(id, out);
        }
        id
    }

    /// `FirSyntheticCallGenerator.resolveCallableReferenceWithSyntheticOuterCall` (not ported:
    /// the reference stays unresolved without diagnostic).
    pub fn resolve_callable_reference_with_synthetic_outer_call(&mut self, id: ExprId, _expected: Option<TypeId>) -> ExprId {
        let Some((name, source)) = self.callee_name_source(id) else { return id };
        let d = self.cone(ConeDiagnostic::Unsupported { reason: "callable reference resolution is not available".into() });
        self.set_callee(id, Reference::ConeError { name, diagnostic: d, source });
        let t = TypeId::error(ErrorKind::Other("unresolved callable reference".into()));
        self.set_ty(id, t);
        id
    }

    /// `findTypesForSuperCandidates` with a single candidate type (several: resolved later by
    /// the call).
    pub fn find_type_for_super_candidates(&mut self, _super_types: &[TypeId], _containing_call: ExprId) -> TypeId {
        TypeId::error(ErrorKind::Other("Unresolved super method".into()))
    }

    /// `ImplicitValue.computeExpression()`: an implicit `this` receiver expression.
    pub fn implicit_receiver_expression_of(&mut self, v: &ImplicitValueRef) -> ExprId {
        let bound = Some(super::expressions::this_owner(v.bound_symbol));
        let callee = Reference::BoundThis { label: None, bound, context_receiver_number: None, is_implicit: true, diagnostic: None, source: v.source };
        let e = self.alloc(Source::NONE, ExprKind::QualifiedAccess { callee, explicit_receiver: None, type_arguments: Vec::new(), resolved: None }, Some(v.ty()));
        self.implicit_values_of.insert(e, v.clone());
        e
    }

    /// `transformExpressionUsingSmartcastInfo` of the expressions transformer (CFG nodes of the
    /// access) + `components.transformExpressionUsingSmartcastInfo` (ResolveUtils.kt).
    pub fn transform_expression_using_smartcast_info(&mut self, id: ExprId) -> ExprId {
        let unwrapped = match self.kind(id) {
            ExprKind::DesugaredAssignmentValueReference { expression } => *expression,
            _ => id,
        };
        match self.kind(unwrapped) {
            ExprKind::Call { .. } => {}
            ExprKind::QualifiedAccess { .. } => {
                let r = self.xref(unwrapped);
                self.with_dfa(|d, h| d.exit_qualified_access_expression(h, r));
            }
            ExprKind::ResolvedQualifier(_) => {
                let r = self.xref(unwrapped);
                self.with_dfa(|d, h| d.exit_resolved_qualifier_node(h, r));
            }
            ExprKind::WhenSubject { .. } => {}
            _ => return id,
        }
        let r = self.xref(id);
        let Some(st) = self.dfa.get_type_using_smartcast_info(&*self, r) else { return id };
        let Some(original_with_aliases) = self.ty(id) else { return id };
        let original = self.fully_expanded_type(original_with_aliases);
        if st.upper_types_stability == ktrs_sema::hir::SmartcastStability::PropertyWithGetter {
            if let Some(c) = self.resolved_callable(id) {
                if c.kind() == CallableKind::Property && !c.data().type_parameters.is_empty() {
                    return id;
                }
            }
        }
        let is_stub = matches!(original.kind(), ktrs_sema::types::TypeKind::Stub { .. });
        let mut all_upper = st.upper_types.clone();
        if !is_stub {
            all_upper.push(original);
        }
        let is_dynamic = |t: TypeId| matches!(t.kind(), ktrs_sema::types::TypeKind::Dynamic { .. });
        let intersected = if all_upper.iter().any(|t| !is_dynamic(*t)) { Some(self.ctx.intersect_types(&all_upper)) } else { None };
        let intersected = intersected.filter(|t| !(*t == original && !is_dynamic(*t)));
        if st.lower_types.is_empty() && intersected.is_none() {
            return id;
        }
        let is_kind_of_nothing = |t: TypeId| tu::is_nothing(t.lower_bound_if_flexible()) || tu::is_nullable_nothing(t.lower_bound_if_flexible());
        let non_nothing: Vec<TypeId> = all_upper.iter().copied().filter(|t| !is_kind_of_nothing(*t)).collect();
        let without_nullable_nothing = (intersected.is_some_and(is_kind_of_nothing) && !tu::is_nullable_nothing(original) && !tu::is_nothing(original) && !is_stub && !non_nothing.is_empty())
            .then(|| self.ctx.intersect_types(&non_nothing));
        let stable = st.upper_types_stability == ktrs_sema::hir::SmartcastStability::StableValue;
        let ty = match intersected {
            Some(t) if stable => t,
            _ => original_with_aliases,
        };
        let lower_types = if st.lower_types_stability == ktrs_sema::hir::SmartcastStability::StableValue {
            st.lower_types
                .iter()
                .map(|l| match l {
                    crate::dfa::statements::DfaType::Cone(t) => ktrs_sema::hir::SmartcastLowerType::Cone(*t),
                    crate::dfa::statements::DfaType::BooleanLiteral(b) => ktrs_sema::hir::SmartcastLowerType::BooleanLiteral(*b),
                    crate::dfa::statements::DfaType::Symbol(s) => ktrs_sema::hir::SmartcastLowerType::Symbol(match s {
                        crate::dfa::host::DfaSymbol::Class(c) => ResolvedSymbol::Class(*c),
                        crate::dfa::host::DfaSymbol::Callable(c) | crate::dfa::host::DfaSymbol::ExtensionReceiver(c) => ResolvedSymbol::Callable(*c),
                    }),
                })
                .collect()
        } else {
            Vec::new()
        };
        let source = self.e(id).source;
        let sc = self.alloc(
            source,
            ExprKind::SmartCast {
                original: id,
                smartcast_type: intersected.unwrap_or(original),
                smartcast_type_without_nullable_nothing: without_nullable_nothing,
                upper_types: st.upper_types.clone(),
                lower_types,
                stability: st.upper_types_stability,
            },
            Some(ty),
        );
        let scr = self.xref(sc);
        self.with_dfa(|d, h| d.exit_smart_cast_expression(h, scr));
        sc
    }

    // ------------------------------------------------------------------ synthetic calls

    /// Completes the not yet completed call a branch of a synthetic call ends with (the
    /// synthetic call itself is not generated, so its arguments are completed on their own).
    fn complete_branch(&mut self, e: ExprId, mode: &ResolutionMode) {
        let mode = match mode {
            ResolutionMode::WithExpected(w) if !w.from_cast => ResolutionMode::with_expected_type(w.expected_type),
            _ => ResolutionMode::ContextIndependent,
        };
        let mut cur = e;
        loop {
            match self.kind(cur).clone() {
                ExprKind::Block { .. } => match self.last_expression(cur) {
                    Some(l) => {
                        let before = self.ty(l);
                        self.complete_branch(l, &mode);
                        if self.ty(l) != before {
                            if let Some(t) = self.ty(l) {
                                if !self.unit_coerced_blocks.contains(&cur) {
                                    self.set_ty(cur, t);
                                }
                            }
                        }
                        return;
                    }
                    None => return,
                },
                ExprKind::SmartCast { original, .. } => cur = original,
                ExprKind::IntegerLiteralOperatorCall { .. } | ExprKind::Literal { .. } => {
                    self.approximate_integer_literal_and_operator(cur, mode.expected_type());
                    return;
                }
                _ => {
                    if self.has_candidate(cur) {
                        self.complete_call(cur, &mode, false);
                    }
                    return;
                }
            }
        }
    }

    /// The expression a branch evaluates to (last expression of blocks, through smart casts).
    fn branch_value(&self, e: ExprId) -> ExprId {
        let mut cur = e;
        loop {
            match self.kind(cur) {
                ExprKind::Block { .. } => match self.last_expression(cur) {
                    Some(l) => cur = l,
                    None => return cur,
                },
                _ => return cur,
            }
        }
    }

    fn is_proper(&self, t: TypeId) -> bool {
        !t.is_error()
            && !tu::contains(t, &mut |x| {
                matches!(x.kind(), ktrs_sema::types::TypeKind::TypeVariable { .. } | ktrs_sema::types::TypeKind::Stub { .. } | ktrs_sema::types::TypeKind::IntegerLiteral { .. })
            })
    }

    /// Completes the branches of a synthetic call: branches whose type does not depend on the
    /// expected type first, then the others with the expected type of the call or the common
    /// supertype of the completed branches (what the synthetic call's type variable would be
    /// inferred to).
    fn complete_branches(&mut self, branches: &[ExprId], mode: &ResolutionMode) {
        let expected = match mode {
            ResolutionMode::WithExpected(w) if !w.from_cast => Some(w.expected_type),
            _ => None,
        };
        let mut pending: Vec<ExprId> = Vec::new();
        for &b in branches {
            let v = self.branch_value(b);
            let r = self.xref(v);
            let depends = match self.calls.candidate_of.get(&r) {
                Some(c) => !self.is_proper(completion::initial_type_of_candidate(&*self, c)),
                None => false,
            };
            if depends || self.is_integer_literal_or_operator_call(v) {
                pending.push(b);
            } else {
                self.complete_branch(b, &ResolutionMode::ContextIndependent);
            }
        }
        let finish = |this: &mut Self| {
            for &b in branches {
                this.analyze_remaining_lambda_arguments(b);
            }
        };
        while !pending.is_empty() {
            let proper: Vec<TypeId> = branches.iter().filter(|b| !pending.contains(b)).filter_map(|b| self.ty(*b)).filter(|t| self.is_proper(*t) && !tu::is_nothing(*t)).collect();
            let e = expected.or_else(|| (!proper.is_empty()).then(|| common_super_type(self.ctx, &proper)));
            match e {
                Some(t) => {
                    for b in std::mem::take(&mut pending) {
                        self.complete_branch(b, &ResolutionMode::with_expected_type(t));
                    }
                }
                None => {
                    let b = pending.remove(0);
                    self.complete_branch(b, &ResolutionMode::ContextIndependent);
                }
            }
        }
        finish(self);
    }

    fn synthetic_call_type(&self, branch_types: &[TypeId], mode: &ResolutionMode) -> TypeId {
        let improper = |t: TypeId| {
            tu::contains(t, &mut |x| matches!(x.kind(), ktrs_sema::types::TypeKind::TypeVariable { .. } | ktrs_sema::types::TypeKind::Stub { .. } | ktrs_sema::types::TypeKind::IntegerLiteral { .. }))
        };
        if branch_types.iter().any(|t| improper(*t)) {
            return TypeId::error(ErrorKind::Other("synthetic call over non-proper types".into()));
        }
        if branch_types.iter().any(|t| t.is_error()) {
            return TypeId::error(ErrorKind::Other("synthetic call with error branch".into()));
        }
        if let Some(e) = mode.expected_type() {
            if self.is_unit_or_flexible_unit(e) {
                return e;
            }
        }
        if branch_types.is_empty() {
            return self.builtin_types().nothing;
        }
        common_super_type(self.ctx, branch_types)
    }

    /// `generateCalleeForWhenExpression` + completion.
    pub fn complete_synthetic_when_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::When { branches, .. } = self.kind(id).clone() else { unreachable!() };
        let results: Vec<ExprId> = branches.iter().map(|b| b.result).collect();
        self.complete_branches(&results, mode);
        let types: Vec<TypeId> = branches.iter().map(|b| self.resolved_type(b.result)).collect();
        let t = self.synthetic_call_type(&types, mode);
        self.set_ty(id, t);
    }

    /// `generateCalleeForTryExpression` + completion.
    pub fn complete_synthetic_try_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Try { block, catches, .. } = self.kind(id).clone() else { unreachable!() };
        let mut results = vec![block];
        results.extend(catches.iter().map(|c| c.block));
        self.complete_branches(&results, mode);
        let mut types = vec![self.resolved_type(block)];
        for c in &catches {
            types.push(self.resolved_type(c.block));
        }
        let t = self.synthetic_call_type(&types, mode);
        self.set_ty(id, t);
    }

    /// `generateCalleeForElvisExpression` + completion.
    pub fn complete_synthetic_elvis_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Elvis { lhs, rhs } = self.kind(id).clone() else { unreachable!() };
        let nullable_mode = match mode.expected_type() {
            Some(t) => ResolutionMode::with_expected_type(self.ctx.with_nullability(t, true)),
            None => ResolutionMode::ContextIndependent,
        };
        self.complete_branch(lhs, &nullable_mode);
        self.complete_branch(rhs, mode);
        self.analyze_remaining_lambda_arguments(lhs);
        self.analyze_remaining_lambda_arguments(rhs);
        let lhs_type = self.resolved_type(lhs);
        let lhs_not_null = self.ctx.make_definitely_not_null_or_not_null(lhs_type, false);
        let t = self.synthetic_call_type(&[lhs_not_null, self.resolved_type(rhs)], mode);
        self.set_ty(id, t);
    }

    /// `generateCalleeForCheckNotNullCall` + completion.
    pub fn complete_synthetic_check_not_null_call(&mut self, id: ExprId, _mode: &ResolutionMode) {
        let ExprKind::CheckNotNull { argument } = self.kind(id).clone() else { unreachable!() };
        self.complete_branch(argument, &ResolutionMode::ContextIndependent);
        self.analyze_remaining_lambda_arguments(argument);
        let t = self.resolved_type(argument);
        let t = if t.is_error() { t } else { self.ctx.make_definitely_not_null_or_not_null(t, false) };
        self.set_ty(id, t);
    }

    /// `generateCalleeForEqualityOperatorCall` + completion.
    pub fn complete_synthetic_equality_call(&mut self, _id: ExprId, _mode: &ResolutionMode) {}

    /// The last statement of a block as an expression (`FirBlock.lastExpression`).
    pub fn last_expression(&self, block: ExprId) -> Option<ExprId> {
        match self.kind(block) {
            ExprKind::Block { statements } => match statements.last() {
                Some(Stmt::Expr(e)) => Some(*e),
                _ => None,
            },
            _ => None,
        }
    }

    #[allow(unused)]
    fn class_of(&self, t: TypeId) -> Option<ClassSymbol> {
        tu::class_id(t).and_then(|c| self.r.class_like(self.session, c))
    }
}

impl ResolutionHost for BodyResolver {
    fn session(&self) -> &'static CallResolutionSession {
        self.call_session()
    }

    fn file(&self) -> ktrs_sema::hir::FileId {
        self.file.id
    }

    fn containing_declarations(&self) -> &[ContainingDeclaration] {
        &self.calls.containing_declarations
    }

    fn tower_data_context(&self) -> &FirTowerDataContext {
        self.context.tower_data_context()
    }

    fn file_imports_scope(&self) -> &[crate::scopes::Scope] {
        &self.context.file_imports_scope
    }

    fn expr_kind(&self, r: ExprRef) -> crate::calls::ExprKind {
        use crate::calls::ExprKind as K;
        let e = self.expr_of_ref(r);
        if let Some(q) = self.calls.qualifiers.get(&r) {
            return K::ResolvedQualifier(q.clone());
        }
        match self.kind(e) {
            ExprKind::AnonymousFunction(d) => {
                let DeclKind::AnonymousFunction(f) = &self.arena.decls[d.idx()].kind else { unreachable!() };
                let ty = |t: ktrs_sema::hir::TypeRefId| self.arena.type_ref(t).ty;
                let value_parameter_types = f
                    .value_parameters
                    .iter()
                    .map(|p| match &self.arena.decls[p.idx()].kind {
                        DeclKind::ValueParameter(vp) => ty(vp.type_ref),
                        _ => None,
                    })
                    .collect();
                K::AnonymousFunction(Rc::new(AnonymousFunctionInfo {
                    expr: r,
                    source: self.e(e).source,
                    is_lambda: f.is_lambda,
                    has_explicit_parameter_list: f.has_explicit_parameter_list,
                    is_trailing_lambda: self.trailing_lambdas.contains(&e),
                    value_parameter_types,
                    receiver_type: f.receiver.as_ref().and_then(|rp| ty(rp.type_ref)).filter(|_| !f.is_lambda),
                    context_parameter_types: f.context_parameters.iter().filter_map(|p| match &self.arena.decls[p.idx()].kind {
                        DeclKind::ValueParameter(vp) => ty(vp.type_ref),
                        _ => None,
                    }).collect(),
                    return_type: if f.is_lambda { None } else { ty(f.return_type) },
                    is_suspend: self.arena.decls[d.idx()].modifiers.has(ktrs_sema::hir::Modifiers::SUSPEND),
                    label: f.label.map(|l| l.name),
                }))
            }
            ExprKind::CallableReference { callee, explicit_receiver, has_question_mark_at_lhs, .. } => {
                let (name, callee_source) = match callee {
                    Reference::Named { name, source } => (*name, *source),
                    Reference::ResolvedNamed { name, source, .. } | Reference::ConeError { name, source, .. } => (*name, *source),
                    _ => (ktrs_sema::name::Name::new("<ref>"), Source::NONE),
                };
                K::CallableReference(Rc::new(CallableReferenceInfo {
                    expr: r,
                    name,
                    callee_source,
                    explicit_receiver: explicit_receiver.map(|x| self.xref(x)),
                    has_question_mark_at_lhs: *has_question_mark_at_lhs,
                    has_resolved_type: self.ty(e).is_some(),
                }))
            }
            ExprKind::SafeCall { selector, .. } => K::SafeCall { selector: Some(self.xref(self.unwrap_smartcast_expression(*selector))) },
            ExprKind::Block { .. } => K::Block { last_expression: self.last_expression(e).map(|x| self.xref(x)) },
            ExprKind::Error { expression, .. } => K::ErrorExpression { expression: expression.map(|x| self.xref(x)) },
            ExprKind::QualifiedErrorAccess { selector, .. } => K::QualifiedErrorAccess { selector: self.xref(*selector) },
            ExprKind::CollectionLiteral { .. } => K::CollectionLiteral,
            ExprKind::SmartCast { original, smartcast_type, stability, .. } => {
                K::SmartCast { original: self.xref(*original), is_stable: *stability == ktrs_sema::hir::SmartcastStability::StableValue, smartcast_type: *smartcast_type }
            }
            ExprKind::CheckNotNull { argument } => K::CheckNotNull { argument: self.xref(*argument) },
            ExprKind::CheckedSafeCallSubject { original_receiver } => K::CheckedSafeCallSubject { original_receiver: self.xref(*original_receiver) },
            ExprKind::QualifiedAccess { callee: Reference::BoundThis { is_implicit, .. }, .. } => {
                K::ThisReceiver { implicit_value: self.implicit_values_of.get(&e).cloned(), is_implicit: *is_implicit }
            }
            ExprKind::QualifiedAccess { callee: Reference::This { .. }, .. } => K::ThisReceiver { implicit_value: None, is_implicit: false },
            ExprKind::QualifiedAccess { callee: Reference::Super { .. }, .. } => K::SuperReceiver,
            ExprKind::Literal { value, .. } => K::Literal {
                rendered_value: match value {
                    ktrs_sema::hir::LiteralValue::Null => "null".into(),
                    ktrs_sema::hir::LiteralValue::Bool(b) => b.to_string(),
                    ktrs_sema::hir::LiteralValue::Integer(i) => i.to_string(),
                    ktrs_sema::hir::LiteralValue::String(s) => s.to_string(),
                    ktrs_sema::hir::LiteralValue::Char(c) => char::from_u32(*c).map(|c| c.to_string()).unwrap_or_default(),
                    ktrs_sema::hir::LiteralValue::Float(f) => f.to_string(),
                    ktrs_sema::hir::LiteralValue::Double(d) => d.to_string(),
                },
                is_null: matches!(value, ktrs_sema::hir::LiteralValue::Null),
            },
            ExprKind::IntegerLiteralOperatorCall { .. } => K::IntegerLiteralOperatorCall,
            _ => K::Other { candidate: self.calls.candidate_of.get(&r).cloned() },
        }
    }

    fn resolved_type(&self, r: ExprRef) -> TypeId {
        BodyResolver::resolved_type(self, self.expr_of_ref(r))
    }

    fn expr_source(&self, r: ExprRef) -> Source {
        self.e(self.expr_of_ref(r)).source
    }

    fn return_type(&self, symbol: CallableSymbol) -> TypeId {
        super::implicit::return_type(self.phase, symbol)
    }

    fn inference_session(&self) -> Option<completion::InferenceSession> {
        self.inference_session.clone()
    }

    fn build_resolved_qualifier(&mut self, q: crate::calls::ResolvedQualifier) -> ExprRef {
        let class_id = q.relative_class_name.map(|rel| q.symbol.map(|s| s.class_id()).unwrap_or_else(|| ktrs_sema::name::ClassId::new(q.package, rel, false)));
        let node = ktrs_sema::hir::ResolvedQualifier {
            package: q.package,
            class_id,
            symbol: q.symbol,
            accessed_object: q.accessed_object_symbol,
            explicit_parent: q.explicit_parent.map(|p| self.expr_of_ref(p)),
            is_nullable_lhs_for_callable_reference: false,
            resolved_lhs_type_for_callable_reference: None,
            resolved_to_companion_object: false,
            type_arguments: q.type_arguments.iter().map(|t| Projection::Invariant(*t)).collect(),
            non_fatal_diagnostics: Vec::new(),
            error: None,
        };
        let e = self.alloc(q.source, ExprKind::ResolvedQualifier(Box::new(node)), Some(q.resolved_type));
        let r = self.xref(e);
        self.calls.qualifiers.insert(r, Rc::new(q));
        r
    }

    fn implicit_receiver_expression(&mut self, value: &ImplicitValueRef) -> ExprRef {
        let e = self.implicit_receiver_expression_of(value);
        self.xref(e)
    }

    fn build_invoke_receiver(&mut self, request: completion::InvokeReceiverRequest) -> Option<ExprRef> {
        let c = request.candidate;
        let symbol = candidate_symbol_to_resolved(c.symbol())?;
        let name = c.call_info.name;
        let explicit = match request.original_explicit_receiver {
            Some(ExplicitReceiver::Expr(e)) => Some(self.expr_of_ref(e)),
            _ => None,
        };
        let source = self.e(self.expr_of_ref(request.call_site.expr())).source;
        let access = self.alloc(
            source.with_kind(ktrs_sema::hir::Desugaring::ImplicitInvokeCall),
            ExprKind::QualifiedAccess { callee: Reference::Named { name, source }, explicit_receiver: explicit, type_arguments: Vec::new(), resolved: None },
            None,
        );
        let _ = symbol;
        self.store_named_reference(access, NamedReference::WithCandidate(c), None);
        let completed = self.complete_call(access, &ResolutionMode::RECEIVER_RESOLUTION, false);
        let r = self.transform_expression_using_smartcast_info(completed);
        Some(self.xref(r))
    }

    fn analyze_lambda(&mut self, request: completion::LambdaAnalysisRequest) -> completion::LambdaAnalysisResult {
        let e = self.expr_of_ref(request.lambda.expr);
        let ExprKind::AnonymousFunction(d) = self.kind(e).clone() else { unreachable!("lambda atom of a non-lambda") };
        let DeclKind::AnonymousFunction(f) = self.arena.decls[d.idx()].kind.clone() else { unreachable!() };
        let mut params = f.value_parameters.clone();
        if request.need_it_parameter && params.is_empty() {
            if let Some(t) = request.parameters.first() {
                let it = self.create_it_parameter(d, *t);
                params.push(it);
                if let DeclKind::AnonymousFunction(af) = &mut self.arena.decls[d.idx()].kind {
                    af.value_parameters = params.clone();
                }
            }
        }
        for (p, t) in params.iter().zip(&request.parameters) {
            if let Some(LocalSymbol::Callable(s)) = self.local_symbol(*p) {
                let _ = s.data().return_type.set(*t);
            }
        }
        let key = crate::dfa::host::DeclKey { body: self.body_id, decl: d };
        let dependent = request.expected_return_type.is_none();
        if dependent {
            self.context.anonymous_functions_analyzed_in_dependent_context.insert(key);
        }
        let saved = self.context.anonymous_function_contexts.get(&key).cloned();
        let pcla = request.pcla_session.clone().map(completion::InferenceSession::Pcla);
        let run = |this: &mut Self| {
            let old = match pcla {
                Some(p) => std::mem::replace(&mut this.inference_session, Some(p)),
                None => this.inference_session.clone(),
            };
            let t = this.transform_anonymous_function_body(e, d, request.receiver_type, request.expected_return_type);
            this.inference_session = old;
            t
        };
        let _ = match saved {
            Some(ctx) => self.with_tower_data_context(ctx, run),
            None => run(self),
        };
        if dependent {
            self.context.anonymous_functions_analyzed_in_dependent_context.remove(&key);
        }
        let DeclKind::AnonymousFunction(f) = self.arena.decls[d.idx()].kind.clone() else { unreachable!() };
        let mut returns = Vec::new();
        let mut last_expression = None;
        if let Some(body) = f.body {
            self.collect_lambda_returns(body.root, d, &mut returns);
            let last = self.last_expression(body.root).filter(|l| !matches!(self.kind(*l), ExprKind::Return { .. }));
            // `returnExpressionsOfAnonymousFunction` includes the last statement.
            if let Some(l) = last {
                returns.push(l);
            }
            last_expression = last.map(|l| self.xref(l));
        }
        completion::LambdaAnalysisResult { return_expressions: returns.into_iter().map(|x| self.xref(x)).collect(), last_expression }
    }
}

impl BodyResolver {
    fn collect_lambda_returns(&self, root: ExprId, lambda: ktrs_sema::hir::DeclId, out: &mut Vec<ExprId>) {
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if let ExprKind::Return { target: ktrs_sema::hir::ReturnTarget::AnonymousFunction(ktrs_sema::hir::DeclRef::Local(t)), result } = self.kind(e) {
                if *t == lambda {
                    out.push(*result);
                }
            }
            super::model::for_each_child(self.kind(e), &mut |c| stack.push(c));
        }
        out.reverse();
    }

    /// Callable kinds of local variables (for the `ArgumentKind` import).
    #[allow(unused)]
    fn _kinds(_: ArgumentKind, _: CallableKind) {}
}
