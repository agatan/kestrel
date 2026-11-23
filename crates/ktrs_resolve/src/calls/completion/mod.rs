//! Call completion: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/inference/
//! {FirCallCompleter, PostponedArgumentsAnalyzer, CompletionModeCalculator}.kt, of the call-tree
//! part of ConstraintSystemCompleter.kt (`getOrderedNotAnalyzedPostponedArguments`,
//! `findStatementOfFirstAtomWithVariable`, candidate traversal of calls/candidate/CandidateTraversal.kt)
//! and of transformers/FirCallCompletionResultsWriterTransformer.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! # Boundary with body resolution
//!
//! - Lambda bodies are analyzed by body resolution through [`ResolutionHost::analyze_lambda`]
//!   (`LambdaAnalyzer.analyzeAndGetLambdaReturnArguments`): it receives the lambda's receiver,
//!   context parameter, parameter and expected return types, transforms the body and returns the
//!   return expressions of the lambda.
//! - The results writer does not mutate a tree: [`complete_call`] returns the
//!   [`CompletionWrite`]s (resolved callee, substituted types, type arguments, receivers, argument
//!   mapping) for the call and every nested call / lambda / callable reference of its tree, in
//!   the order `FirCallCompletionResultsWriterTransformer` visits them.
//!
//! Not supported yet: PCLA and delegate inference sessions (`FirInferenceSession` is the default
//! one), collection literal and context-sensitive resolution atoms, eager lambda analysis.

pub mod delegate;
pub mod pcla;
pub mod results;

use std::rc::Rc;

use ktrs_sema::hir::Source;
use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration;
use ktrs_sema::typesystem::substitution::ConeSubstitutor;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_sema::types::{TypeId, TypeKind, TypeVarId};

use crate::inference::completer::{complete, AtomRef as CompleterAtomRef, CompletionHost};
use crate::inference::completion::ConstraintSystemCompletionMode;
use crate::inference::components::{new_type_variable_for_lambda_return_type, TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE};
use crate::inference::dependency_provider::TypeVariableDependencyInformationProvider;
use crate::inference::model::position::{ConstraintPosition, ElementRef};
use crate::inference::model::system::NewConstraintSystemImpl;

use super::atoms::{element_of, AtomExpr, AtomKind, AtomRef, PostponedAtom};
use super::call_info::ExplicitReceiver;
use super::candidate::{CandidateRef, CandidateSymbol, ResolutionDiagnostic};
use super::stages::argument_checking::{create_resolved_lambda_atom, resolve_argument_expression, ArgumentContext};
use super::{AnonymousFunctionRef, CallSite, ExprRef, ResolutionHost, ResolutionMode};

pub use results::{CompletionWrite, ResolvedCallWrite};

/// `FirInferenceSession` of the current context (`None` is `DEFAULT`).
#[derive(Clone)]
pub enum InferenceSession {
    Pcla(pcla::PclaSessionRef),
    Delegate(delegate::DelegateSessionRef),
}

impl InferenceSession {
    pub fn as_pcla(&self) -> Option<&pcla::PclaSessionRef> {
        match self {
            InferenceSession::Pcla(p) => Some(p),
            _ => None,
        }
    }
}

/// The request of [`ResolutionHost::build_invoke_receiver`].
pub struct InvokeReceiverRequest {
    /// The candidate of the receiver variable (`f` of `f()`).
    pub candidate: CandidateRef,
    /// The explicit receiver of the original call when the variable is accessed on it (`x.f()`).
    pub original_explicit_receiver: Option<ExplicitReceiver>,
    pub call_site: CallSite,
}

/// The request of [`ResolutionHost::analyze_lambda`] (`analyzeAndGetLambdaReturnArguments`).
pub struct LambdaAnalysisRequest {
    pub lambda: AnonymousFunctionRef,
    /// `lambda.matchingParameterFunctionType`.
    pub expected_type: Option<TypeId>,
    /// The receiver of the lambda (already approximated; `None` when the first parameter is
    /// coerced to the receiver or there is none).
    pub receiver_type: Option<TypeId>,
    pub context_parameters: Vec<TypeId>,
    /// Value parameter types to assign to the declared parameters, in order (the receiver type
    /// first when `coerce_first_parameter_to_extension_receiver`), already approximated.
    pub parameters: Vec<TypeId>,
    /// Whether an implicit `it` parameter of `parameters[0]` must be created.
    pub need_it_parameter: bool,
    /// The expected type of return expressions (`expectedReturnTypeRef`), when proper.
    pub expected_return_type: Option<TypeId>,
    pub candidate: CandidateRef,
    /// The PCLA session to install as `inferenceSession` while the body is resolved
    /// (`withInferenceSession(pclaInferenceSession)`), when the lambda is analyzed with PCLA.
    pub pcla_session: Option<pcla::PclaSessionRef>,
}

/// The result of [`ResolutionHost::analyze_lambda`].
pub struct LambdaAnalysisResult {
    /// `returnExpressionsOfAnonymousFunction(lambda)` (in body order).
    pub return_expressions: Vec<ExprRef>,
    /// `lambda.lastStatement()` when it is an expression.
    pub last_expression: Option<ExprRef>,
}

/// `FirCallCompleter.completeCall(call, resolutionMode)` result.
pub struct CompletionResult {
    pub mode: ConstraintSystemCompletionMode,
    /// `call.resultType` after completion (the initial type for partial completion).
    pub result_type: TypeId,
    /// Writes of the completion results writer (FULL mode only).
    pub writes: Vec<CompletionWrite>,
}

/// `typeFromCallee` / `initialTypeOfCandidate`: the return type of the candidate with fresh
/// type variables substituted.
/// The reason of the error type of a lambda receiver that was still a type variable when the
/// lambda was analyzed (`ConeCannotInferReceiverParameterType`).
pub(crate) const CANNOT_INFER_RECEIVER_PARAMETER_TYPE: &str = "Cannot infer receiver parameter type";

