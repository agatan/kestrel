//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirSyntheticCallGenerator.kt and of the synthetic-call part of
//! FirCallCompletionResultsWriterTransformer.kt (`transformSyntheticCall`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! `when`, `try`, `?:`, `!!` and `==` (with a non-proper right-hand side) are resolved as calls of
//! synthetic generic functions (`fun <K> WHEN_CALL(vararg branches: K): K`, ...), so the types of
//! their branches are inferred together, and together with an outer call when the expression is
//! one of its arguments. HIR has no callee on these expressions: the callee reference of a
//! synthetic call lives in [`ResolvedBody::synthetic_callees`](super::ResolvedBody).
//!
//! Callable references outside call arguments are resolved as the argument of a fake call of
//! `fun ACCEPT_SPECIFIC_TYPE_CALL(reference: <expected type or Any>): Unit`; the fake call is an
//! unreachable `Call` node of the arena.

use std::rc::Rc;
use std::sync::OnceLock;

use ktrs_sema::hir::{Argument, ArgumentKind, CallOrigin, ExprId, ExprKind, Modality, Reference, Visibility};
use ktrs_sema::name::{CallableId, FqName, Name};
use ktrs_sema::symbols::{
    CallableData, CallableKind, CallableSymbol, Origin, SessionId, Signature, Status, SyntheticKind, TypeParamData, TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{attr_flags, Args, Attrs, Projection, TypeId, TypeParamId};
use ktrs_sema::typesystem::common_supertype::common_super_type;
use ktrs_sema::typesystem::type_utils as tu;

use crate::calls::call_info::{CallArgument, CallInfo, CallInfoInit, CallKind, CallSite, ImplicitInvokeMode};
use crate::calls::call_resolver::NamedReference;
use crate::calls::candidate::{CandidateSymbol, ExplicitReceiverKind};
use crate::calls::candidate_factory::CandidateFactory;
use crate::calls::completion::results::{CalleeWrite, ResolvedCallWrite};
use crate::calls::diagnostics::ConeCallDiagnostic;

use super::cone::ConeDiagnostic;
use super::mode::ResolutionMode;
use super::transformer::BodyResolver;

/// `SyntheticCallableId`.
pub mod synthetic_callable_id {
    pub const WHEN: &str = "WHEN_CALL";
    pub const TRY: &str = "TRY_CALL";
    pub const CHECK_NOT_NULL: &str = "CHECK_NOT_NULL_CALL";
    pub const ELVIS: &str = "ELVIS_CALL";
    pub const EQUALITY: &str = "EQUALITY_CALL";
    pub const ID: &str = "ID_CALL";
    pub const ACCEPT_SPECIFIC_TYPE: &str = "ACCEPT_SPECIFIC_TYPE_CALL";
}

fn synthetic_id(name: &str) -> CallableId {
    CallableId { package: FqName::parse("_synthetic"), class: None, name: Name::identifier(name) }
}

/// Whether `s` is a function of a synthetic call (`FirDeclarationOrigin.Synthetic.FakeFunction`).
pub fn is_fake_function(s: CallableSymbol) -> bool {
    matches!(s.data().origin, Origin::Synthetic { kind: SyntheticKind::FakeFunction, .. })
}

/// `generateMemberFunction`: a public final synthetic function.
fn member_function(session: SessionId, name: &str, type_parameters: Vec<TypeParamId>, value_parameters: Vec<ValueParam>, return_type: TypeId) -> CallableSymbol {
    let mut d = CallableData::new(CallableKind::Function, synthetic_id(name), Origin::Synthetic { session, kind: SyntheticKind::FakeFunction });
    d.type_parameters = type_parameters.clone().into_boxed_slice();
    d.status.set(Status { visibility: Visibility::Public, modality: Modality::Final, flags: 0 }).expect("fresh symbol");
    d.return_type.set(return_type).expect("fresh symbol");
    d.signature.set(Signature { receiver: None, context_parameters: Default::default(), value_parameters: value_parameters.into_iter().collect() }).expect("fresh symbol");
    d.annotations.set(Box::new([])).expect("fresh symbol");
    let s = CallableSymbol::alloc(d);
    for p in &type_parameters {
        p.data().owner.set(TypeParamOwner::Callable(s)).expect("fresh type parameter");
    }
    s
}

/// `toValueParameter`.
fn value_parameter(name: &str, ty: TypeId, vararg_element: Option<TypeId>) -> ValueParam {
    ValueParam { name: Name::identifier(name), ty, vararg_element, has_default: false, is_crossinline: false, is_noinline: false, symbol: None }
}

/// `generateSyntheticSelectTypeParameter`: `K` with the default bound `Any?`.
fn select_type_parameter() -> TypeParamId {
    let p = TypeParamId::alloc(TypeParamData {
        name: Name::identifier("K"),
        variance: ktrs_sema::types::Variance::Invariant,
        is_reified: false,
        owner: OnceLock::new(),
        bounds: OnceLock::new(),
        annotations: OnceLock::new(),
    });
    p.data().bounds.set(Box::new([tu::standard_types().nullable_any])).expect("fresh type parameter");
    p.data().annotations.set(Box::new([])).expect("fresh type parameter");
    p
}

/// `generateSyntheticSelectFunction`: `fun <K> select(vararg branches: K): K`.
fn select_function(session: SessionId, name: &str) -> CallableSymbol {
    let k = select_type_parameter();
    let kt = TypeId::type_parameter(k, false);
    let array = TypeId::class(ktrs_sema::standard::standard_class_ids().array, Args::from_elem(Projection::Invariant(kt), 1), false);
    member_function(session, name, vec![k], vec![value_parameter("branches", array, Some(kt))], kt)
}

/// The synthetic functions of a use-site session (`FirSyntheticCallGenerator`'s fields).
pub struct SyntheticFunctions {
    pub when_select: CallableSymbol,
    pub try_select: CallableSymbol,
    pub id: CallableSymbol,
    pub check_not_null: CallableSymbol,
    pub elvis: CallableSymbol,
    pub equality: CallableSymbol,
}

impl SyntheticFunctions {
    pub fn new(session: SessionId) -> SyntheticFunctions {
        use synthetic_callable_id as ids;
        // fun <K> checkNotNull(arg: K?): K & Any
        let check_not_null = {
            let k = select_type_parameter();
            let kt = TypeId::type_parameter(k, false);
            member_function(session, ids::CHECK_NOT_NULL, vec![k], vec![value_parameter("arg", TypeId::type_parameter(k, true), None)], TypeId::definitely_not_null(kt))
        };
        // fun <K> elvis(x: K?, y: K): @Exact K
        let elvis = {
            let k = select_type_parameter();
            let kt = TypeId::type_parameter(k, false);
            let exact = kt.with_attrs(Attrs { flags: attr_flags::EXACT, ..Attrs::default() });
            member_function(session, ids::ELVIS, vec![k], vec![value_parameter("x", TypeId::type_parameter(k, true), None), value_parameter("y", kt, None)], exact)
        };
        // fun equals(x: Any?, y: Any?): Boolean
        let st = tu::standard_types();
        let equality = member_function(session, ids::EQUALITY, Vec::new(), vec![value_parameter("x", st.nullable_any, None), value_parameter("y", st.nullable_any, None)], st.boolean);
        SyntheticFunctions {
            when_select: select_function(session, ids::WHEN),
            try_select: select_function(session, ids::TRY),
            id: select_function(session, ids::ID),
            check_not_null,
            elvis,
            equality,
        }
    }
}

impl BodyResolver {
    fn synthetic_functions(&self) -> &'static SyntheticFunctions {
        self.phase.synthetic_functions(self.session)
    }

    /// `generateCallInfo` + `generateCandidate` + `processCandidate`
    /// (`generateCalleeReferenceWithCandidate`).
    fn generate_callee_reference_with_candidate(&mut self, call_site: ExprId, function: CallableSymbol, arguments: &[ExprId], call_kind: CallKind, mode: ResolutionMode) -> NamedReference {
        let name = function.data().id.name;
        let arguments: Rc<[CallArgument]> = arguments.iter().map(|a| CallArgument { expr: self.xref(*a), kind: ArgumentKind::Positional, source: self.e(*a).source }).collect();
        let init = CallInfoInit {
            call_site: CallSite::Synthetic { expr: self.xref(call_site) },
            call_kind,
            name,
            explicit_receiver: None,
            arguments,
            type_arguments: Rc::new([]),
            resolution_mode: mode,
            origin: CallOrigin::Regular,
            implicit_invoke_mode: ImplicitInvokeMode::None,
            is_used_as_get_class_receiver: false,
        };
        let info = CallInfo::new(&*self, init);
        let factory = CandidateFactory::new(&*self, &info);
        let candidate = factory.create_candidate(&*self, &std::rc::Rc::new(info.clone()), CandidateSymbol::Callable(function), ExplicitReceiverKind::NoExplicitReceiver, None, None, None, false, false);
        let applicability = crate::calls::stages::process_candidate(self, &candidate, true, false);
        let source = self.e(call_site).source;
        if !candidate.is_successful() {
            return NamedReference::Error { name, diagnostic: ConeCallDiagnostic::InapplicableCandidate { applicability, candidate: candidate.clone() }, candidate, source };
        }
        NamedReference::WithCandidate(candidate)
    }

    /// `transformCalleeReference(UpdateReference, reference)` of a synthetic call.
    fn store_synthetic_reference(&mut self, id: ExprId, reference: NamedReference) {
        let r = self.xref(id);
        let source = self.e(id).source;
        let (candidate, name, error) = match reference {
            NamedReference::WithCandidate(c) => {
                let name = c.call_info.name;
                (c, name, None)
            }
            NamedReference::Error { name, diagnostic, candidate, source: s } => {
                let d = self.call_cone(&diagnostic, s, Some(source));
                (candidate, name, Some(d))
            }
            NamedReference::Resolved { .. } => unreachable!("synthetic calls are resolved with a candidate"),
        };
        let cid = ktrs_sema::hir::CandidateId(self.calls.candidates.len() as u32);
        self.calls.candidates.push(candidate.clone());
        self.calls.candidate_of.insert(r, candidate);
        self.synthetic_callees.insert(id, Reference::WithCandidate { name, candidate: cid, error, source });
    }

    fn generate_synthetic_select_callee(&mut self, id: ExprId, function: CallableSymbol, arguments: &[ExprId], mode: &ResolutionMode) {
        let reference = self.generate_callee_reference_with_candidate(id, function, arguments, CallKind::SyntheticSelect, mode.clone());
        self.store_synthetic_reference(id, reference);
    }

    /// `generateSyntheticArrayOfCall`: the callee of an array literal, the `arrayOf` function of
    /// the expected type (`calculateArrayOfSymbol`: `toArrayOfFactoryName` with
    /// `eagerlyReturnNonPrimitive`, so `arrayOf` for an expected type that is no array). Without
    /// that function in the session the literal gets an error type (`ConeUnresolvedNameError`).
    pub fn generate_synthetic_array_of_call(&mut self, id: ExprId, arguments: &[ExprId], expected: TypeId, mode: &ResolutionMode) {
        let ids = ktrs_sema::standard::standard_class_ids();
        let class = self.fully_expanded_type(expected).lower_bound_if_flexible().class_id();
        let element = class.and_then(|class| ids.primitive_array_type_by_element_type.iter().chain(&ids.unsigned_array_type_by_element_type).find(|(_, a)| **a == class).map(|(e, _)| *e));
        let name = match element {
            // `intArrayOf`, ..., `ubyteArrayOf`, ...
            Some(e) => Name::new(&format!("{}ArrayOf", e.short_name().as_str().to_lowercase())),
            None => Name::new("arrayOf"),
        };
        let mut found = crate::providers::Callables::new();
        self.r.top_level_callables(self.session, FqName::parse("kotlin"), name, &mut found);
        match found.into_iter().find(|c| c.kind() == CallableKind::Function) {
            Some(function) => {
                let reference = self.generate_callee_reference_with_candidate(id, function, arguments, CallKind::Function, mode.clone());
                self.store_synthetic_reference(id, reference);
            }
            None => self.set_ty(id, TypeId::error(ktrs_sema::types::ErrorKind::Other("unresolved arrayOf".into()))),
        }
    }

    /// `generateCalleeForWhenExpression`.
    pub fn generate_callee_for_when_expression(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::When { branches, .. } = self.kind(id) else { unreachable!() };
        let arguments: Vec<ExprId> = branches.iter().map(|b| b.result).collect();
        let f = self.synthetic_functions().when_select;
        self.generate_synthetic_select_callee(id, f, &arguments, mode);
    }

    /// `generateCalleeForTryExpression`.
    pub fn generate_callee_for_try_expression(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Try { block, catches, .. } = self.kind(id) else { unreachable!() };
        let mut arguments = vec![*block];
        arguments.extend(catches.iter().map(|c| c.block));
        let f = self.synthetic_functions().try_select;
        self.generate_synthetic_select_callee(id, f, &arguments, mode);
    }

    /// `generateCalleeForCheckNotNullCall`.
    pub fn generate_callee_for_check_not_null_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::CheckNotNull { argument } = self.kind(id) else { unreachable!() };
        let arguments = [*argument];
        let f = self.synthetic_functions().check_not_null;
        self.generate_synthetic_select_callee(id, f, &arguments, mode);
    }

    /// `generateCalleeForElvisExpression`.
    pub fn generate_callee_for_elvis_expression(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Elvis { lhs, rhs } = self.kind(id) else { unreachable!() };
        let arguments = [*lhs, *rhs];
        let f = self.synthetic_functions().elvis;
        self.generate_synthetic_select_callee(id, f, &arguments, mode);
    }

    /// `generateCalleeForEqualityOperatorCall`.
    pub fn generate_callee_for_equality_operator_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Equality { left, right, .. } = self.kind(id) else { unreachable!() };
        let arguments = [*left, *right];
        let f = self.synthetic_functions().equality;
        self.generate_synthetic_select_callee(id, f, &arguments, mode);
    }

    /// `generateCalleeReferenceToFunctionWithSingleParameterOfSpecifiedType`: resolves `argument`
    /// as the argument of a fake call of `fun ACCEPT_SPECIFIC_TYPE_CALL(reference: <type>): Unit`
    /// (the fake call is allocated in the arena, unreachable from the tree).
    fn generate_fake_call_with_single_parameter_of_type(&mut self, argument: ExprId, parameter_type: TypeId) -> ExprId {
        let st = tu::standard_types();
        let function = member_function(self.session, synthetic_callable_id::ACCEPT_SPECIFIC_TYPE, Vec::new(), vec![value_parameter("reference", parameter_type, None)], st.unit);
        let source = self.e(argument).source;
        let fake = self.alloc(
            source,
            ExprKind::Call {
                callee: Reference::Named { name: function.data().id.name, source },
                explicit_receiver: None,
                type_arguments: Vec::new().into(),
                arguments: vec![Argument { expr: argument, kind: ArgumentKind::Positional, source }].into(),
                origin: CallOrigin::Regular,
                is_implicit_invoke: false,
                is_call_with_explicit_receiver: false,
                resolved: None,
            },
            None,
        );
        let reference = self.generate_callee_reference_with_candidate(fake, function, &[argument], CallKind::SyntheticIdForCallableReferencesResolution, ResolutionMode::ContextIndependent);
        self.store_named_reference(fake, reference, Some(source));
        fake
    }

    /// `resolveCallableReferenceWithSyntheticOuterCall`.
    pub fn resolve_callable_reference_with_synthetic_outer_call(&mut self, id: ExprId, expected: Option<TypeId>) -> ExprId {
        // `generateCalleeReferenceToFunctionWithExpectedTypeForArgument`
        let parameter_type = match expected {
            Some(t) if !self.is_unit_or_flexible_unit(t) => t,
            _ => tu::standard_types().any,
        };
        let mut fake = self.generate_fake_call_with_single_parameter_of_type(id, parameter_type);
        let mut initial_call_was_unresolved = false;
        if self.fake_call_is_inapplicable(fake) {
            // Resolve with any type to report INITIALIZER_TYPE_MISMATCH / NONE_APPLICABLE
            // instead of UNRESOLVED_REFERENCE.
            fake = self.generate_fake_call_with_single_parameter_of_type(id, tu::standard_types().any);
            initial_call_was_unresolved = true;
        }
        self.complete_call(fake, &ResolutionMode::ContextIndependent, false);
        self.update_errors_if_necessary(id, fake, initial_call_was_unresolved);
        id
    }

    /// `resolveAnonymousFunctionExpressionWithSyntheticOuterCall`: a lambda that is not a call
    /// argument is resolved as the argument of `ACCEPT_SPECIFIC_TYPE_CALL(<expected type or Any>)`.
    pub fn resolve_anonymous_function_expression_with_synthetic_outer_call(&mut self, id: ExprId, expected: Option<TypeId>) -> ExprId {
        let ExprKind::AnonymousFunction(d) = *self.kind(id) else { unreachable!() };
        let key = self.dkey(d);
        // `storeContextForAnonymousFunction`: the lambda is analyzed by completion.
        self.pending_lambdas.insert((self.body_id, d));
        let snapshot = self.context.tower_data_context().create_snapshot(true);
        self.context.anonymous_function_contexts.insert(key, snapshot);
        let expected = expected.map(|t| self.adapt_expected_type_for_lambda_if_needed(t, d));
        let parameter_type = match expected {
            Some(t) if !self.is_unit_or_flexible_unit(t) => t,
            _ => tu::standard_types().any,
        };
        let fake = self.generate_fake_call_with_single_parameter_of_type(id, parameter_type);
        let (fr, er) = (self.xref(fake), self.xref(id));
        self.with_dfa(|dfa, h| dfa.enter_call_arguments(h, fr, true, &[key]));
        self.with_dfa(|dfa, h| dfa.enter_anonymous_function_expression(h, er, key));
        self.with_dfa(|dfa, h| dfa.exit_call_arguments(h));
        let candidate = self.calls.candidate_of.get(&fr).cloned();
        let diagnostics_mark = self.diagnostics.len();
        self.complete_call(fake, &ResolutionMode::ContextIndependent, false);
        self.analyze_remaining_lambda_arguments(fake);
        self.with_dfa(|dfa, h| dfa.exit_function_call(h, fr, true, true));
        let diagnostic = match self.callee_of(fake) {
            Some(Reference::ConeError { diagnostic, .. }) => *diagnostic,
            Some(Reference::ResolvedError(e)) => e.diagnostic,
            // `resultingCall.arguments[0]`: a SAM-converted lambda is wrapped into the conversion
            // (`wrapInFunctionTypeConversionExpression`), typed with the SAM type with the
            // nullability of the lambda (the parameter type has no type variables to substitute).
            _ => {
                let sam_type = candidate.and_then(|c| c.sam_conversion_infos_of_arguments.borrow().iter().find(|(e, _)| *e == er).map(|(_, info)| info.sam_type));
                let Some(sam_type) = sam_type else { return id };
                let ty = self.ctx.with_nullability(sam_type, false);
                let source = self.e(id).source;
                return self.alloc(source, ExprKind::FunctionTypeConversion { expression: id, kind: ktrs_sema::hir::FunctionConversionKind::SamConversion }, Some(ty));
            }
        };
        // `withAdaptedError`: a type mismatch of the whole lambda is reported by checkers on the
        // lambda with its own type; other errors wrap the lambda into an error expression.
        if let Some(actual) = candidate.as_ref().and_then(|c| self.whole_argument_type_mismatch(c, er)) {
            self.diagnostics.truncate(diagnostics_mark);
            self.set_ty(id, actual);
            return id;
        }
        let source = self.e(id).source;
        super::errors::cone_to_diagnostics(self.file.id, source, &self.cone_diagnostics[diagnostic.idx()], &mut self.diagnostics);
        let ty = self.ty(id);
        let error = ktrs_sema::hir::Diagnostic::new(ktrs_sema::hir::DiagnosticKind::Other, "top-level lambda");
        self.alloc(source, ExprKind::Error { diagnostic: error, expression: Some(id), non_expression: None }, ty)
    }

    /// `adaptForTypeMismatch`: the actual type of the single `ArgumentTypeMismatch` on the whole
    /// argument `argument`, substituted with the fixed (non-error) variables.
    fn whole_argument_type_mismatch(&self, candidate: &crate::calls::candidate::CandidateRef, argument: crate::calls::ExprRef) -> Option<TypeId> {
        use crate::calls::candidate::ResolutionDiagnostic;
        use ktrs_sema::typesystem::substitution::ConeSubstitutor;
        let diagnostics = candidate.diagnostics();
        let mut mismatches = diagnostics.iter().filter_map(|d| match d {
            ResolutionDiagnostic::ArgumentTypeMismatch { argument: a, actual_type, .. } if a.expr.expr() == Some(argument) => Some(*actual_type),
            _ => None,
        });
        let actual = mismatches.next()?;
        if mismatches.next().is_some() {
            return None;
        }
        let system = candidate.system_ref();
        let non_error: Vec<(ktrs_sema::typesystem::TypeConstructor, TypeId)> = system
            .fixed_type_variables()
            .iter()
            .filter(|(_, t)| !t.is_error())
            .map(|(v, t)| (ktrs_sema::typesystem::TypeConstructor::TypeVariable(*v), *t))
            .collect();
        let substituted = ktrs_sema::typesystem::substitution::ConeTypeSubstitutorByTypeConstructor::new(non_error, false).substitute_or_self(self.ctx, actual);
        let outer: Vec<ktrs_sema::types::TypeVarId> = system.outer_type_variables().map(|s| s.into_iter().collect()).unwrap_or_default();
        Some(ktrs_sema::typesystem::substitution::remove_type_variable_types_to_errors(
            self.ctx,
            substituted,
            crate::inference::components::TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE,
            &outer,
        ))
    }

    /// `ConeKotlinType.adaptExpectedTypeForLambdaIfNeeded`: a lambda with an explicit parameter
    /// list for all parameters of an extension / context function type is typed as a plain
    /// function type.
    fn adapt_expected_type_for_lambda_if_needed(&self, t: TypeId, lambda: ktrs_sema::hir::DeclId) -> TypeId {
        let ktrs_sema::hir::DeclKind::AnonymousFunction(f) = &self.arena.decls[lambda.idx()].kind else { return t };
        if !f.has_explicit_parameter_list || !self.ctx.is_some_function_type(t) {
            return t;
        }
        let lower = t.lower_bound_if_flexible();
        let attrs = lower.attrs();
        let is_extension = attrs.flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0;
        if !is_extension && attrs.context_function_type_params == 0 {
            return t;
        }
        if !matches!(lower.kind(), ktrs_sema::types::TypeKind::Class { .. }) {
            return t;
        }
        let parameters_including_receiver = lower.type_arguments().len().saturating_sub(1);
        if f.value_parameters.len() != parameters_including_receiver {
            return t;
        }
        let mut a = attrs.clone();
        a.flags &= !attr_flags::EXTENSION_FUNCTION_TYPE;
        a.context_function_type_params = 0;
        lower.with_attrs(a)
    }

    /// `reference is FirErrorReferenceWithCandidate && reference.diagnostic is ConeInapplicableCandidateError`.
    fn fake_call_is_inapplicable(&self, fake: ExprId) -> bool {
        matches!(self.callee_of(fake), Some(Reference::WithCandidate { error: Some(_), .. }))
    }

    /// `FirCallableReferenceAccess.updateErrorsIfNecessary`.
    fn update_errors_if_necessary(&mut self, reference: ExprId, fake: ExprId, initial_call_was_unresolved: bool) {
        let fake_diagnostic = match self.callee_of(fake) {
            Some(Reference::ConeError { diagnostic, .. }) => Some(*diagnostic),
            Some(Reference::ResolvedError(e)) => Some(e.diagnostic),
            _ => None,
        };
        let Some(callee) = self.callee_of(reference).cloned() else { return };
        match fake_diagnostic {
            Some(diagnostic) => match callee {
                Reference::WithCandidate { name, candidate, source, .. } => {
                    self.set_callee(reference, Reference::WithCandidate { name, candidate, error: Some(diagnostic), source });
                }
                Reference::ResolvedNamed { name, symbol, source, .. } => {
                    self.set_callee(reference, Reference::ResolvedError(Box::new(ktrs_sema::hir::ResolvedErrorReference { name, symbol, diagnostic, source })));
                }
                _ => {}
            },
            None if initial_call_was_unresolved => {
                // Several applicable overloads with target type `Any`: no overload was applicable
                // with the expected type, so OVERLOAD_RESOLUTION_AMBIGUITY becomes NONE_APPLICABLE.
                if let Reference::ConeError { diagnostic, .. } = callee {
                    if let ConeDiagnostic::Call(c) = &mut self.cone_diagnostics[diagnostic.idx()] {
                        if c.factory == "OVERLOAD_RESOLUTION_AMBIGUITY" {
                            c.factory = "NONE_APPLICABLE";
                        }
                    }
                }
            }
            None => {}
        }
    }

    /// `transformSyntheticCall` of the results writer: the substituted type and the resolved
    /// callee of a synthetic call (its arguments are written by their own writes).
    pub fn apply_synthetic_call_write(&mut self, e: ExprId, c: ResolvedCallWrite) {
        let (name, source, previous_error) = match self.synthetic_callees.get(&e) {
            Some(Reference::WithCandidate { name, source, error, .. }) => (*name, *source, *error),
            _ => (c.candidate.call_info.name, self.e(e).source, None),
        };
        let is_contradiction = matches!(c.callee, CalleeWrite::Error { .. }) && c.candidate.lowest_applicability().is_success();
        let callee = self.resolved_callee_of_write(e, name, source, previous_error, &c.candidate, c.callee.clone());
        if !c.result_type.is_error() && is_contradiction {
            // Resolved after the arguments are written (`write_result_types_of_synthetic_call_blocks`).
            self.synthetic_calls_with_contradiction.insert(e);
        }
        // Read before the candidate is gone (`transformSyntheticCallWithDataFlowTypeRefining`);
        // elvis expressions are not refined.
        if c.candidate.was_expected_type_added_as_equality_for_synthetic_call.get() && !matches!(self.kind(e), ExprKind::Elvis { .. }) {
            self.synthetic_calls_with_equality_expected_type.insert(e);
        }
        self.set_ty(e, c.result_type);
        self.synthetic_callees.insert(e, callee);
    }

    /// `transformBlock` of the results writer for the arguments of a written synthetic call:
    /// blocks get the type of their last expression (unless coerced to Unit).
    pub fn write_result_types_of_synthetic_call_blocks(&mut self, e: ExprId) {
        let arguments: Vec<ExprId> = match self.kind(e) {
            ExprKind::When { branches, .. } => branches.iter().map(|b| b.result).collect(),
            ExprKind::Try { block, catches, .. } => std::iter::once(*block).chain(catches.iter().map(|c| c.block)).collect(),
            ExprKind::Elvis { lhs, rhs } => vec![*lhs, *rhs],
            ExprKind::CheckNotNull { argument } => vec![*argument],
            _ => Vec::new(),
        };
        for a in &arguments {
            self.write_block_result_type(*a);
        }
        // A conflict between the expected type and the inferred type: the expression gets the
        // common supertype of its arguments, so that INITIALIZER_TYPE_MISMATCH /
        // RETURN_TYPE_MISMATCH is reported.
        if self.synthetic_calls_with_contradiction.remove(&e) && !arguments.is_empty() {
            let argument_types: Vec<TypeId> = arguments.iter().map(|a| self.resolved_type(*a)).collect();
            let improper = |t: &TypeId| tu::contains(*t, &mut |x| x.is_error() || matches!(x.kind(), ktrs_sema::types::TypeKind::TypeVariable { .. } | ktrs_sema::types::TypeKind::Stub { .. }));
            if !argument_types.iter().any(improper) {
                let t = common_super_type(self.ctx, &argument_types);
                if !tu::contains(t, &mut |x| x.is_error()) {
                    self.set_ty(e, t);
                }
            }
        }
        if self.synthetic_calls_with_equality_expected_type.remove(&e) {
            self.refine_type_for_data_flow(e, &arguments);
        }
    }

    /// The `computeBranchTypes` + `addRefinedTypeForDataFlow` part of
    /// `transformSyntheticCallWithDataFlowTypeRefining` (EqualityConstraintForOperatorsUnderAssignments,
    /// 2.3): the equality constraint with the expected type makes `x = if (c) a else b` a `T?`
    /// for `x: T?`, but smart casts see the common supertype of the branches.
    fn refine_type_for_data_flow(&mut self, e: ExprId, arguments: &[ExprId]) {
        let branch_types: Vec<TypeId> = match self.kind(e) {
            ExprKind::When { exhaustiveness, .. } => {
                if !exhaustiveness.as_ref().is_some_and(|s| s.is_exhaustive()) {
                    return;
                }
                arguments.iter().map(|a| self.resolved_type(*a)).collect()
            }
            ExprKind::Try { .. } => arguments.iter().map(|a| self.resolved_type(*a)).collect(),
            ExprKind::CheckNotNull { argument } => {
                let t = self.resolved_type(*argument);
                vec![self.ctx.make_definitely_not_null_or_not_null(t, false)]
            }
            _ => return,
        };
        // `addRefinedTypeForDataFlow(branchTypes)`
        let current_type = self.resolved_type(e);
        if self.is_unit_or_flexible_unit(current_type) {
            return;
        }
        if branch_types.iter().any(|t| tu::contains(*t, &mut |x| x.is_error())) {
            return;
        }
        let refined = common_super_type(self.ctx, &branch_types);
        if !self.is_unit_or_flexible_unit(refined) && current_type != refined && ktrs_sema::typesystem::checker::AbstractTypeChecker::is_subtype_of_ctx(self.ctx, refined, current_type, true) {
            let mut attrs = current_type.attrs().clone();
            attrs.refined_type_for_data_flow = Some(refined);
            self.set_ty(e, current_type.with_attrs(attrs));
        }
    }

    fn write_block_result_type(&mut self, b: ExprId) {
        if !matches!(self.kind(b), ExprKind::Block { .. }) {
            return;
        }
        let Some(last) = self.last_expression(b) else { return };
        self.write_block_result_type(last);
        if self.unit_coerced_blocks.contains(&b) {
            return;
        }
        if let Some(t) = self.ty(last) {
            self.set_ty(b, t);
        }
    }

    /// `transformSafeCallExpression` of the results writer: safe calls whose selector was written
    /// get the selector's final type (`propagateTypeFromQualifiedAccessAfterNullCheck`), in the
    /// tree of `root` including bodies of lambdas.
    pub fn write_safe_call_types(&mut self, root: ExprId, written: &rustc_hash::FxHashSet<ExprId>) {
        if written.is_empty() {
            return;
        }
        // Post-order: inner safe calls (`a?.b?.c`) first.
        let mut stack = vec![(root, false)];
        while let Some((e, done)) = stack.pop() {
            if done {
                if let ExprKind::SafeCall { selector, .. } = self.kind(e) {
                    let s = *selector;
                    if written.contains(&self.unwrap_smartcast_expression(s)) {
                        self.propagate_type_from_qualified_access_after_null_check(e);
                    }
                }
                continue;
            }
            stack.push((e, true));
            if let ExprKind::AnonymousFunction(d) = self.kind(e) {
                if let ktrs_sema::hir::DeclKind::AnonymousFunction(f) = &self.arena.decls[d.idx()].kind {
                    if let Some(b) = f.body {
                        stack.push((b.root, false));
                    }
                }
                continue;
            }
            let mut children = Vec::new();
            super::model::for_each_child(self.kind(e), &mut |c| children.push(c));
            if let ExprKind::Block { statements } = self.kind(e) {
                for st in statements {
                    if let ktrs_sema::hir::Stmt::Decl(d) = st {
                        if let ktrs_sema::hir::DeclKind::Property(p) = &self.arena.decls[d.idx()].kind {
                            if let Some(i) = p.initializer.filter(|i| Some(i.body) == self.body_id) {
                                children.push(i.root);
                            }
                        }
                    }
                }
            }
            stack.extend(children.into_iter().map(|c| (c, false)));
        }
    }

    /// Whether `e` is a synthetic call (its callee is in `synthetic_callees`).
    pub fn is_synthetic_call(&self, e: ExprId) -> bool {
        self.synthetic_callees.contains_key(&e)
    }

}
