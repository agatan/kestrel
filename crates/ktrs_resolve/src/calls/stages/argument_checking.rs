//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/stages/
//! {ArgumentCheckingProcessor, CheckArguments}.kt, of `CheckExtensionReceiver`,
//! `CheckDispatchReceiver`, `CheckContextArguments` and `CheckLambdaAgainstTypeVariableContradiction`
//! of ResolutionStages.kt, of calls/ArgumentUtils.kt (`prepareCapturedType`,
//! `captureFromTypeParameterUpperBoundIfNeeded`, `getExpectedType`) and of
//! inference/InferenceUtils.kt (`extractLambdaInfoFromFunctionType`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.

use std::rc::Rc;

use ktrs_sema::hir::Source;
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_sema::types::{TypeId, TypeKind, TypeVarId};

use crate::inference::components::{new_type_variable, new_type_variable_for_lambda_return_type, TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE, TYPE_VARIABLE_NAME_PREFIX_FOR_LAMBDA_PARAMETER_TYPE};
use crate::inference::model::constraint::ConstraintKind;
use crate::inference::model::position::ConstraintPosition;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::java::sam::SamResolver;

use super::super::atoms::{element_of, AtomExpr, AtomKind, AtomRef, PostponedAtom};
use super::super::candidate::{Candidate, CandidateRef, CandidateSymbol, CheckerSink, FunctionConversionDescription, ParamRef, ResolutionDiagnostic, SamConversionInfo, StageResult};
use super::super::symbol_utils as su;
use super::super::{AnonymousFunctionRef, ExprKind, ExprRef, ResolutionHost};
use super::function_types as ft;

/// `ArgumentCheckingProcessor.ArgumentContext`.
pub struct ArgumentContext<'a> {
    pub containing_call_candidate: &'a CandidateRef,
    pub expected_type: Option<TypeId>,
    pub sink: Option<&'a CheckerSink<'a>>,
    pub is_receiver: bool,
    pub is_dispatch: bool,
    pub anonymous_function_if_return_expression: Option<ExprRef>,
    /// Unused (kept for symmetry with upstream's explicit `csBuilder`).
    pub cs_override: Option<&'a std::cell::RefCell<NewConstraintSystemImpl<'static>>>,
    /// The candidate whose system is `csBuilder` when it is not the containing candidate's
    /// (completion of postponed atoms uses the top-level call's system).
    pub cs_owner: Option<&'a CandidateRef>,
}

impl ArgumentContext<'_> {
    fn report(&self, d: ResolutionDiagnostic) {
        if let Some(s) = self.sink {
            s.report_diagnostic(d);
        }
    }

    fn with_cs<R>(&self, f: impl FnOnce(&mut NewConstraintSystemImpl<'static>) -> R) -> R {
        match (self.cs_override, self.cs_owner) {
            (Some(cs), _) => f(&mut cs.borrow_mut()),
            (None, Some(owner)) => f(&mut owner.system()),
            (None, None) => f(&mut self.containing_call_candidate.system()),
        }
    }
}

/// `prepareCapturedType(argumentType, session)`.
pub fn prepare_captured_type(host: &dyn ResolutionHost, argument_type: TypeId) -> TypeId {
    if tu::is_raw(argument_type) {
        return argument_type;
    }
    let ctx = host.session().ctx;
    ctx.capture_from_expression(ctx.fully_expanded_type(argument_type)).unwrap_or(argument_type)
}

/// `captureFromTypeParameterUpperBoundIfNeeded(argumentType, expectedType, session)`.
pub fn capture_from_type_parameter_upper_bound_if_needed(host: &dyn ResolutionHost, argument_type: TypeId, expected_type: TypeId) -> TypeId {
    let ctx = host.session().ctx;
    let Some(expected_class_id) = tu::class_id(expected_type.upper_bound_if_flexible()) else { return argument_type };
    let simplified = argument_type.lower_bound_if_flexible();
    let simplified = match simplified.kind() {
        TypeKind::DefinitelyNotNull { original } => *original,
        _ => simplified,
    };
    let TypeKind::TypeParameter { param, .. } = simplified.kind() else { return argument_type };
    let mut bounds = Vec::new();
    collect_upper_bounds(host, *param, &mut bounds, &mut Vec::new());
    let mut matching = bounds.into_iter().filter(|b| ctx.any_super_type_constructor(*b, |s| tu::class_id(s) == Some(expected_class_id)));
    let chosen = match (matching.next(), matching.next()) {
        (Some(c), None) => c,
        _ => return argument_type,
    };
    let Some(captured) = ctx.capture_from_expression(chosen) else { return argument_type };
    if matches!(argument_type.kind(), TypeKind::DefinitelyNotNull { .. }) {
        ctx.create_definitely_not_null(captured, false).unwrap_or(captured)
    } else {
        captured
    }
}

/// `collectUpperBounds()`: the class-like bounds reachable through type parameter bounds.
fn collect_upper_bounds(host: &dyn ResolutionHost, p: ktrs_sema::types::TypeParamId, out: &mut Vec<TypeId>, visited: &mut Vec<ktrs_sema::types::TypeParamId>) {
    if visited.contains(&p) {
        return;
    }
    visited.push(p);
    let ctx = host.session().ctx;
    for b in ctx.get_upper_bounds(p) {
        match b.lower_bound_if_flexible().kind() {
            TypeKind::TypeParameter { param, .. } => collect_upper_bounds(host, *param, out, visited),
            _ => out.push(*b),
        }
    }
}

/// `getExpectedType(session, parameter)`: the vararg element type for unwrapped vararg arguments.
pub fn get_expected_type(argument: &AtomRef, parameter: &ktrs_sema::symbols::ValueParam) -> TypeId {
    let wrapped = argument.wrapper.is_some();
    match (wrapped, parameter.vararg_element) {
        (false, Some(e)) => e,
        _ => parameter.ty,
    }
}

// ----------------------------------------------------------------------------- receivers

