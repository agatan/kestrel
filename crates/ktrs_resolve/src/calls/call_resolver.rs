//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/FirCallResolver.kt,
//! the qualifier parts of calls/QualifierReceiver.kt, ResolveUtils.kt (`buildResolvedQualifierForClass`,
//! `typeForQualifier`) and QualifiedNameResolution.kt (`resolveRootPartOfQualifier`,
//! `continueQualifier`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Results are values: the `FirNamedReference` upstream stores into the callee becomes a
//! [`NamedReference`] that body resolution writes into its resolved tree.

use crate::member_scopes::FirScope as _;
use std::cell::RefCell;
use std::rc::Rc;

use ktrs_sema::hir::{ClassKind, Source};
use ktrs_sema::name::{FqName, Name};
use ktrs_sema::symbols::{CallableKind, ClassLikeKind, ClassSymbol};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::{Projection, TypeId, TypeKind};

use crate::inference::model::position::CandidateApplicability;
use crate::tower_data::TowerScope;

use super::atoms::PostponedAtom;
use super::call_info::{CallInfo, CallInfoInit, CallKind, CallSite, CallableReferenceData, ExplicitReceiver};
use super::candidate::{CandidateCollector, CandidateRef, CandidateSymbol, ExplicitReceiverKind};
use super::candidate_factory::{companion_object_symbol, fully_expanded_class, CandidateFactory};
use super::diagnostics::{create_cone_diagnostic_for_candidate_with_error, ConeCallDiagnostic};
use super::stages::{fully_process_candidate, process_candidate};
use super::tower::{self, CollectorRef};
use super::{ExprKind, ExprRef, ResolutionHost, ResolvedQualifier};

/// The resolved callee (`FirNamedReference` subclasses).
#[derive(Clone, Debug)]
pub enum NamedReference {
    /// `FirResolvedNamedReference` created without completion (local variables, properties
    /// without type parameters).
    Resolved { name: Name, symbol: CandidateSymbol, source: Source, candidate: CandidateRef },
    /// `FirNamedReferenceWithCandidate`: to be completed.
    WithCandidate(CandidateRef),
    /// `FirErrorReferenceWithCandidate`.
    Error { name: Name, diagnostic: ConeCallDiagnostic, candidate: CandidateRef, source: Source },
}

impl NamedReference {
    pub fn candidate(&self) -> &CandidateRef {
        match self {
            NamedReference::Resolved { candidate, .. } | NamedReference::WithCandidate(candidate) | NamedReference::Error { candidate, .. } => candidate,
        }
    }

    pub fn diagnostic(&self) -> Option<&ConeCallDiagnostic> {
        match self {
            NamedReference::Error { diagnostic, .. } => Some(diagnostic),
            _ => None,
        }
    }
}

/// `ResolutionResult`.
struct ResolutionResult {
    info: CallInfo,
    applicability: CandidateApplicability,
    candidates: Vec<CandidateRef>,
    forwarded_diagnostics: Vec<super::candidate::ResolutionDiagnostic>,
}

/// The result of [`resolve_call_and_select_candidate`].
pub struct CallResolutionResult {
    pub reference: NamedReference,
    /// The call info of the selected candidate when it differs from the call's (the call was
    /// resolved to an implicit `invoke`: body resolution desugars `f(args)` into
    /// `f.invoke(args)` with `explicit_receiver`, `dispatch/extension receivers` and arguments
    /// of the candidate).
    pub implicit_invoke: Option<CallInfo>,
    /// Forwarded diagnostics (`ImplicitPropertyTypeMakesBehaviorOrderDependant`).
    pub forwarded_diagnostics: Vec<super::candidate::ResolutionDiagnostic>,
}

/// `reduceCandidates(collector)`.
fn reduce_candidates(host: &mut dyn ResolutionHost, collector: &CandidateCollector) -> (Vec<CandidateRef>, CandidateApplicability) {
    let candidates: Vec<CandidateRef> = collector.best_candidates().to_vec();
    let current = collector.current_applicability;
    if collector.is_success() {
        return (choose_most_specific(&*host, candidates), current);
    }
    if !candidates.is_empty() {
        // Group by the worst applicability after full processing; take the least bad group.
        let mut groups: Vec<(CandidateApplicability, Vec<CandidateRef>)> = Vec::new();
        for c in candidates {
            fully_process_candidate(host, &c);
            let a = c.diagnostics().iter().map(|d| d.applicability()).min().unwrap_or(CandidateApplicability::Resolved);
            match groups.iter_mut().find(|(k, _)| *k == a) {
                Some((_, v)) => v.push(c),
                None => groups.push((a, vec![c])),
            }
        }
        let (a, best) = groups.into_iter().max_by(|x, y| x.0.cmp(&y.0)).expect("non-empty");
        return (choose_most_specific(&*host, best), a);
    }
    (candidates, current)
}

fn choose_most_specific(host: &dyn ResolutionHost, list: Vec<CandidateRef>) -> Vec<CandidateRef> {
    if list.len() == 1 {
        return list;
    }
    super::overloads::choose_maximally_specific_candidates(host, list)
}

