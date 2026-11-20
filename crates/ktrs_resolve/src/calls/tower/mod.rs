//! Tower resolution: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/
//! tower/{FirTowerResolver, FirTowerResolveTask, TowerResolveManager,
//! FirInvokeResolveTowerExtension}.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! # Tasks without coroutines
//!
//! Upstream resolver tasks are coroutines that suspend in `requestGroup` before every tower
//! level until their group is the smallest one queued (`TowerResolveManager`). Here a task is a
//! queue of *steps* (one per `processLevel` call) generated from the same enumeration code; a
//! step is executed when the task is resumed, and the manager reproduces `requestGroup`:
//! a task is abandoned when `shouldStopAtTheLevel(group)`, and re-queued with the step's group
//! when some queued task has a group `<=` it. Decisions taken by upstream tasks between levels
//! (`emptyScopes`, `implicitReceiverValuesWithEmptyScopes`) are evaluated when the step runs, so
//! the observable order is the same. The queue is a port of `java.util.PriorityQueue`'s binary
//! heap so that ties are broken identically.

pub mod group;
pub mod levels;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ktrs_sema::hir::Source;
use ktrs_sema::name::{known, Name};
use ktrs_sema::symbols::ClassSymbol;
use ktrs_sema::types::TypeId;

use crate::inference::model::position::CandidateApplicability;
use crate::scopes::Scope;
use crate::tower_data::{FirTowerDataContext, FirTowerDataElement, ImplicitValueRef, TowerScope};

use super::call_info::{CallArgument, CallInfo, CallKind, ExplicitReceiver};
use super::candidate::{CandidateCollector, CandidateRef, CandidateSymbol, ExplicitReceiverKind};
use super::candidate_factory::CandidateFactory;
use super::stages::process_candidate;
use super::{ExprKind, ExprRef, ResolutionHost};

use group::{InvokeResolvePriority, TowerGroup};
use levels::{ConstructorFilter, LevelCandidate, LevelScope, ProcessResult, ReceiverValue, StaticsReceiver, TowerLevel};

pub type CollectorRef = Rc<RefCell<CandidateCollector>>;

/// The mutable state shared by the tasks of one resolution (`BodyResolveComponents` access).
pub struct TowerContext<'h> {
    pub host: &'h mut dyn ResolutionHost,
    implicit_qualifiers: Vec<(ClassSymbol, ExprRef)>,
}

impl<'h> TowerContext<'h> {
    pub fn new(host: &'h mut dyn ResolutionHost) -> TowerContext<'h> {
        TowerContext { host, implicit_qualifiers: Vec::new() }
    }

    /// `toImplicitResolvedQualifierReceiver(...)` of a class (cached per resolution).
    pub fn implicit_qualifier(&mut self, c: ClassSymbol) -> ExprRef {
        if let Some((_, e)) = self.implicit_qualifiers.iter().find(|(k, _)| *k == c) {
            return *e;
        }
        let mut q = super::call_resolver::build_resolved_qualifier_for_class(&*self.host, c, Source::NONE, None, Vec::new());
        // `markNotUsedAsExpressionIf(definitelyNotCompanion && resolvedToCompanionObject)`: the
        // implicit receiver of a static member (an enum entry, a Java static) names the class,
        // never its companion object.
        if q.resolved_to_companion_object {
            q.resolved_to_companion_object = false;
            q.accessed_object_symbol = None;
        }
        let e = self.host.build_resolved_qualifier(q);
        self.implicit_qualifiers.push((c, e));
        e
    }
}

// ----------------------------------------------------------------------------- tower data

/// `TowerDataElementsForName`.
struct TowerDataElementsForName {
    /// `nonLocalTowerDataElements` (outermost first; see [`Self::non_local`]).
    non_local_outer_first: Rc<Vec<FirTowerDataElement>>,
    /// `reversedFilteredLocalScopes` as (index, scope).
    locals: Vec<(usize, TowerScope)>,
}

impl TowerDataElementsForName {
    fn new(name: Name, context: &FirTowerDataContext) -> TowerDataElementsForName {
        let non_local_outer_first = context.shared_non_local_tower_data_elements().clone();
        let base = context.local_scopes();
        let last_index = base.len().wrapping_sub(1);
        let mut locals = Vec::new();
        for i in (0..base.len()).rev() {
            if base[i].may_contain_name(name) {
                locals.push((last_index - i, TowerScope::Local(base[i].clone())));
            }
        }
        TowerDataElementsForName { non_local_outer_first, locals }
    }

    /// `nonLocalTowerDataElements.asReversed()`.
    fn non_local(&self) -> std::iter::Rev<std::slice::Iter<'_, FirTowerDataElement>> {
        self.non_local_outer_first.iter().rev()
    }

    /// The scope a level refers to.
    fn scope<'s>(&'s self, scope: &'s LevelScope) -> &'s TowerScope {
        match scope {
            LevelScope::Local(i) => &self.locals[*i as usize].1,
            LevelScope::NonLocal(depth) => {
                let element = &self.non_local_outer_first[self.non_local_outer_first.len() - 1 - *depth as usize];
                element.scope.as_ref().expect("level of a non-local element without scope")
            }
            LevelScope::Own(s) => s,
        }
    }

    /// `implicitReceivers` with their depth.
    fn implicit_receivers(&self) -> Vec<(usize, ImplicitValueRef)> {
        self.non_local().enumerate().filter_map(|(i, e)| e.implicit_receiver.clone().map(|r| (i, r))).collect()
    }
}

// ----------------------------------------------------------------------------- steps

