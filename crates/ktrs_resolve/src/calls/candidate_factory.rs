//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/candidate/CandidateFactory.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Call refinement extensions (compiler plugins) and wrapped integer operators
//! (`originalForWrappedIntegerOperator`) are not supported.

use std::rc::Rc;

use ktrs_sema::hir::{CallOrigin, ClassKind};
use ktrs_sema::symbols::{CallableKind, ClassLikeKind};
use ktrs_sema::typesystem::LanguageFeature;

use crate::inference::model::system::NewConstraintSystemImpl;

use super::atoms::{AtomExpr, AtomKind, AtomRef, ConeResolutionAtom};
use super::call_info::{CallInfo, CallKind, CallSite};
use super::candidate::{Candidate, CandidateInit, CandidateRef, CandidateSymbol, ExplicitReceiverKind, OriginScope, ResolutionDiagnostic};
use super::symbol_utils as su;
use super::{ExprKind, ResolutionHost};

/// `CandidateFactory`.
pub struct CandidateFactory {
    base_system: Rc<NewConstraintSystemImpl<'static>>,
}

/// `addSubsystemFromAtom`: adds the constraint system of a nested call candidate.
pub fn add_subsystem_from_atom(system: &mut NewConstraintSystemImpl<'static>, atom: &AtomRef) -> bool {
    match &atom.kind {
        AtomKind::WithCandidate { candidate } => {
            let mut cs = candidate.system();
            let storage = cs.as_read_only_storage();
            if !storage.uses_outer_cs {
                system.add_other_system(storage);
            }
            true
        }
        AtomKind::WithSingleChild { sub_atom: Some(s) } => add_subsystem_from_atom(system, s),
        _ => false,
    }
}

impl CandidateFactory {
    /// `CandidateFactory(context, callInfo)`: the base system contains the systems of the
    /// not yet completed argument calls.
    pub fn new(host: &dyn ResolutionHost, call_info: &CallInfo) -> CandidateFactory {
        if let Some(containing) = &call_info.containing_candidate_for_collection_literal {
            return CandidateFactory::for_containing_call(host, containing, Some(call_info));
        }
        let mut system = host.session().inference.create_constraint_system();
        for a in call_info.argument_atoms.iter() {
            add_subsystem_from_atom(&mut system, a);
        }
        system.as_read_only_storage();
        CandidateFactory { base_system: Rc::new(system) }
    }

    /// `createForCallableReferences(context, containingCall)`.
    pub fn for_callable_references(host: &dyn ResolutionHost, containing_call: &CandidateRef) -> CandidateFactory {
        CandidateFactory::for_containing_call(host, containing_call, None)
    }

    fn for_containing_call(host: &dyn ResolutionHost, containing_call: &CandidateRef, call_info: Option<&CallInfo>) -> CandidateFactory {
        let mut system = host.session().inference.create_constraint_system();
        system.set_base_system(containing_call.system_ref().current_storage());
        if let Some(info) = call_info {
            for a in info.argument_atoms.iter() {
                add_subsystem_from_atom(&mut system, a);
            }
        }
        system.as_read_only_storage();
        CandidateFactory { base_system: Rc::new(system) }
    }