/// `collectCandidates(qualifiedAccess, name, forceCallKind, ...)`.
fn collect_candidates(host: &mut dyn ResolutionHost, init: &CallInfoInit, force_call_kind: Option<CallKind>) -> ResolutionResult {
    let call_kind = force_call_kind.unwrap_or(init.call_kind);
    let is_function = matches!(init.call_site, CallSite::FunctionCall { .. });
    let type_arguments = if is_function || force_call_kind == Some(CallKind::Function) { init.type_arguments.clone() } else { Rc::new([]) };
    let arguments = if is_function { init.arguments.clone() } else { Rc::new([]) };
    let info = CallInfo::new(
        &*host,
        CallInfoInit {
            call_site: init.call_site,
            call_kind,
            name: init.name,
            explicit_receiver: init.explicit_receiver,
            arguments,
            type_arguments,
            resolution_mode: init.resolution_mode.clone(),
            origin: init.origin,
            implicit_invoke_mode: init.implicit_invoke_mode,
            is_used_as_get_class_receiver: init.is_used_as_get_class_receiver,
        },
    );
    let collector: CollectorRef = Rc::new(RefCell::new(CandidateCollector::new()));
    tower::run_resolver(host, &info, collector.clone(), None);
    let c = collector.borrow();
    let (mut candidates, applicability) = reduce_candidates(host, &c);
    let all: Vec<CandidateRef> = c.best_candidates().to_vec();
    if !host.session().supports(ktrs_sema::typesystem::LanguageFeature::EagerLambdaAnalysis) {
        candidates = super::overloads::by_lambda_return_type::reduce_candidates(host, &all, candidates);
    }
    ResolutionResult { info, applicability, candidates, forwarded_diagnostics: c.forwarded_diagnostics.clone() }
}

/// `FirCallResolver.resolveCallAndSelectCandidate(functionCall, resolutionMode)`.
pub fn resolve_call_and_select_candidate(host: &mut dyn ResolutionHost, init: CallInfoInit, callee_source: Source) -> CallResolutionResult {
    let name = init.name;
    let result = collect_candidates(host, &init, None);
    let mut force_candidates: Option<Vec<CandidateRef>> = None;
    if result.candidates.is_empty() {
        let new_result = collect_candidates(host, &init, Some(CallKind::VariableAccess));
        if !new_result.candidates.is_empty() {
            force_candidates = Some(new_result.candidates);
        }
    }
    let reference = create_resolved_named_reference(
        host,
        callee_source,
        name,
        &result.info,
        &result.candidates,
        result.applicability,
        result.info.explicit_receiver,
        true,
        force_candidates.as_ref().map(|_| CallKind::VariableAccess),
        force_candidates.as_deref(),
    );
    let candidate = match &reference {
        NamedReference::WithCandidate(c) => Some(c.clone()),
        _ => None,
    };
    if let Some(c) = &candidate {
        c.update_sources_of_receivers();
    }
    let implicit_invoke = candidate.as_ref().filter(|c| c.call_info.name != result.info.name || c.call_info.explicit_receiver != result.info.explicit_receiver).map(|c| (*c.call_info).clone());
    let explicit_receiver = match &implicit_invoke {
        Some(info) => info.explicit_receiver,
        None => result.info.explicit_receiver,
    };
    if let Some((receiver, q)) = qualifier_receiver(&*host, explicit_receiver) {
        if let Some(c) = &candidate {
            if !c.is_from_companion_object_type_scope {
                host.mark_qualifier_resolved_to_companion_recently_fixed(receiver);
            }
            if c.is_successful() && !is_used_as_expression_receiver_in(&*host, receiver, c) {
                host.mark_qualifier_not_used_as_expression(receiver);
            }
        }
        // An implicit invoke on an explicit companion (`Owner.Companion()`): `Owner` was not
        // processed yet.
        if let Some(parent) = q.explicit_parent {
            host.mark_qualifier_not_used_as_expression(parent);
        }
    }
    CallResolutionResult { reference, implicit_invoke, forwarded_diagnostics: result.forwarded_diagnostics }
}

/// The result of [`resolve_variable_access_and_select_candidate`].
pub enum VariableAccessResult {
    /// A qualifier (package/class/object).
    Qualifier(ResolvedQualifier),
    /// `FirResolvedReifiedParameterReference`.
    ReifiedTypeParameter(ktrs_sema::types::TypeParamId),
    /// The access with its resolved callee.
    Access(NamedReference),
}

