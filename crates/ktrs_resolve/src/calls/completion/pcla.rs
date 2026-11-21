//! Inference sessions: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/
//! inference/{FirInferenceSession, FirPCLAInferenceSession}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! The session of the lambda being analyzed lives in body resolution's context (upstream
//! `BodyResolveContext.inferenceSession`): body resolution returns it from
//! [`ResolutionHost::inference_session`](super::super::ResolutionHost::inference_session) while
//! it analyzes a lambda whose [`LambdaAnalysisRequest::pcla_session`](super::LambdaAnalysisRequest)
//! is set. `None` is `FirInferenceSession.DEFAULT`.
//!
//! `currentCommonSystem` is either the session's own shared system or, while a nested lambda
//! is completed (`runLambdaCompletion`), the system of that nested call's candidate.

use std::cell::RefCell;
use std::rc::Rc;

use rustc_hash::FxHashSet;

use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_sema::types::{TypeId, TypeKind, TypeVarId};

use crate::inference::fixation_finder::type_variable_has_proper_constraint;
use crate::inference::model::position::ConstraintPosition;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::result_type_resolver::{find_result_if_there_is_equals_constraint, find_result_type, ResolveDirection};

use super::super::atoms::{AtomExpr, AtomKind, ConeResolutionAtom};
use super::super::call_info::CallSite;
use super::super::candidate::{CandidateRef, CandidateSymbol};

use super::super::{ExprKind, ExprRef, ResolutionHost, ResolutionMode};

pub type PclaSessionRef = Rc<PclaSession>;

enum CommonSystem {
    Own(NewConstraintSystemImpl<'static>),
    /// `runWithSpecifiedCurrentCommonSystem(candidate.system)`.
    Candidate(CandidateRef),
}

/// `FirPCLAInferenceSession`.
pub struct PclaSession {
    pub outer_candidate: CandidateRef,
    common: RefCell<Vec<CommonSystem>>,
    /// `semiFixedVariables`.
    pub semi_fixed_variables: RefCell<Vec<(TypeVarId, TypeId)>>,
}

impl PclaSession {
    /// `FirPCLAInferenceSession(outerCandidate)`: `prepareSharedBaseSystem(outerCandidate.system)`.
    pub fn new(outer_candidate: &CandidateRef) -> PclaSessionRef {
        let mut system = outer_candidate.session.inference.create_constraint_system();
        system.add_outer_system(outer_candidate.system_ref().current_storage());
        Rc::new(PclaSession { outer_candidate: outer_candidate.clone(), common: RefCell::new(vec![CommonSystem::Own(system)]), semi_fixed_variables: RefCell::new(Vec::new()) })
    }

