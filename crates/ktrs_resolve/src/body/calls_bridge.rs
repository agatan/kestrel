//! The boundary between the body transformers and call resolution (`calls`: `FirCallResolver`,
//! `FirCallCompleter`, `FirCallCompletionResultsWriterTransformer`), and the
//! [`ResolutionHost`] implementation call resolution reads expressions through.
//!
//! Every `BodyResolver` function here corresponds to one upstream entry point called by the
//! transformers; results of call resolution (`NamedReference`s, completion writes) are written
//! into the resolved tree.

use std::rc::Rc;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{
    ArgumentKind, CallOrigin, DeclKind, ExprId, ExprKind, MappedArgument, Reference, ResolvedAccess, ResolvedReferenceKind, ResolvedSymbol, Source, Stmt,
    TypeProjectionRef,
};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol};
use ktrs_sema::types::{ErrorKind, Projection, TypeId};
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
    /// The diagnostics of the `FirErrorReferenceWithCandidate`s of error candidates (unresolved,
    /// hidden or ambiguous calls), rendered again when their body is resolved
    /// (`rerender_error_reference_diagnostics`).
    pub error_reference_diagnostics: Vec<PendingErrorReferenceDiagnostic>,
}

/// A call diagnostic rendered before the arguments of its error candidate were completed.
pub struct PendingErrorReferenceDiagnostic {
    body: Option<ktrs_sema::hir::BodyId>,
    id: ktrs_sema::hir::ConeDiagnosticId,
    diagnostic: crate::calls::diagnostics::ConeCallDiagnostic,
    source: Source,
    call_source: Option<Source>,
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
        self.call_session
    }

    pub(super) fn expr_of_ref(&self, r: ExprRef) -> ExprId {
        let (body, e) = self.deref_xref(r);
        debug_assert_eq!(body, self.body_id, "call resolution refers to another arena");
        e
    }

    /// The `FirDelegatedPropertyChecker` diagnostic of a delegate accessor call's error.
    fn delegate_call_error(&self, d: &crate::calls::diagnostics::ConeCallDiagnostic) -> Option<super::cone::DelegateCallError> {
        use super::cone::DelegateCallError as E;
        use crate::calls::diagnostics::ConeCallDiagnostic as C;
        let render = |symbols: &mut dyn Iterator<Item = crate::calls::candidate::CandidateSymbol>| -> String {
            symbols.map(|s| format!("\n{}", crate::calls::diagnostics::render_symbol(&*self, s))).collect()
        };
        Some(match d {
            C::UnresolvedName { .. } | C::InapplicableWrongReceiver { .. } => E::Missing,
            C::Ambiguity { applicability, candidates, .. } => {
                let rendered = render(&mut candidates.iter().map(|(c, _)| c.symbol()));
                if applicability.is_success() {
                    E::Ambiguity(rendered)
                } else {
                    E::NoneApplicable(rendered)
                }
            }
            // `ConeConstraintSystemHasContradiction if !candidate.isSuccessful`: a successful
            // candidate with only `hasAdditionalResolutionErrors` keeps its own diagnostics.
            C::InapplicableCandidate { applicability, candidate } if applicability.is_success() && candidate.is_successful() => return None,
            C::InapplicableCandidate { candidate, .. } => E::NoneApplicable(render(&mut std::iter::once(candidate.symbol()))),
            _ => return None,
        })
    }

    /// The kind of a `for` loop or `componentN` call's error for FirForLoopChecker and
    /// FirDestructuringDeclarationChecker.
    fn convention_call_error(&self, d: &crate::calls::diagnostics::ConeCallDiagnostic) -> super::cone::ConventionCallError {
        use super::cone::{ConventionCallError as E, InapplicableCandidateProblem as P};
        use crate::calls::candidate::ResolutionDiagnostic as R;
        use crate::calls::diagnostics::ConeCallDiagnostic as C;
        let render = |symbols: &mut dyn Iterator<Item = crate::calls::candidate::CandidateSymbol>| -> String {
            symbols.map(|s| format!("\n{}", crate::calls::diagnostics::render_symbol(&*self, s))).collect()
        };
        match d {
            C::UnresolvedName { .. } => E::UnresolvedName,
            C::HiddenCandidate { .. } => E::HiddenCandidate,
            C::InapplicableWrongReceiver { candidates } => E::InapplicableWrongReceiver { candidates: render(&mut candidates.iter().map(|c| c.symbol())) },
            C::Ambiguity { applicability, candidates, .. } => E::Ambiguity { is_success: applicability.is_success(), candidates: render(&mut candidates.iter().map(|(c, _)| c.symbol())) },
            C::InapplicableCandidate { applicability, candidate } => {
                // `candidate.diagnostics.filter { it.applicability == diagnostic.applicability }`;
                // FirForLoopChecker stops at the first unsafe receiver.
                let mut problems = Vec::new();
                for x in candidate.diagnostics().iter().filter(|x| x.applicability() == *applicability) {
                    match x {
                        R::InapplicableUnsafeReceiver { actual_type } => {
                            problems.push(P::UnsafeReceiver(*actual_type));
                            break;
                        }
                        R::OperatorCallOfNonOperatorFunction { function } => {
                            problems.push(P::NonOperator(crate::checkers::symbol_renderer::symbol_with_containing_declaration(self.r, self.session, crate::checkers::context::Sym::Callable(*function))));
                        }
                        _ => {}
                    }
                }
                E::InapplicableCandidate { candidate: render(&mut std::iter::once(candidate.symbol())), problems, system_has_contradiction: applicability.is_success() }
            }
            C::Visibility { candidate } => match candidate.symbol() {
                crate::calls::candidate::CandidateSymbol::Callable(c) => E::Visibility { args: crate::calls::diagnostics::invisible_reference_args(self.r, self.session, crate::checkers::context::Sym::Callable(c)) },
                _ => E::Other,
            },
            _ => E::Other,
        }
    }

    /// `ConeDiagnostic` of a call diagnostic on `source`.
    pub(super) fn call_cone(&mut self, d: &crate::calls::diagnostics::ConeCallDiagnostic, source: Source, call_source: Option<Source>) -> ktrs_sema::hir::ConeDiagnosticId {
        // `ConeTypeParameterInQualifiedAccess` (reported by FirTypeParameterInQualifiedAccessChecker).
        if let crate::calls::diagnostics::ConeCallDiagnostic::TypeParameterInQualifiedAccess { candidate } = d {
            if let crate::calls::candidate::CandidateSymbol::TypeParameter(p) = candidate.symbol() {
                return self.cone(ConeDiagnostic::TypeParameterInQualifiedAccess(p));
            }
        }
        let fir =crate::calls::diagnostics::to_fir_diagnostics(&*self, d, source, call_source);
        let is_unresolved_name = d.is_unresolved_name();
        let delegate = if super::cone::is_delegated_property_accessor(source) { self.delegate_call_error(d) } else { None };
        let call_diagnostic = |f: crate::calls::diagnostics::CallFirDiagnostic| CallDiagnostic {
            factory: f.factory,
            args: f.args,
            positioning: f.positioning,
            source: f.source,
            severity: f.severity,
            is_unresolved_name,
            delegate: delegate.clone(),
            convention: None,
            default_diagnostics: Vec::new(),
            extra_diagnostics: Vec::new(),
        };
        if super::cone::is_convention_call_source(source) {
            // FirForLoopChecker / FirDestructuringDeclarationChecker report the call's
            // diagnostics (or something else): the kind and all of `toFirDiagnostics` are kept.
            let convention = Some(Box::new(self.convention_call_error(d)));
            let default_diagnostics: Vec<crate::diagnostics::Diagnostic> =
                fir.iter().filter_map(|f| super::errors::cone_to_diagnostic(self.file.id, source, &ConeDiagnostic::Call(call_diagnostic(f.clone())))).collect();
            let first = match fir.into_iter().next() {
                Some(f) => call_diagnostic(f),
                // No FIR diagnostic of its own (e.g. a suppressed ambiguity): only the kind.
                None => call_diagnostic(crate::calls::diagnostics::CallFirDiagnostic { factory: "OTHER_ERROR", args: Vec::new(), positioning: crate::diagnostics::Positioning::Default, source: None, severity: crate::diagnostics::Severity::Error, identity: (None, Vec::new()) }),
            };
            return self.cone(ConeDiagnostic::Call(CallDiagnostic { convention, default_diagnostics, ..first }));
        }
        let mut calls = fir.into_iter().map(call_diagnostic);
        let Some(mut first) = calls.next() else {
            return self.cone(ConeDiagnostic::Unsupported { reason: "unreported call diagnostic".into() });
        };
        // The others are reported by FirDelegatedPropertyChecker instead for delegate accessors.
        if delegate.is_none() {
            let file = self.file.id;
            first.extra_diagnostics = calls.filter_map(|c| super::errors::cone_to_diagnostic(file, source, &ConeDiagnostic::Call(c))).collect();
        }
        self.cone(ConeDiagnostic::Call(first))
    }

    fn type_arguments_of(&self, id: ExprId) -> Rc<[TypeArgument]> {
        let args = match self.kind(id) {
            ExprKind::QualifiedAccess { type_arguments, .. } | ExprKind::Call { type_arguments, .. } | ExprKind::CallableReference { type_arguments, .. } => type_arguments.clone(),
            _ => Vec::new().into(),
        };
        args.into_iter()
            .map(|a| match a {
                TypeProjectionRef::Star(s) => TypeArgument::Star { source: s },
                TypeProjectionRef::Placeholder(s) => TypeArgument::Placeholder { source: s },
                TypeProjectionRef::Invariant(t, s) | TypeProjectionRef::In(t, s) | TypeProjectionRef::Out(t, s) => TypeArgument::Type {
                    ty: self.arena.type_ref(t).ty.unwrap_or_else(|| TypeId::error(ErrorKind::Other("type argument".into()))),
                    variance: projection_ref_variance(&a),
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

    /// Renders the ambiguity diagnostics of the error references of the current body again, in
    /// place, once the body is resolved: kotlinc renders a `FirErrorReferenceWithCandidate`'s
    /// diagnostic in the checkers, after the arguments of its error candidate are completed (a
    /// named callable reference argument resolved to an error type suppresses NONE_APPLICABLE,
    /// `containsErrorTypeForSuppressingAmbiguityError`).
    pub(super) fn rerender_error_reference_diagnostics(&mut self) {
        let body = self.body_id;
        let (pending, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.calls.error_reference_diagnostics).into_iter().partition(|p| p.body == body);
        self.calls.error_reference_diagnostics = rest;
        for p in pending {
            let rendered = self.call_cone(&p.diagnostic, p.source, p.call_source);
            self.cone_diagnostics[p.id.idx()] = self.cone_diagnostics[rendered.idx()].clone();
        }
    }

    /// Writes a `NamedReference` into the callee of `id` (and its type).
    pub(super) fn store_named_reference(&mut self, id: ExprId, reference: NamedReference, call_source: Option<Source>) {
        self.store_named_reference_impl(id, reference, call_source, false)
    }

    /// `store_named_reference`; `is_lhs_of_assignment` (`callSite is FirVariableAssignment` in
    /// `resolveVariableAccessAndSelectCandidate`): a resolved reference's type is approximated to
    /// a subtype (`x.foo = ..` with `x: Base<*>` and `foo: Inv<T>?` expects `Nothing?`).
    fn store_named_reference_impl(&mut self, id: ExprId, reference: NamedReference, call_source: Option<Source>, is_lhs_of_assignment: bool) {
        let r = self.xref(id);
        match reference {
            NamedReference::Resolved { name, symbol, source, candidate } => match candidate_symbol_to_resolved(symbol) {
                Some(s) => {
                    // `isExplicitBackingFieldAccess`: `buildExplicitBackingFieldReference`.
                    let kind = self.resolved_reference_kind(&candidate);
                    self.set_callee(id, Reference::ResolvedNamed { name, symbol: s, kind, source });
                    self.write_receivers_of_candidate(id, &candidate);
                    self.record_invisible_setter(id, &candidate);
                    self.store_type_from_callee(id, is_lhs_of_assignment);
                }
                None => {
                    let d = self.cone(ConeDiagnostic::Unsupported { reason: "error symbol".into() });
                    self.set_callee(id, Reference::ConeError { name, diagnostic: d, source });
                    self.set_ty(id, TypeId::error(ErrorKind::Other("error candidate".into())));
                }
            },
            NamedReference::WithCandidate(c) => {
                let name = c.call_info.name;
                // `reference.source`: the callee's (a delegated constructor call's super or this
                // reference has the source of its callee expression).
                let source = match self.callee_of(id) {
                    Some(Reference::Super { source, .. } | Reference::This { source, .. }) if matches!(self.kind(id), ExprKind::DelegatedConstructorCall { .. }) => *source,
                    _ => self.callee_name_source(id).map(|(_, s)| s).unwrap_or(Source::NONE),
                };
                let cid = ktrs_sema::hir::CandidateId(self.calls.candidates.len() as u32);
                self.calls.candidates.push(c.clone());
                self.calls.candidate_of.insert(r, c.clone());
                self.set_callee(id, Reference::WithCandidate { name, candidate: cid, error: None, source });
                self.record_invisible_setter(id, &c);
                let t = completion::initial_type_of_candidate(&*self, &c);
                self.set_ty(id, t);
            }
            NamedReference::Error { name, diagnostic, candidate, source } => {
                let d = self.call_cone(&diagnostic, source, call_source);
                if candidate_symbol_to_resolved(candidate.symbol()).is_none() && matches!(diagnostic, crate::calls::diagnostics::ConeCallDiagnostic::Ambiguity { .. }) {
                    self.calls.error_reference_diagnostics.push(PendingErrorReferenceDiagnostic { body: self.body_id, id: d, diagnostic: diagnostic.clone(), source, call_source });
                }
                let cid = ktrs_sema::hir::CandidateId(self.calls.candidates.len() as u32);
                self.calls.candidates.push(candidate.clone());
                self.calls.candidate_of.insert(r, candidate.clone());
                self.set_callee(id, Reference::WithCandidate { name, candidate: cid, error: Some(d), source });
                // `typeFromCallee`: a `FirErrorReferenceWithCandidate` is a
                // `FirNamedReferenceWithCandidate`, typed by its candidate (`a.get(i).plus(1)` with
                // an unsafe `plus` is an `Int` argument of `set`).
                let t = completion::initial_type_of_candidate(&*self, &candidate);
                self.set_ty(id, t);
            }
        }
    }

    /// Marks an access of a property whose setter is not visible here
    /// (`FirReassignmentAndInvisibleSetterChecker.shouldInvisibleSetterBeReported`). Every access
    /// is marked, not only those resolved as the left-hand side of an assignment: `a.x += 1` and
    /// `a.x++` assign to an access resolved as a read.
    fn record_invisible_setter(&mut self, id: ExprId, c: &CandidateRef) {
        use ktrs_sema::hir::Visibility;
        use ktrs_sema::symbols::CallableKind;
        let crate::calls::candidate::CandidateSymbol::Callable(property) = c.symbol() else { return };
        if !matches!(property.kind(), CallableKind::Property | CallableKind::SyntheticProperty) {
            return;
        }
        let Some(setter) = crate::member_scopes::unwrap_fake_overrides(property).data().accessors.get().and_then(|a| a.setter) else { return };
        if matches!(crate::visibility::callable_visibility(self.r, setter), Visibility::Public | Visibility::Unknown | Visibility::Local) {
            return;
        }
        if crate::calls::visibility::is_setter_visible(&*self, property, c) {
            return;
        }
        let d = self.cone(ConeDiagnostic::InvisibleSetter);
        self.access_mut(id).non_fatal_diagnostics.push(d);
    }

    /// Receivers, context arguments and non-fatal diagnostics of a candidate resolved without
    /// completion (local variables, simple properties).
    fn write_receivers_of_candidate(&mut self, id: ExprId, c: &CandidateRef) {
        let dispatch = c.dispatch_receiver().map(|a| self.materialize_atom(&a));
        let extension = c.chosen_extension_receiver().map(|a| self.materialize_atom(&a));
        if dispatch.is_some() || extension.is_some() {
            let a = self.access_mut(id);
            a.dispatch_receiver = dispatch;
            a.extension_receiver = extension;
        }
        // `replaceContextArguments(candidate.contextArguments())` (a contract of the getter of a
        // property with context parameters refers to them).
        let context_arguments: Vec<ExprId> = c.context_arguments().unwrap_or_default().iter().map(|a| self.materialize_atom(a)).collect();
        if !context_arguments.is_empty() {
            self.access_mut(id).context_arguments = context_arguments.into();
        }
        let non_fatal_diagnostics = self.non_fatal_diagnostics_of_candidate(c);
        if !non_fatal_diagnostics.is_empty() {
            self.access_mut(id).non_fatal_diagnostics.extend(non_fatal_diagnostics);
        }
    }

    /// The `nonFatalDiagnostics` a resolved candidate adds to its access
    /// (`FirCallCompletionResultsWriterTransformer`: `ConeCallToDeprecatedOverrideOfHidden`).
    fn non_fatal_diagnostics_of_candidate(&mut self, c: &CandidateRef) -> Vec<ktrs_sema::hir::ConeDiagnosticId> {
        use crate::calls::candidate::{CandidateSymbol, ResolutionDiagnostic};
        let deprecated = c.diagnostics().iter().any(|d| matches!(d, ResolutionDiagnostic::CallToDeprecatedOverrideOfHidden));
        // `subCandidate.diagnostics.firstIsInstanceOrNull<NotFunctionAsOperator>()`
        let not_function_as_operator = c.diagnostics().iter().find_map(|d| match d {
            ResolutionDiagnostic::NotFunctionAsOperator { symbol: CandidateSymbol::Callable(s) } => Some(ktrs_sema::hir::ResolvedSymbol::Callable(*s)),
            ResolutionDiagnostic::NotFunctionAsOperator { symbol: CandidateSymbol::Class(s) } => Some(ktrs_sema::hir::ResolvedSymbol::Class(*s)),
            _ => None,
        });
        let mut out = Vec::new();
        if deprecated {
            out.push(self.cone(ConeDiagnostic::CallToDeprecatedOverrideOfHidden));
        }
        if let Some(s) = not_function_as_operator {
            out.push(self.cone(ConeDiagnostic::NotFunctionAsOperator(s)));
        }
        out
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
            VariableAccessResult::Qualifier(mut q) => {
                // `buildResolvedQualifierResult(sourceElement = qualifiedAccess.source)`: `a.b`
                // as a whole, not the name `b`.
                q.source = self.e(id).source;
                let written = match self.kind(id) {
                    ExprKind::QualifiedAccess { type_arguments, .. } => type_arguments.clone(),
                    _ => Default::default(),
                };
                let qr = self.build_resolved_qualifier(q);
                let e = self.expr_of_ref(qr);
                if let ExprKind::ResolvedQualifier(node) = &mut self.e_mut(e).kind {
                    node.type_argument_refs = written;
                }
                e
            }
            VariableAccessResult::ReifiedTypeParameter(p) => {
                let t = TypeId::type_parameter(p, false);
                self.alloc(self.e(id).source, ExprKind::ResolvedReifiedParameterReference { param: p }, Some(t))
            }
            VariableAccessResult::Access(reference) => {
                self.store_named_reference_impl(id, reference, None, matches!(mode, ResolutionMode::AssignmentLValue));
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
        let (origin, is_implicit_invoke, is_call_with_explicit_receiver) = match self.kind(id) {
            ExprKind::Call { origin, is_implicit_invoke, is_call_with_explicit_receiver, .. } => (*origin, *is_implicit_invoke, *is_call_with_explicit_receiver),
            // `FirComponentCall.origin` is `FirFunctionCallOrigin.Operator`.
            ExprKind::ComponentCall { .. } => (CallOrigin::Operator, false, false),
            _ => (CallOrigin::Regular, false, false),
        };
        let explicit_receiver = self.explicit_receiver_of(id).map(|e| ExplicitReceiver::Expr(self.xref(e)));
        let init = CallInfoInit {
            call_site: CallSite::FunctionCall { expr: r, origin, is_implicit_invoke, is_call_with_explicit_receiver },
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
            self.replace_lambda_argument_effects(id, &candidate);
        }
        let result = completion::complete_call(self, &candidate, mode);
        if result.writes.is_empty() {
            // FirCallCompleter writes initialType even for an unsuccessful candidate.
            // A delegated getter must infer from that type, not the temporary error-call type.
            self.set_ty(id, result.result_type);
            return id;
        }
        self.calls.candidate_of.remove(&r);
        let mut synthetic = Vec::new();
        let mut written = rustc_hash::FxHashSet::default();
        for mut w in result.writes {
            // The results are written to the completed expression (upstream transforms the
            // expression itself): the candidate of an implicit `invoke` receiver shares the call
            // site of the `invoke` call but belongs to the receiver access built for it.
            if let CompletionWrite::Call(c) = &mut w {
                if Rc::ptr_eq(&c.candidate, &candidate) {
                    c.expr = r;
                }
            }
            if let CompletionWrite::Call(c) = &w {
                let e = self.expr_of_ref(c.expr);
                written.insert(e);
                if self.is_synthetic_call(e) {
                    synthetic.push(e);
                }
            }
            self.apply_completion_write(w);
        }
        self.write_safe_call_types(id, &written);
        // Blocks of synthetic calls get their type after the calls they end with are written.
        for e in synthetic.into_iter().rev() {
            self.write_result_types_of_synthetic_call_blocks(e);
        }
        id
    }

    pub(crate) fn apply_completion_write(&mut self, w: CompletionWrite) {
        let (body, _) = self.deref_xref(w.expr());
        if body != self.body_id {
            let bodies = self.deferred_publication.as_mut().expect("completion writes require a private arena");
            let i = bodies.iter().position(|b| Some(b.body) == body).expect("live completion write arena");
            let mut rb = bodies.remove(i);
            self.with_resolved_body_as_current(&mut rb, |this| this.apply_completion_write(w));
            self.deferred_publication.as_mut().expect("deferring").insert(i, rb);
            return;
        }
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
                        self.arena.type_refs[af.return_type.idx()].ty = Some(l.return_type);
                        let resolved = af.resolved.get_or_insert_with(|| {
                            Box::new(ktrs_sema::hir::ResolvedAnonymousFunction {
                                invocation_kind: None,
                                lambda_argument_parent: None,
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
                if let (Some(call), ExprKind::CallableReference { explicit_receiver: Some(receiver), .. }) = (&c.call, self.kind(e)) {
                    let receiver = ExplicitReceiver::Expr(self.xref(*receiver));
                    if let Some((q, _)) = call_resolver::qualifier_receiver(&*self, Some(receiver)) {
                        if !call_resolver::is_used_as_expression_receiver_in(&*self, q, &call.candidate) {
                            self.mark_qualifier_not_used_as_expression(q);
                        }
                    }
                }
                if let Some(call) = c.call {
                    self.apply_call_write(call);
                } else if let Some(NamedReference::Error { name, diagnostic, source, .. }) = &c.reference {
                    // `FirErrorReferenceWithCandidate.toErrorReference`: the reference keeps its
                    // diagnostic.
                    let d = self.call_cone(diagnostic, *source, None);
                    self.set_callee(e, Reference::ConeError { name: *name, diagnostic: d, source: *source });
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
                // `FirTypeVariablesAfterPCLATransformer`: final types of the lambda's expressions
                // and of the declarations local to it (`transformResolvedTypeRef`: the return type
                // of a local variable, function, accessor or parameter may be a type variable of
                // the builder call).
                let root = self.expr_of_ref(lambda);
                let mut nodes = Vec::new();
                let mut declarations = Vec::new();
                super::model::walk_with_declarations(&self.arena, root, &mut |x| nodes.push(x), &mut |d| declarations.push(d));
                for x in nodes {
                    if let Some(t) = self.ty(x) {
                        let n = substitutor.0.substitute_or_self(self.ctx, t);
                        self.set_ty(x, n);
                    }
                }
                for d in declarations {
                    let type_ref = match &self.arena.decls[d.idx()].kind {
                        DeclKind::Property(p) => Some(p.return_type),
                        DeclKind::Function(f) => Some(f.return_type),
                        DeclKind::AnonymousFunction(f) => Some(f.return_type),
                        DeclKind::PropertyAccessor(a) => Some(a.return_type),
                        DeclKind::ValueParameter(p) => Some(p.type_ref),
                        _ => None,
                    };
                    if let Some(t) = type_ref.and_then(|r| self.arena.type_refs[r.idx()].ty) {
                        self.arena.type_refs[type_ref.expect("type ref").idx()].ty = Some(substitutor.0.substitute_or_self(self.ctx, t));
                    }
                    if let Some(LocalSymbol::Callable(symbol)) = self.local_symbol(d) {
                        if let Some(t) = symbol.data().return_type.get().copied() {
                            let n = substitutor.0.substitute_or_self(self.ctx, t);
                            if n != t {
                                symbol.data().return_type.replace_after_pcla(n);
                            }
                        }
                    }
                }
            }
        }
    }

    fn apply_call_write(&mut self, c: ResolvedCallWrite) {
        let e = self.expr_of_ref(c.expr);
        if self.is_synthetic_call(e) {
            return self.apply_synthetic_call_write(e, c);
        }
        // A call inside a PCLA lambda is written again when the builder call is completed: its
        // callee may already be the error reference of the first writing, which has the same
        // name and source.
        let name = match self.callee_of(e) {
            Some(Reference::WithCandidate { name, .. }) | Some(Reference::Named { name, .. }) | Some(Reference::ResolvedNamed { name, .. }) | Some(Reference::ConeError { name, .. }) => *name,
            Some(Reference::ResolvedError(r)) => r.name,
            _ => c.candidate.call_info.name,
        };
        let source = match self.callee_of(e) {
            Some(Reference::WithCandidate { source, .. }) | Some(Reference::Named { source, .. }) | Some(Reference::ResolvedNamed { source, .. }) | Some(Reference::ConeError { source, .. }) => *source,
            Some(Reference::ResolvedError(r)) => r.source,
            _ => Source::NONE,
        };
        let previous_error = match self.callee_of(e) {
            Some(Reference::WithCandidate { error, .. }) => *error,
            _ => None,
        };
        // `calleeReference as? FirNamedReferenceWithCandidate ?: return`: an error reference
        // without candidate is not written (the ConeOperatorAmbiguityError that
        // `reportAmbiguity` puts on the chosen call of `a += b` before the builder call that
        // contains it is completed).
        let is_error_without_candidate = matches!(self.callee_of(e), Some(Reference::ConeError { .. }));
        let callee = self.resolved_callee_of_write(e, name, source, previous_error, &c.candidate, c.callee.clone());
        if self.callee_of(e).is_some() && !is_error_without_candidate {
            self.set_callee(e, callee);
        }
        self.write_call_results(e, c);
    }

    /// `isExplicitBackingFieldAccess`: `buildExplicitBackingFieldReference` or a plain resolved
    /// reference.
    fn resolved_reference_kind(&mut self, candidate: &crate::calls::candidate::Candidate) -> ResolvedReferenceKind {
        let crate::calls::candidate::CandidateSymbol::Callable(p) = candidate.symbol() else { return ResolvedReferenceKind::Plain };
        let Some(field) = crate::calls::visibility::explicit_backing_field(self, p) else { return ResolvedReferenceKind::Plain };
        let has_visible_backing_field = candidate.has_visible_backing_field.get();
        if has_visible_backing_field {
            // `processBackingFieldAccess` reads the field's type
            // (`returnTypeCalculator.tryCalculateReturnType`): a field of a local class member
            // declared further down is resolved first.
            self.jump_to_local_class_member_owning(field, crate::member_scopes::original_or_self(p));
        }
        ResolvedReferenceKind::PropertyWithExplicitBackingField { has_visible_backing_field }
    }

    /// `FirNamedReferenceWithCandidate.toResolvedReference()` of a written call.
    pub(super) fn resolved_callee_of_write(&mut self, e: ExprId, name: ktrs_sema::name::Name, source: Source, previous_error: Option<ktrs_sema::hir::ConeDiagnosticId>, candidate: &crate::calls::candidate::Candidate, callee: completion::results::CalleeWrite) -> Reference {
        match callee {
            completion::results::CalleeWrite::Resolved(s) => match candidate_symbol_to_resolved(s) {
                Some(symbol) => match previous_error {
                    // `FirErrorReferenceWithCandidate.toResolvedReference()` keeps the diagnostic.
                    Some(d) => Reference::ResolvedError(Box::new(ktrs_sema::hir::ResolvedErrorReference { name, symbol, diagnostic: d, source })),
                    None => Reference::ResolvedNamed { name, symbol, kind: self.resolved_reference_kind(candidate), source },
                },
                None if previous_error.is_some() => Reference::ConeError { name, diagnostic: previous_error.expect("error"), source },
                None => {
                    let d = self.cone(ConeDiagnostic::Unsupported { reason: "error symbol".into() });
                    Reference::ConeError { name, diagnostic: d, source }
                }
            },
            completion::results::CalleeWrite::Error { symbol, diagnostic } => {
                // The reference to an error candidate keeps its diagnostic
                // (`FirErrorReferenceWithCandidate.toResolvedReference()`): an unresolved
                // `setValue` completed with the delegate session's errors stays unresolved, an
                // ambiguous call whose error candidate has an unresolved callable reference
                // argument stays ambiguous.
                let d = match previous_error.filter(|_| candidate_symbol_to_resolved(symbol).is_none()) {
                    Some(d) => d,
                    None => {
                        let call_source = Some(self.e(e).source);
                        self.call_cone(&diagnostic, source, call_source)
                    }
                };
                match candidate_symbol_to_resolved(symbol) {
                    Some(symbol) => Reference::ResolvedError(Box::new(ktrs_sema::hir::ResolvedErrorReference { name, symbol, diagnostic: d, source })),
                    None => Reference::ConeError { name, diagnostic: d, source },
                }
            }
        }
    }

    /// The type, receivers and argument mapping of a written call.
    fn write_call_results(&mut self, e: ExprId, c: ResolvedCallWrite) {
        self.set_ty(e, c.result_type);
        let dispatch = c.dispatch_receiver.map(|r| self.materialize_receiver(r));
        let extension = c.extension_receiver.map(|r| self.materialize_receiver(r));
        let context_arguments = c.context_arguments.into_iter().map(|r| self.materialize_receiver(r)).collect();
        let has_raw_arguments = self.raw_arguments_of(e).is_some_and(|a| !a.is_empty());
        // Function calls (`FirComponentCall` is one) have an argument mapping, possibly empty.
        let argument_mapping = if c.argument_mapping.is_empty()
            && (has_raw_arguments || !matches!(self.kind(e), ExprKind::Call { .. } | ExprKind::ComponentCall { .. } | ExprKind::DelegatedConstructorCall { .. }))
        {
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
        // `annotationCall.replaceArgumentMapping(argumentList.toAnnotationArgumentMapping())`.
        if matches!(self.kind(e), ExprKind::AnnotationCall { resolved: Some(_), .. }) {
            if let Some(constructor) = c.candidate.symbol().callable() {
                let signature = crate::calls::symbol_utils::signature(constructor);
                let mapping: Vec<(ktrs_sema::name::Name, ExprId)> = c.argument_mapping.iter().map(|(a, p)| (p.get(signature).name, self.expr_of_ref(*a))).collect();
                if let ExprKind::AnnotationCall { resolved: Some(r), .. } = &mut self.e_mut(e).kind {
                    r.argument_mapping = mapping;
                }
            }
        }
        if matches!(self.kind(e), ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. } | ExprKind::CallableReference { .. } | ExprKind::ComponentCall { .. } | ExprKind::DelegatedConstructorCall { .. }) {
            // `nonFatalDiagnostics` of the candidate (`FirCallCompletionResultsWriterTransformer`).
            let non_fatal_diagnostics = self.non_fatal_diagnostics_of_candidate(&c.candidate);
            *self.access_mut(e) = ResolvedAccess {
                dispatch_receiver: dispatch,
                extension_receiver: extension,
                context_arguments,
                type_arguments: c.type_arguments.into_iter().map(Projection::Invariant).collect(),
                argument_mapping,
                non_fatal_diagnostics: non_fatal_diagnostics.into_iter().collect(),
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
                matches!(&self.cone_diagnostics[d.idx()], ConeDiagnostic::Call(c) if c.factory == "UNRESOLVED_REFERENCE")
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
    pub fn report_operator_ambiguity(&mut self, call: ExprId, source: Source, other: ExprId) {
        // `candidateSymbols` (the assignment operator, then the other form) by
        // `SYMBOLS_ON_NEXT_LINES`.
        let symbol_of = |id: ExprId| {
            self.candidate_symbol(id).or_else(|| match self.callee_of(id) {
                Some(Reference::ResolvedNamed { symbol: ktrs_sema::hir::ResolvedSymbol::Callable(c), .. }) => Some(*c),
                _ => None,
            })
        };
        let rendered: String = [call, other]
            .into_iter()
            .filter_map(symbol_of)
            .map(|c| format!("\n{}", crate::checkers::symbol_renderer::callable(self.r, self.session, c)))
            .collect();
        let d = self.cone(ConeDiagnostic::Call(CallDiagnostic {
            factory: "ASSIGN_OPERATOR_AMBIGUITY",
            args: vec![rendered],
            positioning: crate::diagnostics::Positioning::Default,
            source: Some(source),
            severity: crate::diagnostics::Severity::Error,
            is_unresolved_name: false,
            delegate: None,
            convention: None,
            default_diagnostics: Vec::new(),
            extra_diagnostics: Vec::new(),
        }));
        let name = self.callee_name_source(call).map(|(n, _)| n).unwrap_or_else(|| ktrs_sema::name::Name::new("<operator>"));
        self.set_callee(call, Reference::ConeError { name, diagnostic: d, source });
    }

    /// `ConeUnresolvedNameError(Name.identifier(operation.operator))` replacing the callee of the
    /// chosen call of an indexed augmented assignment none of whose forms resolves.
    pub fn report_unresolved_augmented_operator(&mut self, call: ExprId, source: Source, operator: &'static str) {
        let name = ktrs_sema::name::Name::identifier(operator);
        let d = self.call_cone(&crate::calls::diagnostics::ConeCallDiagnostic::UnresolvedName { name, operator_token: None, receiver_type: None }, source, Some(source));
        self.set_callee(call, Reference::ConeError { name, diagnostic: d, source });
    }

    /// `FirOuterClassManager.outerType(type)`: the type of the outer instance of an inner class
    /// type (the containing class with the type arguments after the class's own ones).
    fn outer_type(&self, t: TypeId) -> Option<TypeId> {
        let class = t.class_id().and_then(|c| self.r.class_like(self.session, c))?;
        if matches!(class.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) && !self.r.is_inner(class) {
            return None;
        }
        let containing = self.r.containing_class(self.session, class)?;
        let own = self.r.own_type_parameter_count(class);
        let arguments: Vec<ktrs_sema::types::Projection> = t.type_arguments().iter().skip(own).copied().collect();
        Some(TypeId::class(containing.class_id(), arguments, false))
    }

    /// `FirCallResolver.resolveDelegatingConstructorCall` + completion.
    pub fn resolve_delegated_constructor_call(&mut self, id: ExprId) -> ExprId {
        let ExprKind::DelegatedConstructorCall { arguments, is_this, constructed_type, callee_source, .. } = self.kind(id).clone() else { unreachable!() };
        let r = self.xref(id);
        let lambdas: Vec<crate::dfa::host::DeclKey> = arguments
            .iter()
            .filter_map(|a| match self.kind(a.expr) {
                ExprKind::AnonymousFunction(d) => Some(self.dkey(*d)),
                _ => None,
            })
            .collect();
        self.with_dfa(|d, h| d.enter_call_arguments(h, r, false, &lambdas));
        let mut out = Vec::with_capacity(arguments.len());
        for a in arguments {
            let e = self.transform_expr(a.expr, ResolutionMode::CONTEXT_DEPENDENT);
            out.push(ktrs_sema::hir::Argument { expr: e, ..a });
        }
        self.set_raw_arguments(id, out);
        self.with_dfa(|d, h| d.exit_call_arguments(h));
        let class = self.context.containing_class_declarations.last().copied();
        if !is_this && self.arena.type_ref(constructed_type).ty.is_none() && matches!(self.arena.type_ref(constructed_type).kind, ktrs_sema::hir::TypeRefKind::Implicit) {
            self.select_implicit_superclass(id, constructed_type);
        }
        let constructed = if is_this {
            class.map(crate::member_scopes::default_type)
        } else {
            self.arena.type_ref(constructed_type).ty.or_else(|| self.resolve_type_ref_in_body(constructed_type)).filter(|t| !t.is_error()).map(|t| self.fully_expanded_type(t))
        };
        // `callInfoForDelegatingConstructorCall`: the arguments of the constructed type (for the
        // class's own type parameters) are the call's type arguments.
        let type_arguments: Rc<[crate::calls::call_info::TypeArgument]> = match constructed {
            Some(t) => {
                let own = t.class_id().and_then(|c| self.r.class_like(self.session, c)).map_or(0, |c| self.r.own_type_parameter_count(c));
                t.type_arguments()
                    .iter()
                    .take(own)
                    .map(|a| match a.type_or_none() {
                        Some(ty) => crate::calls::call_info::TypeArgument::Type { ty, variance: ktrs_sema::types::Variance::Invariant, source: Source::NONE },
                        None => crate::calls::call_info::TypeArgument::Star { source: Source::NONE },
                    })
                    .collect()
            }
            None => Rc::new([]),
        };
        let init = CallInfoInit {
            call_site: CallSite::DelegatedConstructorCall { expr: r },
            call_kind: CallKind::DelegatingConstructorCall,
            name: ktrs_sema::name::Name::new("<init>"),
            explicit_receiver: None,
            arguments: self.call_arguments(id),
            type_arguments,
            resolution_mode: ResolutionMode::ContextIndependent,
            origin: CallOrigin::Regular,
            implicit_invoke_mode: ImplicitInvokeMode::None,
            is_used_as_get_class_receiver: false,
        };
        let reference = self.with_tower_data_mode(super::context::TowerDataMode::Regular, |this| {
            let outer_type = constructed.and_then(|t| this.outer_type(t));
            call_resolver::resolve_delegating_constructor_call(this, init, constructed, outer_type, callee_source, !is_this)
        });
        // Upstream moves the source after completion; here before the reference is stored,
        // because the diagnostics of the reference take the call's source when they are built.
        if let CandidateSymbol::Callable(constructor) = reference.candidate().symbol() {
            self.update_source_of_uninitialized_supertype_call(id, constructor);
        }
        self.store_named_reference(id, reference, Some(self.e(id).source));
        let unit = self.builtin_types().unit;
        let completed = self.complete_call(id, &ResolutionMode::ContextIndependent, false);
        self.set_ty(completed, unit);
        self.analyze_remaining_lambda_arguments(completed);
        // `exitDelegatedConstructorCall(result, data.forceFullCompletion)`: the call is resolved
        // in `ContextIndependent` mode by its declaration transformer.
        let cr = self.xref(completed);
        self.with_dfa(|d, h| d.exit_delegated_constructor_call(h, cr, true));
        completed
    }

    /// The explicit super type refs of the class being resolved (the innermost class container)
    /// with their resolved types, and the class's source.
    fn containing_class_super_type_refs(&self) -> Option<(Source, Vec<(Source, TypeId)>)> {
        let (symbol, key) = self.context.containers.iter().rev().find_map(|c| match c {
            super::context::Container::Class { symbol, decl, .. } => Some((*symbol, *decl)),
            _ => None,
        })?;
        let decl = match key.body {
            None => self.file.decl(key.decl),
            Some(b) if Some(b) == self.body_id => &self.arena.decls[key.decl.idx()],
            Some(_) => return None,
        };
        let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &decl.kind else { return None };
        let types = symbol.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len())?;
        let refs = k
            .super_types
            .iter()
            .zip(types.iter())
            .map(|(&r, &t)| {
                let source = match key.body {
                    None => self.file.type_ref(r).source,
                    Some(_) => self.arena.type_ref(r).source,
                };
                (source, t)
            })
            .collect();
        Some((decl.source, refs))
    }

    /// `transformDelegatedConstructorCall`, `isSuper && constructedTypeRef is FirImplicitTypeRef`:
    /// the constructed type of a super call without a super type call entry is the first
    /// supertype that is a class (not an interface, enum, annotation class or object), else
    /// `Any`. The constructed type ref takes the type and the source of that super type ref.
    fn select_implicit_superclass(&mut self, call: ExprId, constructed_type: ktrs_sema::hir::TypeRefId) {
        use ktrs_sema::hir::{ClassKind, Desugaring, SrcKind, TypeRefKind};
        use ktrs_sema::symbols::status_flags as sf;
        // `isCallToDelegatedConstructorWithoutArguments`
        let without_arguments = self.e(call).source.kind == SrcKind::Desugared(Desugaring::DelegatingConstructorCall);
        let refs = self.containing_class_super_type_refs().map(|(_, refs)| refs).unwrap_or_default();
        let selected = refs.into_iter().find(|&(_, t)| {
            if t.is_error() {
                return false;
            }
            // `extractSuperTypeDeclaration`: the regular class of the type, through type aliases.
            let Some(class) = self.fully_expanded_type(t).class_id().and_then(|c| self.r.class_like(self.session, c)) else { return false };
            let is_external_constructor_without_arguments = without_arguments && self.r.class_status(class).has(sf::EXTERNAL);
            self.r.class_kind(class) == Some(ClassKind::Class) && !is_external_constructor_without_arguments
        });
        let any = self.builtin_types().any;
        let tr = &mut self.arena.type_refs[constructed_type.idx()];
        match selected {
            Some((source, t)) => {
                tr.ty = Some(t);
                tr.source = source;
            }
            None => {
                // `session.builtinTypes.anyType` (`FirImplicitAnyTypeRef`).
                tr.kind = TypeRefKind::ImplicitBuiltin(any.class_id().expect("Any"));
                tr.source = Source::NONE;
                tr.ty = Some(any);
            }
        }
    }

    /// "Update source of delegated constructor call when supertype isn't initialized": the
    /// implicit super call of a primary constructor has the whole class as (fake) source; it
    /// moves to the super type ref whose type is the return type of the called constructor.
    fn update_source_of_uninitialized_supertype_call(&mut self, call: ExprId, constructor: CallableSymbol) {
        use ktrs_sema::hir::{Desugaring, SrcKind};
        let source = self.e(call).source;
        let SrcKind::Desugared(_) = source.kind else { return };
        let containing_constructor = self.context.containers.iter().rev().find_map(|c| match c {
            super::context::Container::Callable { decl, kind: super::context::CallableContainerKind::Constructor, .. } => Some(*decl),
            _ => None,
        });
        let is_primary = containing_constructor.is_some_and(|key| {
            let decl = match key.body {
                None => self.file.decl(key.decl),
                Some(_) => &self.arena.decls[key.decl.idx()],
            };
            matches!(&decl.kind, DeclKind::Constructor(c) if c.is_primary)
        });
        if !is_primary {
            return;
        }
        let Some((class_source, refs)) = self.containing_class_super_type_refs() else { return };
        if source.node != class_source.node {
            return;
        }
        let Some(return_type) = constructor.data().return_type.get().copied() else { return };
        if let Some((super_source, _)) = refs.into_iter().find(|&(_, t)| t == return_type) {
            if super_source.is_real() {
                self.arena.exprs[call.idx()].source = super_source.with_kind(Desugaring::DelegatingConstructorCall);
            }
        }
    }

    /// `transformAnnotationCall` (`useArrayLiteralResolution()`:
    /// `transformAnnotationCallPreCollectionLiterals`): the arguments are resolved with the types of
    /// the parameters they map to, the call against the primary constructor of the annotation
    /// class (`FirCallResolver.resolveAnnotationCall`), then completed; the argument mapping is
    /// written to `resolved`. `id` is in the current arena with its arguments; an annotation type
    /// that is not resolved to a class only gets its arguments resolved (its error is reported
    /// on the type: `ConeUnreportedDuplicateDiagnostic`).
    pub fn resolve_and_complete_annotation_call(&mut self, id: ExprId, ty: TypeId) -> ExprId {
        let ExprKind::AnnotationCall { arguments, callee, callee_source, type_arguments, .. } = self.kind(id).clone() else { unreachable!() };
        let class = ty.class_id().filter(|_| !ty.is_error()).and_then(|c| self.r.class_like(self.session, c));
        // `CollectionLiterals` (2.7) is not ported: its path (arguments in dependent mode,
        // collection literals as postponed `ConeCollectionLiteralAtom`s) is approximated by the
        // `useArrayLiteralResolution()` one, except that a call with a collection literal
        // argument only gets its arguments resolved.
        let collection_literals = self.supports(ktrs_sema::typesystem::LanguageFeature::CollectionLiterals);
        let class = class.filter(|_| !(collection_literals && arguments.iter().any(|a| matches!(self.kind(a.expr), ExprKind::CollectionLiteral { .. }))));
        let Some(class) = class else {
            let exprs: Vec<ExprId> = arguments.iter().map(|a| a.expr).collect();
            let transformed = self.transform_annotation_call_arguments(&exprs);
            let out = arguments.into_iter().zip(transformed).map(|(a, e)| ktrs_sema::hir::Argument { expr: e, ..a }).collect();
            self.set_raw_arguments(id, out);
            // A class type whose class the session cannot see (a type alias to a class of a
            // missing dependency): `ConeIllegalAnnotationError`. An error type keeps its error on
            // the type (`ConeUnreportedDuplicateDiagnostic`).
            let missing_class = !ty.is_error() && matches!(ty.kind(), ktrs_sema::types::TypeKind::Class { class, .. } if self.r.class_like(self.session, *class).is_none());
            if missing_class {
                if let ExprKind::AnnotationCall { resolved, .. } = &mut self.e_mut(id).kind {
                    *resolved = Some(Box::new(ktrs_sema::hir::ResolvedAnnotation { callee: Reference::Named { name: callee, source: callee_source }, argument_mapping: Vec::new(), ty }));
                }
                let init = self.annotation_call_info(id, callee, &type_arguments);
                let reference = call_resolver::illegal_annotation_reference(self, init, callee_source);
                self.store_named_reference(id, reference, Some(self.e(id).source));
            }
            return id;
        };
        if let ExprKind::AnnotationCall { resolved, .. } = &mut self.e_mut(id).kind {
            *resolved = Some(Box::new(ktrs_sema::hir::ResolvedAnnotation { callee: Reference::Named { name: callee, source: callee_source }, argument_mapping: Vec::new(), ty }));
        }
        let annotation_class = call_resolver::annotation_class_of(&*self, class);
        self.with_dfa(|d, h| d.enter_annotation(h));
        let constructor = annotation_class.and_then(|c| call_resolver::annotation_constructor(&*self, c));
        // `transformAnnotationCallArgumentsPreCollectionLiterals` (or `transformCallArguments` in
        // dependent mode).
        let modes = self.annotation_call_argument_modes(id, constructor);
        let out: Vec<ktrs_sema::hir::Argument> = arguments.iter().zip(modes).map(|(a, mode)| ktrs_sema::hir::Argument { expr: self.transform_expr(a.expr, mode), ..a.clone() }).collect();
        self.set_raw_arguments(id, out);
        let init = self.annotation_call_info(id, callee, &type_arguments);
        let reference = call_resolver::resolve_annotation_call(self, init, Some(class), callee_source);
        self.with_dfa(|d, h| d.exit_annotation(h));
        self.store_named_reference(id, reference, Some(self.e(id).source));
        let completed = self.complete_call(id, &ResolutionMode::ContextIndependent, false);
        self.set_ty(completed, ty);
        completed
    }

    /// The modes of `transformAnnotationCallArgumentsPreCollectionLiterals`: an argument of a call
    /// of an annotation constructor (the annotation call or a nested call like `@Foo(Bar())`) is
    /// resolved with the type of the parameter it maps to, so that array literals get their
    /// expected type.
    fn annotation_call_argument_modes(&mut self, id: ExprId, constructor: Option<CallableSymbol>) -> Vec<ResolutionMode> {
        let arguments = self.raw_arguments_of(id).unwrap_or_default();
        match constructor {
            Some(constructor) if !arguments.is_empty() => {
                let atoms: Vec<crate::calls::atoms::AtomRef> = self.call_arguments(id).iter().map(|a| crate::calls::atoms::create_raw_atom(&*self, a)).collect();
                let mapping = crate::calls::stages::arguments_mapper::map_arguments(&*self, &atoms, constructor, None, false, false);
                let signature = crate::calls::symbol_utils::signature(constructor);
                let by_argument = mapping.to_argument_to_parameter_mapping();
                atoms
                    .iter()
                    .zip(&arguments)
                    .map(|(atom, a)| {
                        let parameter = by_argument.iter().find(|(x, _)| Rc::ptr_eq(x, atom)).map(|(_, p)| *p);
                        let is_vararg = parameter.is_some_and(|p| {
                            mapping.parameter_to_call_argument_map.iter().any(|(q, r)| *q == p && matches!(r, crate::calls::stages::arguments_mapper::ResolvedCallArgument::VarargArgument(_)))
                        });
                        let wrapped = !matches!(a.kind, ArgumentKind::Positional | ArgumentKind::TrailingLambda);
                        let parameter_type = parameter.map(|p| {
                            let v = p.get(signature);
                            match v.vararg_element {
                                Some(element) if is_vararg && !wrapped => element,
                                _ => v.ty,
                            }
                        });
                        match parameter_type {
                            Some(t) => ResolutionMode::WithExpected(crate::calls::WithExpectedType {
                                force_full_completion: false,
                                array_literal_position: Some(crate::calls::ArrayLiteralPosition::AnnotationArgument),
                                ..match ResolutionMode::with_expected_type(t) {
                                    ResolutionMode::WithExpected(w) => w,
                                    _ => unreachable!(),
                                }
                            }),
                            None => ResolutionMode::CONTEXT_DEPENDENT,
                        }
                    })
                    .collect()
            }
            _ => vec![ResolutionMode::CONTEXT_DEPENDENT; arguments.len()],
        }
    }

    /// `transformCallArgumentsInsideAnnotationContext`: a nested call of an annotation
    /// constructor is treated like an annotation call; another call (`arrayOf`) hands the element
    /// type of the expected array type to its arguments (`@Foo(arrayOf(Bar([1])))`).
    pub fn transform_call_arguments_inside_annotation_context(&mut self, id: ExprId, w: &crate::calls::WithExpectedType) {
        let expected = self.fully_expanded_type(w.expected_type);
        let class = expected.class_id().filter(|_| !expected.is_error()).and_then(|c| self.r.class_like(self.session, c));
        let annotation_class = class.and_then(|c| call_resolver::annotation_class_of(&*self, c));
        let Some(annotation_class) = annotation_class else {
            let mode = match crate::body::implicit::array_element_type(self, w.expected_type) {
                Some(element) => ResolutionMode::WithExpected(crate::calls::WithExpectedType { expected_type: element, ..w.clone() }),
                None => ResolutionMode::CONTEXT_DEPENDENT,
            };
            self.transform_call_arguments(id, mode);
            return;
        };
        let constructor = call_resolver::annotation_constructor(&*self, annotation_class);
        let modes = self.annotation_call_argument_modes(id, constructor);
        let arguments = self.raw_arguments_of(id).unwrap_or_default();
        let mut out = Vec::with_capacity(arguments.len());
        for (a, mode) in arguments.into_iter().zip(modes) {
            if a.kind == ArgumentKind::TrailingLambda {
                self.trailing_lambdas.insert((self.body_id, a.expr));
            }
            let e = self.transform_expr(a.expr, mode);
            out.push(ktrs_sema::hir::Argument { expr: e, ..a });
        }
        self.set_raw_arguments(id, out);
    }

    /// `toCallInfo(annotation, reference)` of `FirCallResolver`.
    fn annotation_call_info(&self, id: ExprId, callee: ktrs_sema::name::Name, type_arguments: &[TypeProjectionRef]) -> CallInfoInit {
        let r = self.xref(id);
        let type_arguments: Rc<[TypeArgument]> = type_arguments
            .iter()
            .map(|a| match *a {
                TypeProjectionRef::Star(s) => TypeArgument::Star { source: s },
                TypeProjectionRef::Placeholder(s) => TypeArgument::Placeholder { source: s },
                TypeProjectionRef::Invariant(t, s) | TypeProjectionRef::In(t, s) | TypeProjectionRef::Out(t, s) => TypeArgument::Type {
                    ty: self.arena.type_ref(t).ty.unwrap_or_else(|| TypeId::error(ErrorKind::Other("type argument".into()))),
                    variance: projection_ref_variance(&a),
                    source: s,
                },
            })
            .collect();
        CallInfoInit {
            call_site: CallSite::AnnotationCall { expr: r },
            call_kind: CallKind::Function,
            name: callee,
            explicit_receiver: None,
            arguments: self.call_arguments(id),
            type_arguments,
            resolution_mode: ResolutionMode::ContextIndependent,
            origin: CallOrigin::Regular,
            implicit_invoke_mode: ImplicitInvokeMode::None,
            is_used_as_get_class_receiver: false,
        }
    }

    /// The arguments of an annotation call (`transformAnnotationCall`): resolved in dependent
    /// mode inside the annotation call's fake graph, then completed with the annotation call
    /// (`completeCall(result, ContextIndependent)`; parameter types are not used as expected
    /// types: annotation calls are not resolved against the constructor).
    pub fn transform_annotation_call_arguments(&mut self, arguments: &[ExprId]) -> Vec<ExprId> {
        self.transform_arguments_of_fake_call(arguments, ResolutionMode::CONTEXT_DEPENDENT)
    }

    /// Arguments of a call that is never evaluated (annotation calls): a fake graph
    /// (`enterFakeExpression`) with its own argument level; the arguments are completed in
    /// independent mode.
    pub fn transform_arguments_of_fake_call(&mut self, arguments: &[ExprId], mode: ResolutionMode) -> Vec<ExprId> {
        let Some(&first) = arguments.first() else { return Vec::new() };
        self.with_dfa(|d, h| d.enter_annotation_call(h));
        // `enterCallArguments(annotationCall, arguments)` (not a function call: the call node is
        // only the identity of the lambda split node).
        let lambdas: Vec<crate::dfa::host::DeclKey> = arguments
            .iter()
            .filter_map(|a| match self.kind(*a) {
                ExprKind::AnonymousFunction(d) => Some(self.dkey(*d)),
                _ => None,
            })
            .collect();
        let call = self.xref(first);
        self.with_dfa(|d, h| d.enter_call_arguments(h, call, false, &lambdas));
        let out: Vec<ExprId> = arguments.iter().map(|a| self.transform_expr(*a, mode.clone())).collect();
        self.with_dfa(|d, h| d.exit_call_arguments(h));
        for &e in &out {
            let e = self.complete_call(e, &ResolutionMode::ContextIndependent, false);
            self.analyze_remaining_lambda_arguments(e);
        }
        self.with_dfa(|d, h| d.exit_annotation_call(h));
        out
    }

    /// The type of an unqualified `super` with several supertypes (`transformSuperReceiver`):
    /// the single supertype `findTypesForSuperCandidates` (SuperCalls.kt) selects by the
    /// members named like the containing call, an error type otherwise.
    pub fn find_type_for_super_candidates(&mut self, super_types: &[TypeId], containing_call: ExprId, super_type_ref: ktrs_sema::hir::TypeRefId, super_source: Source) -> TypeId {
        let types = self.find_types_for_super_candidates(super_types, containing_call);
        match types.as_slice() {
            // Errors on the callee are reported (`ConeUnreportedDuplicateDiagnostic`).
            [] => TypeId::error(ErrorKind::Other("Unresolved super method".into())),
            [single] => {
                // `toFirResolvedTypeRef(super source)`: an unresolved supertype becomes an error
                // type ref on `super`, reported there (`class C : Unresolved { super.f() }`).
                if let ktrs_sema::types::TypeKind::Error { kind, .. } = single.kind() {
                    if let ErrorKind::UnresolvedType(q) = kind.as_ref() {
                        let unresolved = crate::calls::diagnostics::ConeCallDiagnostic::UnresolvedName { name: ktrs_sema::name::Name::new(q), operator_token: None, receiver_type: None };
                        let id = self.call_cone(&unresolved, super_source, None);
                        // A `ConeUnresolvedTypeQualifierError`, not a `ConeUnresolvedNameError`:
                        // the call on `super` is still reported (`cannotBeResolved`).
                        if let ConeDiagnostic::Call(c) = &mut self.cone_diagnostics[id.idx()] {
                            c.is_unresolved_name = false;
                        }
                        self.arena.type_refs[super_type_ref.idx()].source = super_source;
                        self.body_type_ref_errors.push((super_type_ref, id));
                    }
                }
                *single
            }
            _ => {
                let d = ConeDiagnostic::AmbiguousSuper(types);
                let t = self.error_type(&d);
                let id = self.cone(d);
                // The error type ref replacing the implicit one has the source of `super`.
                self.arena.type_refs[super_type_ref.idx()].source = super_source;
                self.body_type_ref_errors.push((super_type_ref, id));
                t
            }
        }
    }

    /// `findTypesForSuperCandidates`.
    fn find_types_for_super_candidates(&mut self, super_types: &[TypeId], containing_call: ExprId) -> Vec<TypeId> {
        // The callee of the containing call is not resolved yet.
        let callee_name = |r: &Reference| match r {
            Reference::Named { name, .. } => Some(*name),
            _ => None,
        };
        let (name, call_arguments) = match self.kind(containing_call) {
            ExprKind::Call { callee, arguments, .. } => (callee_name(callee), Some(arguments.len())),
            ExprKind::QualifiedAccess { callee, .. } => (callee_name(callee), None),
            _ => (None, None),
        };
        // `isCallingMethodOfAny`: `ARITY_OF_METHODS_OF_ANY[name] == arguments.size`.
        let is_method_of_any = match (name.map(|n| n.as_str()), call_arguments) {
            (Some("hashCode" | "toString"), Some(0)) | (Some("equals"), Some(1)) => true,
            _ => false,
        };
        if super_types.len() <= 1 && !is_method_of_any {
            return super_types.to_vec();
        }
        let Some(name) = name else { return Vec::new() };
        let ss = self.phase.call_session(self.session).scope_session;
        let members = |t: TypeId, functions: bool, properties: bool| -> Vec<CallableSymbol> {
            let mut out = Vec::new();
            if let Some(scope) = ss.type_scope(t, crate::member_scopes::copy_type::CallableCopyTypeCalculator::DoNothing) {
                if functions {
                    scope.process_functions_by_name(name, &mut |s| out.push(s));
                }
                if properties {
                    scope.process_properties_by_name(name, &mut |s| out.push(s));
                }
            }
            out
        };
        match call_arguments {
            Some(_) if is_method_of_any => {
                // `resolveSupertypesForMethodOfAny`.
                let found = self.resolve_supertypes_by_members(super_types, false, |t| members(t, true, false));
                if found.is_empty() {
                    vec![self.ctx.any_type()]
                } else {
                    found
                }
            }
            // `resolveSupertypesByCalleeName`.
            Some(_) => self.resolve_supertypes_by_members(super_types, true, |t| members(t, true, true)),
            // `resolveSupertypesByPropertyName`.
            None => self.resolve_supertypes_by_members(super_types, true, |t| members(t, false, true)),
        }
    }

    /// `resolveSupertypesByMembers`.
    fn resolve_supertypes_by_members(&self, super_types: &[TypeId], allow_non_concrete_interface_members: bool, get_members: impl Fn(TypeId) -> Vec<CallableSymbol>) -> Vec<TypeId> {
        let any = ktrs_sema::standard::standard_class_ids().any;
        let mut concrete = Vec::new();
        let mut non_concrete = Vec::new();
        for &t in super_types {
            let members = get_members(t);
            if members.is_empty() {
                continue;
            }
            if members.iter().any(|m| self.is_concrete_super_member(t, *m)) {
                concrete.push(t);
            } else if members.iter().any(|m| m.data().dispatch_class.is_some_and(|c| c != any)) {
                non_concrete.push(t);
            }
        }
        concrete.retain(|c| !non_concrete.iter().any(|n| ktrs_sema::typesystem::checker::AbstractTypeChecker::is_subtype_of_ctx(self.ctx, *n, *c, false)));
        if !concrete.is_empty() {
            concrete
        } else if allow_non_concrete_interface_members {
            non_concrete
        } else {
            // Objects and enum classes cannot be inherited / have specific `equals`/`hashCode`.
            non_concrete.into_iter().filter(|t| self.regular_class_of_super_type(*t).is_some_and(|c| self.r.class_kind(c) == Some(ktrs_sema::hir::ClassKind::Class))).collect()
        }
    }

    /// `toRegularClassSymbol()` of a supertype.
    fn regular_class_of_super_type(&self, t: TypeId) -> Option<ClassSymbol> {
        let c = self.r.class_like(self.session, self.fully_expanded_type(t).class_id()?)?;
        self.r.class_kind(c).map(|_| c)
    }

    /// `isConcreteMember`: not abstract, and not a member of `Any` seen through an interface.
    fn is_concrete_super_member(&self, super_type: TypeId, member: CallableSymbol) -> bool {
        if crate::calls::symbol_utils::status(member).modality == ktrs_sema::hir::Modality::Abstract {
            return false;
        }
        let Some(class) = self.regular_class_of_super_type(super_type) else { return true };
        if self.r.class_kind(class) != Some(ktrs_sema::hir::ClassKind::Interface) {
            return true;
        }
        crate::member_scopes::unwrap_fake_overrides(member).data().dispatch_class != Some(ktrs_sema::standard::standard_class_ids().any)
    }



    /// `ImplicitValue.computeExpression()`: an implicit `this` receiver expression, or an
    /// inaccessible receiver expression for an inaccessible receiver.
    pub fn implicit_receiver_expression_of(&mut self, v: &ImplicitValueRef) -> ExprId {
        if let crate::tower_data::ImplicitValueKind::Inaccessible(kind) = v.kind {
            let bound = super::expressions::this_owner(v.bound_symbol);
            let e = self.alloc(Source::NONE, ExprKind::InaccessibleReceiver { bound, kind }, Some(v.ty()));
            self.implicit_values_of.insert(self.xref(e), v.clone());
            return e;
        }
        let bound = Some(super::expressions::this_owner(v.bound_symbol));
        let callee = Reference::BoundThis(Box::new(ktrs_sema::hir::BoundThis { label: None, bound, is_implicit: true, diagnostic: None, source: v.source }));
        let e = self.alloc(Source::NONE, ExprKind::QualifiedAccess { callee, explicit_receiver: None, type_arguments: Vec::new().into(), resolved: None }, Some(v.ty()));
        self.implicit_values_of.insert(self.xref(e), v.clone());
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
            // `FirFunctionCall` (a `FirComponentCall` is one).
            ExprKind::Call { .. } | ExprKind::ComponentCall { .. } => {}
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
        self.apply_smartcast_info(id, None)
    }

    /// `components.transformExpressionUsingSmartcastInfo` (ResolveUtils.kt): the smart cast
    /// type of `id` at the current smart cast position, without a CFG node for it; `extra_upper`
    /// is added to the upper types of its statement.
    fn apply_smartcast_info(&mut self, id: ExprId, extra_upper: Option<TypeId>) -> ExprId {
        let r = self.xref(id);
        let Some(st) = self.dfa.get_type_using_smartcast_info_with_upper_type(&*self, r, extra_upper) else { return id };
        let Some(original_with_aliases) = self.ty(id) else { return id };
        let original = self.fully_expanded_type(original_with_aliases);
        if st.upper_types_stability == ktrs_sema::hir::SmartcastStability::PropertyWithGetter {
            // `expression.calleeReference.symbol`: the candidate's symbol while the access is not
            // completed (a generic property passed as an argument).
            let symbol = match self.callee_of(id) {
                Some(Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. }) => Some(*c),
                Some(Reference::WithCandidate { candidate, .. }) => self.calls.candidates.get(candidate.0 as usize).and_then(|c| c.symbol().callable()),
                _ => None,
            };
            if let Some(c) = symbol {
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

    /// The last statement of a block as an expression (`FirBlock.lastExpression`).
    pub fn last_expression(&self, block: ExprId) -> Option<ExprId> {
        match self.kind(block) {
            ExprKind::Block { statements } => match statements.last() {
                // `FirBlock.lastExpression`: `statements.lastOrNull() as? FirExpression`.
                Some(Stmt::Expr(e)) if self.is_fir_expression(*e) => Some(*e),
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

    fn callee_source_of_call_with(&self, call_site: ExprRef, type_parameter: ktrs_sema::types::TypeParamId) -> Option<Source> {
        let (body, root) = self.deref_xref(call_site);
        let mut stack = vec![(body, root)];
        while let Some((body, e)) = stack.pop() {
            let Some(arena) = self.arena_of(body) else { continue };
            let kind = &arena.expr(e).kind;
            let callee = match kind {
                ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } | ExprKind::ComponentCall { callee, .. } => Some(callee),
                _ => None,
            };
            let resolved = match callee {
                Some(Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), source, .. }) => Some((*c, *source)),
                Some(Reference::ResolvedError(r)) => r.symbol.callable().map(|c| (c, r.source)),
                // Not written yet: the callees of an outer call's arguments are written after it.
                Some(Reference::WithCandidate { candidate, source, .. }) => self.calls.candidates.get(candidate.0 as usize).and_then(|c| c.symbol().callable()).map(|c| (c, *source)),
                _ => None,
            };
            if let Some((symbol, source)) = resolved {
                if symbol.data().type_parameters.contains(&type_parameter) {
                    return Some(source);
                }
            }
            let mut children = Vec::new();
            if let ExprKind::AnonymousFunction(d) = kind {
                if let DeclKind::AnonymousFunction(f) = &arena.decls[d.idx()].kind {
                    if let Some(code) = f.body {
                        children.push((Some(code.body), code.root));
                    }
                }
            }
            super::model::for_each_child(kind, &mut |c| children.push((body, c)));
            stack.extend(children.into_iter().rev());
        }
        None
    }

    fn expr_kind(&self, r: ExprRef) -> crate::calls::ExprKind {
        use crate::calls::ExprKind as K;
        let (body, e) = self.deref_xref(r);
        let arena = self.arena_of(body).expect("live expression arena");
        let xref = |e| self.xref_in(body, e);
        if let Some(q) = self.calls.qualifiers.get(&r) {
            return K::ResolvedQualifier(q.clone());
        }
        match &arena.expr(e).kind {
            // A lambda resolved as a top-level lambda (`resolveAnonymousFunctionExpressionWithSyntheticOuterCall`,
            // e.g. a `when` branch) is an argument with its type.
            ExprKind::AnonymousFunction(d) if self.analyzed_lambdas.contains(&(body, *d)) => {
                K::Other { candidate: None }
            }
            ExprKind::AnonymousFunction(d) => {
                let DeclKind::AnonymousFunction(f) = &arena.decls[d.idx()].kind else { unreachable!() };
                let ty = |t: ktrs_sema::hir::TypeRefId| arena.type_ref(t).ty;
                let value_parameter_types = f
                    .value_parameters
                    .iter()
                    .map(|p| match &arena.decls[p.idx()].kind {
                        DeclKind::ValueParameter(vp) => ty(vp.type_ref),
                        _ => None,
                    })
                    .collect();
                K::AnonymousFunction(Rc::new(AnonymousFunctionInfo {
                    expr: r,
                    source: arena.expr(e).source,
                    is_lambda: f.is_lambda,
                    has_explicit_parameter_list: f.has_explicit_parameter_list,
                    is_trailing_lambda: self.trailing_lambdas.contains(&(body, e)),
                    value_parameter_types,
                    value_parameter_names: f.value_parameters.iter().map(|p| arena.decls[p.idx()].name).collect(),
                    receiver_type: f.receiver.as_ref().and_then(|rp| ty(rp.type_ref)).filter(|_| !f.is_lambda),
                    context_parameter_types: f.context_parameters.iter().filter_map(|p| match &arena.decls[p.idx()].kind {
                        DeclKind::ValueParameter(vp) => ty(vp.type_ref),
                        _ => None,
                    }).collect(),
                    return_type: if f.is_lambda { None } else { ty(f.return_type) },
                    is_suspend: arena.decls[d.idx()].modifiers.has(ktrs_sema::hir::Modifiers::SUSPEND),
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
                    explicit_receiver: explicit_receiver.map(|x| xref(x)),
                    has_question_mark_at_lhs: *has_question_mark_at_lhs,
                    has_resolved_type: arena.expr(e).ty.is_some(),
                }))
            }
            ExprKind::SafeCall { selector, .. } => {
                let mut selector = *selector;
                while let ExprKind::SmartCast { original, .. } = &arena.expr(selector).kind {
                    selector = *original;
                }
                K::SafeCall { selector: Some(xref(selector)) }
            }
            ExprKind::Block { statements } => {
                let last = statements.last().and_then(|s| match s {
                    Stmt::Expr(e) if !matches!(arena.expr(*e).kind, ExprKind::Assignment { .. } | ExprKind::While { .. } | ExprKind::DoWhile { .. }) => Some(xref(*e)),
                    _ => None,
                });
                K::Block { last_expression: last }
            }
            ExprKind::Error { expression, .. } => K::ErrorExpression { expression: expression.map(|x| xref(x)) },
            ExprKind::QualifiedErrorAccess { selector, .. } => K::QualifiedErrorAccess { selector: xref(*selector) },
            // An array literal of an annotation is its `arrayOf` call (`generateSyntheticArrayOfCall`),
            // completed with the annotation call it is an argument of.
            ExprKind::CollectionLiteral { .. } => match self.calls.candidate_of.get(&r) {
                Some(candidate) => K::Other { candidate: Some(candidate.clone()) },
                None => K::CollectionLiteral,
            },
            ExprKind::SmartCast { original, smartcast_type, smartcast_type_without_nullable_nothing, stability, .. } => {
                let mut unwrapped = *original;
                while let ExprKind::SmartCast { original, .. } = &arena.expr(unwrapped).kind {
                    unwrapped = *original;
                }
                let callee_name = match &arena.expr(unwrapped).kind {
                    ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } => match callee {
                        Reference::Named { name, .. } | Reference::ResolvedNamed { name, .. } | Reference::ConeError { name, .. } | Reference::WithCandidate { name, .. } => Some(name.as_str()),
                        Reference::ResolvedError(e) => Some(e.name.as_str()),
                        Reference::This { .. } | Reference::BoundThis(_) | Reference::ImplicitThis(_) => Some("this"),
                        _ => None,
                    },
                    _ => None,
                };
                K::SmartCast {
                    original: xref(*original),
                    is_stable: *stability == ktrs_sema::hir::SmartcastStability::StableValue,
                    smartcast_type: *smartcast_type,
                    smartcast_type_without_nullable_nothing: *smartcast_type_without_nullable_nothing,
                    stability: *stability,
                    callee_name,
                }
            }
            ExprKind::CheckNotNull { argument } => K::CheckNotNull { argument: xref(*argument), candidate: self.calls.candidate_of.get(&r).cloned() },
            ExprKind::CheckedSafeCallSubject { original_receiver } => K::CheckedSafeCallSubject { original_receiver: xref(*original_receiver) },
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(t), .. } => {
                K::ThisReceiver { implicit_value: self.implicit_values_of.get(&r).cloned(), is_implicit: t.is_implicit, bound: t.bound }
            }
            ExprKind::QualifiedAccess { callee: Reference::This { .. }, .. } => K::ThisReceiver { implicit_value: None, is_implicit: false, bound: None },
            ExprKind::InaccessibleReceiver { bound, .. } => K::ThisReceiver { implicit_value: self.implicit_values_of.get(&r).cloned(), is_implicit: true, bound: Some(*bound) },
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
        let e = self.expr_of(r).expect("live expression during completion");
        e.ty.unwrap_or_else(|| TypeId::error(ErrorKind::Other(format!("unresolved expression {:?}", e.kind).into())))
    }

    fn expr_source(&self, r: ExprRef) -> Source {
        self.expr_of(r).expect("live expression").source
    }

    fn is_trailing_lambda_on_new_line(&self, r: ExprRef) -> bool {
        let (body, e) = self.deref_xref(r);
        let Some(arena) = self.arena_of(body) else { return false };
        let Some(ExprKind::AnonymousFunction(d)) = arena.exprs.get(e.idx()).map(|x| &x.kind) else { return false };
        matches!(&arena.decls[d.idx()].kind, DeclKind::AnonymousFunction(f) if f.is_trailing_lambda_on_new_line)
    }

    fn anonymous_function_value_parameters(&self, r: ExprRef) -> Option<Vec<(Option<TypeId>, Source)>> {
        let (body, e) = self.deref_xref(r);
        let arena = self.arena_of(body)?;
        let ExprKind::AnonymousFunction(d) = &arena.exprs.get(e.idx())?.kind else { return None };
        let DeclKind::AnonymousFunction(f) = &arena.decls[d.idx()].kind else { return None };
        Some(
            f.value_parameters
                .iter()
                .map(|p| {
                    let parameter = &arena.decls[p.idx()];
                    let declared = match &parameter.kind {
                        DeclKind::ValueParameter(vp) if !matches!(arena.type_ref(vp.type_ref).kind, ktrs_sema::hir::TypeRefKind::Implicit) => arena.type_ref(vp.type_ref).ty,
                        _ => None,
                    };
                    (declared, parameter.source)
                })
                .collect(),
        )
    }

    fn is_implicit_unit_of_bare_return(&self, r: ExprRef) -> bool {
        let e = self.expr_of(r).expect("live expression");
        matches!(e.kind, ExprKind::Unit) && matches!(e.source.kind, ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::ImplicitUnitReturn))
    }

    fn is_implicit_unit_for_empty_lambda(&self, r: ExprRef) -> bool {
        let e = self.expr_of(r).expect("live expression");
        matches!(e.source.kind, ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::ImplicitUnitForEmptyLambda))
    }

    fn return_type(&self, symbol: CallableSymbol) -> TypeId {
        super::implicit::return_type(self.phase, symbol)
    }

    fn prepare_return_type(&mut self, symbol: CallableSymbol) {
        self.jump_to_local_class_member(symbol);
    }

    fn with_callable_reference_tower_data_context(&mut self, e: ExprRef, f: &mut dyn FnMut(&mut dyn ResolutionHost)) {
        match self.context.callable_reference_contexts.get(&e).cloned() {
            Some(ctx) => self.with_tower_data_context(ctx, |this| f(this)),
            None => f(self),
        }
    }

    fn resolved_variable_of(&self, r: ExprRef) -> Option<CallableSymbol> {
        let (body, e) = self.deref_xref(r);
        let arena = self.arena_of(body).expect("live expression arena");
        let e = match &arena.expr(e).kind {
            ExprKind::SmartCast { original, .. } => *original,
            _ => e,
        };
        match &arena.expr(e).kind {
            ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. }, .. } => Some(*c),
            _ => None,
        }
    }

    fn data_flow_variable(&self, r: ExprRef) -> Option<crate::dfa::variables::DataFlowVariable> {
        self.dfa.get_or_create_variable(self, r)
    }

    fn inference_session(&self) -> Option<completion::InferenceSession> {
        self.inference_session.clone()
    }

    fn build_resolved_qualifier(&mut self, q: crate::calls::ResolvedQualifier) -> ExprRef {
        let error = match q.symbol {
            Some(symbol) if q.visibility_error => Some(self.cone(ConeDiagnostic::Call(CallDiagnostic {
                factory: "INVISIBLE_REFERENCE",
                args: crate::calls::diagnostics::invisible_reference_args(self.r, self.session, crate::checkers::context::Sym::Class(symbol)),
                positioning: crate::diagnostics::Positioning::Default,
                source: None,
                severity: crate::diagnostics::Severity::Error,
                is_unresolved_name: false,
                delegate: None,
                convention: None,
                default_diagnostics: Vec::new(),
                extra_diagnostics: Vec::new(),
            }))),
            Some(symbol) if q.nested_class_accessed_via_instance_reference.is_some() => Some(self.cone(ConeDiagnostic::Call(CallDiagnostic {
                factory: "NESTED_CLASS_ACCESSED_VIA_INSTANCE_REFERENCE",
                args: vec![crate::checkers::symbol_renderer::class_or_object_name_quoted(symbol)],
                positioning: crate::diagnostics::Positioning::Default,
                source: q.nested_class_accessed_via_instance_reference,
                severity: crate::diagnostics::Severity::Error,
                is_unresolved_name: false,
                delegate: None,
                convention: None,
                default_diagnostics: Vec::new(),
                extra_diagnostics: Vec::new(),
            }))),
            _ => None,
        };
        let class_id = q.relative_class_name.map(|rel| q.symbol.map(|s| s.class_id()).unwrap_or_else(|| ktrs_sema::name::ClassId::new(q.package, rel, false)));
        // FirQualifierWithTypeArgumentsChecker: `ConeTypeArgumentsForOuterClass` of a qualifier
        // whose class is not inner.
        let is_inner = q.symbol.is_some_and(|s| s.data().status.get().is_some_and(|status| status.has(ktrs_sema::symbols::status_flags::INNER)));
        let non_fatal_diagnostics = if q.type_arguments_for_outer_class && !is_inner {
            vec![self.cone(ConeDiagnostic::Call(CallDiagnostic {
                factory: "TYPE_ARGUMENTS_FOR_OUTER_CLASS_WHEN_NESTED_REFERENCED",
                args: Vec::new(),
                positioning: crate::diagnostics::Positioning::Default,
                source: None,
                severity: crate::diagnostics::Severity::Error,
                is_unresolved_name: false,
                delegate: None,
                convention: None,
                default_diagnostics: Vec::new(),
                extra_diagnostics: Vec::new(),
            }))]
        } else {
            Vec::new()
        };
        let node = ktrs_sema::hir::ResolvedQualifier {
            package: q.package,
            class_id,
            symbol: q.symbol,
            accessed_object: q.accessed_object_symbol,
            explicit_parent: q.explicit_parent.map(|p| self.expr_of_ref(p)),
            is_nullable_lhs_for_callable_reference: false,
            resolved_lhs_type_for_callable_reference: None,
            resolved_to_companion_object: q.resolved_to_companion_object,
            type_arguments: q.type_arguments.clone(),
            type_argument_refs: Default::default(),
            non_fatal_diagnostics,
            error,
        };
        let e = self.alloc(q.source, ExprKind::ResolvedQualifier(Box::new(node)), Some(q.resolved_type));
        let r = self.xref(e);
        self.calls.qualifiers.insert(r, Rc::new(q));
        r
    }

    fn mark_qualifier_not_used_as_expression(&mut self, r: ExprRef) {
        if let Some(q) = self.calls.qualifiers.get_mut(&r) {
            let q = Rc::make_mut(q);
            q.accessed_object_symbol = None;
            q.resolved_to_companion_object = false;
        }
        let e = self.expr_of_ref(r);
        if let ExprKind::ResolvedQualifier(q) = &mut self.e_mut(e).kind {
            q.accessed_object = None;
            q.resolved_to_companion_object = false;
        }
    }

    fn mark_qualifier_not_function_as_operator(&mut self, r: ExprRef, symbol: ktrs_sema::symbols::ClassSymbol) {
        let e = self.expr_of_ref(r);
        let d = self.cone(ConeDiagnostic::NotFunctionAsOperator(ktrs_sema::hir::ResolvedSymbol::Class(symbol)));
        if let ExprKind::ResolvedQualifier(q) = &mut self.e_mut(e).kind {
            q.non_fatal_diagnostics.push(d);
        }
    }

    fn mark_qualifier_resolved_to_companion_recently_fixed(&mut self, r: ExprRef) {
        let e = self.expr_of_ref(r);
        let ExprKind::ResolvedQualifier(q) = &self.e(e).kind else { return };
        let fixed = ConeDiagnostic::ResolvedToCompanionObjectWasRecentlyFixed;
        if q.non_fatal_diagnostics.iter().any(|d| matches!(self.cone_diagnostics[d.idx()], ConeDiagnostic::ResolvedToCompanionObjectWasRecentlyFixed)) {
            return;
        }
        let d = self.cone(fixed);
        if let ExprKind::ResolvedQualifier(q) = &mut self.e_mut(e).kind {
            q.non_fatal_diagnostics.push(d);
        }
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
        // `fakeSourceForImplicitInvokeCallReceiver`: the source of the call's callee reference
        // (`f` of `f()`), for the access and its reference.
        let call = self.expr_of_ref(request.call_site.expr());
        let callee_source = match self.callee_of(call) {
            Some(Reference::Named { source, .. } | Reference::WithCandidate { source, .. } | Reference::ResolvedNamed { source, .. } | Reference::ConeError { source, .. }) => *source,
            Some(Reference::ResolvedError(e)) => e.source,
            _ => self.e(call).source,
        };
        let source = callee_source.with_kind(ktrs_sema::hir::Desugaring::ImplicitInvokeCall);
        let access = self.alloc(
            source,
            ExprKind::QualifiedAccess { callee: Reference::Named { name, source }, explicit_receiver: explicit, type_arguments: Vec::new().into(), resolved: None },
            None,
        );
        let _ = symbol;
        self.store_named_reference(access, NamedReference::WithCandidate(c), None);
        let completed = self.complete_call(access, &ResolutionMode::RECEIVER_RESOLUTION, false);
        // No CFG node for the receiver (`dataFlowAnalyzer.getTypeUsingSmartcastInfo` without
        // `exitQualifiedAccessExpression`): the invoke may not be chosen, and the smart cast is
        // the one before the call's arguments (`x(run { x = null }, x)` with `x!!` before).
        // The type of an accessible explicit backing field is added to the statement, as
        // `processBackingFieldAccess` would for the CFG node.
        let field_type = crate::dfa::host::DfaHost::explicit_backing_field_type(&*self, self.xref(completed));
        let r = self.apply_smartcast_info(completed, field_type);
        Some(self.xref(r))
    }

    fn matching_parameter_function_type(&self, function: CallableSymbol) -> Option<TypeId> {
        self.matching_parameter_function_types.get(&function).copied()
    }

    fn callable_reference_analyzed(&mut self, reference: ExprRef, resolved_type: TypeId) {
        let (body, e) = self.deref_xref(reference);
        if body == self.body_id {
            self.set_ty(e, resolved_type);
        }
    }

    fn analyze_lambda(&mut self, request: completion::LambdaAnalysisRequest) -> completion::LambdaAnalysisResult {
        let e = self.expr_of_ref(request.lambda.expr);
        let ExprKind::AnonymousFunction(d) = self.kind(e).clone() else { unreachable!("lambda atom of a non-lambda") };
        let DeclKind::AnonymousFunction(f) = self.arena.decls[d.idx()].kind.clone() else { unreachable!() };
        // `lambda.matchingParameterFunctionType = lambdaAtom.expectedType`
        if let (Some(LocalSymbol::Callable(function)), Some(expected)) = (self.local_symbol(d), request.expected_type) {
            self.matching_parameter_function_types.insert(function, expected);
        }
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
        if f.context_parameters.is_empty() && !request.context_parameters.is_empty() {
            let contexts: Vec<(CallableSymbol, TypeId)> = request.context_parameters.iter().map(|t| (self.create_lambda_context_parameter(d, *t), *t)).collect();
            self.lambda_context_parameters.insert((self.body_id, d), contexts);
        }
        for (p, t) in f.context_parameters.iter().zip(&request.context_parameters) {
            if let Some(LocalSymbol::Callable(s)) = self.local_symbol(*p) {
                let _ = s.data().return_type.set(*t);
            }
        }
        // `ConeCannotInferReceiverParameterType`: the receiver type was still a type variable
        // when the lambda was analyzed (`approximateLambdaInputType`); the error type ref of the
        // receiver parameter has the lambda's source.
        let receiver_not_inferred = request.receiver_type.is_some_and(|t| match t.kind() {
            ktrs_sema::types::TypeKind::Error { kind, .. } => matches!(kind.as_ref(), ktrs_sema::types::ErrorKind::Other(reason) if **reason == *completion::CANNOT_INFER_RECEIVER_PARAMETER_TYPE),
            _ => false,
        });
        if receiver_not_inferred {
            let source = self.arena.decl(d).source;
            let diagnostic = crate::diagnostics::Diagnostic::error(self.file.id, source, crate::diagnostics::Positioning::Default, "CANNOT_INFER_RECEIVER_PARAMETER_TYPE", Vec::new());
            if !self.diagnostics.iter().any(|x| x.factory == diagnostic.factory && x.source == diagnostic.source) {
                self.diagnostics.push(diagnostic);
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
            this.resolve_anonymous_function_body(e, d, request.receiver_type, request.expected_return_type);
            this.inference_session = old;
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
            // `returnExpressionsOfAnonymousFunction` includes the last statement, also when it is a
            // jump: the exit node's previous nodes include the dead block exit after it.
            // `lastStatement as? FirExpression ?: buildUnitExpression { source = last statement }`.
            // `FirAnonymousFunction.lastStatement()`: the last statement, through nested blocks
            // (the block around destructured parameters).
            let mut last_statement = match self.kind(body.root) {
                ExprKind::Block { statements } => statements.last().copied(),
                _ => None,
            };
            while let Some(Stmt::Expr(e)) = last_statement {
                match self.kind(e) {
                    ExprKind::Block { statements } if !statements.is_empty() => last_statement = statements.last().copied(),
                    _ => break,
                }
            }
            let last = match self.kind(body.root) {
                ExprKind::Block { .. } => match last_statement {
                    Some(Stmt::Expr(e)) if self.is_fir_expression(e) => Some(e),
                    Some(st) => {
                        let source = match st {
                            Stmt::Expr(e) => self.e(e).source,
                            Stmt::Decl(d) => self.arena.decls[d.idx()].source,
                        };
                        let unit = self.builtin_types().unit;
                        Some(self.alloc(source.with_kind(ktrs_sema::hir::Desugaring::ImplicitUnitOfLastStatement), ExprKind::Unit, Some(unit)))
                    }
                    None => None,
                },
                _ => None,
            };
            // `ControlFlowGraphBuilder.returnExpressionsOfAnonymousFunction`, `BlockExitNode`: the
            // last statement of a lambda is no result when it is an explicit `return` to the
            // lambda itself (it would add a Nothing constraint on the return type, and its
            // argument is a result already); the block of an expression-bodied anonymous function
            // is none either (its implicit `return` gives the result).
            // The HIR has no `ImplicitReturn.FromLastStatement` returns: a lambda's last statement
            // that is a return is explicit or the `ImplicitReturn.FromExpressionBody` of an empty
            // lambda, and neither is a result.
            let last_is_result = match last.map(|l| self.kind(l)) {
                Some(ExprKind::Return { target: ktrs_sema::hir::ReturnTarget::AnonymousFunction(ktrs_sema::hir::DeclRef::Local(t)), .. }) if *t == d => {
                    !f.is_lambda && !f.has_expression_body
                }
                _ => true,
            };
            if let Some(l) = last.filter(|_| last_is_result) {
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
            // Initializers of local variables (statements of blocks).
            if let ExprKind::Block { statements } = self.kind(e) {
                for st in statements {
                    if let ktrs_sema::hir::Stmt::Decl(d) = st {
                        if let DeclKind::Property(p) = &self.arena.decls[d.idx()].kind {
                            if let Some(i) = p.initializer {
                                stack.push(i.root);
                            }
                        }
                    }
                }
            }
            // Returns to `lambda` from nested (inline) lambdas: the jumps to its exit node.
            if let ExprKind::AnonymousFunction(nested) = self.kind(e) {
                if let DeclKind::AnonymousFunction(f) = &self.arena.decls[nested.idx()].kind {
                    if let Some(body) = f.body {
                        stack.push(body.root);
                    }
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

/// The variance of a written type projection (`FirTypeProjectionWithVariance.variance`).
fn projection_ref_variance(a: &TypeProjectionRef) -> ktrs_sema::types::Variance {
    match a {
        TypeProjectionRef::In(..) => ktrs_sema::types::Variance::In,
        TypeProjectionRef::Out(..) => ktrs_sema::types::Variance::Out,
        _ => ktrs_sema::types::Variance::Invariant,
    }
}