/// Identity of a scope across enumerations (`emptyScopes`). Indices are `u32` to keep tower
/// steps small.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ScopeKey {
    Local(u32),
    NonLocal(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OnEmpty {
    Nothing,
    AddEmptyScope(ScopeKey),
    AddEmptyImplicitReceiver(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Guard {
    Always,
    /// `info.callKind == VariableAccess || scope !in emptyScopes`.
    VariableAccessOrScopeNotEmpty(ScopeKey),
    ScopeNotEmpty(ScopeKey),
    ImplicitReceiverNotEmpty(u32),
}

/// The call info of a step.
#[derive(Clone)]
enum StepInfo {
    Shared(Rc<CallInfo>),
    /// `info.withReceiverAsArgument(implicitReceiverValue.receiverExpression)`.
    ReceiverAsArgument(Rc<CallInfo>, ImplicitValueRef),
}

#[derive(Clone)]
enum Step {
    Level { group: TowerGroup, level: TowerLevel, info: StepInfo, explicit_receiver_kind: ExplicitReceiverKind, on_empty: OnEmpty, guard: Guard },
    /// `processCandidatesWithGivenImplicitReceiverAsValue` (expanded when reached).
    ImplicitReceiverBlock { receiver: ImplicitValueRef, depth: usize, group: TowerGroup, info: Rc<CallInfo>, skip_synthetics: bool },
    /// The remaining steps of `runResolverForNoReceiver` from position `next` of its
    /// enumeration (generated one at a time: most calls stop at an early level).
    NoReceiverRest { next: usize, info: Rc<CallInfo>, skip_synthetics: bool },
}

/// What a task does with a successful level (`onSuccessfulLevel`).
enum OnSuccessfulLevel {
    Nothing,
    /// `InvokeReceiverResolveTask`: enqueue `invoke` resolution for the receivers found.
    InvokeReceiver { invoke_builtin_extension_mode: bool, original_info: Rc<CallInfo> },
}

struct Task {
    collector: CollectorRef,
    factory: Rc<CandidateFactory>,
    /// `interceptTowerGroup` of `InvokeReceiverResolveTask`.
    intercept_invoke_receiver: bool,
    on_successful_level: OnSuccessfulLevel,
    steps: VecDeque<Step>,
    names: Rc<TowerDataElementsForName>,
    empty_scopes: Vec<ScopeKey>,
    implicit_receivers_with_empty_scopes: Vec<u32>,
    /// The task ran before (it is queued again by `suspendResolverTask` right before a level
    /// whose `requestGroup` already happened); a fresh task requests the group of its first
    /// level like any other.
    started: bool,
}

// ----------------------------------------------------------------------------- manager

/// `java.util.PriorityQueue<SuspendedResolverTask>` (binary heap ordered by group).
struct TaskQueue {
    heap: Vec<(TowerGroup, Task)>,
}

impl TaskQueue {
    fn push(&mut self, group: TowerGroup, task: Task) {
        self.heap.push((group, task));
        let mut k = self.heap.len() - 1;
        while k > 0 {
            let parent = (k - 1) >> 1;
            if self.heap[k].0 >= self.heap[parent].0 {
                break;
            }
            self.heap.swap(k, parent);
            k = parent;
        }
    }

    fn peek_group(&self) -> Option<TowerGroup> {
        self.heap.first().map(|(g, _)| *g)
    }

    fn poll(&mut self) -> Option<(TowerGroup, Task)> {
        if self.heap.is_empty() {
            return None;
        }
        let last = self.heap.len() - 1;
        self.heap.swap(0, last);
        let result = self.heap.pop();
        // `siftDown(0, x)`
        let n = self.heap.len();
        let mut k = 0;
        let half = n >> 1;
        while k < half {
            let mut child = 2 * k + 1;
            let right = child + 1;
            if right < n && self.heap[child].0 > self.heap[right].0 {
                child = right;
            }
            if self.heap[k].0 <= self.heap[child].0 {
                break;
            }
            self.heap.swap(k, child);
            k = child;
        }
        result
    }
}

/// `TowerResolveManager` + `FirTowerResolver` state of one resolution.
pub struct TowerResolver<'a, 'h> {
    ctx: &'a mut TowerContext<'h>,
    /// The main collector (`shouldStopAtTheLevel` of the manager).
    collector: CollectorRef,
    queue: TaskQueue,
}

impl<'a, 'h> TowerResolver<'a, 'h> {
    fn should_stop_at(&self, group: TowerGroup) -> bool {
        self.collector.borrow().should_stop_at_the_group(group)
    }

    fn enqueue(&mut self, task: Task) {
        self.queue.push(TowerGroup::start(), task);
    }

    /// `runTasks()`.
    fn run_tasks(&mut self) {
        while let Some((group, mut task)) = self.queue.poll() {
            if self.should_stop_at(group) {
                continue;
            }
            let resumed = std::mem::replace(&mut task.started, true);
            self.resume(task, resumed);
        }
    }

    /// Runs `task` until it suspends, stops or finishes. `resumed_at_step`: the task was
    /// suspended right before its first step (whose `requestGroup` already happened).
    fn resume(&mut self, mut task: Task, mut resumed: bool) {
        loop {
            let Some(step) = task.steps.pop_front() else { return };
            match step {
                Step::NoReceiverRest { next, info, skip_synthetics } => {
                    if let Some((step, after)) = no_receiver_step(&task.names, next, &info, skip_synthetics) {
                        task.steps.push_front(Step::NoReceiverRest { next: after, info, skip_synthetics });
                        task.steps.push_front(step);
                    }
                }
                Step::ImplicitReceiverBlock { receiver, depth, group, info, skip_synthetics } => {
                    let new_steps = implicit_receiver_block_steps(&*self.ctx.host, &task.names, receiver, depth, group, &info, skip_synthetics);
                    for s in new_steps.into_iter().rev() {
                        task.steps.push_front(s);
                    }
                }
                Step::Level { group, level, info, explicit_receiver_kind, on_empty, guard } => {
                    let pass = match guard {
                        Guard::Always => true,
                        Guard::VariableAccessOrScopeNotEmpty(k) => step_info_kind(&info) == CallKind::VariableAccess || !task.empty_scopes.contains(&k),
                        Guard::ScopeNotEmpty(k) => !task.empty_scopes.contains(&k),
                        Guard::ImplicitReceiverNotEmpty(d) => !task.implicit_receivers_with_empty_scopes.contains(&d),
                    };
                    if !pass {
                        continue;
                    }
                    let final_group = if task.intercept_invoke_receiver { group.with_invoke_resolve_priority(InvokeResolvePriority::InvokeReceiver) } else { group };
                    if !resumed {
                        // `requestGroup(finalGroup)`.
                        if self.should_stop_at(final_group) {
                            return;
                        }
                        if self.queue.peek_group().is_some_and(|p| p <= final_group) {
                            task.steps.push_front(Step::Level { group, level, info, explicit_receiver_kind, on_empty, guard: Guard::Always });
                            self.queue.push(final_group, task);
                            return;
                        }
                    }
                    resumed = false;
                    let empty = self.process_level(&mut task, &level, &info, explicit_receiver_kind, final_group);
                    if empty {
                        match on_empty {
                            OnEmpty::Nothing => {}
                            OnEmpty::AddEmptyScope(k) => task.empty_scopes.push(k),
                            OnEmpty::AddEmptyImplicitReceiver(d) => task.implicit_receivers_with_empty_scopes.push(d),
                        }
                    }
                }
            }
        }
    }

    /// `FirBaseTowerResolveTask.processLevel`: returns whether the level was empty.
    fn process_level(&mut self, task: &mut Task, level: &TowerLevel, info: &StepInfo, explicit_receiver_kind: ExplicitReceiverKind, group: TowerGroup) -> bool {
        let info: Rc<CallInfo> = match info {
            StepInfo::Shared(i) => i.clone(),
            StepInfo::ReceiverAsArgument(i, receiver) => {
                let e = self.ctx.host.implicit_receiver_expression(receiver);
                let source = self.ctx.host.expr_source(e);
                Rc::new(i.with_receiver_as_argument(&*self.ctx.host, CallArgument::positional(e, source)))
            }
        };
        let collector = task.collector.clone();
        let factory = task.factory.clone();
        let should_stop_resolve = || collector.borrow().should_stop_resolve();
        let mut consumer = |ctx: &mut TowerContext<'_>, c: LevelCandidate| -> CandidateApplicability {
            if let CandidateSymbol::Callable(s) = c.symbol {
                ctx.host.prepare_return_type(s);
            }
            let candidate = factory.create_candidate(
                &*ctx.host,
                &info,
                c.symbol,
                explicit_receiver_kind,
                c.scope,
                c.dispatch_receiver,
                c.given_extension_receiver,
                c.objects_by_name,
                c.is_from_original_type_in_presence_of_smart_cast,
            );
            let applicability = process_candidate(ctx.host, &candidate, true, false);
            collector.borrow_mut().consume_processed_candidate(group, candidate, applicability)
        };
        let names = task.names.clone();
        let result = level.handle(&names, self.ctx, &info, &should_stop_resolve, &mut consumer);
        if task.collector.borrow().is_success() {
            self.on_successful_level(task, group);
        }
        result == ProcessResult::ScopeEmpty
    }

    fn on_successful_level(&mut self, task: &mut Task, group: TowerGroup) {
        let OnSuccessfulLevel::InvokeReceiver { invoke_builtin_extension_mode, original_info } = &task.on_successful_level else { return };
        let candidates: Vec<CandidateRef> = task.collector.borrow().best_candidates().to_vec();
        self.enqueue_resolver_tasks_for_invoke_receiver_candidates(*invoke_builtin_extension_mode, original_info.clone(), group, candidates);
        let forwarded = std::mem::take(&mut task.collector.borrow_mut().forwarded_diagnostics);
        for d in forwarded {
            self.collector.borrow_mut().add_forwarded_diagnostic(d);
        }
        task.collector.borrow_mut().new_data_set();
    }

    // ------------------------------------------------------------------ task builders

    fn new_task(&self, collector: CollectorRef, factory: Rc<CandidateFactory>, name: Name) -> Task {
        Task {
            collector,
            factory,
            intercept_invoke_receiver: false,
            on_successful_level: OnSuccessfulLevel::Nothing,
            steps: VecDeque::new(),
            names: Rc::new(TowerDataElementsForName::new(name, self.ctx.host.tower_data_context())),
            empty_scopes: Vec::new(),
            implicit_receivers_with_empty_scopes: Vec::new(),
            started: false,
        }
    }

    /// `enqueueResolutionTasks`.
    fn enqueue_resolution_tasks(&mut self, info: Rc<CallInfo>, factory: Rc<CandidateFactory>) {
        let mut main = self.new_task(self.collector.clone(), factory, info.name);
        match info.explicit_receiver {
            Some(ExplicitReceiver::Expr(e)) => match self.ctx.host.expr_kind(e) {
                ExprKind::ResolvedQualifier(q) => {
                    run_resolver_for_qualifier_receiver(&*self.ctx.host, &mut main, &info, e, &q);
                    self.enqueue(main);
                    self.enqueue_resolve_tasks_for_qualifier(&info);
                }
                ExprKind::SuperReceiver => {
                    main.steps.push_back(level_step(
                        TowerGroup::EMPTY_ROOT.member(),
                        TowerLevel::DispatchReceiverMember { dispatch_receiver: ReceiverValue::Expression(ExplicitReceiver::Expr(e)), given_extension_receiver: None, skip_synthetics: false },
                        &info,
                        ExplicitReceiverKind::DispatchReceiver,
                    ));
                    self.enqueue(main);
                    self.enqueue_resolve_tasks_for_super_receiver(&info, e);
                }
                _ => {
                    if info.is_implicit_invoke() {
                        self.enqueue_resolve_tasks_for_implicit_invoke_call(&info, ExplicitReceiver::Expr(e));
                        return;
                    }
                    run_resolver_for_expression_receiver(&*self.ctx.host, &mut main, &info, ExplicitReceiver::Expr(e), TowerGroup::EMPTY_ROOT);
                    self.enqueue(main);
                    self.enqueue_resolve_tasks_for_expression_receiver(&info);
                }
            },
            Some(stub @ ExplicitReceiver::Stub { .. }) => {
                run_resolver_for_expression_receiver(&*self.ctx.host, &mut main, &info, stub, TowerGroup::EMPTY_ROOT);
                self.enqueue(main);
            }
            None => {
                run_resolver_for_no_receiver(&*self.ctx.host, &mut main, &info, false);
                self.enqueue(main);
                self.enqueue_resolve_tasks_for_no_receiver(&info);
            }
        }
    }

    // ------------------------------------------------------------------ invoke extension

    fn enqueue_resolve_tasks_for_qualifier(&mut self, info: &Rc<CallInfo>) {
        if info.call_kind != CallKind::Function {
            return;
        }
        self.enqueue_resolve_for_explicit_receiver(info);
    }

    fn enqueue_resolve_tasks_for_expression_receiver(&mut self, info: &Rc<CallInfo>) {
        if info.call_kind != CallKind::Function {
            return;
        }
        self.enqueue_resolve_for_explicit_receiver(info);
    }

    fn enqueue_resolve_tasks_for_no_receiver(&mut self, info: &Rc<CallInfo>) {
        if info.call_kind != CallKind::Function {
            return;
        }
        let receiver_info = Rc::new(info.as_implicit_invoke_receiver());
        let mut task = self.invoke_receiver_task(info, &receiver_info, false);
        run_resolver_for_no_receiver(&*self.ctx.host, &mut task, &receiver_info, false);
        self.enqueue(task);
    }

    fn enqueue_resolve_tasks_for_super_receiver(&mut self, info: &Rc<CallInfo>, receiver: ExprRef) {
        if info.call_kind != CallKind::Function {
            return;
        }
        let receiver_info = Rc::new(info.as_implicit_invoke_receiver());
        let mut task = self.invoke_receiver_task(info, &receiver_info, false);
        task.steps.push_back(level_step(
            TowerGroup::EMPTY_ROOT.member(),
            TowerLevel::DispatchReceiverMember { dispatch_receiver: ReceiverValue::Expression(ExplicitReceiver::Expr(receiver)), given_extension_receiver: None, skip_synthetics: false },
            &receiver_info,
            ExplicitReceiverKind::DispatchReceiver,
        ));
        self.enqueue(task);
    }

    /// `enqueueResolveForExplicitReceiver`.
    fn enqueue_resolve_for_explicit_receiver(&mut self, original: &Rc<CallInfo>) {
        let receiver_info = Rc::new(original.as_implicit_invoke_receiver());
        let mut task = self.invoke_receiver_task(original, &receiver_info, false);
        match receiver_info.explicit_receiver {
            Some(ExplicitReceiver::Expr(e)) => match self.ctx.host.expr_kind(e) {
                ExprKind::ResolvedQualifier(q) => run_resolver_for_qualifier_receiver(&*self.ctx.host, &mut task, &receiver_info, e, &q),
                _ => run_resolver_for_expression_receiver(&*self.ctx.host, &mut task, &receiver_info, ExplicitReceiver::Expr(e), TowerGroup::EMPTY_ROOT),
            },
            other => panic!("explicit receiver expected, got {other:?}"),
        }
        self.enqueue(task);
        let no_receiver_info = Rc::new(receiver_info.replace_explicit_receiver(None));
        let mut task = self.invoke_receiver_task(original, &no_receiver_info, true);
        run_resolver_for_no_receiver(&*self.ctx.host, &mut task, &no_receiver_info, true);
        self.enqueue(task);
    }

    /// `enqueueInvokeReceiverTask` (the task is returned for its steps to be filled).
    fn invoke_receiver_task(&mut self, info: &Rc<CallInfo>, invoke_receiver_info: &Rc<CallInfo>, invoke_builtin_extension_mode: bool) -> Task {
        let collector: CollectorRef = Rc::new(RefCell::new(CandidateCollector::new()));
        let factory = Rc::new(CandidateFactory::new(&*self.ctx.host, invoke_receiver_info));
        let mut task = self.new_task(collector, factory, invoke_receiver_info.name);
        task.intercept_invoke_receiver = true;
        task.on_successful_level = OnSuccessfulLevel::InvokeReceiver { invoke_builtin_extension_mode, original_info: info.clone() };
        task
    }

    /// `enqueueResolverTasksForInvokeReceiverCandidates`.
    fn enqueue_resolver_tasks_for_invoke_receiver_candidates(&mut self, invoke_builtin_extension_mode: bool, info: Rc<CallInfo>, receiver_group: TowerGroup, candidates: Vec<CandidateRef>) {
        let ctx = self.ctx.host.session().ctx;
        for candidate in candidates {
            let is_extension_function_type = match candidate.symbol() {
                CandidateSymbol::Callable(s) => {
                    let t = self.ctx.host.return_type(s);
                    ctx.is_extension_function_type(ctx.fully_expanded_type(t))
                }
                CandidateSymbol::Class(_) => false,
                _ => continue,
            };
            if invoke_builtin_extension_mode && !is_extension_function_type {
                continue;
            }
            let use_implicit_receiver_as_builtin_invoke_argument =
                !invoke_builtin_extension_mode && is_extension_function_type && candidate.explicit_receiver_kind == ExplicitReceiverKind::NoExplicitReceiver;
            let receiver = match candidate.symbol() {
                CandidateSymbol::Class(c) => {
                    let explicit_parent = match info.explicit_receiver {
                        Some(ExplicitReceiver::Expr(e)) if matches!(self.ctx.host.expr_kind(e), ExprKind::ResolvedQualifier(_)) => Some(e),
                        _ => None,
                    };
                    let source = info.call_site.expr();
                    let src = self.ctx.host.expr_source(source);
                    let q = super::call_resolver::build_resolved_qualifier_for_class(&*self.ctx.host, c, src, explicit_parent, Vec::new());
                    let qualifier = self.ctx.host.build_resolved_qualifier(q);
                    let not_function_as_operator = candidate.lowest_applicability() == crate::inference::model::position::CandidateApplicability::K2NotFunctionAsOperator
                        && candidate.diagnostics().iter().any(|d| matches!(d, super::candidate::ResolutionDiagnostic::NotFunctionAsOperator { .. }));
                    if not_function_as_operator {
                        self.ctx.host.mark_qualifier_not_function_as_operator(qualifier, c);
                    }
                    Some(qualifier)
                }
                _ => self.ctx.host.build_invoke_receiver(super::completion::InvokeReceiverRequest {
                    candidate: candidate.clone(),
                    original_explicit_receiver: if invoke_builtin_extension_mode { None } else { info.explicit_receiver },
                    call_site: info.call_site,
                }),
            };
            let Some(receiver) = receiver else { continue };
            if self.ctx.host.resolved_type(receiver).is_error() {
                continue;
            }
            let mut invoke_info = info.for_invoke(ExplicitReceiver::Expr(receiver), (!invoke_builtin_extension_mode).then(|| candidate.clone()));
            if invoke_builtin_extension_mode {
                let Some(ExplicitReceiver::Expr(original_receiver)) = info.explicit_receiver else { panic!("explicit receiver of x.f()") };
                let source = self.ctx.host.expr_source(original_receiver);
                invoke_info = invoke_info.with_receiver_as_argument(&*self.ctx.host, CallArgument::positional(original_receiver, source));
            }
            let invoke_info = Rc::new(invoke_info);
            self.enqueue_resolver_tasks_for_invoke(invoke_info, ExplicitReceiver::Expr(receiver), invoke_builtin_extension_mode, use_implicit_receiver_as_builtin_invoke_argument, receiver_group);
        }
    }

    fn invoke_function_task(&self, info: &Rc<CallInfo>, factory: Rc<CandidateFactory>) -> Task {
        self.new_task(self.collector.clone(), factory, info.name)
    }

    /// `enqueueResolverTasksForInvoke`.
    fn enqueue_resolver_tasks_for_invoke(
        &mut self,
        info: Rc<CallInfo>,
        receiver: ExplicitReceiver,
        invoke_builtin_extension_mode: bool,
        use_implicit_receiver_as_builtin_invoke_argument: bool,
        receiver_group: TowerGroup,
    ) {
        let factory = Rc::new(CandidateFactory::new(&*self.ctx.host, &info));
        if invoke_builtin_extension_mode {
            let mut t = self.invoke_function_task(&info, factory);
            run_resolver_for_builtin_invoke_extension_with_explicit_argument(&mut t, &info, receiver, receiver_group);
            self.enqueue(t);
        } else {
            if use_implicit_receiver_as_builtin_invoke_argument {
                let mut t = self.invoke_function_task(&info, factory.clone());
                run_resolver_for_builtin_invoke_extension_with_implicit_argument(&mut t, &info, receiver, receiver_group);
                self.enqueue(t);
            }
            let mut t = self.invoke_function_task(&info, factory);
            run_resolver_for_invoke(&*self.ctx.host, &mut t, &info, receiver, receiver_group);
            self.enqueue(t);
        }
    }

    /// `enqueueResolveTasksForImplicitInvokeCall` (`x.(f)()`, `(expr)()`).
    fn enqueue_resolve_tasks_for_implicit_invoke_call(&mut self, info: &Rc<CallInfo>, receiver: ExplicitReceiver) {
        let factory = Rc::new(CandidateFactory::new(&*self.ctx.host, info));
        let receiver_group = TowerGroup::EMPTY_ROOT_FOR_INVOKE_RECEIVER;
        let mut t = self.invoke_function_task(info, factory.clone());
        run_resolver_for_invoke(&*self.ctx.host, &mut t, info, receiver, receiver_group);
        self.enqueue(t);
        let mut t = self.invoke_function_task(info, factory.clone());
        run_resolver_for_builtin_invoke_extension_with_explicit_argument(&mut t, info, receiver, receiver_group);
        self.enqueue(t);
        let mut t = self.invoke_function_task(info, factory);
        run_resolver_for_builtin_invoke_extension_with_implicit_argument(&mut t, info, receiver, receiver_group);
        self.enqueue(t);
    }
}

fn step_info_kind(info: &StepInfo) -> CallKind {
    match info {
        StepInfo::Shared(i) | StepInfo::ReceiverAsArgument(i, _) => i.call_kind,
    }
}

fn level_step(group: TowerGroup, level: TowerLevel, info: &Rc<CallInfo>, explicit_receiver_kind: ExplicitReceiverKind) -> Step {
    Step::Level { group, level, info: StepInfo::Shared(info.clone()), explicit_receiver_kind, on_empty: OnEmpty::Nothing, guard: Guard::Always }
}

fn scope_level(scope: LevelScope, extension_receiver: Option<ReceiverValue>) -> TowerLevel {
    let constructor_filter = if extension_receiver.is_none() { ConstructorFilter::OnlyNested } else { ConstructorFilter::Both };
    TowerLevel::ScopeBased { scope, given_extension_receiver: extension_receiver, with_hide_members_only: false, constructor_filter, dispatch_receiver_for_statics: None }
}

fn member_level(receiver: ReceiverValue, extension_receiver: Option<ReceiverValue>, skip_synthetics: bool) -> TowerLevel {
    TowerLevel::DispatchReceiverMember { dispatch_receiver: receiver, given_extension_receiver: extension_receiver, skip_synthetics }
}

/// `HIDES_MEMBERS_NAME_LIST`.
fn is_hides_members_name(name: Name) -> bool {
    matches!(name.as_str(), "forEach" | "addSuppressed")
}

/// `processExtensionsThatHideMembers`.
fn process_extensions_that_hide_members(host: &dyn ResolutionHost, task: &mut Task, info: &Rc<CallInfo>, receiver: ReceiverValue, parent_group: TowerGroup, explicit_receiver_kind: ExplicitReceiverKind) {
    if info.call_kind != CallKind::Function || !is_hides_members_name(info.name) {
        return;
    }
    let importing: Vec<Scope> = host.file_imports_scope().to_vec();
    for (index, scope) in importing.into_iter().enumerate() {
        task.steps.push_back(level_step(
            parent_group.top_prioritized(index),
            TowerLevel::ScopeBased {
                scope: LevelScope::Own(TowerScope::Classifier(scope)),
                given_extension_receiver: Some(receiver.clone()),
                with_hide_members_only: true,
                constructor_filter: ConstructorFilter::Both,
                dispatch_receiver_for_statics: None,
            },
            info,
            explicit_receiver_kind,
        ));
    }
}

/// `runResolverForExpressionReceiver`.
fn run_resolver_for_expression_receiver(host: &dyn ResolutionHost, task: &mut Task, info: &Rc<CallInfo>, receiver: ExplicitReceiver, parent_group: TowerGroup) {
    let explicit_receiver_value = ReceiverValue::Expression(receiver);
    process_extensions_that_hide_members(host, task, info, explicit_receiver_value.clone(), parent_group, ExplicitReceiverKind::ExtensionReceiver);
    task.steps.push_back(level_step(parent_group.member(), member_level(explicit_receiver_value.clone(), None, false), info, ExplicitReceiverKind::DispatchReceiver));
    if info.is_non_trivial_collection_literal_call() {
        return;
    }
    let names = task.names.clone();
    for (i, (index, _)) in names.locals.iter().enumerate() {
        task.steps.push_back(level_step(
            parent_group.local(*index),
            scope_level(LevelScope::Local(i as u32), Some(explicit_receiver_value.clone())),
            info,
            ExplicitReceiverKind::ExtensionReceiver,
        ));
    }
    for (depth, lexical) in names.non_local().enumerate() {
        if !lexical.is_local && lexical.scope.is_some() {
            task.steps.push_back(level_step(
                parent_group.non_local(depth),
                scope_level(LevelScope::NonLocal(depth as u32), Some(explicit_receiver_value.clone())),
                info,
                ExplicitReceiverKind::ExtensionReceiver,
            ));
        }
        if let Some(r) = &lexical.implicit_receiver {
            task.steps.push_back(level_step(
                parent_group.implicit(depth).member(),
                member_level(ReceiverValue::Implicit(r.clone()), Some(explicit_receiver_value.clone()), false),
                info,
                ExplicitReceiverKind::ExtensionReceiver,
            ));
        }
    }
}

/// `runResolverForNoReceiver`: its steps are generated lazily ([`no_receiver_step`]).
fn run_resolver_for_no_receiver(host: &dyn ResolutionHost, task: &mut Task, info: &Rc<CallInfo>, skip_synthetics: bool) {
    let _ = host;
    task.steps.push_back(Step::NoReceiverRest { next: 0, info: info.clone(), skip_synthetics });
}

/// The step at or after position `from` of the `runResolverForNoReceiver` enumeration (local
/// scopes, then for each non-local element its scope level and its implicit receiver block),
/// with the position after it.
fn no_receiver_step(names: &TowerDataElementsForName, from: usize, info: &Rc<CallInfo>, skip_synthetics: bool) -> Option<(Step, usize)> {
    let n_locals = names.locals.len();
    let mut i = from;
    if i < n_locals {
        let index = names.locals[i].0;
        let key = ScopeKey::Local(index as u32);
        return Some((
            Step::Level {
                group: TowerGroup::EMPTY_ROOT.local(index),
                level: scope_level(LevelScope::Local(i as u32), None),
                info: StepInfo::Shared(info.clone()),
                explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
                on_empty: OnEmpty::AddEmptyScope(key),
                guard: Guard::VariableAccessOrScopeNotEmpty(key),
            },
            i + 1,
        ));
    }
    let non_local = &names.non_local_outer_first;
    let n = non_local.len();
    loop {
        let j = i - n_locals;
        let depth = j / 2;
        if depth >= n {
            return None;
        }
        // `nonLocalTowerDataElements.asReversed()`.
        let lexical = &non_local[n - 1 - depth];
        if j % 2 == 0 {
            if !lexical.is_local && lexical.scope.is_some() {
                let key = ScopeKey::NonLocal(depth as u32);
                let step = Step::Level {
                    group: TowerGroup::EMPTY_ROOT.non_local(depth),
                    level: TowerLevel::ScopeBased {
                        scope: LevelScope::NonLocal(depth as u32),
                        given_extension_receiver: None,
                        with_hide_members_only: false,
                        constructor_filter: ConstructorFilter::OnlyNested,
                        dispatch_receiver_for_statics: lexical.static_scope_owner_symbol.map(StaticsReceiver::ImplicitQualifier),
                    },
                    info: StepInfo::Shared(info.clone()),
                    explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
                    on_empty: OnEmpty::AddEmptyScope(key),
                    guard: Guard::VariableAccessOrScopeNotEmpty(key),
                };
                return Some((step, i + 1));
            }
        } else if let Some(r) = &lexical.implicit_receiver {
            let step = Step::ImplicitReceiverBlock { receiver: r.clone(), depth, group: TowerGroup::EMPTY_ROOT.implicit(depth), info: info.clone(), skip_synthetics };
            return Some((step, i + 1));
        }
        i += 1;
    }
}

/// `processCandidatesWithGivenImplicitReceiverAsValue`.
fn implicit_receiver_block_steps(host: &dyn ResolutionHost, names: &Rc<TowerDataElementsForName>, receiver: ImplicitValueRef, depth: usize, parent_group: TowerGroup, info: &Rc<CallInfo>, skip_synthetics: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    let receiver_value = ReceiverValue::Implicit(receiver);
    if info.call_kind == CallKind::Function && is_hides_members_name(info.name) {
        for (index, scope) in host.file_imports_scope().iter().enumerate() {
            steps.push(level_step(
                parent_group.top_prioritized(index),
                TowerLevel::ScopeBased {
                    scope: LevelScope::Own(TowerScope::Classifier(scope.clone())),
                    given_extension_receiver: Some(receiver_value.clone()),
                    with_hide_members_only: true,
                    constructor_filter: ConstructorFilter::Both,
                    dispatch_receiver_for_statics: None,
                },
                info,
                ExplicitReceiverKind::NoExplicitReceiver,
            ));
        }
    }
    steps.push(Step::Level {
        group: parent_group.member(),
        level: member_level(receiver_value.clone(), None, skip_synthetics),
        info: StepInfo::Shared(info.clone()),
        explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
        on_empty: OnEmpty::AddEmptyImplicitReceiver(depth as u32),
        guard: Guard::Always,
    });
    for (i, (index, _)) in names.locals.iter().enumerate() {
        let key = ScopeKey::Local(*index as u32);
        steps.push(Step::Level {
            group: parent_group.local(*index),
            level: scope_level(LevelScope::Local(i as u32), Some(receiver_value.clone())),
            info: StepInfo::Shared(info.clone()),
            explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
            on_empty: OnEmpty::AddEmptyScope(key),
            guard: Guard::ScopeNotEmpty(key),
        });
    }
    for (d, lexical) in names.non_local().enumerate() {
        if !lexical.is_local && lexical.scope.is_some() {
            let key = ScopeKey::NonLocal(d as u32);
            steps.push(Step::Level {
                group: parent_group.non_local(d),
                level: scope_level(LevelScope::NonLocal(d as u32), Some(receiver_value.clone())),
                info: StepInfo::Shared(info.clone()),
                explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
                on_empty: OnEmpty::AddEmptyScope(key),
                guard: Guard::ScopeNotEmpty(key),
            });
        }
        if let Some(r) = &lexical.implicit_receiver {
            steps.push(Step::Level {
                group: parent_group.implicit(d),
                level: member_level(ReceiverValue::Implicit(r.clone()), Some(receiver_value.clone()), false),
                info: StepInfo::Shared(info.clone()),
                explicit_receiver_kind: ExplicitReceiverKind::NoExplicitReceiver,
                on_empty: OnEmpty::Nothing,
                guard: Guard::ImplicitReceiverNotEmpty(d as u32),
            });
        }
    }
    steps
}

/// `runResolverForQualifierReceiver`.
fn run_resolver_for_qualifier_receiver(host: &dyn ResolutionHost, task: &mut Task, info: &Rc<CallInfo>, receiver: ExprRef, q: &super::ResolvedQualifier) {
    let ss = host.session().scope_session;
    // `createQualifierReceiver`: the class (`fullyExpandedClass`: none for an alias whose
    // expansion is not found) or package of the qualifier.
    match q.expanded_class {
        Some(class) => {
            // `processCallableScope`: static members of the class.
            if let Some(statics) = ss.static_callable_member_scope(class) {
                task.steps.push_back(level_step(
                    TowerGroup::qualifier_or_classifier(),
                    TowerLevel::ScopeBased {
                        scope: LevelScope::Own(TowerScope::Member(statics)),
                        given_extension_receiver: None,
                        with_hide_members_only: false,
                        constructor_filter: ConstructorFilter::OnlyNested,
                        dispatch_receiver_for_statics: Some(StaticsReceiver::Explicit(ExplicitReceiver::Expr(receiver))),
                    },
                    info,
                    ExplicitReceiverKind::NoExplicitReceiver,
                ));
            }
            // `processClassifierScope`: nested classes (constructors of nested classes, objects).
            let is_alias = q.symbol.is_some_and(|s| s.data().like == ktrs_sema::symbols::ClassLikeKind::TypeAlias);
            if info.call_kind == CallKind::CallableReference || !is_alias {
                if let Some(nested) = ss.nested_classifier_scope(class) {
                    task.steps.push_back(level_step(
                        TowerGroup::qualifier_or_classifier(),
                        TowerLevel::ScopeBased {
                            scope: LevelScope::Own(TowerScope::Member(nested)),
                            given_extension_receiver: None,
                            with_hide_members_only: false,
                            constructor_filter: ConstructorFilter::OnlyNested,
                            dispatch_receiver_for_statics: None,
                        },
                        info,
                        ExplicitReceiverKind::NoExplicitReceiver,
                    ));
                }
            }
        }
        None => {
            // A package qualifier: its member scope.
            let scope = Scope::PackageMember { package: q.package, excluded: Rc::<[Name]>::from(Vec::new()).to_vec().into() };
            task.steps.push_back(level_step(TowerGroup::qualifier_or_classifier(), scope_level(LevelScope::Own(TowerScope::Classifier(scope)), None), info, ExplicitReceiverKind::NoExplicitReceiver));
        }
    }
    if q.symbol.is_some() {
        if let Some(lhs) = info.lhs_as_type() {
            let source = host.expr_source(receiver);
            let stub = ExplicitReceiver::Stub { ty: lhs.ty, source };
            let stub_info = Rc::new(info.replace_explicit_receiver(Some(stub)));
            run_resolver_for_expression_receiver(host, task, &stub_info, stub, TowerGroup::qualifier_value());
        }
        if q.accessed_object_symbol.is_some() && q.type_arguments.is_empty() {
            run_resolver_for_expression_receiver(host, task, info, ExplicitReceiver::Expr(receiver), TowerGroup::qualifier_value());
        }
    }
}

/// `InvokeFunctionResolveTask.runResolverForInvoke`.
fn run_resolver_for_invoke(host: &dyn ResolutionHost, task: &mut Task, info: &Rc<CallInfo>, invoke_receiver: ExplicitReceiver, receiver_group: TowerGroup) {
    let with_receiver = |g: TowerGroup| g.invoke_receiver(receiver_group, InvokeResolvePriority::CommonInvoke);
    let (is_resolved_qualifier, accessed_object) = match invoke_receiver {
        ExplicitReceiver::Expr(e) => match host.expr_kind(e) {
            ExprKind::ResolvedQualifier(q) => (true, q.accessed_object_symbol.is_some()),
            _ => (false, false),
        },
        _ => (false, false),
    };
    if is_resolved_qualifier && !accessed_object {
        return;
    }
    let value = ReceiverValue::Expression(invoke_receiver);
    task.steps.push_back(level_step(with_receiver(TowerGroup::EMPTY_ROOT.member()), member_level(value.clone(), None, false), info, ExplicitReceiverKind::DispatchReceiver));
    let names = task.names.clone();
    for (i, (index, _)) in names.locals.iter().enumerate() {
        task.steps.push_back(level_step(
            with_receiver(TowerGroup::EMPTY_ROOT.local(*index)),
            scope_level(LevelScope::Local(i as u32), Some(value.clone())),
            info,
            ExplicitReceiverKind::ExtensionReceiver,
        ));
    }
    for (depth, lexical) in names.non_local().enumerate() {
        if !lexical.is_local && lexical.scope.is_some() {
            task.steps.push_back(level_step(
                with_receiver(TowerGroup::EMPTY_ROOT.non_local(depth)),
                scope_level(LevelScope::NonLocal(depth as u32), Some(value.clone())),
                info,
                ExplicitReceiverKind::ExtensionReceiver,
            ));
        }
        if let Some(r) = &lexical.implicit_receiver {
            task.steps.push_back(level_step(
                with_receiver(TowerGroup::EMPTY_ROOT.implicit(depth).member()),
                member_level(ReceiverValue::Implicit(r.clone()), Some(value.clone()), false),
                info,
                ExplicitReceiverKind::ExtensionReceiver,
            ));
        }
    }
}

/// `runResolverForBuiltinInvokeExtensionWithExplicitArgument`.
fn run_resolver_for_builtin_invoke_extension_with_explicit_argument(task: &mut Task, info: &Rc<CallInfo>, invoke_receiver: ExplicitReceiver, receiver_group: TowerGroup) {
    task.steps.push_back(level_step(
        TowerGroup::EMPTY_ROOT.member().invoke_receiver(receiver_group, InvokeResolvePriority::InvokeExtension),
        member_level(ReceiverValue::Expression(invoke_receiver), None, false),
        info,
        ExplicitReceiverKind::DispatchReceiver,
    ));
}

/// `runResolverForBuiltinInvokeExtensionWithImplicitArgument`.
fn run_resolver_for_builtin_invoke_extension_with_implicit_argument(task: &mut Task, info: &Rc<CallInfo>, invoke_receiver: ExplicitReceiver, receiver_group: TowerGroup) {
    let receivers = task.names.implicit_receivers();
    for (depth, implicit) in receivers {
        let group = TowerGroup::EMPTY_ROOT.implicit(depth).invoke_extension_with_implicit_receiver().invoke_receiver(receiver_group, InvokeResolvePriority::InvokeExtension);
        task.steps.push_back(Step::Level {
            group,
            level: member_level(ReceiverValue::Expression(invoke_receiver), None, false),
            info: StepInfo::ReceiverAsArgument(info.clone(), implicit),
            explicit_receiver_kind: ExplicitReceiverKind::DispatchReceiver,
            on_empty: OnEmpty::Nothing,
            guard: Guard::Always,
        });
    }
}

// ----------------------------------------------------------------------------- entry points

/// `FirTowerResolver.runResolver(info, context, collector, manager, candidateFactory)`.
pub fn run_resolver(host: &mut dyn ResolutionHost, info: &CallInfo, collector: CollectorRef, factory: Option<CandidateFactory>) -> CollectorRef {
    let factory = Rc::new(factory.unwrap_or_else(|| CandidateFactory::new(&*host, info)));
    let mut ctx = TowerContext::new(host);
    let mut resolver = TowerResolver { ctx: &mut ctx, collector: collector.clone(), queue: TaskQueue { heap: Vec::new() } };
    resolver.enqueue_resolution_tasks(Rc::new(info.clone()), factory);
    resolver.run_tasks();
    collector
}

/// `FirTowerResolver.runResolverForDelegatingConstructor(info, constructedType, derivedClass)`.
pub fn run_resolver_for_delegating_constructor(host: &mut dyn ResolutionHost, info: &CallInfo, constructed_type: TypeId, outer_type: Option<TypeId>, collector: CollectorRef) -> CollectorRef {
    let session = host.session();
    let Some(class) = constructed_type.class_id().and_then(|c| session.resolver.class_like(session.session, c)) else { return collector };
    let Some(class) = super::candidate_factory::fully_expanded_class(&*host, class) else { return collector };
    let dispatch_receiver = outer_type.and_then(|outer| {
        let receivers: Vec<ImplicitValueRef> = host.tower_data_context().implicit_receivers().iter().rev().skip(1).cloned().collect();
        receivers.into_iter().find(|r| session.ctx.is_subtype_of_types(r.ty(), outer, false))
    });
    let factory = CandidateFactory::new(&*host, info);
    // `constructedType.delegatingConstructorScope(derivedClass, outerType)`: the constructors of
    // an inner class with the type arguments of the outer type.
    let substitutor = match outer_type {
        Some(outer) => {
            let Some(outer_class) = outer.class_id().and_then(|c| session.resolver.class_like(session.session, c)) else { return collector };
            session.scope_session.substitutor_for_scope(&outer_class.data().type_parameters, outer)
        }
        None => crate::member_scopes::ScopeSubstitutor::EMPTY,
    };
    let mut constructors = Vec::new();
    levels::scope_for_constructors(&*host, class, substitutor).process_declared_constructors(&mut |c| constructors.push(c));
    let shared_info = Rc::new(info.clone());
    for c in constructors {
        let candidate = factory.create_candidate(
            &*host,
            &shared_info,
            CandidateSymbol::Callable(c),
            ExplicitReceiverKind::NoExplicitReceiver,
            None,
            dispatch_receiver.as_ref().map(|r| super::atoms::AtomExpr::Implicit { value: r.clone(), ty: r.ty() }),
            None,
            false,
            false,
        );
        if outer_type.is_some() && dispatch_receiver.is_none() {
            candidate.add_diagnostic(super::candidate::ResolutionDiagnostic::MissingInnerClassConstructorReceiver { class });
        }
        let applicability = process_candidate(host, &candidate, true, false);
        collector.borrow_mut().consume_processed_candidate(TowerGroup::EMPTY_ROOT.member(), candidate, applicability);
    }
    collector
}

/// The name used when a call has no name (`<init>` for delegating constructor calls).
pub fn init_name() -> Name {
    known::INIT
}