pub fn initial_type_of_candidate(host: &dyn ResolutionHost, candidate: &CandidateRef) -> TypeId {
    let ctx = host.session().ctx;
    let t = match candidate.symbol() {
        CandidateSymbol::Callable(s) => match candidate.resulting_type_for_callable_reference.get() {
            Some(t) => return t,
            None => host.return_type(s),
        },
        CandidateSymbol::Class(c) => super::call_resolver::build_resolved_qualifier_for_class(host, c, Source::NONE, None, Vec::new()).resolved_type,
        CandidateSymbol::ErrorFunction | CandidateSymbol::ErrorProperty => {
            return candidate.error_symbol_type.get().expect("error candidates are made by createErrorCandidate");
        }
        CandidateSymbol::TypeParameter(_) => return ctx.create_error_type("error candidate", None),
    };
    if !candidate.substitutor_initialized() {
        return t;
    }
    // `initialTypeOfCandidate`: variables fixed already (e.g. by the analysis of overloads by
    // lambda return type) are substituted.
    let t = candidate.substitutor().substitute_or_self(ctx, t);
    let system = candidate.system_ref();
    if system.not_fixed_type_variables().len() == system.all_type_variables().len() {
        return t;
    }
    system.build_current_substitutor().substitute_or_self(ctx, t)
}

/// `FirCallCompleter.completeCall(call, resolutionMode)`.
pub fn complete_call(host: &mut dyn ResolutionHost, candidate: &CandidateRef, resolution_mode: &ResolutionMode) -> CompletionResult {
    let initial_type = initial_type_of_candidate(&*host, candidate);
    add_constraint_from_expected_type(&*host, candidate, initial_type, resolution_mode);
    let mut mode = compute_completion_mode(&*host, candidate, resolution_mode, initial_type);
    if mode == ConstraintSystemCompletionMode::Full {
        // `customCompletionModeInsteadOfFull`
        match host.inference_session() {
            Some(InferenceSession::Pcla(_)) if candidate.used_outer_cs() => mode = ConstraintSystemCompletionMode::PclaPostponedCall,
            Some(InferenceSession::Delegate(d)) => mode = d.custom_completion_mode(candidate).unwrap_or(mode),
            _ => {}
        }
    }
    run_completion_for_call(host, candidate, mode, initial_type);
    match mode {
        ConstraintSystemCompletionMode::Full => {
            // `buildAbstractResultingSubstitutor(typeContext)`: variables still not fixed (those of
            // the parameters of a lambda without a function type expected) become error types.
            let substitutor = {
                let system = candidate.system_ref();
                crate::inference::utils::build_abstract_resulting_substitutor(host.session().ctx, system.current_storage(), true)
                    .unwrap_or_else(|| system.build_current_substitutor())
            };
            let mut writer = results::ResultsWriter::new(&*host, Box::new(substitutor));
            writer.write_call(&*host, candidate);
            let result_type = writer.final_type_of_call(&*host, candidate, initial_type);
            CompletionResult { mode, result_type, writes: writer.into_writes() }
        }
        _ => {
            // `processPartiallyResolvedCall`: the type with the current substitutor.
            let ctx = host.session().ctx;
            let result_type = match host.inference_session() {
                Some(InferenceSession::Delegate(d)) => {
                    d.process_partially_resolved_call(candidate.call_info.call_site.expr(), candidate);
                    initial_type
                }
                Some(InferenceSession::Pcla(session)) => {
                    let mut bindings = Vec::new();
                    if matches!(resolution_mode, ResolutionMode::ReceiverResolution { .. }) {
                        let mut cs = candidate.system();
                        bindings.extend(session.semi_fix_current_result_if_type_variable_and_return_binding(initial_type, &mut cs, false));
                    }
                    let t = candidate.system_ref().build_current_substitutor_with(&bindings).substitute_or_self(ctx, initial_type);
                    session.process_partially_resolved_call(candidate.call_info.call_site.expr(), candidate, resolution_mode, mode);
                    t
                }
                None => initial_type,
            };
            CompletionResult { mode, result_type, writes: Vec::new() }
        }
    }
}

/// `addConstraintFromExpectedType`.
fn add_constraint_from_expected_type(host: &dyn ResolutionHost, candidate: &CandidateRef, initial_type: TypeId, mode: &ResolutionMode) {
    let ResolutionMode::WithExpected(w) = mode else { return };
    if w.array_literal_position == Some(super::ArrayLiteralPosition::AnnotationArgument) {
        return;
    }
    let ctx = host.session().ctx;
    let expected_type = ctx.fully_expanded_type(w.expected_type);
    let position = ConstraintPosition::ExpectedType;
    let mut system = candidate.system();
    // Only add equality constraint in independent contexts (`forceFullCompletion`) for K1
    // compatibility.
    if w.force_full_completion && is_synthetic_function_call_that_should_use_equality_constraint(host, candidate, &system, expected_type) {
        system.add_equality_constraint_if_compatible(initial_type, expected_type, position);
        candidate.mark_was_expected_type_added_as_equality_for_synthetic_call();
    } else if w.from_cast {
        if is_function_for_expect_type_from_cast_feature(candidate) {
            system.add_subtype_constraint(initial_type, expected_type, position);
        }
    } else if tu::is_unit(expected_type.upper_bound_if_flexible().lower_bound_if_flexible()) && w.last_statement_in_block {
        if system.not_fixed_type_variables().is_empty() {
            return;
        }
        if tu::is_unit(expected_type) {
            system.add_equality_constraint_if_compatible(initial_type, expected_type, position);
        } else {
            system.add_subtype_constraint_if_compatible(initial_type, expected_type, position);
        }
    } else {
        system.add_subtype_constraint_if_compatible(initial_type, expected_type, position);
    }
}

