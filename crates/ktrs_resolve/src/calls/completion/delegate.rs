//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/inference/
//! FirDelegatedPropertyInferenceSession.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! Body resolution creates the session for `val x by <delegate>` after resolving the delegate
//! expression in `ResolutionMode::Delegate`, returns it from `ResolutionHost::inference_session`
//! while it resolves the `provideDelegate`/`getValue`/`setValue` operator calls, and finally
//! calls [`DelegateSession::complete_session_or_postpone_if_non_root`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ktrs_sema::hir::CallOrigin;
use ktrs_sema::typesystem::type_utils as tu;

use crate::inference::completer::complete;
use crate::inference::completion::ConstraintSystemCompletionMode;
use crate::inference::model::system::NewConstraintSystemImpl;

use super::super::atoms::{AtomExpr, AtomKind, ConeResolutionAtom};
use super::super::call_info::CallSite;
use super::super::candidate::{CandidateRef, ResolutionDiagnostic};
use super::super::{ExprKind, ExprRef, ResolutionHost};
use super::pcla::PclaSessionRef;
use super::results::{CompletionWrite, FinalSubstitutor, ResultsWriter};
use super::{CallCompletionHost, InferenceSession};

pub type DelegateSessionRef = Rc<DelegateSession>;

/// Where `parentConstraintSystem` lives.
enum ParentSystem {
    /// `delegateCandidate.system`.
    DelegateCandidate(CandidateRef),
    /// A fresh system (or a copy of the PCLA common system, written back at completion).
    Own(RefCell<NewConstraintSystemImpl<'static>>),
}

/// `FirDelegatedPropertyInferenceSession`.
pub struct DelegateSession {
    delegate_expression: Option<ExprRef>,
    delegate_candidate: Option<CandidateRef>,
    non_trivial_parent_session: Option<PclaSessionRef>,
    parent: ParentSystem,
    current: RefCell<NewConstraintSystemImpl<'static>>,
    partially_resolved_calls: RefCell<Vec<(ExprRef, CandidateRef)>>,
    was_completion_run: Cell<bool>,
}

/// The result of [`DelegateSession::complete_session_or_postpone_if_non_root`].
pub enum DelegateCompletion {
    /// Root session: the writes for the delegate expression and the operator calls, and the
    /// final substitutor (`onCompletionResultsWriting(finalSubstitutor)`: property/accessor types).
    Completed { writes: Vec<CompletionWrite>, substitutor: FinalSubstitutor },
    /// Inside a PCLA lambda: integrated into the parent session, written with the outer call.
    Postponed,
}

/// `isAnyOfDelegateOperators()`.
pub fn is_any_of_delegate_operators(call_site: CallSite, name: ktrs_sema::name::Name) -> bool {
    matches!(call_site, CallSite::FunctionCall { origin: CallOrigin::Operator, .. }) && matches!(name.as_str(), "provideDelegate" | "getValue" | "setValue")
}

impl DelegateSession {
    /// `FirDelegatedPropertyInferenceSession(resolutionContext, callCompleter, delegateExpression)`.
    pub fn new(host: &dyn ResolutionHost, delegate_expression: Option<ExprRef>) -> DelegateSessionRef {
        let delegate_candidate = delegate_expression.and_then(|e| match host.expr_kind(e) {
            ExprKind::Other { candidate } => candidate,
            _ => None,
        });
        let non_trivial_parent_session = match host.inference_session() {
            Some(InferenceSession::Pcla(p)) => Some(p),
            _ => None,
        };
        let inference = host.session().inference;
        let parent = match (&delegate_candidate, &non_trivial_parent_session) {
            (Some(c), _) => ParentSystem::DelegateCandidate(c.clone()),
            (None, Some(p)) => {
                let mut s = inference.create_constraint_system();
                p.with_common_system(|c| s.add_other_system(c.current_storage()));
                ParentSystem::Own(RefCell::new(s))
            }
            (None, None) => ParentSystem::Own(RefCell::new(inference.create_constraint_system())),
        };
        let mut current = inference.create_constraint_system();
        match &parent {
            ParentSystem::DelegateCandidate(c) => current.add_outer_system(c.system_ref().current_storage()),
            ParentSystem::Own(s) => current.add_outer_system(s.borrow().current_storage()),
        }
        Rc::new(DelegateSession {
            delegate_expression,
            delegate_candidate,
            non_trivial_parent_session,
            parent,
            current: RefCell::new(current),
            partially_resolved_calls: RefCell::new(Vec::new()),
            was_completion_run: Cell::new(false),
        })
    }