/// `FirCallResolver.resolveVariableAccessAndSelectCandidate`.
pub fn resolve_variable_access_and_select_candidate(host: &mut dyn ResolutionHost, init: CallInfoInit, callee_source: Source, is_used_as_receiver: bool) -> VariableAccessResult {
    let name = init.name;
    let basic_result = collect_candidates(host, &init, None);
    let explicit_qualifier = match init.explicit_receiver {
        Some(ExplicitReceiver::Expr(e)) => match host.expr_kind(unwrap_smart_cast(&*host, e)) {
            ExprKind::ResolvedQualifier(q) => Some((e, q)),
            _ => None,
        },
        _ => None,
    };
    if is_used_as_receiver || !basic_result.applicability.is_success() {
        if let Some((e, q)) = &explicit_qualifier {
            if let Some((qualifier, applicability)) = continue_qualifier(&*host, q, *e, name, callee_source, qualifier_type_arguments(&init.type_arguments)) {
                if applicability == CandidateApplicability::Resolved || !basic_result.applicability.is_success() {
                    host.mark_qualifier_not_used_as_expression(unwrap_smart_cast(&*host, *e));
                    return VariableAccessResult::Qualifier(qualifier);
                }
            }
        }
    }
    let mut result = basic_result;
    if init.explicit_receiver.is_none() {
        let all_class_like = result.candidates.iter().all(|c| matches!(c.symbol(), CandidateSymbol::Class(_)));
        if !result.applicability.is_success() || (is_used_as_receiver && all_class_like) {
            if let Some((qualifier, applicability)) = resolve_root_part_of_qualifier(&*host, name, callee_source, qualifier_type_arguments(&init.type_arguments), is_used_as_receiver) {
                if applicability == CandidateApplicability::Resolved || !result.applicability.is_success() {
                    return VariableAccessResult::Qualifier(qualifier);
                }
            }
        }
    }
    let mut function_call_expected = false;
    if result.candidates.is_empty() {
        let new_result = collect_candidates(host, &init, Some(CallKind::Function));
        if !new_result.candidates.is_empty() {
            result = new_result;
            function_call_expected = true;
        }
    }
    let reference = create_resolved_named_reference(
        host,
        callee_source,
        name,
        &result.info,
        &result.candidates,
        result.applicability,
        init.explicit_receiver,
        true,
        function_call_expected.then_some(CallKind::Function),
        None,
    );
    if let Some((receiver, _)) = qualifier_receiver(&*host, init.explicit_receiver) {
        if result.candidates.is_empty() || !result.candidates.iter().all(|c| is_used_as_expression_receiver_in(&*host, receiver, c)) {
            host.mark_qualifier_not_used_as_expression(receiver);
        }
    }
    let referenced = match &reference {
        NamedReference::Resolved { symbol, .. } => Some(*symbol),
        NamedReference::WithCandidate(c) => Some(c.symbol()),
        NamedReference::Error { .. } => None,
    };
    match referenced {
        Some(CandidateSymbol::Class(c)) => {
            let explicit_parent = explicit_qualifier.map(|(e, _)| e);
            // `typeArgumentsForQualifier = qualifiedAccess.typeArguments` (`A<Int>::foo`).
            let mut qualifier = build_resolved_qualifier_for_class(&*host, c, callee_source, explicit_parent, qualifier_type_arguments(&init.type_arguments));
            // `diagnostic ?: extractNestedClassAccessDiagnostic(source, explicitReceiver, symbol)`.
            if reference.diagnostic().is_none() && qualifier_receiver(&*host, init.explicit_receiver).is_some_and(|(_, receiver)| !receiver.type_arguments.is_empty()) {
                qualifier.nested_class_accessed_via_instance_reference = Some(callee_source);
            }
            return VariableAccessResult::Qualifier(qualifier);
        }
        Some(CandidateSymbol::TypeParameter(p)) if p.data().is_reified && reference.diagnostic().is_none() => return VariableAccessResult::ReifiedTypeParameter(p),
        _ => {}
    }
    if result.candidates.len() == 1 {
        result.candidates[0].update_sources_of_receivers();
    }
    VariableAccessResult::Access(reference)
}

fn unwrap_smart_cast(host: &dyn ResolutionHost, e: ExprRef) -> ExprRef {
    match host.expr_kind(e) {
        ExprKind::SmartCast { original, .. } => original,
        _ => e,
    }
}

/// `FirCallResolver.resolveCallableReference(containingCallCandidate, atom, hasSyntheticOuterCall)`.
pub fn resolve_callable_reference(host: &mut dyn ResolutionHost, containing_call_candidate: &CandidateRef, atom: &Rc<PostponedAtom>, has_synthetic_outer_call: bool) -> (CandidateApplicability, bool) {
    let r = atom.as_callable_reference().expect("callable reference atom");
    assert!(r.state.get().needs_resolution());
    let ExprKind::CallableReference(reference) = host.expr_kind(atom.expr) else { panic!("callable reference expression expected") };
    let ctx = host.session().ctx;
    let expected_type = atom.expected_type_of().map(|t| {
        use ktrs_sema::typesystem::substitution::ConeSubstitutor;
        containing_call_candidate.system_ref().build_current_substitutor().substitute_or_self(ctx, t)
    });
    let mut info = CallInfo::new(
        &*host,
        CallInfoInit {
            call_site: CallSite::CallableReference { expr: atom.expr },
            call_kind: CallKind::CallableReference,
            name: reference.name,
            explicit_receiver: reference.explicit_receiver.map(ExplicitReceiver::Expr),
            arguments: Rc::new([]),
            type_arguments: Rc::new([]),
            resolution_mode: super::ResolutionMode::ContextIndependent,
            origin: ktrs_sema::hir::CallOrigin::Regular,
            implicit_invoke_mode: super::call_info::ImplicitInvokeMode::None,
            is_used_as_get_class_receiver: false,
        },
    );
    info.callable_reference = Some(Rc::new(CallableReferenceData { expected_type, lhs_as_type: r.lhs_as_type, has_synthetic_outer_call }));
    let collector: CollectorRef = Rc::new(RefCell::new(CandidateCollector::new()));
    let factory = CandidateFactory::for_callable_references(&*host, containing_call_candidate);
    let mut factory = Some(factory);
    host.with_callable_reference_tower_data_context(atom.expr, &mut |host| {
        tower::run_resolver(host, &info, collector.clone(), factory.take());
    });
    let (reduced, applicability) = {
        let c = collector.borrow();
        reduce_candidates(host, &c)
    };
    if reduced.is_empty() || reduced.iter().any(|c| !c.is_successful()) {
        let diagnostic = if applicability == CandidateApplicability::K2Unsupported {
            create_cone_diagnostic_for_candidate_with_error(applicability, &reduced[0])
        } else if reduced.len() > 1 {
            ConeCallDiagnostic::Ambiguity {
                name: info.name,
                applicability,
                candidates: reduced.iter().map(|c| (c.clone(), Some(Box::new(create_cone_diagnostic_for_candidate_with_error(c.lowest_applicability(), c))))).collect(),
            }
        } else if reduced.len() == 1 {
            create_cone_diagnostic_for_candidate_with_error(applicability, &reduced[0])
        } else {
            ConeCallDiagnostic::UnresolvedName { name: info.name, operator_token: None, receiver_type: None }
        };
        let error = build_reference_with_error_candidate(host, &info, diagnostic, reference.callee_source);
        initialize_resulting_reference(r, error);
        return (applicability, false);
    }
    if reduced.len() > 1 {
        if r.is_postponed_because_of_ambiguity() {
            let diagnostic = ConeCallDiagnostic::Ambiguity { name: info.name, applicability, candidates: reduced.iter().map(|c| (c.clone(), None)).collect() };
            let error = build_reference_with_error_candidate(host, &info, diagnostic, reference.callee_source);
            initialize_resulting_reference(r, error);
            return (applicability, false);
        }
        r.state.set(super::atoms::CallableReferenceState::PostponedBecauseOfAmbiguity);
        return (applicability, true);
    }
    let chosen = reduced[0].clone();
    chosen.update_sources_of_receivers();
    {
        let mut chosen_cs = chosen.system();
        // The reference candidate's system is a superset of the containing call's one
        // (`CandidateFactory.createForCallableReferences`): apply it back.
        let storage = chosen_cs.as_read_only_storage();
        containing_call_candidate.system().replace_content_with(storage);
    }
    let reference_out = create_resolved_named_reference(host, reference.callee_source, info.name, &info, &reduced, applicability, None, false, None, None);
    initialize_resulting_reference(r, reference_out);
    r.resulting_type_for_callable_reference.set(chosen.resulting_type_for_callable_reference.get());
    (applicability, true)
}