/// `isSyntheticFunctionCallThatShouldUseEqualityConstraint`.
fn is_synthetic_function_call_that_should_use_equality_constraint(host: &dyn ResolutionHost, candidate: &CandidateRef, system: &crate::inference::model::system::NewConstraintSystemImpl<'static>, expected_type: TypeId) -> bool {
    use crate::body::synthetic_calls::{is_fake_function, synthetic_callable_id};
    // `EqualityConstraintForOperatorsUnderAssignments` (2.3) is assumed: the check of
    // `isInsideAssignmentRhs` is not needed.
    let Some(symbol) = candidate.symbol().callable() else { return false };
    // `isUnitOrAnyWithArbitraryNullability`
    let is_unit_or_any = !matches!(expected_type.kind(), TypeKind::Dynamic { .. }) && {
        let u = expected_type.upper_bound_if_flexible();
        u.class_id().is_some_and(|c| {
            let ids = ktrs_sema::standard::standard_class_ids();
            c == ids.unit || c == ids.any
        })
    };
    if !is_fake_function(symbol) || is_unit_or_any {
        return false;
    }
    // No equality constraint to a nullable type for a `!!` call.
    if symbol.data().id.name.as_str() == synthetic_callable_id::CHECK_NOT_NULL && host.session().ctx.can_be_null(expected_type, false) {
        return false;
    }
    // An elvis anywhere in the expression: the equality constraint might influence the inferred
    // type of its right-hand side.
    let is_elvis_variable = |v: &ktrs_sema::types::TypeVarId| {
        v.data().original_type_parameter.is_some_and(|p| match p.data().owner.get() {
            Some(ktrs_sema::symbols::TypeParamOwner::Callable(c)) => is_fake_function(*c) && c.data().id.name.as_str() == synthetic_callable_id::ELVIS,
            _ => false,
        })
    };
    !system.all_type_variables().iter().any(is_elvis_variable)
}

/// `isFunctionForExpectTypeFromCastFeature`.
fn is_function_for_expect_type_from_cast_feature(candidate: &CandidateRef) -> bool {
    if !matches!(&*candidate.type_argument_mapping.borrow(), super::candidate::TypeArgumentMapping::NoExplicitArguments) {
        return false;
    }
    let Some(s) = candidate.symbol().callable() else { return false };
    let [p] = &*s.data().type_parameters else { return false };
    let Some(rt) = s.data().return_type.get() else { return false };
    let unwrap = |t: TypeId| match t.lower_bound_if_flexible().kind() {
        TypeKind::DefinitelyNotNull { original } => *original,
        _ => t.lower_bound_if_flexible(),
    };
    if !matches!(unwrap(*rt).kind(), TypeKind::TypeParameter { param, .. } if param == p) {
        return false;
    }
    let mentions = |t: TypeId| tu::contains(t, &mut |x| matches!(x.kind(), TypeKind::TypeParameter { param, .. } if param == p));
    let sig = super::symbol_utils::signature(s);
    !sig.value_parameters.iter().any(|v| mentions(v.ty)) && !sig.receiver.is_some_and(mentions)
}

/// `Candidate.computeCompletionMode(components, resolutionMode, currentReturnType)`.
pub fn compute_completion_mode(host: &dyn ResolutionHost, candidate: &CandidateRef, mode: &ResolutionMode, current_return_type: TypeId) -> ConstraintSystemCompletionMode {
    if mode.force_full_completion() {
        return ConstraintSystemCompletionMode::Full;
    }
    if candidate.call_info.is_non_trivial_collection_literal_call() {
        panic!("Should not run completion for collection literal");
    }
    if candidate.system_ref().is_proper_type(current_return_type) {
        return ConstraintSystemCompletionMode::Full;
    }
    CalculatorForNestedCall::compute(host, candidate, current_return_type)
}

/// `CalculatorForNestedCall`.
struct CalculatorForNestedCall;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FixationDirection {
    ToSubtype,
    Equality,
}