    fn is_delegate_operator(candidate: &CandidateRef) -> bool {
        is_any_of_delegate_operators(candidate.call_info.call_site, candidate.call_info.name)
    }

    /// `baseConstraintStorageForCandidate`: applies when the result is `Some`.
    pub fn base_for_candidate(&self, candidate: &CandidateRef) -> bool {
        !self.was_completion_run.get() && Self::is_delegate_operator(candidate)
    }

    pub fn with_current_storage<R>(&self, f: impl FnOnce(&crate::inference::MutableConstraintStorage) -> R) -> R {
        f(self.current.borrow().current_storage())
    }

    /// `customCompletionModeInsteadOfFull`.
    pub fn custom_completion_mode(&self, candidate: &CandidateRef) -> Option<ConstraintSystemCompletionMode> {
        (Self::is_delegate_operator(candidate) && !self.was_completion_run.get()).then_some(ConstraintSystemCompletionMode::Partial)
    }

    /// `processPartiallyResolvedCall`.
    pub fn process_partially_resolved_call(&self, call: ExprRef, candidate: &CandidateRef) {
        if self.was_completion_run.get() || !Self::is_delegate_operator(candidate) {
            return;
        }
        // An error candidate (no `provideDelegate` found) is unsuccessful (upstream it carries
        // its unresolved-reference diagnostic).
        let is_error = matches!(candidate.symbol(), super::super::candidate::CandidateSymbol::ErrorFunction | super::super::candidate::CandidateSymbol::ErrorProperty);
        if candidate.call_info.name.as_str() == "provideDelegate" && (is_error || !candidate.is_successful()) {
            return;
        }
        self.partially_resolved_calls.borrow_mut().push((call, candidate.clone()));
        let cs = candidate.system_ref();
        self.current.borrow_mut().replace_content_with(cs.current_storage());
    }

    /// `getResolvedProvideDelegateIfSuccessful` / `findResultTypeForInnerVariableIfNeeded`:
    /// expose the result's member scope without fixing a variable to a type that still
    /// contains outer variables (e.g. `<K> K.provideDelegate(...): K`).
    pub fn provide_delegate_result_type(&self, candidate: &CandidateRef, ty: ktrs_sema::types::TypeId) -> ktrs_sema::types::TypeId {
        use crate::inference::model::position::ConstraintPosition;
        use crate::inference::result_type_resolver::{find_result_type_or_null, ResolveDirection};
        use ktrs_sema::types::{TypeId, TypeKind};
        use ktrs_sema::typesystem::substitution::ConeSubstitutor;
        use ktrs_sema::typesystem::LanguageFeature;

        let mut system = candidate.system();
        let mut bindings = Vec::new();
        if let TypeKind::TypeVariable { var, .. } = tu::unwrap_to_simple_type_using_lower_bound(ty).kind() {
            let var = *var;
            if system.not_fixed_type_variables().contains_key(&var) {
                let counted = if system.ctx().supports(LanguageFeature::EliminateSecondKindIncorporation) {
                    system.not_fixed_type_variables().keys().copied().collect()
                } else {
                    system.outer_type_variables().unwrap_or_default()
                };
                let result = system.with_type_variables_that_are_counted_as_proper_types(counted, true, |system| {
                    find_result_type_or_null(system, var, ResolveDirection::Unknown)
                });
                if let Some(result) = result {
                    let variable = TypeId::of(TypeKind::TypeVariable { var, nullable: false });
                    system.add_equality_constraint(variable, result, ConstraintPosition::ProvideDelegateFixation);
                    bindings.push((var, result));
                }
            }
        }
        self.current.borrow_mut().replace_content_with(system.current_storage());
        system.build_current_substitutor_with(&bindings).substitute_or_self(system.ctx(), ty)
    }

