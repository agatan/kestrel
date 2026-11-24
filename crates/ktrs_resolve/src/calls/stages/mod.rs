//! Resolution stages: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/
//! stages/{ResolutionStageRunner, ResolutionStages, TypeArgumentMapping,
//! CreateFreshTypeVariableSubstitutorStage}.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream stages are suspend functions resumed by the runner; a stage suspends only through
//! `sink.yieldIfNeed()` when the candidate became unsuccessful and the runner stops on the
//! first error, and a later run restarts after the suspended stage (`passedStages` was already
//! incremented). Here a stage returns `Err(Yield)` at those points, which has the same effect.

pub mod argument_checking;
pub mod arguments_mapper;
pub mod callable_references;
pub mod dsl;
pub mod function_types;
mod type_variable_usages;

use std::rc::Rc;

use ktrs_sema::hir::{CallOrigin, Modality};
use ktrs_sema::name::known;
use ktrs_sema::symbols::{CallableKind, ClassLikeKind};
use ktrs_sema::typesystem::substitution::{substitutor_by_map, ConeSubstitutor, EmptySubstitutor};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use crate::inference::components::new_type_parameter_based_type_variable;
use crate::inference::model::constraint::ConstraintKind;
use crate::inference::model::position::{CandidateApplicability, ConstraintPosition};

use super::atoms::AtomExpr;
use super::call_info::{CallKind, CallSite, TypeArgument};
use super::candidate::{Candidate, CandidateRef, CandidateSymbol, CheckerSink, OriginScope, ResolutionDiagnostic, StageResult, TypeArgumentMapping};
use super::symbol_utils as su;
use super::{ExprKind, ResolutionHost};

/// The resolution stages (`ResolutionStage` objects).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Stage {
    CheckHiddenDeclaration,
    CheckVisibility,
    DiscriminateSyntheticAndForbiddenProperties,
    NoTypeArguments,
    MapTypeArguments,
    InitializeEmptyArgumentMap,
    MapArguments,
    CreateFreshTypeVariableSubstitutorStage,
    CollectTypeVariableUsagesInfo,
    CheckDispatchReceiver,
    CheckExtensionReceiver,
    CheckArguments,
    CheckContextArguments,
    CheckShadowedImplicits,
    CheckCallModifiers,
    EagerResolveOfCallableReferences,
    EagerResolveOfCollectionLiteral,
    EagerResolveOfContextSensitiveSimpleName,
    CheckLowPriorityInOverloadResolution,
    ProcessDynamicExtensionAnnotation,
    LowerPriorityIfDynamic,
    ConstraintSystemForks,
    CheckIncompatibleTypeVariableUpperBounds,
    TypeParameterAsCallable,
    TypeVariablesInExplicitReceivers,
    InferThrowableTypeParameterToUpperBound,
    CheckLambdaAgainstTypeVariableContradiction,
    CheckCallableReferenceExpectedType,
}

/// `ResolutionStageRunner.processCandidate(candidate, context, stopOnFirstError, runAdditionalStages)`.
pub fn process_candidate(host: &mut dyn ResolutionHost, candidate: &CandidateRef, stop_on_first_error: bool, run_additional_stages: bool) -> CandidateApplicability {
    let sink = CheckerSink { candidate, stop_on_first_error };
    let sequence = if run_additional_stages {
        candidate.call_info.call_kind.resolution_sequence_with_additional_stages()
    } else {
        candidate.call_info.call_kind.resolution_sequence()
    };
    while candidate.passed_stages.get() < sequence.len() {
        let stage = sequence[candidate.passed_stages.get()];
        candidate.passed_stages.set(candidate.passed_stages.get() + 1);
        if check(stage, host, candidate, &sink).is_err() {
            break;
        }
    }
    candidate.lowest_applicability()
}

/// `fullyProcessCandidate`: all stages without stopping on errors.
pub fn fully_process_candidate(host: &mut dyn ResolutionHost, candidate: &CandidateRef) -> CandidateApplicability {
    process_candidate(host, candidate, false, false)
}