impl CalculatorForNestedCall {
    fn compute(host: &dyn ResolutionHost, candidate: &CandidateRef, return_type: TypeId) -> ConstraintSystemCompletionMode {
        let cs = candidate.system_ref();
        let ctx = cs.ctx();
        let mut directions: Vec<(TypeVarId, FixationDirection)> = Vec::new();
        let mut queued: Vec<TypeVarId> = Vec::new();
        let mut types: std::collections::VecDeque<TypeId> = std::collections::VecDeque::new();
        types.push_back(return_type);
        let not_fixed = cs.not_fixed_type_variables();
        let var_of = |t: TypeId| -> Option<TypeVarId> {
            match ctx.type_constructor(t) {
                ktrs_sema::typesystem::TypeConstructor::TypeVariable(v) if not_fixed.contains_key(&v) => Some(v),
                _ => None,
            }
        };
        while let Some(t) = types.pop_front() {
            if !ctx.contains(t, &mut |x| var_of(x).is_some()) {
                continue;
            }
            let mut found: Vec<(TypeVarId, FixationDirection)> = Vec::new();
            collect_required_directions(ctx, t, Variance3::Out, &var_of, &mut found);
            for (v, d) in found {
                match directions.iter_mut().find(|(x, _)| *x == v) {
                    Some(slot) => {
                        if slot.1 != FixationDirection::Equality && slot.1 != d {
                            slot.1 = FixationDirection::Equality;
                        }
                    }
                    None => directions.push((v, d)),
                }
                if !queued.contains(&v) {
                    for c in not_fixed[&v].constraints_snapshot() {
                        types.push_back(c.type_);
                    }
                    queued.push(v);
                }
            }
        }
        let postponed = ordered_not_analyzed_postponed_arguments(candidate);
        let holds = directions.iter().all(|(v, d)| has_proper_constraint(&cs, host, *v, *d, &postponed));
        if holds {
            ConstraintSystemCompletionMode::Full
        } else {
            ConstraintSystemCompletionMode::Partial
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variance3 {
    In,
    Out,
    Inv,
}

fn collect_required_directions(
    ctx: ktrs_sema::typesystem::TypeContext<'_>,
    t: TypeId,
    outer: Variance3,
    var_of: &dyn Fn(TypeId) -> Option<TypeVarId>,
    out: &mut Vec<(TypeVarId, FixationDirection)>,
) {
    let unwrapped = ctx.lower_bound_if_flexible(t);
    let n = ctx.arguments_count(unwrapped);
    let ctor = ctx.type_constructor(unwrapped);
    if n > 0 && !unwrapped.is_error() && n == ctx.parameters_count(ctor) {
        for i in 0..n {
            let a = ctx.get_argument(unwrapped, i);
            let Some(at) = a.type_or_none() else { continue };
            let p = ctx.get_parameter(ctor, i);
            let declared = p.variance();
            let use_site = a.kind().unwrap_or(ktrs_sema::types::Variance::Invariant);
            let effective = match ktrs_sema::typesystem::checker::effective_variance(declared, use_site) {
                Some(ktrs_sema::types::Variance::In) => Variance3::In,
                Some(ktrs_sema::types::Variance::Out) => Variance3::Out,
                _ => Variance3::Inv,
            };
            let composite = match outer {
                Variance3::Inv => Variance3::Inv,
                Variance3::Out => effective,
                Variance3::In => match effective {
                    Variance3::In => Variance3::Out,
                    Variance3::Out => Variance3::In,
                    Variance3::Inv => Variance3::Inv,
                },
            };
            collect_required_directions(ctx, at, composite, var_of, out);
        }
    } else if let Some(v) = var_of(t) {
        let d = match outer {
            Variance3::Out => FixationDirection::ToSubtype,
            _ => FixationDirection::Equality,
        };
        if !out.contains(&(v, d)) {
            out.push((v, d));
        }
    }
}

fn has_proper_constraint(cs: &NewConstraintSystemImpl<'static>, host: &dyn ResolutionHost, v: TypeVarId, d: FixationDirection, postponed: &[Rc<PostponedAtom>]) -> bool {
    let ctx = cs.ctx();
    let Some(variable) = cs.not_fixed_type_variables().get(&v) else { return true };
    let mut ilt = false;
    let mut proper = false;
    let mut non_nothing = false;
    let default_type = TypeId::of(TypeKind::TypeVariable { var: v, nullable: false });
    let _ = host;
    for c in variable.constraints_snapshot() {
        let required = match d {
            FixationDirection::ToSubtype => c.kind.is_lower() || c.kind.is_equal(),
            FixationDirection::Equality => c.kind.is_equal(),
        };
        if !required || !cs.is_proper_type(c.type_) {
            continue;
        }
        if ctx.is_integer_literal_type_constructor(ctx.type_constructor(c.type_)) {
            ilt = true;
        } else if (crate::inference::oracle::TrivialConstraintTypeInferenceOracle { ctx }).is_suitable_resulted_type(c.type_) {
            proper = true;
            non_nothing = true;
        } else if !(c.kind.is_lower() && postponed.iter().any(|a| a.expected_type_of().is_some_and(|e| ctx.contains(e, &mut |x| x == default_type)))) {
            proper = true;
        }
    }
    if !proper {
        return false;
    }
    !ilt || non_nothing
}

// ----------------------------------------------------------------------------- traversal

/// `processCandidatesAndPostponedAtoms` from a top-level candidate.
fn process_candidates_and_postponed_atoms(candidate: &CandidateRef, on_candidate: &mut dyn FnMut(&CandidateRef), on_postponed: &mut dyn FnMut(&Rc<PostponedAtom>)) {
    let mut visited: Vec<*const ()> = Vec::new();
    fn visit_candidate(c: &CandidateRef, visited: &mut Vec<*const ()>, on_candidate: &mut dyn FnMut(&CandidateRef), on_postponed: &mut dyn FnMut(&Rc<PostponedAtom>)) {
        on_candidate(c);
        if !c.argument_mapping_initialized() {
            return;
        }
        let arguments = c.arguments().clone();
        for a in &arguments {
            visit_atom(a, visited, on_candidate, on_postponed);
        }
        let pcla_calls = c.postponed_pcla_calls.borrow().clone();
        for a in &pcla_calls {
            visit_atom(a, visited, on_candidate, on_postponed);
        }
    }
    fn visit_postponed(p: &Rc<PostponedAtom>, visited: &mut Vec<*const ()>, on_candidate: &mut dyn FnMut(&CandidateRef), on_postponed: &mut dyn FnMut(&Rc<PostponedAtom>)) {
        let key = Rc::as_ptr(p) as *const ();
        if visited.contains(&key) {
            return;
        }
        visited.push(key);
        on_postponed(p);
        if let Some(l) = p.as_lambda() {
            if p.analyzed.get() {
                let returns = l.return_statements.borrow().clone();
                for r in &returns {
                    visit_atom(r, visited, on_candidate, on_postponed);
                }
            }
        } else if let Some(l) = p.as_lambda_with_tv() {
            if let Some(sub) = l.sub_atom.borrow().clone() {
                visit_postponed(&sub, visited, on_candidate, on_postponed);
            }
        } else if let Some(r) = p.as_callable_reference() {
            if let Some(super::call_resolver::NamedReference::WithCandidate(c)) = &*r.resulting_reference.borrow() {
                visit_candidate(c, visited, on_candidate, on_postponed);
            }
        }
    }
    fn visit_atom(a: &AtomRef, visited: &mut Vec<*const ()>, on_candidate: &mut dyn FnMut(&CandidateRef), on_postponed: &mut dyn FnMut(&Rc<PostponedAtom>)) {
        let key = Rc::as_ptr(a) as *const ();
        if visited.contains(&key) {
            return;
        }
        visited.push(key);
        match &a.kind {
            AtomKind::SimpleLeaf => {}
            AtomKind::Postponed(p) => visit_postponed(p, visited, on_candidate, on_postponed),
            AtomKind::WithCandidate { candidate } => visit_candidate(candidate, visited, on_candidate, on_postponed),
            AtomKind::WithSingleChild { sub_atom } => {
                if let Some(s) = sub_atom {
                    visit_atom(s, visited, on_candidate, on_postponed);
                }
            }
            AtomKind::WithPostponedChild { sub_atom, .. } => {
                if let Some(s) = sub_atom.borrow().clone() {
                    visit_atom(&s, visited, on_candidate, on_postponed);
                }
            }
        }
    }
    visit_candidate(candidate, &mut visited, on_candidate, on_postponed);
}

/// `getOrderedNotAnalyzedPostponedArguments(candidate)`.
pub fn ordered_not_analyzed_postponed_arguments(candidate: &CandidateRef) -> Vec<Rc<PostponedAtom>> {
    let mut result = Vec::new();
    process_candidates_and_postponed_atoms(candidate, &mut |_| {}, &mut |p| {
        if !p.analyzed.get() {
            result.push(p.clone());
        }
    });
    result
}

// ----------------------------------------------------------------------------- completion host

/// The `PostponedAtomAnalyzer` + call tree view the completer works on.
struct CallCompletionHost<'a> {
    host: &'a mut dyn ResolutionHost,
    /// The top-level atoms (one call, or the calls of a delegate inference session).
    roots: Vec<CandidateRef>,
}

/// Installs the system the completer works on into the candidate while analysis code that
/// accesses `candidate.system()` runs, and takes it back afterwards.
fn with_installed_system<R>(candidate: &CandidateRef, c: &mut NewConstraintSystemImpl<'static>, f: impl FnOnce() -> R) -> R {
    // The candidate may still hold its own system (roots of a delegate inference session other
    // than the one owning the completed system): stash it meanwhile.
    let stash = candidate.take_system_if_present();
    let placeholder = candidate.session.inference.create_constraint_system();
    let system = std::mem::replace(c, placeholder);
    candidate.put_system(Box::new(system));
    let r = f();
    *c = *candidate.take_system();
    if let Some(s) = stash {
        candidate.put_system(s);
    }
    r
}

impl CompletionHost for CallCompletionHost<'_> {
    type StaticReceiverState = ();

    fn ordered_not_analyzed_postponed_arguments(&self) -> Vec<CompleterAtomRef> {
        self.roots.iter().flat_map(ordered_not_analyzed_postponed_arguments).map(|p| p as CompleterAtomRef).collect()
    }

    fn ordered_type_variables(&self) -> Vec<TypeVarId> {
        let result = std::cell::RefCell::new(Vec::new());
        for root in &self.roots {
        process_candidates_and_postponed_atoms(
            root,
            &mut |c| result.borrow_mut().extend(c.fresh_variables().iter().copied()),
            &mut |p| {
                if let Some(l) = p.as_lambda() {
                    result.borrow_mut().extend(l.type_variable_for_lambda_return_type());
                }
                if p.as_revisable_atom() {
                    use crate::inference::postponed::PostponedAtomWithRevisableExpectedType;
                    result.borrow_mut().extend(p.registered_type_variables());
                }
            },
        );
        }
        result.into_inner()
    }

    fn find_statement_of_first_atom_with_variable(&self, type_variable: TypeVarId) -> Option<ElementRef> {
        let result = std::cell::Cell::new(None);
        for root in &self.roots {
        process_candidates_and_postponed_atoms(
            root,
            &mut |c| {
                if result.get().is_none() && c.fresh_variables().contains(&type_variable) {
                    result.set(Some(element_of(c.call_info.call_site.expr())));
                }
            },
            &mut |p| {
                if result.get().is_none() {
                    if let Some(l) = p.as_lambda() {
                        if l.type_variable_for_lambda_return_type() == Some(type_variable) {
                            result.set(Some(element_of(l.anonymous_function.expr)));
                        }
                    }
                }
            },
        );
        }
        result.get()
    }

    fn first_top_level_atom_expression(&self) -> Option<ElementRef> {
        self.roots.first().map(|c| element_of(c.call_info.call_site.expr()))
    }

    fn analyze(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &CompleterAtomRef, with_pcla_session: bool) {
        let c: &mut NewConstraintSystemImpl<'static> = unsafe_static(c);
        let (candidate, atom) = find_atom(&self.roots, atom);
        let host = &mut *self.host;
        with_installed_system(&candidate, c, || analyze_postponed(host, &candidate, &atom, with_pcla_session));
    }

    fn analyze_context_sensitive_alternative(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _atom: &CompleterAtomRef) {
        panic!("context-sensitive alternatives exist only in IDE mode");
    }

    fn analyze_static_receiver_state(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _state: ()) {
        panic!("collection literal / context-sensitive atoms are not supported yet");
    }

    fn find_first_atom_with_expected_type_as_static_receiver_for_fixation(
        &self,
        _c: &NewConstraintSystemImpl<'_>,
        _postponed_arguments: &[CompleterAtomRef],
        _dependency_provider: &TypeVariableDependencyInformationProvider,
    ) -> Option<((), bool)> {
        None
    }

    fn transform_to_resolved_lambda(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &CompleterAtomRef, revised_expected_type: TypeId) {
        let c: &mut NewConstraintSystemImpl<'static> = unsafe_static(c);
        let (candidate, atom) = find_atom(&self.roots, atom);
        let host = &*self.host;
        with_installed_system(&candidate, c, || {
            transform_to_resolved_lambda(host, &candidate, &atom, Some(revised_expected_type), None);
        });
    }
}

/// The completer is generic over the system lifetime; candidates' systems are `'static`.
fn unsafe_static<'x>(c: &'x mut NewConstraintSystemImpl<'_>) -> &'x mut NewConstraintSystemImpl<'static> {
    // SAFETY: every constraint system of call resolution is created from the session's
    // `&'static InferenceComponents`, so the lifetime parameter is `'static` in fact; the
    // completer only erases it to stay generic.
    unsafe { std::mem::transmute::<&'x mut NewConstraintSystemImpl<'_>, &'x mut NewConstraintSystemImpl<'static>>(c) }
}