    /// `createCandidate(callInfo, symbol, explicitReceiverKind, scope, dispatchReceiver,
    /// givenExtensionReceiver, objectsByName, isFromOriginalTypeInPresenceOfSmartCast)`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_candidate(
        &self,
        host: &dyn ResolutionHost,
        call_info: &std::rc::Rc<CallInfo>,
        symbol: CandidateSymbol,
        explicit_receiver_kind: ExplicitReceiverKind,
        scope: Option<OriginScope>,
        dispatch_receiver: Option<AtomExpr>,
        given_extension_receiver: Option<AtomExpr>,
        objects_by_name: bool,
        is_from_original_type_in_presence_of_smart_cast: bool,
    ) -> CandidateRef {
        let session = host.session();
        let symbol = unwrap_integer_operator_symbol_if_needed(host, symbol, call_info);
        let to_atom = |e: AtomExpr| -> AtomRef {
            match e {
                AtomExpr::Expr(x) => super::atoms::create_raw_atom_for_expr(host, x),
                other => ConeResolutionAtom::leaf(other),
            }
        };
        let is_from_companion_object_type_scope = match explicit_receiver_kind {
            ExplicitReceiverKind::ExtensionReceiver => is_candidate_from_companion_object_type_scope(host, given_extension_receiver.as_ref()),
            ExplicitReceiverKind::DispatchReceiver => is_candidate_from_companion_object_type_scope(host, dispatch_receiver.as_ref()),
            _ => false,
        };
        let inaccessible = |e: &Option<AtomExpr>| matches!(e, Some(AtomExpr::Implicit { value, .. }) if value.produces_inapplicable_candidate());
        let dispatch_inaccessible = inaccessible(&dispatch_receiver).then(|| dispatch_receiver.clone());
        let extension_inaccessible = inaccessible(&given_extension_receiver).then(|| given_extension_receiver.clone());
        let result = Candidate::new(CandidateInit {
            symbol,
            dispatch_receiver: dispatch_receiver.map(&to_atom),
            given_extension_receiver: given_extension_receiver.map(&to_atom),
            explicit_receiver_kind,
            base_system: self.base_system.clone(),
            call_info: call_info.clone(),
            origin_scope: scope,
            is_from_companion_object_type_scope,
            is_from_original_type_in_presence_of_smart_cast,
            session,
        });
        if let CallSite::CallableReference { .. } = call_info.call_site {
            if let CandidateSymbol::Callable(s) = symbol {
                match s.kind() {
                    CallableKind::ValueParameter | CallableKind::LocalVariable | CallableKind::Field
                        // A field that is not Java's is a backing field (`FirBackingFieldSymbol`).
                        if s.kind() != CallableKind::Field || !s.data().origin.is_java() =>
                    {
                        result.add_diagnostic(ResolutionDiagnostic::Unsupported { message: "References to variables aren't supported yet".into() });
                    }
                    CallableKind::EnumEntry => {
                        result.add_diagnostic(ResolutionDiagnostic::Unsupported { message: "References to enum entries aren't supported".into() });
                    }
                    _ => {}
                }
            }
        } else if objects_by_name && is_regular_class_without_companion(host, symbol) {
            if !call_info.is_implicit_invoke_receiver {
                result.add_diagnostic(ResolutionDiagnostic::NoCompanionObject);
            } else {
                result.add_diagnostic(ResolutionDiagnostic::InvokeReceiverNoCompanionObject);
            }
        }
        if let Some(r) = &call_info.candidate_for_common_invoke_receiver {
            if r.diagnostics().iter().any(|d| matches!(d, ResolutionDiagnostic::InvokeReceiverNoCompanionObject)) {
                let is_static = symbol.callable().is_some_and(su::is_static);
                if !is_static || !session.supports(LanguageFeature::CompanionBlocksAndExtensions) {
                    result.add_diagnostic(ResolutionDiagnostic::InvokeOnHiddenCompanionObject);
                }
            }
        }
        if call_info.origin == CallOrigin::Operator {
            let normalized = if symbol.is_function() {
                call_info.candidate_for_common_invoke_receiver.as_ref().map(|c| c.symbol()).filter(|s| !s.is_function())
            } else {
                Some(symbol)
            };
            if let Some(s) = normalized {
                result.add_diagnostic(ResolutionDiagnostic::NotFunctionAsOperator { symbol: s });
            }
        }
        for receiver in [&dispatch_inaccessible, &extension_inaccessible] {
            if let Some(Some(AtomExpr::Implicit { value, .. })) = receiver {
                result.add_diagnostic(ResolutionDiagnostic::of_inaccessible_receiver(value));
            }
        }
        // `baseConstraintStorageForCandidate` of the inference session (evaluated here: all its
        // inputs are known at creation).
        if !self.base_system.storage().uses_outer_cs {
            match host.inference_session() {
                Some(super::completion::InferenceSession::Pcla(pcla)) => {
                    if !pcla.might_be_analyzed_and_completed_independently(host, &result) {
                        pcla.with_common_system(|c| result.init_system_with_session_base(c.current_storage()));
                    }
                }
                Some(super::completion::InferenceSession::Delegate(d)) => {
                    if d.base_for_candidate(&result) {
                        d.with_current_storage(|s| result.init_system_with_session_base(s));
                    }
                }
                None => {}
            }
        }
        result
    }

    /// `createErrorCandidate(callInfo, diagnostic)`.
    pub fn create_error_candidate(&self, host: &dyn ResolutionHost, call_info: &CallInfo, diagnostic: &super::diagnostics::ConeCallDiagnostic) -> CandidateRef {
        let symbol = match call_info.call_kind {
            CallKind::VariableAccess => CandidateSymbol::ErrorProperty,
            CallKind::Function | CallKind::DelegatingConstructorCall | CallKind::CallableReference | CallKind::CollectionLiteral => CandidateSymbol::ErrorFunction,
            other => panic!("error candidate for {other:?}"),
        };
        let candidate = Candidate::new(CandidateInit {
            symbol,
            dispatch_receiver: None,
            given_extension_receiver: None,
            explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
            base_system: self.base_system.clone(),
            call_info: std::rc::Rc::new(call_info.clone()),
            origin_scope: None,
            is_from_companion_object_type_scope: false,
            is_from_original_type_in_presence_of_smart_cast: false,
            session: host.session(),
        });
        let reason: Box<str> = "error candidate".into();
        let kind = if diagnostic.is_unresolved_name() { ktrs_sema::types::ErrorKind::CannotBeResolved(reason) } else { ktrs_sema::types::ErrorKind::Other(reason) };
        candidate.error_symbol_type.set(Some(ktrs_sema::types::TypeId::error(kind)));
        // Only the delegate session's base: error candidates joining the PCLA common system are
        // not written back by the PCLA completion yet (they lose their diagnostic).
        if let Some(super::completion::InferenceSession::Delegate(d)) = host.inference_session() {
            if !self.base_system.storage().uses_outer_cs && d.base_for_candidate(&candidate) {
                d.with_current_storage(|s| candidate.init_system_with_session_base(s));
            }
        }
        candidate
    }
}

