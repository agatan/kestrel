//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/stages/
//! CheckCallableReferenceExpectedType.kt, of the `EagerResolveOfCallableReferences` stage of
//! ResolutionStages.kt, of calls/CallableReferenceAdaptation.kt, of `createKPropertyType`
//! (ResolveUtils.kt) and of FirCallableReferenceLhsResolver.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Plugin function kinds (`supportsConversionFromSimpleFunctionType` of non-builtin kinds) are
//! not modeled: the only custom conversion is to suspend function types.

use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::symbols::{status_flags as sf, CallableKind};
use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::{Args, Projection, TypeId, TypeKind};

use crate::inference::model::position::{CandidateApplicability, ConstraintPosition};

use super::super::atoms::{element_of, AtomExpr, ConeResolutionAtom};
use super::super::call_info::{CallableReferenceLhsAsType, ExplicitReceiver};
use super::super::candidate::{ParamRef, CallableReferenceAdaptation, Candidate, CandidateRef, CandidateSymbol, CheckerSink, ResolutionDiagnostic, ResolvedCallArgumentKind, StageResult};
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
/// a qualifier of a non-object class (`FirTypeResolverImpl.resolveTypeOnDoubleColonLhs`). The type
/// is built from the qualifier's own symbol, so a type alias keeps the arguments it fixes
/// (`typealias P = Pair<String, Int>`; `P::first`). The arguments are those written on the
/// qualifier and on its explicit parents, in this order (`FirResolvedQualifier.typeArguments`);
/// those not written are star projections, or the type parameter itself for a local class
/// capturing a type parameter of its enclosing function. Not ported: the implicit outer-class
/// arguments of inner classes (`ProperSupportOfInnerClassesInCallableReferenceLHS`, 2.5:
/// `matchQualifierPartsAndClassesForLhs`, `addImplicitTypeArguments`). The diagnostics of the
/// LHS are those of `checkers::expression::type_in_lhs_of_callable_reference`.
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
    let symbol = q.symbol?;
    let is_local = symbol.class_id().is_local();
    let mut type_arguments = q.type_arguments.clone();
    let mut parent = q.explicit_parent;
    while let Some(p) = parent {
        let ExprKind::ResolvedQualifier(pq) = host.expr_kind(p) else { break };
        type_arguments.extend(pq.type_arguments.iter().copied());
        parent = pq.explicit_parent;
    }
    let args: Args = symbol
        .data()
        .type_parameters
        .iter()
        .enumerate()
        .map(|(i, p)| match type_arguments.get(i) {
            Some(t) => Projection::Invariant(*t),
            None if is_local && !matches!(p.data().owner.get(), Some(ktrs_sema::symbols::TypeParamOwner::Class(_) | ktrs_sema::symbols::TypeParamOwner::TypeAlias(_))) => {
                Projection::Invariant(TypeId::type_parameter(*p, false))
            }
            None => Projection::Star,
        })
        .collect();
    let ty = host.session().ctx.fully_expanded_type(TypeId::class(symbol.class_id(), args, info.has_question_mark_at_lhs));
    Some(CallableReferenceLhsAsType { ty })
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
    // `candidate.symbol !is FirCallableSymbol`: the `FirErrorFunction` of an error candidate is one.
    let symbol = match candidate.symbol() {
        CandidateSymbol::Callable(symbol) => Some(symbol),
        CandidateSymbol::ErrorFunction => None,
        _ => return Ok(()),
    };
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
    let (raw_resulting_type, adaptation) = match symbol {
        Some(symbol) => build_resulting_type_and_adaptation(host, symbol, resulting_receiver_type, candidate, is_expected_type_reflection_type),
        None => error_function_resulting_type_and_adaptation(host, resulting_receiver_type, candidate, is_expected_type_reflection_type),
    };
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
    // An error candidate has no proper system (without the containing call's variables): no
    // constraint is added for it.
    if let (Some(expected), Some(_)) = (expected_type, symbol) {
        let position = ConstraintPosition::RegularArgument { argument: element_of(candidate.call_info.call_site.expr()) };
        candidate.system().add_subtype_constraint(resulting_type, expected, position);
    }
    if candidate.system().has_contradiction() {
        return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableCandidate);
    }
    Ok(())
}