fn check(stage: Stage, host: &mut dyn ResolutionHost, candidate: &CandidateRef, sink: &CheckerSink<'_>) -> StageResult {
    use Stage::*;
    match stage {
        CheckHiddenDeclaration => check_hidden_declaration(host, candidate, sink),
        CheckVisibility => check_visibility(host, candidate, sink),
        DiscriminateSyntheticAndForbiddenProperties => discriminate_synthetic_and_forbidden_properties(candidate, sink),
        NoTypeArguments => no_type_arguments(candidate, sink),
        MapTypeArguments => map_type_arguments(host, candidate, sink),
        InitializeEmptyArgumentMap => {
            candidate.initialize_argument_mapping(Vec::new(), Vec::new());
            Ok(())
        }
        MapArguments => arguments_mapper::map_arguments_stage(host, candidate, sink),
        CreateFreshTypeVariableSubstitutorStage => create_fresh_type_variable_substitutor(host, candidate, sink),
        CollectTypeVariableUsagesInfo => type_variable_usages::collect_type_variable_usages_info(host, candidate),
        CheckDispatchReceiver => argument_checking::check_dispatch_receiver(host, candidate, sink),
        CheckExtensionReceiver => argument_checking::check_extension_receiver(host, candidate, sink),
        CheckArguments => argument_checking::check_arguments(host, candidate, sink),
        CheckContextArguments => argument_checking::check_context_arguments(host, candidate, sink),
        CheckShadowedImplicits => dsl::check_shadowed_implicits(host, candidate, sink),
        CheckCallModifiers => check_call_modifiers(candidate, sink),
        EagerResolveOfCallableReferences => callable_references::eager_resolve_of_callable_references(host, candidate, sink),
        EagerResolveOfCollectionLiteral | EagerResolveOfContextSensitiveSimpleName => Ok(()),
        CheckLowPriorityInOverloadResolution => {
            if let CandidateSymbol::Callable(s) = candidate.symbol() {
                if matches!(s.kind(), CallableKind::Function | CallableKind::Property | CallableKind::Constructor) && su::has_low_priority_annotation(s) {
                    sink.report_diagnostic(ResolutionDiagnostic::ResolvedWithLowPriority);
                }
            }
            Ok(())
        }
        ProcessDynamicExtensionAnnotation => process_dynamic_extension_annotation(host, candidate),
        LowerPriorityIfDynamic => {
            if candidate.call_info.is_implicit_invoke() {
                if let Some(super::call_info::ExplicitReceiver::Expr(e)) = candidate.call_info.explicit_receiver {
                    if tu::is_dynamic(host.resolved_type(e)) {
                        candidate.add_diagnostic(ResolutionDiagnostic::LowerPriorityForDynamic);
                    }
                }
            }
            Ok(())
        }
        ConstraintSystemForks => constraint_system_forks(candidate, sink),
        CheckIncompatibleTypeVariableUpperBounds => check_incompatible_type_variable_upper_bounds(candidate, sink),
        TypeParameterAsCallable => {
            if let CandidateSymbol::TypeParameter(p) = candidate.symbol() {
                if !(candidate.call_info.is_used_as_get_class_receiver && p.data().is_reified) {
                    return sink.yield_diagnostic(ResolutionDiagnostic::TypeParameterAsExpression);
                }
            }
            Ok(())
        }
        TypeVariablesInExplicitReceivers => type_variables_in_explicit_receivers(host, candidate, sink),
        // `LanguageFeature.InferThrowableTypeParameterToUpperBound` is not enabled by any language version.
        InferThrowableTypeParameterToUpperBound => Ok(()),
        CheckLambdaAgainstTypeVariableContradiction => argument_checking::check_lambda_against_type_variable_contradiction(host, candidate, sink),
        CheckCallableReferenceExpectedType => callable_references::check_callable_reference_expected_type(host, candidate, sink),
    }
}

// ----------------------------------------------------------------------------- simple stages

fn api_version(host: &dyn ResolutionHost) -> ktrs_sema::typesystem::LanguageVersion {
    let s = host.session();
    s.resolver.language(s.session).language_version
}