/// `ConeResolvedCallableReferenceAtom.initializeResultingReference`.
fn initialize_resulting_reference(r: &super::atoms::ConeResolvedCallableReferenceAtom, reference: NamedReference) {
    let mut slot = r.resulting_reference.borrow_mut();
    assert!(slot.is_none(), "resultingReference already initialized");
    *slot = Some(reference);
    r.state.set(super::atoms::CallableReferenceState::Resolved);
}

/// `FirCallResolver.resolveDelegatingConstructorCall(call, constructedType, derivedClass)`.
pub fn resolve_delegating_constructor_call(host: &mut dyn ResolutionHost, init: CallInfoInit, constructed_type: Option<TypeId>, outer_type: Option<TypeId>, callee_source: Source, is_super: bool) -> NamedReference {
    let info = CallInfo::new(&*host, init);
    let Some(constructed_type) = constructed_type else {
        return build_reference_with_error_candidate(host, &info, ConeCallDiagnostic::ErroneousDelegatedConstructorCall, callee_source);
    };
    let collector: CollectorRef = Rc::new(RefCell::new(CandidateCollector::new()));
    tower::run_resolver_for_delegating_constructor(host, &info, constructed_type, outer_type, collector.clone());
    let (reduced, applicability) = {
        let c = collector.borrow();
        reduce_candidates(host, &c)
    };
    // `classLikeBySuperRef?.isInterface`: a super call to an interface has no constructor.
    if reduced.is_empty() && is_super {
        let class = constructed_type.class_id().and_then(|c| host.session().resolver.class_like(host.session().session, c));
        if class.and_then(|c| fully_expanded_class(&*host, c)).is_some_and(|c| super::symbol_utils::class_kind(c) == Some(ClassKind::Interface)) {
            return build_reference_with_error_candidate(host, &info, ConeCallDiagnostic::NoConstructor, callee_source);
        }
    }
    let reference = create_resolved_named_reference(host, callee_source, info.name, &info, &reduced, applicability, None, true, None, None);
    if reduced.len() == 1 {
        reduced[0].update_sources_of_receivers();
    }
    reference
}

/// `FirCallResolver.resolveAnnotationCall` for an annotation type that is a class type without a
/// class symbol: `ConeIllegalAnnotationError`.
pub fn illegal_annotation_reference(host: &mut dyn ResolutionHost, init: CallInfoInit, callee_source: Source) -> NamedReference {
    let info = CallInfo::new(&*host, init);
    build_reference_with_error_candidate(host, &info, ConeCallDiagnostic::IllegalAnnotation { name: info.name }, callee_source)
}

/// `FirCallResolver.resolveAnnotationCall`: resolution against the primary constructor of the
/// annotation class (`runResolutionForGivenSymbol`).
pub fn resolve_annotation_call(host: &mut dyn ResolutionHost, init: CallInfoInit, annotation_class: Option<ClassSymbol>, callee_source: Source) -> NamedReference {
    let info = CallInfo::new(&*host, init);
    let Some(class) = annotation_class else {
        return build_reference_with_error_candidate(host, &info, ConeCallDiagnostic::UnresolvedName { name: info.name, operator_token: None, receiver_type: None }, callee_source);
    };
    let Some(expanded) = annotation_class_of(&*host, class) else {
        return build_reference_with_error_candidate(host, &info, ConeCallDiagnostic::IllegalAnnotation { name: info.name }, callee_source);
    };
    let Some(constructor) = annotation_constructor(&*host, expanded) else {
        return build_reference_with_error_candidate(host, &info, ConeCallDiagnostic::NoConstructor, callee_source);
    };
    let factory = CandidateFactory::new(&*host, &info);
    let candidate = factory.create_candidate(&*host, &std::rc::Rc::new(info.clone()), CandidateSymbol::Callable(constructor), ExplicitReceiverKind::NoExplicitReceiver, None, None, None, false, false);
    let applicability = process_candidate(host, &candidate, true, false);
    create_resolved_named_reference(host, callee_source, info.name, &info, &[candidate], applicability, None, true, None, None)
}