/// The postponed atom behind a completer atom and the root call containing it
/// (`getCurrentCandidate`: the last root whose tree contains the atom).
fn find_atom(roots: &[CandidateRef], atom: &CompleterAtomRef) -> (CandidateRef, Rc<PostponedAtom>) {
    let ptr = Rc::as_ptr(atom) as *const ();
    for root in roots.iter().rev() {
        let mut found = None;
        process_candidates_and_postponed_atoms(root, &mut |_| {}, &mut |p| {
            if Rc::as_ptr(p) as *const () == ptr {
                found = Some(p.clone());
            }
        });
        if let Some(f) = found {
            return (root.clone(), f);
        }
    }
    panic!("postponed atom of the completed call tree")
}

impl PostponedAtom {
    fn as_revisable_atom(&self) -> bool {
        self.as_lambda().is_none()
    }
}

/// `runCompletionForCall(candidate, completionMode, call, initialType, analyzer)`.
pub(crate) fn run_completion_for_call(host: &mut dyn ResolutionHost, candidate: &CandidateRef, mode: ConstraintSystemCompletionMode, initial_type: TypeId) {
    let mut system = candidate.take_system();
    {
        let mut completion_host = CallCompletionHost { host, roots: vec![candidate.clone()] };
        complete(system.as_constraint_system_completer_context(), mode, initial_type, &mut completion_host, false);
    }
    candidate.put_system(system);
}