    /// Runs `f` on `currentCommonSystem`.
    pub fn with_common_system<R>(&self, f: impl FnOnce(&mut NewConstraintSystemImpl<'static>) -> R) -> R {
        let mut stack = self.common.borrow_mut();
        match stack.last_mut().expect("common system") {
            CommonSystem::Own(s) => f(s),
            CommonSystem::Candidate(c) => {
                let c = c.clone();
                drop(stack);
                let mut s = c.system();
                f(&mut s)
            }
        }
    }

    /// `runLambdaCompletion(candidate, forOverloadByLambdaReturnType = false, block)`.
    pub fn run_with_candidate_system<R>(&self, candidate: &CandidateRef, block: impl FnOnce() -> R) -> R {
        self.common.borrow_mut().push(CommonSystem::Candidate(candidate.clone()));
        let r = block();
        self.common.borrow_mut().pop();
        r
    }

    /// `runLambdaCompletion(candidate, forOverloadByLambdaReturnType = true, block)`: the lambda
    /// shared by several candidates is analyzed against a constraint accumulator based on the
    /// current common system; its storage is merged into every candidate afterwards.
    pub fn run_with_constraint_accumulator<R>(&self, block: impl FnOnce() -> R) -> (R, NewConstraintSystemImpl<'static>) {
        let mut accumulator = self.outer_candidate.session.inference.create_constraint_system();
        self.with_common_system(|c| accumulator.set_base_system(c.current_storage()));
        self.common.borrow_mut().push(CommonSystem::Own(accumulator));
        let r = block();
        let Some(CommonSystem::Own(accumulator)) = self.common.borrow_mut().pop() else { unreachable!("the constraint accumulator is the current common system") };
        (r, accumulator)
    }

    /// `applyResultsToMainCandidate()`.
    pub fn apply_results_to_main_candidate(&self) {
        let mut outer = self.outer_candidate.system();
        self.with_common_system(|c| outer.replace_content_with(c.storage()));
    }

    /// `semiFixedVariables` as additional bindings of a substitutor.
    pub fn semi_fixed(&self) -> Vec<(TypeVarId, TypeId)> {
        self.semi_fixed_variables.borrow().clone()
    }

    fn contains_not_fixed_type_variables(&self, t: TypeId) -> bool {
        self.with_common_system(|c| {
            let all = c.all_type_variables().clone();
            tu::contains(t, &mut |x| matches!(x.kind(), TypeKind::TypeVariable { var, .. } if all.contains(var)))
        })
    }

    /// `mightBeAnalyzedAndCompletedIndependently`.
    pub fn might_be_analyzed_and_completed_independently(&self, host: &dyn ResolutionHost, candidate: &CandidateRef) -> bool {
        match &candidate.call_info.resolution_mode {
            ResolutionMode::Delegate => return false,
            ResolutionMode::WithExpected(w) if self.contains_not_fixed_type_variables(w.expected_type) => return false,
            _ => {}
        }
        if matches!(candidate.call_info.call_site, CallSite::AnnotationCall { .. }) {
            return true;
        }
        if matches!(candidate.call_info.call_site, CallSite::Synthetic { .. }) {
            return false;
        }
        let postponed = |a: &Option<super::super::atoms::AtomRef>| {
            a.as_ref().is_some_and(|a| self.contains_not_fixed_type_variables(a.resolved_type(host)) || a.candidate().is_some_and(|c| c.used_outer_cs()))
        };
        if postponed(&candidate.dispatch_receiver()) || postponed(&candidate.given_extension_receiver) {
            return false;
        }
        if let CandidateSymbol::Callable(s) = candidate.symbol() {
            if !super::super::symbol_utils::signature(s).context_parameters.is_empty() {
                return false;
            }
            if self.contains_not_fixed_type_variables(host.return_type(s)) {
                return false;
            }
        }
        candidate.call_info.arguments.iter().all(|a| self.is_trivial_argument(host, a.expr))
    }

    /// `isTrivialArgument`.
    fn is_trivial_argument(&self, host: &dyn ResolutionHost, e: ExprRef) -> bool {
        match host.expr_kind(e) {
            ExprKind::CallableReference(_) | ExprKind::CollectionLiteral | ExprKind::AnonymousFunction(_) => false,
            ExprKind::Other { candidate: Some(c) } => !c.used_outer_cs(),
            ExprKind::SmartCast { original, .. } => self.is_trivial_argument(host, original),
            ExprKind::CheckedSafeCallSubject { original_receiver } => self.is_trivial_argument(host, original_receiver),
            ExprKind::Literal { .. } | ExprKind::ResolvedQualifier(_) => true,
            ExprKind::Other { candidate: None } | ExprKind::ThisReceiver { .. } => !self.contains_not_fixed_type_variables(host.resolved_type(e)),
            _ => false,
        }
    }

    /// `semiFixCurrentResultIfTypeVariableAndReturnBinding(type, myCs, allowFixationToOtherTypeVariables)`.
    pub fn semi_fix_current_result_if_type_variable_and_return_binding(
        &self,
        t: TypeId,
        my_cs: &mut NewConstraintSystemImpl<'static>,
        allow_fixation_to_other_type_variables: bool,
    ) -> Option<(TypeVarId, TypeId)> {
        let TypeKind::TypeVariable { var, .. } = tu::unwrap_to_simple_type_using_lower_bound(t).kind() else { return None };
        let var = *var;
        assert!(my_cs.all_type_variables().contains(&var), "{var:?} not found");
        my_cs.not_fixed_type_variables().get(&var)?;
        let is_21 = my_cs.ctx().supports(LanguageFeature::PCLAEnhancementsIn21);
        let outer: FxHashSet<TypeVarId> = my_cs.outer_type_variables().unwrap_or_default();
        let counted: FxHashSet<TypeVarId> = if is_21 { my_cs.not_fixed_type_variables().keys().copied().collect() } else { outer.clone() };
        if outer.contains(&var) && !is_21 {
            return my_cs
                .with_type_variables_that_are_counted_as_proper_types(counted, allow_fixation_to_other_type_variables, |c| {
                    if !type_variable_has_proper_constraint(c, var) {
                        return None;
                    }
                    find_result_if_there_is_equals_constraint(c, var, true)
                })
                .map(|r| (var, r));
        }
        let result = my_cs.with_type_variables_that_are_counted_as_proper_types(counted, allow_fixation_to_other_type_variables, |c| {
            if !type_variable_has_proper_constraint(c, var) {
                return None;
            }
            Some(find_result_type(c, var, ResolveDirection::Unknown))
        })?;
        let v = TypeId::of(TypeKind::TypeVariable { var, nullable: false });
        my_cs.add_equality_constraint(v, result, ConstraintPosition::SemiFixVariable { variable: var });
        self.semi_fixed_variables.borrow_mut().push((var, result));
        Some((var, result))
    }

    /// `getAndSemiFixCurrentResultIfTypeVariable(type)` (receivers of calls inside the lambda).
    pub fn get_and_semi_fix_current_result_if_type_variable(&self, t: TypeId) -> Option<TypeId> {
        let mut stack = self.common.borrow_mut();
        let r = match stack.last_mut().expect("common system") {
            CommonSystem::Own(s) => self.semi_fix_current_result_if_type_variable_and_return_binding(t, s, false),
            CommonSystem::Candidate(c) => {
                let c = c.clone();
                drop(stack);
                let mut s = c.system();
                return self.semi_fix_current_result_if_type_variable_and_return_binding(t, &mut s, false).map(|(_, t)| t);
            }
        };
        r.map(|(_, t)| t)
    }

    /// `semiFixTypeVariablesAllowingFixationToOtherOnes(type, myCs)`.
    pub fn semi_fix_type_variables_allowing_fixation_to_other_ones(&self, t: TypeId, my_cs: &mut NewConstraintSystemImpl<'static>) {
        let mut parts = Vec::new();
        tu::contains(t, &mut |x| {
            parts.push(x);
            false
        });
        for p in parts {
            self.semi_fix_current_result_if_type_variable_and_return_binding(p, my_cs, true);
        }
    }

    /// `addSubtypeConstraintIfCompatible(lowerType, upperType, element)` (expected types of
    /// statements inside the lambda).
    pub fn add_subtype_constraint_if_compatible(&self, lower: TypeId, upper: TypeId) {
        self.with_common_system(|c| c.add_subtype_constraint_if_compatible(lower, upper, ConstraintPosition::ExpectedType));
    }

    /// `processPartiallyResolvedCall(call, resolutionMode, completionMode)` minus the type update
    /// (returned by `complete_call`).
    pub fn process_partially_resolved_call(&self, call: ExprRef, candidate: &CandidateRef, mode: &ResolutionMode, completion_mode: crate::inference::completion::ConstraintSystemCompletionMode) {
        if !candidate.used_outer_cs() || matches!(mode, ResolutionMode::Delegate) {
            return;
        }
        {
            let cs = candidate.system_ref();
            self.with_common_system(|c| c.replace_content_with(cs.current_storage()));
        }
        if completion_mode == crate::inference::completion::ConstraintSystemCompletionMode::PclaPostponedCall {
            let atom = Rc::new(ConeResolutionAtom { expr: AtomExpr::Expr(call), wrapper: None, kind: AtomKind::WithCandidate { candidate: candidate.clone() } });
            self.outer_candidate.postponed_pcla_calls.borrow_mut().push(atom);
        }
    }
}
