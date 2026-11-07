//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/stages/
//! CheckCallableReferenceExpectedType.kt, of the `EagerResolveOfCallableReferences` stage of
//! ResolutionStages.kt, of calls/CallableReferenceAdaptation.kt, of `createKPropertyType`
//! (ResolveUtils.kt) and of FirCallableReferenceLhsResolver.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Not ported yet: vararg adaptation of callable references (`varargParameterTypeByExpectedParameter`)
//! and suspend conversion of references (`CallableReferenceConversionStrategy.CustomConversion`);
//! references needing them are inapplicable.

use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::symbols::{status_flags as sf, CallableKind};
use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::{Args, Projection, TypeId, TypeKind};

use crate::inference::model::position::{CandidateApplicability, ConstraintPosition};

use super::super::atoms::{element_of, AtomExpr, ConeResolutionAtom};
use super::super::call_info::{CallableReferenceLhsAsType, ExplicitReceiver};
use super::super::candidate::{CallableReferenceAdaptation, Candidate, CandidateRef, CandidateSymbol, CheckerSink, ResolutionDiagnostic, ResolvedCallArgumentKind, StageResult};
use super::super::symbol_utils as su;
use super::super::{ExprKind, ExprRef, ResolutionHost};
use super::arguments_mapper::{map_arguments, ResolvedCallArgument};
use super::function_types as ft;

/// `createKPropertyType(receiverType, rawReturnType, isMutable)`.
pub fn create_kproperty_type(receiver_type: Option<TypeId>, return_type: TypeId, is_mutable: bool) -> TypeId {
    let mut args: Args = Args::new();
    if let Some(r) = receiver_type {
        args.push(Projection::Invariant(r));
    }
    args.push(Projection::Invariant(return_type));
    let name = format!("K{}Property{}", if is_mutable { "Mutable" } else { "" }, args.len() - 1);
    TypeId::class(ClassId::top_level(FqName::parse("kotlin.reflect"), Name::identifier(&name)), args, false)
}

/// `FirCallableReferenceLhsResolver.resolveLhsAsType`: the LHS of `T::foo` as a type when it is
/// a qualifier of a non-object class (type arguments as written, star projections otherwise).
pub fn resolve_lhs_as_type(host: &dyn ResolutionHost, reference: ExprRef) -> Option<CallableReferenceLhsAsType> {
    let ExprKind::CallableReference(info) = host.expr_kind(reference) else { return None };
    let lhs = info.explicit_receiver?;
    let lhs = match host.expr_kind(lhs) {
        ExprKind::SmartCast { original, .. } => original,
        _ => lhs,
    };
    let ExprKind::ResolvedQualifier(q) = host.expr_kind(lhs) else { return None };
    let class = q.expanded_class?;
    if !info.has_question_mark_at_lhs && su::class_kind(class) == Some(ktrs_sema::hir::ClassKind::Object) {
        return None;
    }
    let params = &class.data().type_parameters;
    let args: Args = if q.type_arguments.is_empty() {
        params.iter().map(|_| Projection::Star).collect()
    } else {
        q.type_arguments.iter().map(|t| Projection::Invariant(*t)).collect()
    };
    Some(CallableReferenceLhsAsType { ty: TypeId::class(class.class_id(), args, info.has_question_mark_at_lhs) })
}

/// `EagerResolveOfCallableReferences`.
pub fn eager_resolve_of_callable_references(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    let atoms = candidate.postponed_atoms.borrow().clone();
    for atom in atoms {
        if atom.as_callable_reference().is_none() {
            continue;
        }
        let has_synthetic_outer_call = candidate.call_info.name.as_str() == crate::body::synthetic_calls::synthetic_callable_id::ACCEPT_SPECIFIC_TYPE;
        let (applicability, success) = super::super::call_resolver::resolve_callable_reference(host, candidate, &atom, has_synthetic_outer_call);
        if !success {
            sink.yield_diagnostic(ResolutionDiagnostic::UnsuccessfulCallableReferenceArgument)?;
        } else if applicability == CandidateApplicability::ResolvedNeedPreserveCompatibility {
            sink.report_diagnostic(ResolutionDiagnostic::LowerPriorityToPreserveCompatibility);
        }
    }
    Ok(())
}