// ----------------------------------------------------------------------------- analyzer

/// `PostponedArgumentsAnalyzer.analyze(c, argument, candidate, withPCLASession)` (the system
/// is installed in `candidate`).
fn analyze_postponed(host: &mut dyn ResolutionHost, candidate: &CandidateRef, atom: &Rc<PostponedAtom>, with_pcla_session: bool) {
    if atom.as_lambda().is_some() {
        analyze_lambda_with(host, candidate, atom, LambdaAnalysisMode::Regular { with_pcla_session });
    } else if atom.as_lambda_with_tv().is_some() {
        let resolved = transform_to_resolved_lambda(&*host, candidate, atom, None, None);
        analyze_lambda_with(host, candidate, &resolved, LambdaAnalysisMode::Regular { with_pcla_session });
    } else if atom.as_callable_reference().is_some() {
        process_callable_reference(host, candidate, atom);
    }
}

/// `processCallableReference`.
fn process_callable_reference(host: &mut dyn ResolutionHost, candidate: &CandidateRef, atom: &Rc<PostponedAtom>) {
    let r = atom.as_callable_reference().expect("callable reference");
    if r.state.get().needs_resolution() {
        let before = r.state.get();
        super::call_resolver::resolve_callable_reference(host, candidate, atom, false);
        if r.is_postponed_because_of_ambiguity() && host.session().supports(LanguageFeature::CallableReferenceOverloadResolutionInLambda) {
            assert_eq!(before, super::atoms::CallableReferenceState::NotResolvedYet);
            return;
        }
    }
    atom.analyzed.set(true);
    // `callableReferenceAccess.replaceConeTypeOrNull(resolvedType)`: the type is known as soon as
    // the reference is resolved, before the results of its call are written (inside a PCLA lambda
    // that is when the builder call is completed, and `(::f)()` needs the receiver type before).
    let resolved_type = match r.resulting_type_for_callable_reference.get() {
        Some(t) => t,
        None => host.session().ctx.create_error_type("Unresolved callable reference", None),
    };
    host.callable_reference_analyzed(atom.expr, resolved_type);
}

/// `ConeLambdaWithTypeVariableAsExpectedTypeAtom.transformToResolvedLambda(csBuilder, context, expectedType, returnTypeVariable)`.
fn transform_to_resolved_lambda(host: &dyn ResolutionHost, candidate: &CandidateRef, atom: &Rc<PostponedAtom>, expected_type: Option<TypeId>, return_type_variable: Option<TypeVarId>) -> Rc<PostponedAtom> {
    let l = atom.as_lambda_with_tv().expect("lambda with type variable");
    let ctx = host.session().ctx;
    let fixed_expected_type = candidate.system_ref().build_current_substitutor().substitute_or_self(ctx, expected_type.unwrap_or_else(|| atom.expected_type_of().expect("expected type")));
    let containing = atom.containing_candidate().expect("containing candidate");
    let c = ArgumentContext {
        containing_call_candidate: &containing,
        expected_type: Some(fixed_expected_type),
        sink: None,
        is_receiver: false,
        is_dispatch: false,
        anonymous_function_if_return_expression: atom.anonymous_function_if_return_expression,
        cs_override: None,
        cs_owner: Some(candidate),
    };
    let holder = super::atoms::ConeResolutionAtom::leaf(AtomExpr::Expr(l.anonymous_function.expr));
    let holder = Rc::new(super::atoms::ConeResolutionAtom {
        expr: holder.expr.clone(),
        wrapper: None,
        kind: AtomKind::WithPostponedChild { sub_atom: std::cell::RefCell::new(None), fallback_sub_atom: None },
    });
    let resolved = create_resolved_lambda_atom(host, &c, &holder, l.anonymous_function.clone(), true, return_type_variable);
    *l.sub_atom.borrow_mut() = Some(resolved.clone());
    atom.analyzed.set(true);
    resolved
}

/// `ReturnArgumentsAnalysisResult`, with the expressions of the return atoms and the last
/// statement of the lambda.
pub(crate) struct ReturnArgumentsAnalysisResult {
    pub return_atoms: Vec<AtomRef>,
    pub return_expressions: Vec<ExprRef>,
    pub last_expression: Option<ExprRef>,
    /// `additionalConstraints`: what the calls of the lambda added to the common system of a
    /// PCLA session while it was analyzed for overload resolution by lambda return type.
    pub additional_constraints: Option<crate::inference::model::system::NewConstraintSystemImpl<'static>>,
}

/// The flags of `PostponedArgumentsAnalyzer.analyzeLambda`.
#[derive(Clone, Copy)]
pub(crate) enum LambdaAnalysisMode {
    Regular { with_pcla_session: bool },
    /// `forOverloadByLambdaReturnType = true, withPCLASession = false`.
    OverloadByLambdaReturnType { allow_fixation_to_other_type_variables: bool },
}