/// `prepareImplicitArgument`.
fn prepare_implicit_argument(host: &dyn ResolutionHost, receiver: &AtomRef, expected_type: TypeId) -> TypeId {
    let t = capture_from_type_parameter_upper_bound_if_needed(host, receiver.resolved_type(host), expected_type);
    let t = prepare_captured_type(host, t);
    match t.kind() {
        TypeKind::IntegerLiteral { lit, .. } if lit.is_operator_result => {
            host.session().ctx.possible_integer_types(t).first().copied().expect("integer operator type has possible types")
        }
        _ => t,
    }
}

/// `CheckExtensionReceiver`.
pub fn check_extension_receiver(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    if let super::super::call_info::CallSite::FunctionCall { is_implicit_invoke: true, is_call_with_explicit_receiver, .. } = candidate.call_info.call_site {
        if !super::is_invoke_from_extension_function_type(host, candidate) && is_call_with_explicit_receiver {
            sink.report_diagnostic(ResolutionDiagnostic::NoReceiverAllowed);
        }
    }
    let Some(expected_receiver_type) = candidate.symbol().callable().and_then(su::receiver_type) else { return Ok(()) };
    let ctx = host.session().ctx;
    let expected_type = candidate.substitutor().substitute_or_self(ctx, expected_receiver_type);
    let Some(given) = candidate.given_extension_receiver.clone() else { return Ok(()) };
    let prepared = prepare_implicit_argument(host, &given, expected_type);
    let expected_type = expected_type_with_numeric_class_conversion(candidate, &given, prepared, expected_type).unwrap_or(expected_type);
    let argument_context = ArgumentContext {
        containing_call_candidate: candidate,
        expected_type: Some(expected_type),
        sink: Some(sink),
        is_receiver: true,
        is_dispatch: false,
        anonymous_function_if_return_expression: None,
        cs_override: None,
        cs_owner: None,
    };
    resolve_plain_argument_type(host, &argument_context, &given, prepared, false);
    candidate.set_chosen_extension_receiver(Some(given));
    sink.yield_if_need()
}

/// `CheckDispatchReceiver`.
pub fn check_dispatch_receiver(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    if super::is_super_call(host, candidate) {
        if let CandidateSymbol::Callable(s) = candidate.symbol() {
            if super::is_abstract(s) {
                sink.report_diagnostic(ResolutionDiagnostic::ResolvedWithLowPriority);
            }
        }
    }
    let Some(dispatch) = candidate.dispatch_receiver() else { return Ok(()) };
    let ctx = host.session().ctx;
    let t = dispatch.resolved_type(host);
    let is_receiver_unsafe = !ktrs_sema::typesystem::checker::AbstractNullabilityChecker::is_subtype_of_any_ctx(ctx, t);
    let is_candidate_from_unstable_smartcast = match (candidate.origin_scope, candidate.symbol()) {
        (Some(super::super::candidate::OriginScope::Type(scope)), CandidateSymbol::Callable(s)) => crate::member_scopes::unstable_smartcast::is_symbol_from_unstable_smartcast(scope, s),
        _ => false,
    };
    // Unstable smart casts on the explicit receiver.
    let explicit = match candidate.call_info.explicit_receiver {
        Some(super::super::call_info::ExplicitReceiver::Expr(e)) => Some(e),
        _ => None,
    };
    let smartcasted = explicit.and_then(|e| {
        let e = match host.expr_kind(e) {
            ExprKind::CheckNotNull { argument, .. } => argument,
            _ => e,
        };
        match host.expr_kind(e) {
            ExprKind::SmartCast { original, is_stable, smartcast_type, .. } => Some((e, original, is_stable, smartcast_type)),
            _ => None,
        }
    });
    if let Some((e, original, false, smartcast_type)) = smartcasted {
        if is_candidate_from_unstable_smartcast || (is_receiver_unsafe && !is_unsafe_as_dispatch_receiver(ctx, smartcast_type)) {
            let target = candidate
                .symbol()
                .callable()
                .and_then(|s| crate::member_scopes::dispatch_receiver_type(host.session().scope_session.env, s))
                .map(|d| {
                    host.session()
                        .approximator
                        .approximate_to_super_type(d, ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration::FinalApproximationAfterResolutionAndInference)
                        .unwrap_or(d)
                })
                .unwrap_or(smartcast_type);
            let is_cast_to_not_null = is_type_mismatch_due_to_nullability(host, host.resolved_type(original), target);
            return sink.yield_diagnostic(ResolutionDiagnostic::UnstableSmartCast {
                argument: e,
                target_type: target,
                is_cast_to_not_null,
                is_implicit_invoke_receiver: candidate.call_info.is_implicit_invoke(),
            });
        }
    }
    if is_receiver_unsafe {
        let actual_type = match &dispatch.expr {
            AtomExpr::Expr(e) => match host.expr_kind(*e) {
                ExprKind::CheckedSafeCallSubject { original_receiver } => host.resolved_type(original_receiver),
                _ => t,
            },
            _ => t,
        };
        return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableUnsafeReceiver { actual_type });
    }
    if is_candidate_from_unstable_smartcast {
        return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableWrongReceiver { expected_type: None, actual_type: None });
    }
    Ok(())
}

fn is_unsafe_as_dispatch_receiver(ctx: ktrs_sema::typesystem::TypeContext<'_>, t: TypeId) -> bool {
    !ktrs_sema::typesystem::checker::AbstractNullabilityChecker::is_subtype_of_any_ctx(ctx, t)
}

/// `isTypeMismatchDueToNullability(actualType, expectedType)`. Asked for every argument of
/// every inapplicable candidate (1.7M times in a cold check of the 552-session benchmark, mostly
/// for the same types against the parameters of the same overloads), so the answers for types
/// it is a function of are kept per session.
pub fn is_type_mismatch_due_to_nullability(host: &dyn ResolutionHost, actual: TypeId, expected: TypeId) -> bool {
    let s = host.session();
    let compute = || {
        let ctx = s.ctx;
        let nullable_expected = ctx.with_nullability(expected, true);
        ctx.is_subtype_of_types(actual, nullable_expected, false) || {
            let not_null_actual = ctx.with_nullability(actual, false);
            ctx.is_subtype_of_types(not_null_actual, expected, false)
        }
    };
    if has_no_unique_parts(actual) && has_no_unique_parts(expected) {
        s.nullability_mismatches.get_or_insert_with((actual, expected), compute)
    } else {
        compute()
    }
}