/// The annotation class of an annotation type (`getCorrespondingClassSymbolOrNull` with
/// `classKind == ANNOTATION_CLASS`), fully expanded.
pub fn annotation_class_of(host: &dyn ResolutionHost, class: ClassSymbol) -> Option<ClassSymbol> {
    fully_expanded_class(host, class).filter(|c| super::symbol_utils::class_kind(*c) == Some(ClassKind::AnnotationClass))
}

/// `getAnnotationConstructorSymbol`: the primary constructor of an annotation class.
pub fn annotation_constructor(host: &dyn ResolutionHost, annotation_class: ClassSymbol) -> Option<ktrs_sema::symbols::CallableSymbol> {
    let mut primary = None;
    host.session().scope_session.declared_member_scope(annotation_class).process_declared_constructors(&mut |c| {
        if primary.is_none() {
            primary = Some(c);
        }
    });
    primary
}

/// `createResolvedNamedReference(...)`.
#[allow(clippy::too_many_arguments)]
fn create_resolved_named_reference(
    host: &mut dyn ResolutionHost,
    source: Source,
    name: Name,
    call_info: &CallInfo,
    candidates: &[CandidateRef],
    applicability: CandidateApplicability,
    explicit_receiver: Option<ExplicitReceiver>,
    create_resolved_reference_without_candidate_for_local_variables: bool,
    expected_call_kind: Option<CallKind>,
    expected_candidates: Option<&[CandidateRef]>,
) -> NamedReference {
    let diagnostic_or_null = |host: &mut dyn ResolutionHost| -> Option<ConeCallDiagnostic> {
        match candidates.len() {
            0 => {
                if name.as_str() == "invoke" {
                    if let Some(ExplicitReceiver::Expr(e)) = explicit_receiver {
                        if let ExprKind::Literal { rendered_value, .. } = host.expr_kind(e) {
                            return Some(ConeCallDiagnostic::FunctionExpected { expression: rendered_value, ty: host.resolved_type(e) });
                        }
                    }
                }
                let receiver_type = match explicit_receiver {
                    Some(ExplicitReceiver::Expr(e)) if !matches!(host.expr_kind(e), ExprKind::ResolvedQualifier(_)) => Some(host.resolved_type(e)),
                    _ => None,
                };
                Some(ConeCallDiagnostic::UnresolvedName { name, operator_token: call_info.operator_token(), receiver_type })
            }
            1 => {
                let c = &candidates[0];
                (!c.is_successful()).then(|| create_cone_diagnostic_for_candidate_with_error(applicability, c))
            }
            _ => Some(ConeCallDiagnostic::Ambiguity {
                name,
                applicability,
                candidates: candidates.iter().map(|c| (c.clone(), (!c.is_successful()).then(|| Box::new(create_cone_diagnostic_for_candidate_with_error(c.lowest_applicability(), c))))).collect(),
            }),
        }
    };
    let diagnostic = match expected_call_kind {
        Some(CallKind::Function) => {
            let has_value_parameters = candidates.iter().any(|c| c.symbol().callable().is_some_and(|s| !super::symbol_utils::signature(s).value_parameters.is_empty()));
            Some(ConeCallDiagnostic::FunctionCallExpected { name, has_value_parameters, original: diagnostic_or_null(host).map(Box::new) })
        }
        Some(_) => {
            let single = expected_candidates.and_then(|c| if c.len() == 1 { Some(c[0].clone()) } else { None });
            let mut symbol = single.as_ref().map(|c| c.symbol());
            if let Some(CandidateSymbol::Class(c)) = symbol {
                if let Some(e) = fully_expanded_class(&*host, c) {
                    symbol = Some(CandidateSymbol::Class(e));
                }
            }
            match symbol {
                Some(CandidateSymbol::Class(c)) if matches!(c.data().like, ClassLikeKind::Class(_)) => Some(ConeCallDiagnostic::ResolutionToClassifier { candidate: single.clone().expect("single"), class: c }),
                _ => {
                    let receiver_type = match explicit_receiver {
                        Some(ExplicitReceiver::Expr(e)) => Some(host.resolved_type(e)),
                        _ => None,
                    };
                    match receiver_type {
                        Some(rt) if !tu::is_unit(rt) => {
                            let declaration_type = symbol.and_then(|s| s.callable()).map(|s| host.return_type(s));
                            match &single {
                                Some(s) if !s.is_successful() && declaration_type.is_some_and(|t| host.session().ctx.is_some_function_type(t)) => {
                                    Some(create_cone_diagnostic_for_candidate_with_error(s.lowest_applicability(), s))
                                }
                                _ => Some(ConeCallDiagnostic::FunctionExpected { expression: name.as_str().to_string(), ty: declaration_type.unwrap_or(rt) }),
                            }
                        }
                        _ => match &single {
                            Some(s) if !s.is_successful() => Some(create_cone_diagnostic_for_candidate_with_error(s.lowest_applicability(), s)),
                            _ => Some(ConeCallDiagnostic::UnresolvedName { name, operator_token: call_info.operator_token(), receiver_type: None }),
                        },
                    }
                }
            }
        }
        None => diagnostic_or_null(host),
    };
    if let Some(diagnostic) = diagnostic {
        return match candidates {
            [single] if !diagnostic.is_unresolved_or_hidden() => NamedReference::Error { name, diagnostic, candidate: single.clone(), source },
            _ => build_reference_with_error_candidate(host, call_info, diagnostic, source),
        };
    }
    let candidate = candidates[0].clone();
    let symbol = candidate.symbol();
    let is_variable_without_type_parameters = match symbol {
        CandidateSymbol::Callable(s) => {
            candidate.symbol().is_variable() && (s.kind() != CallableKind::Property || s.data().type_parameters.is_empty())
        }
        _ => false,
    };
    let receiver_is_integer_literal = match explicit_receiver {
        Some(ExplicitReceiver::Expr(e)) => matches!(host.resolved_type(e).kind(), TypeKind::IntegerLiteral { .. }),
        _ => false,
    };
    if !candidate.used_outer_cs()
        && create_resolved_reference_without_candidate_for_local_variables
        && !receiver_is_integer_literal
        && is_variable_without_type_parameters
        && !candidate.does_resolution_result_override_other_to_preserve_compatibility()
    {
        return NamedReference::Resolved { name, symbol, source, candidate };
    }
    NamedReference::WithCandidate(candidate)
}