/// `PostponedArgumentsAnalyzer.analyzeLambda`.
pub(crate) fn analyze_lambda_with(host: &mut dyn ResolutionHost, candidate: &CandidateRef, atom: &Rc<PostponedAtom>, mode: LambdaAnalysisMode) -> ReturnArgumentsAnalysisResult {
    if atom.analyzed.get() {
        let l = atom.as_lambda().expect("resolved lambda");
        let return_atoms = l.return_statements.borrow().clone();
        let return_expressions = return_atoms.iter().filter_map(|a| a.expr.expr()).collect();
        return ReturnArgumentsAnalysisResult { return_atoms, return_expressions, last_expression: None, additional_constraints: None };
    }
    let (with_pcla_session, for_overload_by_lambda_return_type, allow_fixation_to_other_type_variables) = match mode {
        LambdaAnalysisMode::Regular { with_pcla_session } => (with_pcla_session, false, false),
        LambdaAnalysisMode::OverloadByLambdaReturnType { allow_fixation_to_other_type_variables } => (false, true, allow_fixation_to_other_type_variables),
    };
    let l = atom.as_lambda().expect("resolved lambda");
    let ctx = host.session().ctx;
    let outer_session = host.inference_session().and_then(|s| s.as_pcla().cloned());
    if let (Some(session), Some(r)) = (&outer_session, l.receiver_type) {
        let mut cs = candidate.system();
        session.semi_fix_current_result_if_type_variable_and_return_binding(r, &mut cs, allow_fixation_to_other_type_variables);
    }
    let semi_fixed = outer_session.as_ref().map(|s| s.semi_fixed()).unwrap_or_default();
    let substitutor = candidate.system_ref().build_current_substitutor_with(&semi_fixed);
    let substitute = |t: TypeId| substitutor.substitute_or_self(ctx, t);
    let receiver = l.receiver_type.map(substitute);
    let context_parameters: Vec<TypeId> = l.context_parameter_types.iter().map(|t| substitute(*t)).collect();
    let parameters: Vec<TypeId> = l.parameter_types.iter().map(|t| substitute(*t)).collect();
    let lambda_return_type = l.return_type();
    let expected_type_for_return_arguments = {
        let cs = candidate.system_ref();
        if cs.can_be_proper(lambda_return_type) {
            Some(substitute(lambda_return_type))
        } else if !lambda_return_type.is_marked_nullable() && cs.has_upper_or_equal_unit_constraint(lambda_return_type) {
            Some(tu::standard_types().unit)
        } else if with_pcla_session && host.session().supports(LanguageFeature::PCLAEnhancementsIn21) {
            Some(substitute(lambda_return_type))
        } else {
            None
        }
    };
    l.analyzed_return_type_ref.set(expected_type_for_return_arguments);
    let in_pcla = with_pcla_session || outer_session.is_some();
    let f = l.anonymous_function.clone();
    let need_it = f.value_parameter_types.is_empty() && !f.has_explicit_parameter_list && parameters.len() == 1;
    let top_level_lambda = candidate.call_info.name.as_str() == crate::body::synthetic_calls::synthetic_callable_id::ACCEPT_SPECIFIC_TYPE;
    // `approximateLambdaInputType(valueParameter)`: `parameter` is the index of the value
    // parameter (`None` for the receiver and context parameters).
    let approximate = |t: TypeId, parameter: Option<usize>| -> TypeId {
        // `useErrorTypeInsteadOfTypeVariableForParameterType`
        let is_receiver = parameter.is_none();
        let use_error = match t.kind() {
            TypeKind::TypeVariable { var, .. } => is_receiver || !in_pcla || var.data().original_type_parameter.is_none(),
            _ => false,
        };
        if use_error {
            let fresh = matches!(t.kind(), TypeKind::TypeVariable { var, .. } if var.data().kind == ktrs_sema::types::TypeVarKind::LambdaParameterType);
            return match parameter {
                // `ConeCannotInferValueParameterType(parameter, isTopLevelLambda)`; the implicit `it`
                // parameter has no declaration here. Only for the variables created for the
                // parameters of a lambda without a function type expected (nothing can fix them):
                // a variable of a type parameter of the call is fixed before the analysis by
                // kotlinc, and one left unfixed here is a fixation order ktrs does not reproduce
                // (it is not reported, as a false CANNOT_INFER_VALUE_PARAMETER_TYPE would be).
                Some(i) if fresh => TypeId::error(ktrs_sema::types::ErrorKind::CannotInferValueParameterType {
                    parameter: if need_it { None } else { f.value_parameter_names.get(i).copied() },
                    top_level_lambda,
                }),
                Some(_) => ctx.create_error_type("Cannot infer lambda parameter type", None),
                None => ctx.create_error_type(CANNOT_INFER_RECEIVER_PARAMETER_TYPE, None),
            };
        }
        host.session().approximator.approximate_to_super_type(t, TypeApproximatorConfiguration::IntermediateApproximationToSupertypeAfterCompletionInK2).unwrap_or(t)
    };
    let the_parameters: Vec<TypeId> = if l.coerce_first_parameter_to_extension_receiver {
        let r = receiver.expect("Coercion to extension receiver while no receiver present");
        std::iter::once(r).chain(parameters.iter().copied()).collect()
    } else {
        parameters.clone()
    };
    let request = LambdaAnalysisRequest {
        lambda: f.clone(),
        expected_type: l.expected_type(),
        receiver_type: if l.coerce_first_parameter_to_extension_receiver { None } else { receiver.map(|r| approximate(r, None)) },
        context_parameters: context_parameters.iter().map(|t| approximate(*t, None)).collect(),
        parameters: the_parameters.iter().enumerate().map(|(i, t)| approximate(*t, Some(i))).collect(),
        need_it_parameter: need_it,
        expected_return_type: expected_type_for_return_arguments,
        candidate: candidate.clone(),
        pcla_session: with_pcla_session.then(|| pcla::PclaSession::new(candidate)),
    };
    let pcla_session = request.pcla_session.clone();
    if pcla_session.is_some() {
        candidate.lambdas_analyzed_with_pcla.borrow_mut().push(f.expr);
    }
    let mut additional_constraints = None;
    let result = match (&pcla_session, &outer_session) {
        (Some(session), _) => {
            let r = host.analyze_lambda(request);
            session.apply_results_to_main_candidate();
            r
        }
        // `inferenceSession.runLambdaCompletion(candidate, forOverloadByLambdaReturnType)`
        (None, Some(outer)) if for_overload_by_lambda_return_type => {
            let (r, storage) = outer.run_with_constraint_accumulator(|| host.analyze_lambda(request));
            additional_constraints = Some(storage);
            r
        }
        (None, Some(outer)) => outer.run_with_candidate_system(candidate, || host.analyze_lambda(request)),
        (None, None) => host.analyze_lambda(request),
    };
    let return_atoms: Vec<AtomRef> = result.return_expressions.iter().map(|e| super::atoms::create_raw_atom_for_expr(&*host, *e)).collect();
    let result = ReturnArgumentsAnalysisResult { return_atoms, return_expressions: result.return_expressions, last_expression: result.last_expression, additional_constraints };
    apply_results_of_analyzed_lambda_to_candidate_system(host, candidate, atom, &result.return_atoms, &result, &semi_fixed);
    result
}