/// `CheckCallableReferenceExpectedType`.
pub fn check_callable_reference_expected_type(host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    let data = candidate.call_info.callable_reference.clone().expect("CallableReferenceInfo");
    let expected_type = data.expected_type;
    let CandidateSymbol::Callable(symbol) = candidate.symbol() else { return Ok(()) };
    let explicit_is_qualifier = match candidate.call_info.explicit_receiver {
        Some(ExplicitReceiver::Expr(e)) => {
            let e = match host.expr_kind(e) {
                ExprKind::SmartCast { original, .. } => original,
                _ => e,
            };
            matches!(host.expr_kind(e), ExprKind::ResolvedQualifier(_))
        }
        _ => false,
    };
    let resulting_receiver_type = data.lhs_as_type.map(|l| l.ty).filter(|_| !explicit_is_qualifier);
    let ctx = host.session().ctx;
    let is_expected_type_reflection_type = expected_type.and_then(|t| ctx.function_type_kind(t)).is_some_and(|k| k.is_reflect_type());
    let (raw_resulting_type, adaptation) = build_resulting_type_and_adaptation(host, symbol, resulting_receiver_type, candidate, is_expected_type_reflection_type);
    if adaptation.is_some() {
        if !host.session().supports(ktrs_sema::typesystem::LanguageFeature::DisableCompatibilityModeForNewInference) {
            sink.report_diagnostic(ResolutionDiagnostic::LowerPriorityToPreserveCompatibility);
        }
        if is_expected_type_reflection_type {
            sink.report_diagnostic(ResolutionDiagnostic::AdaptedCallableReferenceIsUsedWithReflection);
        }
    }
    let resulting_type = candidate.substitutor().substitute_or_self(ctx, raw_resulting_type);
    candidate.initialize_callable_reference_adaptation(adaptation, resulting_type);
    if let Some(expected) = expected_type {
        let position = ConstraintPosition::RegularArgument { argument: element_of(candidate.call_info.call_site.expr()) };
        candidate.system().add_subtype_constraint(resulting_type, expected, position);
    }
    if candidate.system().has_contradiction() {
        return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableCandidate);
    }
    Ok(())
}

/// `buildResultingTypeAndAdaptation`.
fn build_resulting_type_and_adaptation(
    host: &mut dyn ResolutionHost,
    symbol: ktrs_sema::symbols::CallableSymbol,
    receiver_type: Option<TypeId>,
    candidate: &Candidate,
    force_reflection_type: bool,
) -> (TypeId, Option<CallableReferenceAdaptation>) {
    let ctx = host.session().ctx;
    let return_type = host.return_type(symbol);
    let signature = su::signature(symbol);
    match symbol.kind() {
        CallableKind::Function | CallableKind::Constructor | CallableKind::PropertyAccessor | CallableKind::AnonymousFunction => {
            let unbound = usize::from(receiver_type.is_some());
            let expected = candidate.call_info.callable_reference.as_ref().and_then(|d| d.expected_type).map(|t| t.lower_bound_if_flexible());
            let adaptation = get_callable_reference_adaptation(host, candidate, symbol, expected, unbound);
            let mut parameters: Vec<TypeId> = Vec::new();
            if signature.receiver.is_none() {
                if let Some(r) = receiver_type {
                    parameters.push(r);
                }
            }
            let rt = match &adaptation {
                None => {
                    let is_sam_constructor = matches!(symbol.data().origin, ktrs_sema::symbols::Origin::Synthetic { kind: ktrs_sema::symbols::SyntheticKind::SamConstructor, .. });
                    for p in &signature.value_parameters {
                        if matches!(symbol.kind(), CallableKind::Function | CallableKind::Constructor) && !is_sam_constructor {
                            let mut attrs = p.ty.attrs().clone();
                            attrs.parameter_name = Some(p.name);
                            parameters.push(p.ty.with_attrs(attrs));
                        } else {
                            parameters.push(p.ty);
                        }
                    }
                    return_type
                }
                Some(a) => {
                    parameters.extend(a.argument_types.iter().copied());
                    let has_synthetic_outer_call = candidate.call_info.callable_reference.as_ref().is_some_and(|d| d.has_synthetic_outer_call);
                    if !a.coercion_strategy_is_coerce_to_unit
                        || (has_synthetic_outer_call && matches!(tu::unwrap_to_simple_type_using_lower_bound(return_type).kind(), TypeKind::TypeParameter { .. }))
                    {
                        return_type
                    } else {
                        tu::standard_types().unit
                    }
                }
            };
            let base_kind = if su::has_flag(symbol, sf::SUSPEND) { FunctionTypeKind::SuspendFunction } else { FunctionTypeKind::Function };
            let kind = if adaptation.is_none() || force_reflection_type { base_kind.reflect_kind() } else { base_kind.non_reflect_kind() };
            let receiver = receiver_type.filter(|_| signature.receiver.is_some());
            let _ = ctx;
            (ft::create_function_type(kind, &parameters, receiver, rt, &[], false), adaptation)
        }
        _ => {
            let is_mutable = can_be_mutable_reference(host, symbol, candidate);
            let property_type = if is_mutable && tu::has_capture(return_type) {
                host.session().approximator.approximate_to_super_type(return_type, TypeApproximatorConfiguration::InternalTypesApproximation).unwrap_or(return_type)
            } else {
                return_type
            };
            (create_kproperty_type(receiver_type, property_type, is_mutable), None)
        }
    }
}