/// `buildReferenceWithErrorCandidate` / `createErrorReferenceWithErrorCandidate`: an error
/// candidate processed without stopping on errors (`ResolutionStageRunner.createErrorCandidate`),
/// so that its arguments become atoms (callable references are resolved by
/// `EagerResolveOfCallableReferences`, lambdas are analyzed during completion).
fn build_reference_with_error_candidate(host: &mut dyn ResolutionHost, call_info: &CallInfo, diagnostic: ConeCallDiagnostic, source: Source) -> NamedReference {
    let factory = CandidateFactory::new(&*host, call_info);
    let candidate = factory.create_error_candidate(&*host, call_info, &diagnostic);
    // Not processed (its lambdas are then analyzed by `analyze_remaining_lambda_arguments`):
    // - inside a PCLA lambda: the variables of the error candidate's lambdas would join the
    //   common system, which does not write error candidates back yet;
    // - for an ambiguity between successful candidates under EagerLambdaAnalysis, which is not
    //   ported (`runEagerLambdaAnalysisAndFilterOutInapplicableCandidates` would mostly have
    //   chosen one): the arguments completed without expected types would add errors to a
    //   false OVERLOAD_RESOLUTION_AMBIGUITY.
    let in_pcla = matches!(host.inference_session(), Some(super::completion::InferenceSession::Pcla(_)));
    let unported_eager_lambda_ambiguity = matches!(&diagnostic, ConeCallDiagnostic::Ambiguity { applicability, .. } if applicability.is_success())
        && host.session().supports(ktrs_sema::typesystem::LanguageFeature::EagerLambdaAnalysis);
    if !in_pcla && !unported_eager_lambda_ambiguity {
        process_candidate(host, &candidate, false, false);
    }
    NamedReference::Error { name: call_info.name, diagnostic, candidate, source }
}

// ----------------------------------------------------------------------------- qualifiers

/// `typeForQualifier`: the type of a qualifier used as an expression.
/// `initTypeAndObjectAccess`: (type, accessed object, resolved to companion, can be value).
fn type_for_qualifier(host: &dyn ResolutionHost, symbol: Option<ClassSymbol>) -> (TypeId, Option<ClassSymbol>, bool, bool) {
    let unit = tu::standard_types().unit;
    let Some(symbol) = symbol else { return (unit, None, false, false) };
    let Some(class) = fully_expanded_class(host, symbol) else { return (unit, None, false, false) };
    match super::symbol_utils::class_kind(class) {
        Some(ClassKind::Object) | Some(ClassKind::EnumEntry) => (crate::member_scopes::default_type(class), Some(class), false, true),
        _ => match companion_object_symbol(host, class) {
            Some(companion) => (crate::member_scopes::default_type(companion), Some(companion), true, true),
            None => (unit, None, false, false),
        },
    }
}

/// `FirResolvedQualifier.isUsedAsExpressionReceiverIn(candidate)`.
pub fn is_used_as_expression_receiver_in(host: &dyn ResolutionHost, qualifier: ExprRef, candidate: &CandidateRef) -> bool {
    let is = |a: Option<super::atoms::AtomRef>| a.and_then(|a| a.expr.expr()).is_some_and(|e| unwrap_smart_cast(host, e) == qualifier);
    let is_static = matches!(candidate.symbol(), CandidateSymbol::Callable(s) if super::symbol_utils::is_static(s));
    (is(candidate.dispatch_receiver()) && !is_static) || is(candidate.chosen_extension_receiver())
}

/// The explicit receiver when it is a (possibly smart cast) `FirResolvedQualifier`.
pub(crate) fn qualifier_receiver(host: &dyn ResolutionHost, receiver: Option<ExplicitReceiver>) -> Option<(ExprRef, Rc<ResolvedQualifier>)> {
    let Some(ExplicitReceiver::Expr(e)) = receiver else { return None };
    let e = unwrap_smart_cast(host, e);
    match host.expr_kind(e) {
        ExprKind::ResolvedQualifier(q) => Some((e, q)),
        _ => None,
    }
}