/// `FirCallCompleter.prepareLambdaAtomForFactoryPattern(atom, candidate)`.
pub(crate) fn prepare_lambda_atom_for_factory_pattern(host: &dyn ResolutionHost, atom: &Rc<PostponedAtom>, candidate: &CandidateRef) {
    let l = atom.as_lambda().expect("resolved lambda");
    let ctx = host.session().ctx;
    let return_variable = new_type_variable_for_lambda_return_type(TYPE_VARIABLE_NAME_FOR_LAMBDA_RETURN_TYPE);
    candidate.system().register_variable(return_variable);
    let functional_type = candidate.system_ref().build_current_substitutor().substitute_or_self(ctx, l.expected_type().expect("expected type"));
    let return_type = TypeId::of(TypeKind::TypeVariable { var: return_variable, nullable: false });
    let mut args: Vec<ktrs_sema::types::Projection> = functional_type.type_arguments().to_vec();
    let last = args.len() - 1;
    args[last] = ktrs_sema::types::Projection::Invariant(return_type);
    let expected_type = tu::with_arguments(functional_type.lower_bound_if_flexible(), &args);
    candidate.system().add_subtype_constraint(expected_type, functional_type, ConstraintPosition::RegularArgument { argument: element_of(l.anonymous_function.expr) });
    l.replace_expected_type(expected_type, return_type);
    l.replace_type_variable_for_lambda_return_type(return_variable);
}

/// `applyResultsOfAnalyzedLambdaToCandidateSystem`.
pub(crate) fn apply_results_of_analyzed_lambda_to_candidate_system(
    host: &mut dyn ResolutionHost,
    candidate: &CandidateRef,
    atom: &Rc<PostponedAtom>,
    // The return atoms to resolve (fresh copies of `results.return_atoms` for the candidates
    // after the first one of an overload resolution by lambda return type).
    return_atoms: &[AtomRef],
    results: &ReturnArgumentsAnalysisResult,
    // `substituteAlreadyFixedVariables`: the semi-fixed variables of the PCLA session are
    // substituted as fixed ones.
    semi_fixed: &[(TypeVarId, TypeId)],
) {
    let (return_expressions, last_expression) = (&results.return_expressions[..], results.last_expression);
    if let Some(accumulator) = &results.additional_constraints {
        candidate.system().merge_other_system(accumulator.current_storage());
    }
    let l = atom.as_lambda().expect("resolved lambda");
    let ctx = host.session().ctx;
    let substitute = |t: TypeId| candidate.system_ref().build_current_substitutor_with(semi_fixed).substitute_or_self(ctx, t);
    let f = &l.anonymous_function;
    let mut has_expression_in_return_arguments = false;
    let return_type = f.return_type.unwrap_or_else(|| substitute(l.return_type()));
    let is_unit_or_flexible_unit = tu::is_unit(return_type.lower_bound_if_flexible()) && tu::is_unit(return_type.upper_bound_if_flexible());
    let will_become_unit = !return_type.is_marked_nullable() && candidate.system_ref().has_upper_or_equal_unit_constraint(return_type);
    // `lambdaWithExplicitEmptyReturns`: a bare `return@label` makes the last expression coerced.
    let has_explicit_empty_return = f.is_lambda && return_expressions.iter().any(|e| host.is_implicit_unit_of_bare_return(*e));
    let is_last_expression_coerced_to_unit = is_unit_or_flexible_unit || will_become_unit || has_explicit_empty_return;
    let sink = super::candidate::CheckerSink { candidate, stop_on_first_error: false };
    for (atom_r, e) in return_atoms.iter().zip(return_expressions) {
        if host.is_implicit_unit_for_empty_lambda(*e) {
            continue;
        }
        let is_last_expression = Some(*e) == last_expression;
        let have_subsystem = {
            let mut cs = candidate.system();
            super::candidate_factory::add_subsystem_from_atom(&mut cs, atom_r)
        };
        if is_last_expression && is_last_expression_coerced_to_unit {
            if have_subsystem {
                let t = host.resolved_type(*e);
                candidate.system().add_subtype_constraint_if_compatible(
                    t,
                    return_type,
                    ConstraintPosition::LambdaArgument { anonymous_function: element_of(f.expr), return_expression: Some(element_of(*e)), with_coercion_to_unit: true },
                );
            }
            continue;
        }
        has_expression_in_return_arguments = true;
        let has_contradiction = candidate.system().has_contradiction();
        if !has_contradiction || matches!(atom_r.kind, AtomKind::WithPostponedChild { .. }) {
            let containing = atom.containing_candidate().unwrap_or_else(|| candidate.clone());
            let expected = substitute(l.return_type());
            let c = ArgumentContext {
                containing_call_candidate: &containing,
                expected_type: Some(expected),
                sink: Some(&sink),
                is_receiver: false,
                is_dispatch: false,
                anonymous_function_if_return_expression: Some(f.expr),
                cs_override: None,
                cs_owner: Some(candidate),
            };
            resolve_argument_expression(host, &c, atom_r);
        }
    }
    if !has_expression_in_return_arguments {
        let lambda_return_type = substitute(l.return_type());
        let has_contradiction = candidate.system().has_contradiction();
        if !lambda_return_type.is_error() && !has_contradiction {
            let position = ConstraintPosition::LambdaArgument { anonymous_function: element_of(f.expr), return_expression: None, with_coercion_to_unit: true };
            let unit = tu::standard_types().unit;
            if !candidate.system().add_subtype_constraint_if_compatible(unit, lambda_return_type, position.clone()) {
                match l.expected_type().map(substitute) {
                    Some(whole) => {
                        let kind = l.expected_function_type_kind.unwrap_or(ktrs_sema::standard::FunctionTypeKind::Function);
                        let lambda_type = super::stages::function_types::create_function_type(kind, &l.parameter_types, l.receiver_type, unit, &l.context_parameter_types, false);
                        sink.report_diagnostic(ResolutionDiagnostic::UnitReturnTypeLambdaContradictsExpectedType { lambda: f.expr, lambda_type, whole_lambda_expected_type: whole })
                    }
                    None => candidate.system().add_subtype_constraint(unit, lambda_return_type, position),
                }
            }
        }
    }
    atom.analyzed.set(true);
    *l.return_statements.borrow_mut() = return_atoms.to_vec();
}