/// `CheckHiddenDeclaration`.
fn check_hidden_declaration(host: &mut dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let api = api_version(host);
    match candidate.symbol() {
        CandidateSymbol::Callable(s) => {
            if su::is_deprecated_hidden(s, api) || is_hidden_for_this_call_site(host, candidate, s, sink) {
                return sink.yield_diagnostic(ResolutionDiagnostic::HiddenCandidate);
            }
            // Property accessors' deprecation (`getDeprecation(callSite)` uses the getter/setter).
            if s.kind() == CallableKind::Property {
                if let Some(acc) = s.data().accessors.get() {
                    let accessor = if matches!(candidate.call_info.call_site, CallSite::VariableAssignment { .. }) { acc.setter } else { acc.getter };
                    if accessor.is_some_and(|a| su::is_deprecated_hidden(a, api)) {
                        return sink.yield_diagnostic(ResolutionDiagnostic::HiddenCandidate);
                    }
                }
            }
            Ok(())
        }
        CandidateSymbol::Class(c) => {
            if su::is_class_deprecated_hidden(c, api) && host.session().supports(LanguageFeature::SkipHiddenObjectsInResolution) {
                sink.report_diagnostic(ResolutionDiagnostic::HiddenCandidate);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `isHiddenForThisCallSite`: members of JVM-mapped classes that Kotlin hides
/// (`hiddenStatusOfCall`), e.g. `CharSequence.isEmpty()` of JDK 15+, so that
/// `kotlin.text.isEmpty` is chosen. Calls of overrides of members hidden in their declaring
/// class (`ArrayList.getFirst()` of JDK 21) and super calls of them stay visible with
/// `CallToDeprecatedOverrideOfHidden` (reported as DEPRECATION by the deprecation checker).
fn is_hidden_for_this_call_site(host: &dyn ResolutionHost, candidate: &Candidate, s: ktrs_sema::symbols::CallableSymbol, sink: &CheckerSink<'_>) -> bool {
    use crate::java::mapped::{hidden_status_of_call, CallToPotentiallyHiddenSymbolResult as R};
    if s.kind() == CallableKind::SyntheticProperty && crate::java::synthetic::is_deprecated_override_of_hidden(s) {
        sink.report_diagnostic(ResolutionDiagnostic::CallToDeprecatedOverrideOfHidden);
    }
    if s.kind() != CallableKind::Function || s.data().dispatch_receiver_type.is_none() {
        return false;
    }
    let is_super_call = is_super_call(host, candidate);
    if hidden_status_of_call(s, is_super_call, false) == R::Hidden {
        return true;
    }
    let Some(OriginScope::Type(scope)) = candidate.origin_scope.as_ref() else { return false };
    let scope = *scope;
    let mut hidden = false;
    let mut deprecated = false;
    crate::member_scopes::process_all_overridden(scope, crate::member_scopes::OverriddenKind::Function, s, &mut |o| match hidden_status_of_call(o, is_super_call, true) {
        R::Visible => crate::member_scopes::ProcessorAction::Next,
        result => {
            hidden = result == R::Hidden;
            deprecated = result == R::VisibleWithDeprecation;
            crate::member_scopes::ProcessorAction::Stop
        }
    });
    if deprecated {
        sink.report_diagnostic(ResolutionDiagnostic::CallToDeprecatedOverrideOfHidden);
    }
    hidden
}

/// `CheckVisibility`.
fn check_visibility(host: &mut dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let CandidateSymbol::Callable(s) = candidate.symbol() else { return Ok(()) };
    if s.kind() == CallableKind::Constructor {
        let class = s.data().dispatch_class.and_then(|c| host.session().resolver.class_like(host.session().session, c));
        if class.is_some_and(|c| matches!(c.data().like, ClassLikeKind::Class(_)) && su::is_singleton(c)) {
            sink.yield_diagnostic(ResolutionDiagnostic::HiddenCandidate)?;
        }
    }
    if !super::visibility::is_visible(host, s, candidate) || !super::visibility::is_type_alias_of_constructor_visible(host, s) {
        return sink.yield_diagnostic(ResolutionDiagnostic::VisibilityError);
    }
    Ok(())
}

/// `DiscriminateSyntheticAndForbiddenProperties`.
fn discriminate_synthetic_and_forbidden_properties(candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    if let CandidateSymbol::Callable(s) = candidate.symbol() {
        if s.kind() == CallableKind::SyntheticProperty {
            sink.report_diagnostic(ResolutionDiagnostic::ResolvedWithSynthetic);
        }
        if s.kind() == CallableKind::EnumEntry && s.name().as_str() == "entries" && candidate.session.supports(LanguageFeature::ForbidEnumEntryNamedEntries) {
            sink.report_diagnostic(ResolutionDiagnostic::ResolvedWithLowPriority);
        }
    }
    Ok(())
}

/// `NoTypeArguments`.
fn no_type_arguments(candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    *candidate.type_argument_mapping.borrow_mut() = TypeArgumentMapping::NoExplicitArguments;
    if !candidate.call_info.type_arguments.is_empty() {
        return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableCandidate);
    }
    Ok(())
}

/// The type parameters of the candidate's declaration (`FirTypeParameterRefsOwner.typeParameters`).
pub fn candidate_type_parameters(host: &dyn ResolutionHost, candidate: &Candidate) -> &'static [TypeParamId] {
    match candidate.symbol() {
        CandidateSymbol::Callable(s) => {
            let session = host.session();
            su::type_parameters(s, |c| session.resolver.class_like(session.session, c))
        }
        _ => &[],
    }
}

/// `MapTypeArguments`.
fn map_type_arguments(host: &mut dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let type_arguments = candidate.call_info.type_arguments.clone();
    let params = candidate_type_parameters(host, candidate);
    if type_arguments.is_empty() {
        let raw_member = candidate.symbol().callable().and_then(|s| crate::member_scopes::dispatch_receiver_type(host.session().scope_session.env, s)).is_some_and(tu::is_raw);
        *candidate.type_argument_mapping.borrow_mut() = if raw_member {
            let ctx = host.session().ctx;
            TypeArgumentMapping::Mapped(
                params.iter().map(|p| TypeArgument::Type { ty: ctx.intersect_types(ctx.get_upper_bounds(*p)), variance: ktrs_sema::types::Variance::Invariant, source: ktrs_sema::hir::Source::NONE }).collect(),
            )
        } else {
            TypeArgumentMapping::NoExplicitArguments
        };
        return Ok(());
    }
    let desired = params.len();
    if type_arguments.len() == desired || candidate.call_info.call_kind == CallKind::DelegatingConstructorCall {
        *candidate.type_argument_mapping.borrow_mut() = TypeArgumentMapping::Mapped(type_arguments.to_vec());
        Ok(())
    } else {
        let taken: Vec<TypeArgument> = type_arguments.iter().take(desired).copied().collect();
        *candidate.type_argument_mapping.borrow_mut() = TypeArgumentMapping::Mapped(taken);
        sink.yield_diagnostic(ResolutionDiagnostic::WrongNumberOfTypeArguments { desired_count: desired, symbol: candidate.symbol() })
    }
}

/// `CreateFreshTypeVariableSubstitutorStage`.
fn create_fresh_type_variable_substitutor(host: &mut dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let params = candidate_type_parameters(host, candidate);
    if params.is_empty() {
        candidate.initialize_substitutor_and_variables(Rc::new(EmptySubstitutor), Vec::new());
        return Ok(());
    }
    let ctx = host.session().ctx;
    let fresh: Vec<_> = params.iter().map(|p| new_type_parameter_based_type_variable(*p)).collect();
    let map: smallvec::SmallVec<[(TypeParamId, TypeId); 4]> = params.iter().zip(&fresh).map(|(p, v)| (*p, TypeId::of(TypeKind::TypeVariable { var: *v, nullable: false }))).collect();
    let to_fresh: Rc<dyn ConeSubstitutor> = Rc::from(substitutor_by_map(map, false));
    {
        let mut cs = candidate.system();
        for v in &fresh {
            cs.register_variable(*v);
        }
        // `addConstraintsProperly` (ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables)
        // and `addConstraintsTheOldWay` agree for non-type-alias declarations. For a type alias
        // constructor the proper way constrains the arguments of the expanded type by the bounds
        // of the expanded class (`typealias A<T> = C<List<T>>`: `List<Tv> <: bound of C's
        // parameter`), so a violating explicit argument makes the candidate inapplicable; the old
        // way only has the bounds of the alias's own parameters, which have none.
        let alias_expansion = match candidate.symbol() {
            CandidateSymbol::Callable(c) if host.session().supports(LanguageFeature::ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables) => {
                super::typealias_constructors::type_alias_of_constructor(c).and_then(|alias| host.session().resolver.alias_expansion(alias)).map(|t| ctx.fully_expanded_type(t))
            }
            _ => None,
        };
        // (argument, bound) pairs: the bound still in terms of the declaration's parameters.
        let mut constraints: Vec<(TypeId, TypeId)> = Vec::new();
        match alias_expansion.and_then(|expanded| Some((expanded, host.session().resolver.class_like(host.session().session, expanded.class_id()?)?))) {
            Some((expanded, class)) => {
                // `typeAliasConstructorInfo.substitutor`: the expanded class's parameters by the
                // arguments of the expansion.
                let class_parameters: &[TypeParamId] = &class.data().type_parameters;
                let of_class: smallvec::SmallVec<[(TypeParamId, TypeId); 4]> =
                    class_parameters.iter().zip(expanded.type_arguments()).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect();
                let class_substitutor = substitutor_by_map(of_class, false);
                for (index, parameter) in class_parameters.iter().enumerate() {
                    let Some(argument) = expanded.type_arguments().get(index).and_then(|a| a.type_or_none()) else { continue };
                    for bound in ctx.get_upper_bounds(*parameter) {
                        constraints.push((argument, class_substitutor.substitute_or_self(ctx, *bound)));
                    }
                }
            }
            None => {
                for (index, p) in params.iter().enumerate() {
                    let argument_type = TypeId::of(TypeKind::TypeVariable { var: fresh[index], nullable: false });
                    for bound in ctx.get_upper_bounds(*p) {
                        constraints.push((argument_type, *bound));
                    }
                }
            }
        }
        for (argument, bound) in constraints {
            let argument_type = to_fresh.substitute_or_self(ctx, argument);
            let substituted = to_fresh.substitute_or_self(ctx, bound);
            let is_redundant = tu::class_id(substituted.lower_bound_if_flexible()) == Some(ktrs_sema::standard::standard_class_ids().any)
                && substituted.upper_bound_if_flexible().is_marked_nullable();
            if !is_redundant {
                cs.add_subtype_constraint(argument_type, substituted, ConstraintPosition::DeclaredUpperBound);
            }
        }
    }
    candidate.initialize_substitutor_and_variables(to_fresh, fresh.clone());
    if candidate.system().has_contradiction() {
        return sink.yield_diagnostic(ResolutionDiagnostic::InapplicableCandidate);
    }
    let mapping = candidate.type_argument_mapping.borrow().clone();
    let TypeArgumentMapping::Mapped(arguments) = mapping else { return Ok(()) };
    for (index, p) in params.iter().enumerate() {
        let v = TypeId::of(TypeKind::TypeVariable { var: fresh[index], nullable: false });
        match arguments.get(index) {
            Some(TypeArgument::Type { ty, .. }) => {
                let t = ctx.fully_expanded_type(type_preserving_flexibility_wrt_type_variable(host, *ty, *p));
                let element = super::atoms::element_of(super::ExprRef(u32::MAX - 1 - index as u32));
                candidate.system().add_equality_constraint(v, t, ConstraintPosition::ExplicitTypeParameter { type_argument: element });
            }
            Some(TypeArgument::Star { .. }) => {
                let bound = ctx.get_upper_bounds(*p).first().copied().unwrap_or(tu::standard_types().nullable_any);
                candidate.system().add_equality_constraint(v, bound, ConstraintPosition::SimpleConstraintSystem);
            }
            Some(TypeArgument::Placeholder { .. }) | None => {}
        }
    }
    if candidate.system().has_contradiction() {
        let errors = candidate.system_ref().errors().to_vec();
        for e in errors {
            sink.report_diagnostic(ResolutionDiagnostic::InferenceError(e));
        }
        sink.yield_if_need()?;
    }
    Ok(())
}

/// `getTypePreservingFlexibilityWrtTypeVariable`.
fn type_preserving_flexibility_wrt_type_variable(host: &dyn ResolutionHost, t: TypeId, p: TypeParamId) -> TypeId {
    let ctx = host.session().ctx;
    let dont_make_nullable_flexible = host.session().supports(LanguageFeature::DontMakeExplicitNullableJavaTypeArgumentsFlexible);
    if dont_make_nullable_flexible && ctx.is_nullable_type(t) {
        return t;
    }
    if !may_explicit_argument_be_flexible(host, p, &mut Vec::new()) {
        return t;
    }
    match t.kind() {
        TypeKind::Flexible { lower, upper } => TypeId::flexible(ctx.with_nullability(*lower, false), ctx.with_nullability(*upper, true)),
        _ => ctx.to_trivial_flexible_type(ctx.with_nullability(t, false)),
    }
}

fn may_explicit_argument_be_flexible(host: &dyn ResolutionHost, p: TypeParamId, visited: &mut Vec<TypeParamId>) -> bool {
    if visited.contains(&p) {
        return false;
    }
    visited.push(p);
    let ctx = host.session().ctx;
    ctx.get_upper_bounds(p).iter().any(|b| match b.kind() {
        TypeKind::Flexible { .. } => true,
        TypeKind::TypeParameter { param, .. } => may_explicit_argument_be_flexible(host, *param, visited),
        _ => false,
    })
}

/// `CheckCallModifiers`.
fn check_call_modifiers(candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let CallSite::FunctionCall { origin, .. } = candidate.call_info.call_site else { return Ok(()) };
    let CandidateSymbol::Callable(s) = candidate.symbol() else { return Ok(()) };
    let eligible_operator = || su::is_operator(s) && candidate.call_info.name == s.name();
    match s.kind() {
        CallableKind::Function => {
            if origin == CallOrigin::Infix && !su::is_infix(s) {
                sink.report_diagnostic(ResolutionDiagnostic::InfixCallOfNonInfixFunction { function: s });
            } else if (origin == CallOrigin::Operator || candidate.call_info.is_implicit_invoke()) && !eligible_operator() {
                sink.report_diagnostic(ResolutionDiagnostic::OperatorCallOfNonOperatorFunction { function: s });
            }
        }
        CallableKind::Constructor if origin == CallOrigin::Operator => {
            sink.report_diagnostic(ResolutionDiagnostic::OperatorCallOfConstructor { constructor: s });
        }
        _ => {}
    }
    Ok(())
}

/// `ProcessDynamicExtensionAnnotation`: dynamic types only exist on JS.
fn process_dynamic_extension_annotation(host: &dyn ResolutionHost, candidate: &Candidate) -> StageResult {
    let Some(receiver) = candidate.chosen_extension_receiver() else { return Ok(()) };
    let argument_is_dynamic = tu::is_dynamic(receiver.resolved_type(host));
    let parameter_is_dynamic = candidate.symbol().callable().and_then(su::receiver_type).is_some_and(tu::is_dynamic);
    if parameter_is_dynamic != argument_is_dynamic || parameter_is_dynamic {
        candidate.add_diagnostic(ResolutionDiagnostic::HiddenCandidate);
    }
    Ok(())
}

/// `ConstraintSystemForks`.
fn constraint_system_forks(candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let mut cs = candidate.system();
    if cs.has_contradiction() {
        return Ok(());
    }
    if cs.are_there_contradictions_in_forks() {
        assert!(!candidate.session.supports(LanguageFeature::ConsiderForkPointsWhenCheckingContradictions), "This part should only work for obsolete language-version settings");
        cs.resolve_fork_points_constraints();
        let errors = cs.errors().to_vec();
        drop(cs);
        for e in errors {
            sink.report_diagnostic(ResolutionDiagnostic::InferenceError(e));
        }
    }
    Ok(())
}

/// `CheckIncompatibleTypeVariableUpperBounds`.
fn check_incompatible_type_variable_upper_bounds(candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let found = {
        let mut cs = candidate.system();
        cs.as_constraint_system_completer_context();
        let mut found = None;
        for (v, variable_with_constraints) in cs.not_fixed_type_variables().iter() {
            let constraints = variable_with_constraints.constraints_snapshot();
            let upper_types = crate::inference::completion::extract_upper_types_to_check_intersection_emptiness(&cs, &constraints);
            if upper_types.len() <= 1 || constraints.iter().any(|c| c.kind.is_lower()) {
                continue;
            }
            let Some(info) = cs.get_empty_intersection_type_kind(&upper_types) else { continue };
            if constraints.iter().any(|c| c.kind == ConstraintKind::Equality && matches!(c.position.from(), ConstraintPosition::ExplicitTypeParameter { .. })) {
                return Ok(());
            }
            found = Some((upper_types, info, *v));
            break;
        }
        found
    };
    if let Some((upper_types, info, v)) = found {
        let is_error = info.kind.is_error(candidate.session.ctx);
        return sink.yield_diagnostic(ResolutionDiagnostic::InferredEmptyIntersection {
            incompatible_types: upper_types,
            causing_types: info.casing_types.to_vec(),
            type_variable: v,
            kind: info.kind,
            is_error,
        });
    }
    Ok(())
}

/// `TypeVariablesInExplicitReceivers`.
fn type_variables_in_explicit_receivers(host: &dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    if super::completion::delegate::is_any_of_delegate_operators(candidate.call_info.call_site, candidate.call_info.name) { return Ok(()); }
    let Some(super::call_info::ExplicitReceiver::Expr(e)) = candidate.call_info.explicit_receiver else { return Ok(()) };
    let Some(v) = obtain_type_variable(host.resolved_type(e)) else { return Ok(()) };
    let Some(p) = v.data().original_type_parameter else { return Ok(()) };
    sink.report_diagnostic(ResolutionDiagnostic::TypeVariableAsExplicitReceiver { explicit_receiver: e, type_parameter: p });
    Ok(())
}

fn obtain_type_variable(t: TypeId) -> Option<ktrs_sema::types::TypeVarId> {
    match t.kind() {
        TypeKind::Flexible { lower, .. } => obtain_type_variable(*lower),
        TypeKind::TypeVariable { var, .. } => Some(*var),
        TypeKind::DefinitelyNotNull { original } => obtain_type_variable(*original),
        TypeKind::Intersection { types, .. } => types.iter().find_map(|t| obtain_type_variable(*t)),
        _ => None,
    }
}

/// `isSuperCall()`: the explicit receiver of the call is `super`.
pub fn is_super_call(host: &dyn ResolutionHost, candidate: &Candidate) -> bool {
    match candidate.call_info.explicit_receiver {
        Some(super::call_info::ExplicitReceiver::Expr(e)) => matches!(host.expr_kind(e), ExprKind::SuperReceiver),
        _ => false,
    }
}

/// `CheckDispatchReceiver` part for `super` calls to abstract members.
pub fn is_abstract(s: ktrs_sema::symbols::CallableSymbol) -> bool {
    su::modality(s) == Some(Modality::Abstract)
}

/// `isInvokeFromExtensionFunctionType`.
pub fn is_invoke_from_extension_function_type(host: &dyn ResolutionHost, candidate: &Candidate) -> bool {
    if !candidate.call_info.is_implicit_invoke() {
        return false;
    }
    let ctx = host.session().ctx;
    candidate.dispatch_receiver().is_some_and(|r| ctx.is_extension_function_type(ctx.fully_expanded_type(r.resolved_type(host))))
}

/// The name `invoke` (for implicit invoke checks).
pub fn is_invoke_name(n: ktrs_sema::name::Name) -> bool {
    n == known::INVOKE
}

/// `AtomExpr` of an expression atom (helper for stages that need the underlying expression).
pub fn atom_expr_ref(a: &AtomExpr) -> Option<super::ExprRef> {
    a.expr()
}