/// `qualifiedAccess.typeArguments` as qualifier type arguments (`buildResolvedQualifier`): a
/// placeholder projection becomes an invariant error type.
fn qualifier_type_arguments(type_arguments: &[super::call_info::TypeArgument]) -> Vec<Projection> {
    use super::call_info::TypeArgument;
    use ktrs_sema::types::Variance;
    type_arguments
        .iter()
        .map(|a| match *a {
            TypeArgument::Type { ty, variance: Variance::Invariant, .. } => Projection::Invariant(ty),
            TypeArgument::Type { ty, variance: Variance::In, .. } => Projection::In(ty),
            TypeArgument::Type { ty, variance: Variance::Out, .. } => Projection::Out(ty),
            TypeArgument::Star { .. } => Projection::Star,
            // `ConePlaceholderProjectionInQualifierResolution`
            TypeArgument::Placeholder { .. } => Projection::Invariant(TypeId::error(ktrs_sema::types::ErrorKind::Other("Type argument inference is not supported for qualifier resolution".into()))),
        })
        .collect()
}

/// `buildResolvedQualifierForClass(symbol, source, explicitParent, typeArguments)`.
pub fn build_resolved_qualifier_for_class(host: &dyn ResolutionHost, symbol: ClassSymbol, source: Source, explicit_parent: Option<ExprRef>, type_arguments: Vec<Projection>) -> ResolvedQualifier {
    let class_id = symbol.class_id();
    let (resolved_type, accessed_object_symbol, resolved_to_companion_object, can_be_value) = type_for_qualifier(host, Some(symbol));
    ResolvedQualifier {
        source,
        package: class_id.package(),
        relative_class_name: Some(class_id.relative()),
        symbol: Some(symbol),
        expanded_class: fully_expanded_class(host, symbol),
        type_arguments,
        resolved_type,
        accessed_object_symbol,
        resolved_to_companion_object,
        explicit_parent,
        is_fully_qualified: explicit_parent.is_some(),
        can_be_value,
        visibility_error: false,
        nested_class_accessed_via_instance_reference: None,
        type_arguments_for_outer_class: false,
    }
}

fn package_qualifier(package: FqName, source: Source, explicit_parent: Option<ExprRef>) -> ResolvedQualifier {
    ResolvedQualifier {
        source,
        package,
        relative_class_name: None,
        symbol: None,
        expanded_class: None,
        type_arguments: Vec::new(),
        resolved_type: tu::standard_types().unit,
        accessed_object_symbol: None,
        resolved_to_companion_object: false,
        explicit_parent,
        is_fully_qualified: explicit_parent.is_some(),
        can_be_value: false,
        visibility_error: false,
        nested_class_accessed_via_instance_reference: None,
        type_arguments_for_outer_class: false,
    }
}

/// `resolveRootPartOfQualifier`: a classifier by `name` (scopes of the tower, innermost first;
/// a visible one wins over invisible ones of inner scopes, and an invisible one makes the
/// qualifier carry `ConeVisibilityError`), else `continueQualifierInPackage(ROOT, name)`: a
/// top-level package, or (KT-72173, as K1) a class of the root package without import when the
/// access is a receiver (`Root.f()`).
pub fn resolve_root_part_of_qualifier(host: &dyn ResolutionHost, name: Name, source: Source, type_arguments: Vec<Projection>, is_used_as_receiver: bool) -> Option<(ResolvedQualifier, CandidateApplicability)> {
    let s = host.session();
    let context = host.tower_data_context();
    let containing: Vec<ClassSymbol> = host
        .containing_declarations()
        .iter()
        .filter_map(|d| match d {
            super::ContainingDeclaration::Class(c) => Some(*c),
            _ => None,
        })
        .collect();
    // `scope.getUnambiguousCandidate(name)` for each scope, innermost first: the candidates of a
    // scope with its best applicability (`FirTypeCandidateCollector`: RESOLVED, else
    // K2_VISIBILITY_ERROR, else HIDDEN for `@Deprecated(level = HIDDEN)`); several of them are an
    // ambiguity, and the scope gives no qualifier. The first scope with a single resolved
    // candidate wins; else the first single unsuccessful one is taken (`firstUnsuccessful`).
    let api_version = s.resolver.language(s.session).language_version;
    let unambiguous = |candidates: Vec<ClassSymbol>| -> Option<(ClassSymbol, CandidateApplicability)> {
        let mut visible: Vec<ClassSymbol> = Vec::new();
        let mut invisible: Vec<ClassSymbol> = Vec::new();
        let mut hidden: Vec<ClassSymbol> = Vec::new();
        for c in candidates {
            let list = if super::symbol_utils::is_class_deprecated_hidden(c, api_version) {
                &mut hidden
            } else if crate::visibility::is_class_visible(s.resolver, s.session, host.file(), &containing, c) {
                &mut visible
            } else {
                &mut invisible
            };
            if !list.contains(&c) {
                list.push(c);
            }
        }
        let (mut best, applicability) = if !visible.is_empty() {
            (visible, CandidateApplicability::Resolved)
        } else if !invisible.is_empty() {
            (invisible, CandidateApplicability::K2VisibilityError)
        } else {
            (hidden, CandidateApplicability::Hidden)
        };
        crate::type_resolver::filter_out_ambiguous_typealiases(&mut best, |c| Some(c.class_id()));
        match best[..] {
            [single] => Some((single, applicability)),
            _ => None,
        }
    };
    let mut scopes: Vec<Vec<ClassSymbol>> = Vec::new();
    for local in context.local_scopes().iter().rev() {
        let mut found = Vec::new();
        local.process_classifiers_by_name(name, &mut |c| found.push(c));
        scopes.push(found);
    }
    for element in context.non_local_tower_data_elements().iter().rev() {
        let mut found = Vec::new();
        match &element.scope {
            Some(TowerScope::Classifier(scope)) => scope.process_classifiers_by_name_with_substitution(s.resolver, s.session, name, &mut |c, _| {
                if let crate::scopes::ScopeClassifier::Class(c) = c {
                    found.push(c);
                }
            }),
            Some(TowerScope::Member(m)) => m.process_classifiers_by_name_with_substitution(name, &mut |c, _| {
                if let crate::member_scopes::ClassifierSymbol::Class(c) = c {
                    found.push(c);
                }
            }),
            Some(TowerScope::Local(l)) => l.process_classifiers_by_name(name, &mut |c| found.push(c)),
            None => {}
        }
        scopes.push(found);
    }
    let mut first_unsuccessful: Option<(ClassSymbol, CandidateApplicability)> = None;
    for found in scopes {
        match unambiguous(found) {
            Some((c, CandidateApplicability::Resolved)) => return Some((build_resolved_qualifier_for_class(host, c, source, None, type_arguments), CandidateApplicability::Resolved)),
            Some(unsuccessful) => {
                first_unsuccessful.get_or_insert(unsuccessful);
            }
            None => {}
        }
    }
    if let Some((c, applicability)) = first_unsuccessful {
        let mut qualifier = build_resolved_qualifier_for_class(host, c, source, None, type_arguments);
        qualifier.visibility_error = applicability == CandidateApplicability::K2VisibilityError;
        return Some((qualifier, applicability));
    }
    continue_qualifier_in_package(host, FqName::ROOT, name, source, None, type_arguments).filter(|(q, _)| is_used_as_receiver || q.symbol.is_none())
}