    /// `completeSessionOrPostponeIfNonRoot(onCompletionResultsWriting)`.
    pub fn complete_session_or_postpone_if_non_root(&self, host: &mut dyn ResolutionHost) -> DelegateCompletion {
        assert!(!self.was_completion_run.get());
        self.was_completion_run.set(true);
        {
            let current = self.current.borrow();
            match &self.parent {
                ParentSystem::DelegateCandidate(c) => c.system().replace_content_with(current.current_storage()),
                ParentSystem::Own(s) => s.borrow_mut().replace_content_with(current.current_storage()),
            }
        }
        if let Some(pcla) = &self.non_trivial_parent_session {
            if let Some(c) = &self.delegate_candidate {
                let initial = super::initial_type_of_candidate(&*host, c);
                super::run_completion_for_call(host, c, ConstraintSystemCompletionMode::PclaPostponedCall, initial);
            }
            let mut atoms = Vec::new();
            if let Some(e) = self.delegate_expression {
                atoms.push(super::super::atoms::create_raw_atom_for_expr(&*host, e));
            }
            for (e, c) in self.partially_resolved_calls.borrow().iter() {
                atoms.push(Rc::new(ConeResolutionAtom { expr: AtomExpr::Expr(*e), wrapper: None, kind: AtomKind::WithCandidate { candidate: c.clone() } }));
            }
            pcla.outer_candidate.postponed_pcla_calls.borrow_mut().extend(atoms);
            match &self.parent {
                ParentSystem::DelegateCandidate(c) => {
                    let cs = c.system_ref();
                    pcla.with_common_system(|common| common.replace_content_with(cs.current_storage()));
                }
                ParentSystem::Own(s) => pcla.with_common_system(|common| common.replace_content_with(s.borrow().current_storage())),
            }
            return DelegateCompletion::Postponed;
        }
        let roots = self.complete_candidates_for_root_session(host);
        let substitutor = {
            let system = match &self.parent {
                ParentSystem::DelegateCandidate(c) => c.system_ref().build_current_substitutor(),
                ParentSystem::Own(s) => s.borrow().build_current_substitutor(),
            };
            FinalSubstitutor(Rc::new(system))
        };
        let mut writer = ResultsWriter::with_substitutor(substitutor.0.clone());
        for c in &roots {
            writer.write_call(&*host, c);
        }
        DelegateCompletion::Completed { writes: writer.into_writes(), substitutor }
    }

    /// `completeCandidatesForRootSession()`.
    fn complete_candidates_for_root_session(&self, host: &mut dyn ResolutionHost) -> Vec<CandidateRef> {
        let mut roots: Vec<CandidateRef> = Vec::new();
        roots.extend(self.delegate_candidate.clone());
        roots.extend(self.partially_resolved_calls.borrow().iter().map(|(_, c)| c.clone()));
        let mut system = match &self.parent {
            ParentSystem::DelegateCandidate(c) => c.take_system(),
            ParentSystem::Own(s) => Box::new(std::mem::replace(&mut *s.borrow_mut(), host.session().inference.create_constraint_system())),
        };
        system.prepare_for_global_completion();
        {
            let mut completion_host = CallCompletionHost { host, roots: roots.clone() };
            complete(system.as_constraint_system_completer_context(), ConstraintSystemCompletionMode::Full, tu::standard_types().unit, &mut completion_host, false);
        }
        let errors = system.errors().to_vec();
        match &self.parent {
            ParentSystem::DelegateCandidate(c) => c.put_system(system),
            ParentSystem::Own(s) => *s.borrow_mut() = *system,
        }
        for c in &roots {
            for e in &errors {
                c.add_diagnostic(ResolutionDiagnostic::InferenceError(e.clone()));
            }
        }
        roots
    }
}