/// `buildResultingTypeAndAdaptation` of the `FirErrorFunction` of an error candidate: no value
/// parameters, no receiver, an error return type. Its only possible adaptation is the coercion
/// of that return type to `Unit` (with a suspend conversion) against an expected function type
/// without parameters, which makes the containing call's candidate lose against those without
/// adaptation (`hasPostponedAtomWithAdaptation`).
fn error_function_resulting_type_and_adaptation(
    host: &dyn ResolutionHost,
    receiver_type: Option<TypeId>,
    candidate: &Candidate,
    force_reflection_type: bool,
) -> (TypeId, Option<CallableReferenceAdaptation>) {
    let ctx = host.session().ctx;
    let return_type = candidate.error_symbol_type.get().expect("error candidate return type");
    let expected = candidate.call_info.callable_reference.as_ref().and_then(|d| d.expected_type).map(|t| t.lower_bound_if_flexible());
    let unbound = usize::from(receiver_type.is_some());
    let adaptation = expected.and_then(|expected_type| {
        if tu::class_id(expected_type).is_some_and(|c| c.as_string() == "kotlin/reflect/KCallable") {
            return None;
        }
        let (input_types, return_expected_type) = super::super::atoms::extract_input_output_types_from_callable_reference_expected_type(host.session(), Some(expected_type))?;
        // Any argument is too many for a function without parameters.
        if input_types.len().checked_sub(unbound)? != 0 {
            return None;
        }
        let coerce_to_unit = tu::is_unit(return_expected_type.lower_bound_if_flexible()) && !tu::is_unit(ctx.fully_expanded_type(return_type));
        let suspend_conversion = ctx.function_type_kind(expected_type).filter(|k| !matches!(k, FunctionTypeKind::Function | FunctionTypeKind::KFunction));
        if !coerce_to_unit && suspend_conversion.is_none() {
            return None;
        }
        Some(CallableReferenceAdaptation { argument_types: Vec::new(), coercion_strategy_is_coerce_to_unit: coerce_to_unit, defaults: 0, mapped_arguments: Vec::new(), suspend_conversion })
    });
    let parameters: Vec<TypeId> = receiver_type.into_iter().collect();
    let rt = match &adaptation {
        Some(a) if a.coercion_strategy_is_coerce_to_unit => tu::standard_types().unit,
        _ => return_type,
    };
    let base_kind = adaptation.as_ref().and_then(|a| a.suspend_conversion).unwrap_or(FunctionTypeKind::Function);
    let kind = if adaptation.is_none() || force_reflection_type { base_kind.reflect_kind() } else { base_kind.non_reflect_kind() };
    (ft::create_function_type(kind, &parameters, None, rt, &[], false), adaptation)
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
            let base_kind = adaptation.as_ref().and_then(|a| a.suspend_conversion).unwrap_or(if su::has_flag(symbol, sf::SUSPEND) { FunctionTypeKind::SuspendFunction } else { FunctionTypeKind::Function });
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
    // `(A, B, C) -> Unit` against `fun foo(a: A, b: B = B(), vararg c: C)`.
    let mut defaults = 0;
    let mut vararg_mapping_state: Option<VarargMappingState> = None;
    let mut mapped_argument_types: Vec<Option<TypeId>> = vec![None; fake.len()];
    let mut mapped_arguments = Vec::new();
    let mut mapped_vararg_elements: Vec<(ParamRef, usize)> = Vec::new();
    let index_of = |atom: &super::super::atoms::AtomRef| fake.iter().position(|f| std::rc::Rc::ptr_eq(f, atom)).expect("fake argument");
    for (p, a) in &mapping.parameter_to_call_argument_map {
        let param = p.get(signature);
        let arguments: &[super::super::atoms::AtomRef] = match a {
            ResolvedCallArgument::DefaultArgument => &[],
            ResolvedCallArgument::SimpleArgument(atom) => std::slice::from_ref(atom),
            ResolvedCallArgument::VarargArgument(args) => args,
        };
        for atom in arguments {
            let index = index_of(atom);
            let mapped_argument = match param.vararg_element {
                Some(element_type) => {
                    let (vararg_type, state) = vararg_parameter_type_by_expected_parameter(host, candidate, input_types[index + unbound_receiver_count], element_type, param.ty, vararg_mapping_state);
                    vararg_mapping_state = Some(state);
                    match state {
                        // A second argument mapped to the array is always a type mismatch.
                        VarargMappingState::MappedWithArray => mapped_arguments.push((*p, ResolvedCallArgumentKind::Simple)),
                        VarargMappingState::MappedWithPlainArgs => match mapped_vararg_elements.iter_mut().find(|(x, _)| x == p) {
                            Some((_, n)) => *n += 1,
                            None => mapped_vararg_elements.push((*p, 1)),
                        },
                    }
                    vararg_type
                }
                None => {
                    mapped_arguments.push((*p, ResolvedCallArgumentKind::Simple));
                    Some(param.ty)
                }
            };
            mapped_argument_types[index] = mapped_argument;
        }
        if matches!(a, ResolvedCallArgument::DefaultArgument) {
            defaults += 1;
            mapped_arguments.push((*p, ResolvedCallArgumentKind::Default));
        }
    }
    if mapped_argument_types.iter().any(Option::is_none) {
        return None;
    }
    let mut is_there_vararg = !mapped_vararg_elements.is_empty();
    for (p, n) in mapped_vararg_elements {
        mapped_arguments.push((p, ResolvedCallArgumentKind::Vararg(n)));
    }
    for (i, p) in signature.value_parameters.iter().enumerate() {
        let r = ParamRef::Value(i as u32);
        if p.vararg_element.is_some() && !mapped_arguments.iter().any(|(x, _)| *x == r) {
            mapped_arguments.push((r, ResolvedCallArgumentKind::Vararg(0)));
            is_there_vararg = true;
        }
    }
    let return_type = host.return_type(function);
    let coerce_to_unit = tu::is_unit(return_expected_type.lower_bound_if_flexible()) && !tu::is_unit(host.session().ctx.fully_expanded_type(return_type));
    if is_base_type_for_numbered_reference_types(expected_type) {
        mapped_arguments.clear();
    }
    // `CallableReferenceConversionStrategy.CustomConversion`: a non-suspend function referenced
    // where a suspend function type is expected.
    let expected_kind = host.session().ctx.function_type_kind(expected_type).filter(|k| !matches!(k, FunctionTypeKind::Function | FunctionTypeKind::KFunction));
    let suspend_conversion = expected_kind.filter(|_| !su::has_flag(function, sf::SUSPEND));
    if defaults == 0 && !is_there_vararg && !coerce_to_unit && suspend_conversion.is_none() {
        // A trivial adaptation would make the resulting type FunctionN instead of KFunctionN.
        return None;
    }
    Some(CallableReferenceAdaptation {
        argument_types: mapped_argument_types.into_iter().map(|t| t.expect("mapped")).collect(),
        coercion_strategy_is_coerce_to_unit: coerce_to_unit,
        defaults,
        mapped_arguments,
        suspend_conversion,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VarargMappingState {
    MappedWithPlainArgs,
    MappedWithArray,
}

/// `varargParameterTypeByExpectedParameter`: the type an expected parameter is mapped to for a
/// vararg parameter (`None`: no vararg adaptation possible). `array_type` is the vararg
/// parameter's type (`elementType.createOutArrayType()`).
fn vararg_parameter_type_by_expected_parameter(
    host: &dyn ResolutionHost,
    candidate: &Candidate,
    expected_parameter_type: TypeId,
    element_type: TypeId,
    array_type: TypeId,
    state: Option<VarargMappingState>,
) -> (Option<TypeId>, VarargMappingState) {
    let refined = host.session().supports(ktrs_sema::typesystem::LanguageFeature::RefinedVarargConversionRulesForCallableReferences);
    match state {
        None => {
            let ctx = host.session().ctx;
            if is_array_or_primitive_array(expected_parameter_type)
                || is_applicable_type_variable_for_mapping_as_array(candidate, expected_parameter_type, candidate.substitutor().substitute_or_self(ctx, array_type), refined)
            {
                (Some(array_type), VarargMappingState::MappedWithArray)
            } else {
                (Some(element_type), VarargMappingState::MappedWithPlainArgs)
            }
        }
        Some(VarargMappingState::MappedWithPlainArgs) => {
            if !refined && (is_array_or_primitive_array(expected_parameter_type) || matches!(expected_parameter_type.kind(), TypeKind::TypeVariable { .. })) {
                (None, VarargMappingState::MappedWithPlainArgs)
            } else {
                (Some(element_type), VarargMappingState::MappedWithPlainArgs)
            }
        }
        Some(VarargMappingState::MappedWithArray) => (None, VarargMappingState::MappedWithArray),
    }
}

/// `isApplicableTypeVariableForMappingAsArray`: `fun <T> myMap(x: (T) -> Unit)` with
/// `myMap(::of)` for `fun of(vararg args: String)` may pass `Tv` as `Array<String>` unless a
/// lower constraint of `Tv` is incompatible with the array.
fn is_applicable_type_variable_for_mapping_as_array(candidate: &Candidate, expected_parameter_type: TypeId, array_type: TypeId, refined: bool) -> bool {
    let TypeKind::TypeVariable { var, .. } = *expected_parameter_type.kind() else { return false };
    if !refined {
        return true;
    }
    let mut system = candidate.system();
    let constraints = system.not_fixed_type_variables().get(&var).unwrap_or_else(|| panic!("Not found type variable: {var:?}")).constraints_snapshot();
    constraints.iter().all(|c| !c.kind.implies_lower() || system.is_subtype_constraint_compatible(c.type_, array_type))
}

/// `ConeKotlinType.isBaseTypeForNumberedReferenceTypes`.
fn is_base_type_for_numbered_reference_types(t: TypeId) -> bool {
    tu::class_id(t.lower_bound_if_flexible()).is_some_and(|c| matches!(c.as_string().as_str(), "kotlin/reflect/KProperty" | "kotlin/reflect/KMutableProperty" | "kotlin/reflect/KCallable"))
}

/// `ConeKotlinType.isArrayOrPrimitiveArray` (unsigned arrays included).
fn is_array_or_primitive_array(t: TypeId) -> bool {
    let ids = ktrs_sema::standard::standard_class_ids();
    tu::class_id(t.lower_bound_if_flexible()).is_some_and(|c| {
        c == ids.array || ids.primitive_array_type_by_element_type.values().any(|a| *a == c) || ids.unsigned_array_type_by_element_type.values().any(|a| *a == c)
    })
}