/// `continueQualifierInPackage(parentFqName, name, ...)`: the package `parent.name`, else the
/// top-level class `parent.name` with the type arguments written on this part
/// (`buildResolvedQualifierResult(qualifiedAccess, ...)` reads `qualifiedAccess.typeArguments`).
fn continue_qualifier_in_package(
    host: &dyn ResolutionHost,
    parent: FqName,
    name: Name,
    source: Source,
    explicit_parent: Option<ExprRef>,
    type_arguments: Vec<Projection>,
) -> Option<(ResolvedQualifier, CandidateApplicability)> {
    let s = host.session();
    let package = parent.child(name);
    // `qualifiedAccess.canBePackagePartOfQualifier()`; the annotations of the access are not read.
    let can_be_package = type_arguments.is_empty() || !s.supports(ktrs_sema::typesystem::LanguageFeature::ForbidAnnotationsTypeArgumentsAndParenthesesForPackageQualifier);
    if can_be_package && s.resolver.has_package(s.session, package) {
        return Some((package_qualifier(package, source, explicit_parent), CandidateApplicability::Resolved));
    }
    let c = s.resolver.class_like(s.session, ktrs_sema::name::ClassId::top_level(parent, name))?;
    Some((build_resolved_qualifier_for_class(host, c, source, explicit_parent, type_arguments), CandidateApplicability::Resolved))
}

/// `FirResolvedQualifier.continueQualifier(...)`: `a.b` where `a` is a qualifier.
pub fn continue_qualifier(
    host: &dyn ResolutionHost,
    receiver: &ResolvedQualifier,
    receiver_expr: ExprRef,
    name: Name,
    source: Source,
    type_arguments: Vec<Projection>,
) -> Option<(ResolvedQualifier, CandidateApplicability)> {
    let s = host.session();
    match receiver.expanded_class.or(receiver.symbol) {
        Some(class) => {
            let nested = crate::scopes::nested_classifier(s.resolver, s.session, class, name)?;
            // `getUnambiguousCandidate`: `FirTypeCandidateCollector` makes a `@Deprecated(HIDDEN)`
            // classifier a HIDDEN candidate, so a successful callable (`C.A` of a companion's `A`
            // next to a hidden `object A`) wins over it.
            let api = s.resolver.language(s.session).language_version;
            let applicability = if super::symbol_utils::is_class_deprecated_hidden(nested, api) { CandidateApplicability::Hidden } else { CandidateApplicability::Resolved };
            // `typeArgumentsForQualifier = qualifiedAccess.typeArguments + extraTypeArguments`: the
            // arguments of this part, then those of the outer parts (`Outer<Int>.Inner<Char>`);
            // `ConeTypeArgumentsForOuterClass` when the continued qualifier has type arguments.
            let mut type_arguments = type_arguments;
            type_arguments.extend(receiver.type_arguments.iter().copied());
            let mut qualifier = build_resolved_qualifier_for_class(host, nested, source, Some(receiver_expr), type_arguments);
            qualifier.type_arguments_for_outer_class = !receiver.type_arguments.is_empty();
            Some((qualifier, applicability))
        }
        None => continue_qualifier_in_package(host, receiver.package, name, source, Some(receiver_expr), type_arguments),
    }
}