/// Whether a type has no type variable, stub, captured or error type in it. The others are
/// unique to one constraint system or expression (never asked again), and a captured type's
/// supertypes are set after it is created, so a subtype check involving one is not a function
/// of the type. Such a type is also left unchanged by a substitution of type variables.
fn has_no_unique_parts(t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Class { args, .. } => args.iter().all(|p| p.type_or_none().is_none_or(has_no_unique_parts)),
        TypeKind::TypeParameter { .. } | TypeKind::IntegerLiteral { .. } => true,
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => has_no_unique_parts(*lower) && has_no_unique_parts(*upper),
        TypeKind::DefinitelyNotNull { original } => has_no_unique_parts(*original),
        TypeKind::Intersection { types, upper_bound_for_approximation } => {
            types.iter().all(|t| has_no_unique_parts(*t)) && upper_bound_for_approximation.is_none_or(has_no_unique_parts)
        }
        TypeKind::Captured { .. } | TypeKind::TypeVariable { .. } | TypeKind::Stub { .. } | TypeKind::Error { .. } => false,
    }
}

/// `CheckContextArguments`.
pub fn check_context_arguments(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    let Some(callable) = candidate.symbol().callable() else { return Ok(()) };
    let signature = su::signature(callable);
    let invoke_count = candidate.expected_context_parameter_count_for_invoke.get();
    let context_params: Vec<ParamRef> = match invoke_count {
        Some(n) => (0..n as u32).map(ParamRef::Value).collect(),
        None if !signature.context_parameters.is_empty() => (0..signature.context_parameters.len() as u32).map(ParamRef::Context).collect(),
        None => return Ok(()),
    };
    let s = host.session();
    if !s.supports(LanguageFeature::ContextParameters) && !s.supports(LanguageFeature::ContextReceivers) {
        sink.report_diagnostic(ResolutionDiagnostic::UnsupportedContextualDeclarationCall);
        return Ok(());
    }
    let ctx = s.ctx;
    // Implicit values grouped by their containing declaration, innermost group first.
    let values = host.tower_data_context().implicit_value_storage.implicit_values().to_vec();
    let mut groups: Vec<(crate::tower_data::ImplicitOwner, Vec<crate::tower_data::ImplicitValueRef>)> = Vec::new();
    for v in values {
        let key = v.bound_symbol.containing_declaration_if_parameter();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(v),
            None => groups.push((key, vec![v])),
        }
    }
    groups.reverse();
    let named: Vec<(ParamRef, AtomRef)> = if candidate.argument_mapping_initialized() {
        candidate.argument_mapping().iter().filter(|(_, p)| matches!(p, ParamRef::Context(_))).map(|(a, p)| (*p, a.clone())).collect()
    } else {
        Vec::new()
    };
    let mut result: Vec<AtomRef> = Vec::new();
    let mut error_reported = false;
    for p in &context_params {
        if let Some((_, a)) = named.iter().find(|(q, _)| q == p) {
            result.push(a.clone());
            continue;
        }
        let expected_type = candidate.substitutor().substitute_or_self(ctx, p.get(signature).ty);
        let mut found: Vec<(AtomRef, TypeId)> = Vec::new();
        for (_, group) in &groups {
            for v in group.iter().filter(|v| !v.is_inaccessible()) {
                let atom = super::super::atoms::ConeResolutionAtom::leaf(AtomExpr::Implicit { value: v.clone(), ty: v.ty() });
                let t = prepare_implicit_argument(host, &atom, expected_type);
                if candidate.system().is_subtype_constraint_compatible(t, expected_type) {
                    found.push((atom, t));
                }
            }
            if !found.is_empty() {
                break;
            }
        }
        match found.len() {
            0 => {
                sink.report_diagnostic(ResolutionDiagnostic::NoContextArgument { parameter: *p });
                error_reported = true;
            }
            1 => {
                let (atom, t) = found.pop().expect("one");
                candidate.system().add_subtype_constraint(t, expected_type, ConstraintPosition::SimpleConstraintSystem);
                result.push(atom);
            }
            _ => {
                sink.report_diagnostic(ResolutionDiagnostic::AmbiguousContextArgument { parameter: *p });
                error_reported = true;
            }
        }
    }
    let resulting = (!error_reported).then_some(result);
    match invoke_count {
        None => candidate.set_context_arguments(resulting),
        Some(n) => {
            let prefix: Vec<AtomRef> = (0..n)
                .map(|i| match &resulting {
                    Some(r) => r[i].clone(),
                    None => super::super::atoms::ConeResolutionAtom::leaf(AtomExpr::Stub { ty: Some(ctx.create_error_type("Unresolved context argument", None)), source: Source::NONE }),
                })
                .collect();
            candidate.replace_argument_prefix(prefix);
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------- arguments

/// `CheckArguments`.
pub fn check_arguments(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    let mapping = candidate.argument_mapping().clone();
    let arguments = candidate.arguments().clone();
    let is_invoke_from_extension_function_type = super::is_invoke_from_extension_function_type(host, candidate);
    let contradiction_is_already_reported = candidate.system().has_contradiction() && !super::super::candidate::all_successful(&candidate.diagnostics());
    let context_arguments_of_invoke = candidate.expected_context_parameter_count_for_invoke.get().unwrap_or(0);
    let signature = candidate.signature();
    for (index, argument) in arguments.iter().enumerate() {
        if index < context_arguments_of_invoke {
            continue;
        }
        if let AtomExpr::Implicit { value, .. } = &argument.expr {
            if value.produces_inapplicable_candidate() {
                sink.report_diagnostic(ResolutionDiagnostic::of_inaccessible_receiver(value));
            }
        }
        let parameter = mapping.iter().find(|(a, _)| Rc::ptr_eq(a, argument)).map(|(_, p)| *p);
        let expected_type = match (parameter, signature) {
            (Some(p), Some(sig)) => Some(prepare_expected_type(host, candidate, argument, p.get(sig))),
            _ => None,
        };
        let argument_context = ArgumentContext {
            containing_call_candidate: candidate,
            expected_type,
            sink: Some(sink),
            is_receiver: index == 0 && is_invoke_from_extension_function_type,
            is_dispatch: false,
            anonymous_function_if_return_expression: None,
            cs_override: None,
            cs_owner: None,
        };
        resolve_argument_expression(host, &argument_context, argument);
    }
    if candidate.system().has_contradiction() && !candidate.call_info.arguments.is_empty() {
        if !contradiction_is_already_reported {
            return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableCandidate);
        }
    } else if should_have_low_priority_due_to_sam(host, candidate) {
        if !host.session().supports(LanguageFeature::DisableCompatibilityModeForNewInference) {
            sink.report_diagnostic(ResolutionDiagnostic::LowerPriorityToPreserveCompatibility);
        }
    } else if candidate.uses_numeric_class_conversion() {
        sink.report_diagnostic(ResolutionDiagnostic::LowerPriorityForNumericClassConversion);
    }
    Ok(())
}

/// `shouldHaveLowPriorityDueToSAM` (Java SAM types used by a non-Java candidate).
pub(crate) fn should_have_low_priority_due_to_sam(host: &dyn ResolutionHost, candidate: &Candidate) -> bool {
    if !candidate.uses_sam_conversion() {
        return false;
    }
    let Some(s) = candidate.symbol().callable() else { return false };
    if su::is_java_or_enhancement(s) {
        return false;
    }
    let sam = SamResolver { ss: host.session().scope_session };
    let Some(sig) = candidate.signature() else { return false };
    candidate.argument_mapping().iter().any(|(_, p)| {
        let t = p.get(sig).ty;
        sam.sam_info_for_possible_sam_type(t).is_some()
            && t.class_id().and_then(|c| host.session().resolver.class_like(host.session().session, c)).is_some_and(|c| c.data().origin.is_java())
    })
}

/// `prepareExpectedType(callInfo, argument, parameter)`.
fn prepare_expected_type(host: &dyn ResolutionHost, candidate: &Candidate, argument: &AtomRef, parameter: &ktrs_sema::symbols::ValueParam) -> TypeId {
    let basic = get_expected_type(argument, parameter);
    let ctx = host.session().ctx;
    let expected = expected_type_with_sam_conversion(host, candidate, argument, basic)
        .unwrap_or(basic);
    candidate.substitutor().substitute_or_self(ctx, expected)
}

fn unwrap_argument_expr(argument: &AtomRef) -> Option<ExprRef> {
    argument.expr.expr()
}

/// `getExpectedTypeWithSAMConversion`.
fn expected_type_with_sam_conversion(host: &dyn ResolutionHost, candidate: &Candidate, argument: &AtomRef, candidate_expected_type: TypeId) -> Option<TypeId> {
    let ctx = host.session().ctx;
    if ctx.is_some_function_type(candidate_expected_type) {
        return None;
    }
    let sam = SamResolver { ss: host.session().scope_session };
    let info = sam.sam_info_for_possible_sam_type(candidate_expected_type)?;
    let e = unwrap_argument_expr(argument)?;
    if !should_use_sam_conversion(host, candidate, e, candidate_expected_type) {
        return None;
    }
    candidate.set_sam_conversion_of_argument(e, SamConversionInfo { function_type: info.functional_type, sam_type: info.sam_type });
    Some(info.functional_type)
}

/// `shouldUseSamConversion`.
fn should_use_sam_conversion(host: &dyn ResolutionHost, candidate: &Candidate, e: ExprRef, candidate_expected_type: TypeId) -> bool {
    match host.expr_kind(e) {
        ExprKind::CollectionLiteral => return false,
        ExprKind::AnonymousFunction(_) | ExprKind::CallableReference(_) => return true,
        ExprKind::Other { candidate: Some(inner) } => {
            let ctx = host.session().ctx;
            let t = host.resolved_type(e);
            if inner.postponed_atoms.borrow().iter().any(|a| a.as_lambda_with_tv().is_some() && a.expected_type_of().is_some_and(|x| ctx.type_constructor(x) == ctx.type_constructor(t))) {
                return true;
            }
        }
        _ => {}
    }
    let ctx = host.session().ctx;
    let expression_type = host.resolved_type(e);
    let substituted = candidate.substitutor().substitute_or_self(ctx, candidate_expected_type);
    if candidate.system().is_subtype_constraint_compatible(expression_type, substituted) {
        return false;
    }
    ctx.any_super_type_constructor(expression_type, |s| ctx.is_some_function_type(s))
}


/// `getExpectedTypeWithNumericClassConversion`: only with `NumericClassConversions` (not
/// enabled by any stable language version).
fn expected_type_with_numeric_class_conversion(candidate: &Candidate, _argument: &AtomRef, _argument_type: TypeId, _expected: TypeId) -> Option<TypeId> {
    if !candidate.session.supports(LanguageFeature::ImplicitSignedToUnsignedIntegerConversion) {
        return None;
    }
    None
}

/// `ArgumentCheckingProcessor.resolveArgumentExpression(atom)`.
pub fn resolve_argument_expression(host: &mut dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef) {
    match &atom.kind {
        AtomKind::WithPostponedChild { .. } => {
            let e = atom.expr.expr().expect("postponed child atom of an expression");
            match host.expr_kind(e) {
                ExprKind::AnonymousFunction(f) => preprocess_lambda_argument(host, c, atom, f),
                ExprKind::CallableReference(_) => preprocess_callable_reference(host, c, atom, e),
                ExprKind::CollectionLiteral => {
                    // `useArrayLiteralResolution()`: collection literals are array literals
                    // (annotation arguments) until the `CollectionLiterals` feature.
                    atom.set_postponed_sub_atom(super::super::atoms::ConeResolutionAtom::leaf(AtomExpr::Expr(e)));
                    let sub = atom.sub_atom().expect("sub atom");
                    resolve_argument_expression(host, c, &sub);
                }
                other => panic!("Unknown kind of atom with postponed child: {other:?}"),
            }
        }
        AtomKind::SimpleLeaf | AtomKind::WithCandidate { .. } => resolve_plain_expression_argument(host, c, atom, false),
        AtomKind::Postponed(_) => panic!("Unexpected type of atom: postponed"),
        AtomKind::WithSingleChild { sub_atom } => {
            if atom.wrapper.is_some() {
                match sub_atom {
                    Some(s) => resolve_argument_expression(host, c, s),
                    None => resolve_plain_expression_argument(host, c, atom, false),
                }
                return;
            }
            let e = atom.expr.expr().expect("single child atom of an expression");
            match host.expr_kind(e) {
                ExprKind::SafeCall { .. } => match sub_atom {
                    None => {
                        let unit = tu::standard_types().unit;
                        check_applicability_for_argument_type(host, c, atom, unit, ConstraintPosition::SimpleConstraintSystem);
                    }
                    Some(selector) => resolve_plain_expression_argument(host, c, selector, true),
                },
                ExprKind::Block { .. } => match sub_atom {
                    None => {
                        let nc = ArgumentContext { is_receiver: false, is_dispatch: false, ..*c };
                        let t = host.resolved_type(e);
                        check_applicability_for_argument_type(host, &nc, atom, t, ConstraintPosition::SimpleConstraintSystem);
                    }
                    Some(last) => resolve_argument_expression(host, c, last),
                },
                _ => match sub_atom {
                    None => resolve_plain_expression_argument(host, c, atom, false),
                    Some(s) => resolve_argument_expression(host, c, s),
                },
            }
        }
    }
}

impl Clone for ArgumentContext<'_> {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for ArgumentContext<'_> {}

fn resolve_plain_expression_argument(host: &mut dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, use_nullable_argument_type: bool) {
    if c.expected_type.is_none() {
        return;
    }
    let t = atom.resolved_type(host);
    resolve_plain_argument_type(host, c, atom, t, use_nullable_argument_type);
}

fn create_argument_constraint_position(c: &ArgumentContext<'_>, atom: &AtomRef) -> ConstraintPosition {
    match c.anonymous_function_if_return_expression {
        None => ConstraintPosition::RegularArgument { argument: atom.element_ref() },
        Some(f) => ConstraintPosition::LambdaArgument { anonymous_function: element_of(f), return_expression: Some(atom.element_ref()), with_coercion_to_unit: false },
    }
}

/// `resolvePlainArgumentType`.
pub fn resolve_plain_argument_type(host: &mut dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, argument_type: TypeId, use_nullable_argument_type: bool) {
    let position = if c.is_receiver { ConstraintPosition::Receiver { receiver: atom.element_ref() } } else { create_argument_constraint_position(c, atom) };
    let ctx = host.session().ctx;
    let captured = prepare_captured_type(host, argument_type);
    let mut argument_type_for_applicability_check = if use_nullable_argument_type { ctx.with_nullability(captured, true) } else { captured };
    if let Some(expected_type) = c.expected_type {
        if should_run_conversion(host, c) {
            let mut is_from_simple_to_custom = false;
            let mut is_for_unit_coercion = false;
            let mut original_function_type = None;
            if let Some((after, original)) = argument_type_with_custom_conversion(host, expected_type, argument_type_for_applicability_check) {
                argument_type_for_applicability_check = after;
                original_function_type = Some(original);
                is_from_simple_to_custom = true;
            }
            if let Some((after, original)) = argument_type_with_unit_conversion(host, c, expected_type, argument_type_for_applicability_check) {
                argument_type_for_applicability_check = after;
                original_function_type.get_or_insert(original);
                is_for_unit_coercion = true;
            }
            if is_from_simple_to_custom || is_for_unit_coercion {
                if let Some(e) = atom.expr.expr() {
                    c.containing_call_candidate.add_function_kind_conversion_of_argument(
                        e,
                        FunctionConversionDescription {
                            is_from_simple_to_custom,
                            is_for_unit_coercion,
                            expected_type,
                            original_argument_as_function_type: original_function_type.expect("original function type"),
                        },
                    );
                }
            }
        }
    }
    check_applicability_for_argument_type(host, c, atom, argument_type_for_applicability_check, position);
}

fn should_run_conversion(host: &dyn ResolutionHost, c: &ArgumentContext<'_>) -> bool {
    if c.anonymous_function_if_return_expression.is_some() {
        return !host.session().supports(LanguageFeature::DoNotRunSuspendConversionForLambdaReturnStatements);
    }
    // Receivers too: `(::f).ext()` with `fun (suspend () -> Unit).ext()` (KT-46288).
    true
}

/// `argumentTypeWithCustomConversion` (suspend conversion).
fn argument_type_with_custom_conversion(host: &dyn ResolutionHost, expected_type: TypeId, argument_type: TypeId) -> Option<(TypeId, TypeId)> {
    let ctx = host.session().ctx;
    let expected_kind = ctx.function_type_kind(expected_type)?;
    if matches!(expected_kind, FunctionTypeKind::Function | FunctionTypeKind::KFunction) {
        return None;
    }
    // `supportsConversionFromSimpleFunctionType`: only `SuspendFunction` among builtin kinds.
    if expected_kind != FunctionTypeKind::SuspendFunction {
        return None;
    }
    let expected_function_type = ft::custom_function_type_to_simple_function_type(ctx, expected_type);
    if !ctx.is_some_function_type(argument_type) && !ctx.any_super_type_constructor(argument_type, |s| ctx.is_some_function_type(s)) {
        return None;
    }
    let ctor = ctx.type_constructor(expected_function_type);
    let function_type = ctx.fast_corresponding_supertypes(tu::unwrap_lower_bound(argument_type), ctor)?.first().copied()?;
    let function_type = ctx.with_nullability(function_type, expected_function_type.is_marked_nullable());
    let args: Vec<TypeId> = function_type.type_arguments().iter().map(|p| p.type_or_none().unwrap_or(tu::standard_types().nullable_any)).collect();
    if args.is_empty() {
        return None;
    }
    let (ret, params) = args.split_last().expect("non-empty");
    Some((ft::create_function_type(expected_kind, params, None, *ret, &[], false), function_type))
}

/// `argumentTypeWithUnitConversion`.
fn argument_type_with_unit_conversion(host: &dyn ResolutionHost, c: &ArgumentContext<'_>, expected_type: TypeId, argument_type: TypeId) -> Option<(TypeId, TypeId)> {
    if !host.session().supports(LanguageFeature::UnitConversionsOnArbitraryExpressions) {
        return None;
    }
    let ctx = host.session().ctx;
    ctx.function_type_kind(expected_type)?;
    let expected_class_like = expected_type.lower_bound_if_flexible();
    if !matches!(expected_class_like.kind(), TypeKind::Class { .. }) {
        return None;
    }
    if c.with_cs(|cs| cs.is_subtype_constraint_compatible(argument_type, expected_type)) {
        return None;
    }
    let expected_return_type = ft::return_type(ctx, expected_class_like);
    if !tu::is_unit(expected_return_type.lower_bound_if_flexible()) {
        return None;
    }
    let mut state = ctx.new_type_checker_state(false, false);
    let found = ktrs_sema::typesystem::checker::AbstractTypeChecker::find_corresponding_supertypes(&mut state, tu::unwrap_lower_bound(argument_type), ctx.type_constructor(expected_class_like));
    let [argument_as_function_type] = found.as_slice() else { return None };
    let argument_as_function_type = *argument_as_function_type;
    if tu::is_unit(ft::return_type(ctx, argument_as_function_type)) {
        return None;
    }
    let mut args: Vec<ktrs_sema::types::Projection> = argument_as_function_type.type_arguments().to_vec();
    let last = args.len() - 1;
    args[last] = ktrs_sema::types::Projection::Invariant(expected_return_type);
    Some((tu::with_arguments(argument_as_function_type, &args), argument_as_function_type))
}

/// `checkApplicabilityForArgumentType`.
fn check_applicability_for_argument_type(host: &mut dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, argument_type_before_capturing: TypeId, position: ConstraintPosition) {
    let Some(expected_type) = c.expected_type else { return };
    let ctx = host.session().ctx;
    let argument_type = capture_from_type_parameter_upper_bound_if_needed(host, argument_type_before_capturing, expected_type);
    if c.is_receiver && c.is_dispatch {
        if !tu::is_marked_or_flexibly_nullable(expected_type) && argument_type.is_marked_nullable() {
            c.report(ResolutionDiagnostic::InapplicableWrongReceiver { expected_type: None, actual_type: None });
        }
        return;
    }
    if c.with_cs(|cs| cs.add_subtype_constraint_if_compatible(argument_type, expected_type, position.clone())) {
        return;
    }
    if let Some(e) = atom.expr.expr() {
        if let ExprKind::SmartCast { is_stable: false, smartcast_type, .. } = host.expr_kind(e) {
            if c.with_cs(|cs| cs.add_subtype_constraint_if_compatible(smartcast_type, expected_type, position.clone())) {
                c.report(ResolutionDiagnostic::UnstableSmartCast {
                    argument: e,
                    target_type: expected_type,
                    is_cast_to_not_null: is_type_mismatch_due_to_nullability(host, argument_type, expected_type),
                    is_implicit_invoke_receiver: false,
                });
                return;
            }
        }
    }
    if !c.is_receiver {
        let d = subtype_error(host, c, atom, argument_type, expected_type);
        c.report(d);
        return;
    }
    let nullable_expected = ctx.with_nullability(expected_type, true);
    if c.with_cs(|cs| cs.add_subtype_constraint_if_compatible(argument_type, nullable_expected, position.clone())) {
        let actual_type = match atom.expr.expr().map(|e| host.expr_kind(e)) {
            Some(ExprKind::CheckedSafeCallSubject { original_receiver }) => host.resolved_type(original_receiver),
            _ => argument_type,
        };
        c.report(ResolutionDiagnostic::InapplicableUnsafeReceiver { actual_type });
    } else {
        c.with_cs(|cs| cs.add_subtype_constraint(argument_type, expected_type, position));
        c.report(ResolutionDiagnostic::InapplicableWrongReceiver { expected_type: None, actual_type: None });
    }
}

/// `subtypeError`.
fn subtype_error(host: &dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, argument_type: TypeId, expected_type: TypeId) -> ResolutionDiagnostic {
    let is_null_literal = atom.expr.expr().is_some_and(|e| matches!(host.expr_kind(e), ExprKind::Literal { is_null: true, .. }));
    if is_null_literal && !tu::is_marked_or_flexibly_nullable(expected_type) {
        return ResolutionDiagnostic::NullForNotNullType { argument: atom.clone(), expected_type };
    }
    if argument_type.is_error() || expected_type.is_error() {
        return ResolutionDiagnostic::ErrorTypeInArguments;
    }
    // Without type variables (also none inside captured or error types) the substitution is the
    // identity; building the substitutor for every inapplicable overload was 1% of a cold check.
    let (prepared_expected, prepared_actual) = if has_no_unique_parts(expected_type) && has_no_unique_parts(argument_type) {
        (expected_type, argument_type)
    } else {
        c.with_cs(|cs| (prepare_type_for_argument_type_mismatch(cs, expected_type), prepare_type_for_argument_type_mismatch(cs, argument_type)))
    };
    ResolutionDiagnostic::ArgumentTypeMismatch {
        expected_type: prepared_expected,
        actual_type: prepared_actual,
        argument: atom.clone(),
        is_mismatch_due_to_nullability: is_type_mismatch_due_to_nullability(host, argument_type, expected_type),
        anonymous_function_if_return_expression: c.anonymous_function_if_return_expression,
        system_had_contradiction: c.with_cs(|cs| cs.has_contradiction()),
    }
}

/// `prepareTypeForArgumentTypeMismatch`: substitutes fixed type variables of the system.
fn prepare_type_for_argument_type_mismatch(cs: &NewConstraintSystemImpl<'static>, t: TypeId) -> TypeId {
    use ktrs_sema::typesystem::substitution::ConeSubstitutor;
    let s = cs.build_current_substitutor();
    s.substitute_or_self(cs.ctx(), t)
}

fn preprocess_callable_reference(host: &mut dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, e: ExprRef) {
    let lhs = super::callable_references::resolve_lhs_as_type(host, e);
    let postponed = PostponedAtom::resolved_callable_reference(host.session(), e, c.expected_type, lhs, c.containing_call_candidate, c.anonymous_function_if_return_expression);
    atom.set_postponed_sub_atom(super::super::atoms::ConeResolutionAtom::postponed(AtomExpr::Expr(e), postponed.clone()));
    c.containing_call_candidate.add_postponed_atom(postponed);
}

fn preprocess_lambda_argument(host: &mut dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, f: AnonymousFunctionRef) {
    if create_lambda_with_type_variable_as_expected_type_atom_if_needed(host, c, atom, &f) {
        return;
    }
    create_resolved_lambda_atom(host, c, atom, f, false, None);
}

/// `createLambdaWithTypeVariableAsExpectedTypeAtomIfNeeded`.
fn create_lambda_with_type_variable_as_expected_type_atom_if_needed(host: &dyn ResolutionHost, c: &ArgumentContext<'_>, atom: &AtomRef, f: &AnonymousFunctionRef) -> bool {
    let Some(expected_type) = c.expected_type else { return false };
    let ctx = host.session().ctx;
    let is_tv = c.with_cs(|cs| cs.is_type_variable(expected_type));
    if !is_tv {
        return false;
    }
    let TypeKind::TypeVariable { var, .. } = ctx.lower_bound_if_flexible(expected_type).kind() else { return false };
    let explicit_type_argument = c.with_cs(|cs| {
        let v = cs.not_fixed_type_variables().get(var)?;
        Some(v.constraints_snapshot().iter().find(|cn| cn.kind == ConstraintKind::Equality && matches!(cn.position.from(), ConstraintPosition::ExplicitTypeParameter { .. })).map(|cn| cn.type_))
    });
    let Some(explicit) = explicit_type_argument else { return false };
    if let Some(t) = explicit {
        if t.type_arguments().is_empty() {
            return false;
        }
    }
    let postponed = PostponedAtom::lambda_with_type_variable_as_expected_type(host.session(), f.clone(), expected_type, c.containing_call_candidate, c.anonymous_function_if_return_expression);
    c.containing_call_candidate.add_postponed_atom(postponed.clone());
    atom.set_postponed_sub_atom(super::super::atoms::ConeResolutionAtom::postponed(AtomExpr::Expr(f.expr), postponed));
    true
}

/// `createResolvedLambdaAtom(atom, duringCompletion, returnTypeVariable)`.
pub fn create_resolved_lambda_atom(
    host: &dyn ResolutionHost,
    c: &ArgumentContext<'_>,
    atom: &AtomRef,
    f: AnonymousFunctionRef,
    during_completion: bool,
    return_type_variable: Option<TypeVarId>,
) -> Rc<PostponedAtom> {
    let resolved = extract_lambda_info_from_function_type(host, c.expected_type, &f, return_type_variable, during_completion, Some(c.containing_call_candidate))
        .unwrap_or_else(|| extract_lambda_info(host, c, &f));
    atom.set_postponed_sub_atom(super::super::atoms::ConeResolutionAtom::postponed(AtomExpr::Expr(f.expr), resolved.clone()));
    c.containing_call_candidate.add_postponed_atom(resolved.clone());
    if let Some(expected_type) = c.expected_type {
        let l = resolved.as_lambda().expect("resolved lambda");
        let kind = if f.is_suspend { Some(FunctionTypeKind::SuspendFunction) } else { None }
            .or_else(|| l.expected_function_type_kind.map(|k| k.non_reflect_kind()))
            .unwrap_or(FunctionTypeKind::Function);
        let lambda_type = ft::create_function_type(kind, &l.parameter_types, l.receiver_type, l.return_type(), &l.context_parameter_types, false);
        let position = match c.anonymous_function_if_return_expression {
            None => ConstraintPosition::RegularArgument { argument: element_of(f.expr) },
            Some(af) => ConstraintPosition::LambdaArgument { anonymous_function: element_of(af), return_expression: Some(element_of(f.expr)), with_coercion_to_unit: false },
        };
        if during_completion {
            c.with_cs(|cs| cs.add_subtype_constraint(lambda_type, expected_type, position));
        } else if !c.with_cs(|cs| cs.add_subtype_constraint_if_compatible(lambda_type, expected_type, position)) {
            c.report(ResolutionDiagnostic::ArgumentTypeMismatch {
                expected_type,
                actual_type: lambda_type,
                argument: atom.clone(),
                is_mismatch_due_to_nullability: is_type_mismatch_due_to_nullability(host, lambda_type, expected_type),
                anonymous_function_if_return_expression: c.anonymous_function_if_return_expression,
                system_had_contradiction: false,
            });
        }
    }
    resolved
}

/// `extractLambdaInfo(argument, sourceForFunctionExpression)`.
fn extract_lambda_info(host: &dyn ResolutionHost, c: &ArgumentContext<'_>, f: &AnonymousFunctionRef) -> Rc<PostponedAtom> {
    let type_variable = new_type_variable_for_lambda_return_type(TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE);
    let tv_type = TypeId::of(TypeKind::TypeVariable { var: type_variable, nullable: false });
    let receiver_type = f.receiver_type;
    let return_type = f.return_type.unwrap_or(tv_type);
    let parameters: Vec<TypeId> = f
        .value_parameter_types
        .iter()
        .enumerate()
        .map(|(i, t)| {
            t.unwrap_or_else(|| {
                let v = new_type_variable(&format!("{TYPE_VARIABLE_NAME_PREFIX_FOR_LAMBDA_PARAMETER_TYPE}{i}"), None, ktrs_sema::types::TypeVarKind::LambdaParameterType);
                c.with_cs(|cs| cs.register_variable(v));
                TypeId::of(TypeKind::TypeVariable { var: v, nullable: false })
            })
        })
        .collect();
    let context_parameters = f.context_parameter_types.clone();
    let new_type_variable_used = return_type == tv_type;
    if new_type_variable_used {
        c.with_cs(|cs| cs.register_variable(type_variable));
    }
    PostponedAtom::resolved_lambda(
        host.session(),
        f.clone(),
        c.expected_type,
        None,
        receiver_type,
        context_parameters,
        parameters,
        return_type,
        new_type_variable_used.then_some(type_variable),
        false,
        Some(c.containing_call_candidate),
        Some(f.source),
    )
}

/// `extractLambdaInfoFromFunctionType`.
pub fn extract_lambda_info_from_function_type(
    host: &dyn ResolutionHost,
    expected_type: Option<TypeId>,
    lambda: &AnonymousFunctionRef,
    return_type_variable: Option<TypeVarId>,
    allow_coercion_to_extension_receiver: bool,
    containing_call_candidate: Option<&CandidateRef>,
) -> Option<Rc<PostponedAtom>> {
    let ctx = host.session().ctx;
    let expected_class_like = ctx.fully_expanded_type(expected_type?).lower_bound_if_flexible();
    if !matches!(expected_class_like.kind(), TypeKind::Class { .. }) {
        return None;
    }
    let expected_function_kind = ctx.function_type_kind(expected_class_like)?;
    let actual_function_kind = if lambda.is_suspend {
        Some(FunctionTypeKind::SuspendFunction)
    } else if !lambda.is_lambda {
        Some(FunctionTypeKind::Function)
    } else {
        None
    };
    let return_type = lambda.return_type.unwrap_or_else(|| ft::return_type(ctx, expected_class_like));
    let receiver_type = if lambda.is_lambda { ft::receiver_type(ctx, expected_class_like) } else { lambda.receiver_type };
    let context_parameter_number = if lambda.is_lambda { ft::context_parameter_number(expected_class_like) } else { lambda.context_parameter_types.len() };
    let value_parameters_types_including_receiver = ft::value_parameter_types_including_receiver(ctx, expected_class_like);
    let is_extension_function_type = ctx.is_extension_function_type(expected_class_like);
    let to_drop = usize::from(receiver_type.is_some() && is_extension_function_type) + context_parameter_number;
    let expected_parameters: Vec<TypeId> = value_parameters_types_including_receiver.iter().skip(to_drop).map(|t| ft::remove_parameter_name_annotation(*t)).collect();
    let mut coerce_first_parameter_to_extension_receiver = false;
    let argument_value_parameters = &lambda.value_parameter_types;
    let parameters: Vec<TypeId> = if lambda.is_lambda && !lambda.has_explicit_parameter_list && expected_parameters.len() < 2 {
        expected_parameters.clone()
    } else {
        if allow_coercion_to_extension_receiver && lambda.is_lambda && is_extension_function_type && value_parameters_types_including_receiver.len() == argument_value_parameters.len() {
            // (pre-2.4: only when the first declared parameter type is the extension receiver type)
            if host.session().supports(LanguageFeature::LexicographicVariableReadinessCalculation)
                || argument_value_parameters.first().copied().flatten() == value_parameters_types_including_receiver.first().copied()
            {
                coerce_first_parameter_to_extension_receiver = true;
            }
        }
        let skipped = usize::from(coerce_first_parameter_to_extension_receiver);
        argument_value_parameters[skipped..]
            .iter()
            .enumerate()
            .map(|(i, t)| {
                t.or_else(|| expected_parameters.get(i).copied()).unwrap_or_else(|| {
                    // `ConeCannotInferValueParameterType(parameter, "Lambda or anonymous function has
                    // more parameters than expected")`.
                    let parameter = lambda.value_parameter_names.get(i + skipped).copied();
                    TypeId::error(ktrs_sema::types::ErrorKind::CannotInferValueParameterType { parameter, top_level_lambda: false })
                })
            })
            .collect()
    };
    let context_parameters: Vec<TypeId> = if context_parameter_number == 0 {
        Vec::new()
    } else if lambda.is_lambda {
        value_parameters_types_including_receiver[..context_parameter_number].to_vec()
    } else {
        lambda.context_parameter_types.clone()
    };
    Some(PostponedAtom::resolved_lambda(
        host.session(),
        lambda.clone(),
        Some(expected_class_like),
        Some(actual_function_kind.unwrap_or(expected_function_kind)),
        receiver_type,
        context_parameters,
        parameters,
        return_type,
        return_type_variable,
        coerce_first_parameter_to_extension_receiver,
        containing_call_candidate,
        Some(lambda.source),
    ))
}

/// `CheckLambdaAgainstTypeVariableContradiction`.
pub fn check_lambda_against_type_variable_contradiction(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    if !host.session().supports(LanguageFeature::CheckLambdaAgainstTypeVariableContradictionInResolution) {
        return Ok(());
    }
    if candidate.system().has_contradiction() {
        return Ok(());
    }
    let ctx = host.session().ctx;
    let atoms = candidate.postponed_atoms.borrow().clone();
    for a in atoms {
        let Some(l) = a.as_lambda_with_tv() else { continue };
        let expected_type = a.expected_type_of().expect("lambda with type variable has an expected type");
        let has_function_type_constraint = {
            let cs = candidate.system_ref();
            match ctx.lower_bound_if_flexible(expected_type).kind() {
                TypeKind::TypeVariable { var, .. } => cs
                    .not_fixed_type_variables()
                    .get(var)
                    .is_some_and(|v| v.constraints_snapshot().iter().any(|cn| ctx.is_some_function_type(cn.type_))),
                _ => false,
            }
        };
        if has_function_type_constraint {
            continue;
        }
        let lambda_type = TypeId::class(standard_class_ids().function, smallvec::smallvec![ktrs_sema::types::Projection::Invariant(tu::standard_types().nothing)], false);
        if !candidate.system().is_subtype_constraint_compatible(lambda_type, expected_type) {
            let atom = super::super::atoms::ConeResolutionAtom::leaf(AtomExpr::Expr(l.anonymous_function.expr));
            sink.report_diagnostic(ResolutionDiagnostic::ArgumentTypeMismatch {
                expected_type,
                actual_type: lambda_type,
                argument: atom,
                is_mismatch_due_to_nullability: false,
                anonymous_function_if_return_expression: None,
                system_had_contradiction: false,
            });
        }
    }
    Ok(())
}