/// `FirVariable.canBeMutableReference(candidate)`.
fn can_be_mutable_reference(host: &mut dyn ResolutionHost, symbol: ktrs_sema::symbols::CallableSymbol, candidate: &Candidate) -> bool {
    if !su::has_flag(symbol, sf::IS_VAR) {
        return false;
    }
    if symbol.kind() == CallableKind::Field {
        return true;
    }
    let original = crate::member_scopes::original_or_self(symbol);
    match original.data().accessors.get().and_then(|a| a.setter) {
        Some(setter) => super::super::visibility::is_visible(host, setter, candidate),
        None => true,
    }
}

/// `getCallableReferenceAdaptation` (defaults and coercion to `Unit`).
fn get_callable_reference_adaptation(
    host: &dyn ResolutionHost,
    candidate: &Candidate,
    function: ktrs_sema::symbols::CallableSymbol,
    expected_type: Option<TypeId>,
    unbound_receiver_count: usize,
) -> Option<CallableReferenceAdaptation> {
    let expected_type = expected_type?;
    if tu::class_id(expected_type).is_some_and(|c| c.as_string() == "kotlin/reflect/KCallable") {
        return None;
    }
    let (input_types, return_expected_type) = super::super::atoms::extract_input_output_types_from_callable_reference_expected_type(host.session(), Some(expected_type))?;
    let expected_arguments_count = input_types.len().checked_sub(unbound_receiver_count)?;
    let signature = su::signature(function);
    // Fake arguments `FirFakeArgumentForCallableReference(index)`: positional stubs.
    let fake: Vec<_> = (0..expected_arguments_count).map(|i| ConeResolutionAtom::leaf(AtomExpr::Stub { ty: input_types.get(i + unbound_receiver_count).copied(), source: ktrs_sema::hir::Source::NONE })).collect();
    let origin_scope = crate::member_scopes::dispatch_receiver_type(host.session().scope_session.env, function)
        .and_then(|t| host.session().scope_session.type_scope(t, crate::member_scopes::copy_type::CallableCopyTypeCalculator::DoNothing))
        .map(super::super::candidate::OriginScope::Type);
    let mapping = map_arguments(host, &fake, function, origin_scope, false, false);
    if !super::super::candidate::all_successful(&mapping.diagnostics) {
        return None;
    }
    let mut defaults = 0;
    let mut mapped_argument_types: Vec<Option<TypeId>> = vec![None; fake.len()];
    let mut mapped_arguments = Vec::new();
    let mut is_there_vararg = false;
    for (p, a) in &mapping.parameter_to_call_argument_map {
        let param = p.get(signature);
        match a {
            ResolvedCallArgument::DefaultArgument => {
                defaults += 1;
                mapped_arguments.push((*p, ResolvedCallArgumentKind::Default));
            }
            ResolvedCallArgument::SimpleArgument(atom) => {
                if param.vararg_element.is_some() {
                    return None;
                }
                let index = fake.iter().position(|f| std::rc::Rc::ptr_eq(f, atom)).expect("fake argument");
                mapped_argument_types[index] = Some(param.ty);
                mapped_arguments.push((*p, ResolvedCallArgumentKind::Simple));
            }
            ResolvedCallArgument::VarargArgument(args) => {
                if !args.is_empty() {
                    return None;
                }
                is_there_vararg = true;
                mapped_arguments.push((*p, ResolvedCallArgumentKind::Vararg(0)));
            }
        }
    }
    if mapped_argument_types.iter().any(Option::is_none) {
        return None;
    }
    let return_type = host.return_type(function);
    let coerce_to_unit = tu::is_unit(return_expected_type.lower_bound_if_flexible()) && !tu::is_unit(host.session().ctx.fully_expanded_type(return_type));
    if defaults == 0 && !is_there_vararg && !coerce_to_unit {
        return None;
    }
    let _ = candidate;
    Some(CallableReferenceAdaptation {
        argument_types: mapped_argument_types.into_iter().map(|t| t.expect("mapped")).collect(),
        coercion_strategy_is_coerce_to_unit: coerce_to_unit,
        defaults,
        mapped_arguments,
        suspend_conversion: false,
    })
}