/// `isRegularClassWithoutCompanion`.
fn is_regular_class_without_companion(host: &dyn ResolutionHost, symbol: CandidateSymbol) -> bool {
    let CandidateSymbol::Class(c) = symbol else { return false };
    let Some(class) = fully_expanded_class(host, c) else { return false };
    if su::class_kind(class) == Some(ClassKind::Object) {
        return false;
    }
    match companion_object_symbol(host, class) {
        None => true,
        Some(companion) => {
            let api = host.session().resolver.language(host.session().session).language_version;
            host.session().supports(LanguageFeature::SkipHiddenObjectsInResolution) && su::is_class_deprecated_hidden(companion, api)
        }
    }
}

/// `fullyExpandedClass(session)` of a class-like symbol.
pub fn fully_expanded_class(host: &dyn ResolutionHost, c: ktrs_sema::symbols::ClassSymbol) -> Option<ktrs_sema::symbols::ClassSymbol> {
    let s = host.session();
    let mut c = c;
    for _ in 0..32 {
        match c.data().like {
            ClassLikeKind::TypeAlias => {
                let e = s.resolver.alias_expansion(c)?;
                c = s.resolver.class_like(s.session, s.ctx.fully_expanded_type(e).class_id()?)?;
            }
            _ => return Some(c),
        }
    }
    None
}

/// `companionObjectSymbol`.
pub fn companion_object_symbol(host: &dyn ResolutionHost, c: ktrs_sema::symbols::ClassSymbol) -> Option<ktrs_sema::symbols::ClassSymbol> {
    let name = c.data().companion_name()?;
    let s = host.session();
    s.resolver.class_like(s.session, c.class_id().nested(name))
}

/// `isCandidateFromCompanionObjectTypeScope`.
fn is_candidate_from_companion_object_type_scope(host: &dyn ResolutionHost, e: Option<&AtomExpr>) -> bool {
    let Some(AtomExpr::Expr(e)) = e else { return false };
    let unwrapped = match host.expr_kind(*e) {
        ExprKind::SmartCast { original, .. } => original,
        _ => *e,
    };
    let ExprKind::ResolvedQualifier(q) = host.expr_kind(unwrapped) else { return false };
    let Some(origin_class) = host.resolved_type(*e).class_id() else { return false };
    let companion = q.symbol.and_then(|s| fully_expanded_class(host, s)).and_then(|c| companion_object_symbol(host, c));
    companion.is_some_and(|c| c.class_id() == origin_class)
}

/// `unwrapIntegerOperatorSymbolIfNeeded`: a wrapped integer operator applies only when the
/// first argument is an integer literal or an integer operator call.
fn unwrap_integer_operator_symbol_if_needed(host: &dyn ResolutionHost, symbol: CandidateSymbol, call_info: &CallInfo) -> CandidateSymbol {
    let CandidateSymbol::Callable(s) = symbol else { return symbol };
    if su::signature(s).value_parameters.is_empty() {
        return symbol;
    }
    let Some(original) = super::integer_operators::original_for_wrapped_integer_operator(s) else { return symbol };
    let first_is_literal_or_operator_call = call_info.arguments.first().is_some_and(|a| match host.expr_kind(a.expr) {
        ExprKind::IntegerLiteralOperatorCall => true,
        ExprKind::Literal { .. } => matches!(host.resolved_type(a.expr).kind(), ktrs_sema::types::TypeKind::IntegerLiteral { .. }),
        _ => false,
    });
    if first_is_literal_or_operator_call {
        symbol
    } else {
        CandidateSymbol::Callable(original)
    }
}
