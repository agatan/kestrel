//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/cfa/
//! {FirPropertyInitializationAnalyzer,VariableInitializationCheckProcessor}.kt and
//! cfa/util/PropertyInitializationInfoCollector.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. The collector only tracks the variables that are checked
//! (`filterProperties`): the ranges of different variables do not influence each other.
//! `declaredVariablesInLoop` is recorded while the declarations are resolved instead of being
//! collected from the tree afterwards.

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{DeclId, DeclKind, DeclOrigin, ExprKind};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol};
use ktrs_sema::types::{ErrorKind, TypeKind};

use crate::dfa::cfg::{Cfg, Edge, EdgeLabel, GraphId, GraphKind, GraphOwner, NodeId, NodeKind};
use crate::dfa::contracts::EventOccurrencesRange;
use crate::dfa::host::{DeclKey, ExprRef};
use crate::diagnostics::Diagnostic;

use super::info::{previous_cfg_nodes, traverse_to_fixed_point, visit_edge, Event, EventCollector, PathInfo, RangeAtNode};
use super::{initialization_nodes, is_property_symbol, CfaAnalysis, DeadEnd, InitializationOwner, PropertyInitialization, Repeatable};
use crate::body::transformer::BodyResolver;

/// `PropertyInitializationInfoData` + `PropertyInitializationInfoCollector`.
struct InitializationData<'a> {
    t: &'a BodyResolver,
    /// `receiver`: the class whose members are tracked; `None` for local variables and
    /// top-level properties.
    receiver: Option<ClassSymbol>,
    /// The tracked variables (`filterProperties`).
    tracked: &'a [CallableSymbol],
    index: FxHashMap<CallableSymbol, Event>,
    declared_in_repeatable: &'a [(Repeatable, CallableSymbol)],
    /// The declaration the tracked properties are members of (`getContainingSymbol`), as the
    /// declaration of its graph; `None` for local variables.
    container: Option<GraphOwner>,
}

impl<'a> InitializationData<'a> {
    fn new(t: &'a BodyResolver, receiver: Option<ClassSymbol>, tracked: &'a [CallableSymbol], declared_in_repeatable: &'a [(Repeatable, CallableSymbol)], container: Option<GraphOwner>) -> Self {
        let index = tracked.iter().enumerate().map(|(i, s)| (*s, i as Event)).collect();
        InitializationData { t, receiver, tracked, index, declared_in_repeatable, container }
    }

    fn event(&self, symbol: CallableSymbol) -> Option<Event> {
        self.index.get(&symbol).copied()
    }

    /// `toSymbolIfOurs`.
    fn symbol_if_ours(&self, access: Option<super::AccessFacts>, symbol: Option<CallableSymbol>) -> Option<Event> {
        let symbol = symbol.filter(|s| is_property_symbol(*s))?;
        let receiver = access.map_or(super::ReceiverFacts::Other, |a| a.receiver);
        if !receiver.is_this_of(self.receiver) {
            return None;
        }
        self.event(symbol)
    }

    /// The symbol of the declaration of a node (`node.fir.symbol`).
    fn declared(&self, key: DeclKey) -> Option<CallableSymbol> {
        self.t.cfa_symbol(key)
    }

    fn remove_declared_in(&self, repeatable: Repeatable, mut data: PathInfo) -> PathInfo {
        for (r, symbol) in self.declared_in_repeatable {
            if *r == repeatable {
                if let Some(e) = self.event(*symbol) {
                    data = data.remove_range(e);
                }
            }
        }
        data
    }
}

impl EventCollector for InitializationData<'_> {
    // When looking for initializations of member properties, the subgraphs of member functions
    // are skipped: all properties are assumed to be initialized there.
    fn visit_sub_graph(&self, cfg: &Cfg, node: NodeId, _graph: GraphId) -> bool {
        self.receiver.is_none() || !matches!(cfg.kind(node), NodeKind::ClassExit { .. }) || cfg.graph(cfg.node(node).owner).exit_node != node
    }

    fn visit_edge(&self, cfg: &Cfg, from: NodeId, to: NodeId, metadata: Edge, data: &PathInfo) -> PathInfo {
        let result = visit_edge(cfg, from, to, metadata, data);
        if !metadata.kind.is_back() {
            return result;
        }
        let repeatable = match (cfg.kind(from), cfg.kind(to)) {
            (NodeKind::PostponedLambdaExit { function, .. }, _) => Repeatable::Lambda(*function),
            (_, NodeKind::LoopEnter { loop_ } | NodeKind::LoopBlockEnter { loop_ } | NodeKind::LoopConditionEnter { loop_, .. }) => Repeatable::Loop(loop_.expr),
            // The above handles all possible back edges.
            _ => return result,
        };
        // Upstream filters the data of the source node, not the result of the edge.
        self.remove_declared_in(repeatable, data.clone())
    }

    fn visit_node(&self, cfg: &Cfg, node: NodeId, data: PathInfo) -> PathInfo {
        match cfg.kind(node) {
            NodeKind::VariableAssignment { expr } => {
                let Some((access, symbol, _)) = self.t.cfa_assignment(*expr) else { return data };
                match self.symbol_if_ours(access, symbol) {
                    Some(e) => data.add_range(e, RangeAtNode::exactly_once(node)),
                    None => data,
                }
            }
            NodeKind::QualifiedAccess { expr } => {
                let Some(access) = self.t.cfa_access(*expr).filter(|a| !a.is_invoke_receiver) else { return data };
                match self.symbol_if_ours(Some(access), access.symbol) {
                    Some(e) => data.add_range_if_empty(e, RangeAtNode { range: EventOccurrencesRange::Zero, location: None, must_be_lateinit: true }),
                    None => data,
                }
            }
            NodeKind::VariableDeclarationExit { property } => {
                let Some(e) = self.declared(*property).and_then(|s| self.event(s)) else { return data };
                let initialized = matches!(&self.t.cfa_decl(*property).kind, DeclKind::Property(p) if p.initializer.is_some() || p.delegate.is_some());
                if initialized {
                    data.overwrite_range(e, RangeAtNode::exactly_once(node))
                } else {
                    data.remove_range(e)
                }
            }
            NodeKind::PropertyInitializerExit { property } => {
                let Some(e) = self.declared(*property).and_then(|s| self.event(s)) else { return data };
                // A member property without nodes between the enter and exit node of its
                // initializer is not initialized by its declaration, unless its initializer was
                // resolved before this graph was built (see `cfa` "Implicit types").
                let empty = cfg.node(node).previous_nodes.first().is_some_and(|p| matches!(cfg.kind(*p), NodeKind::PropertyInitializerEnter { .. }));
                let opaque = matches!(&self.t.cfa_decl(*property).kind, DeclKind::Property(p) if p.initializer.is_some() || p.delegate.is_some());
                if empty && !opaque {
                    data
                } else {
                    data.overwrite_range(e, RangeAtNode::exactly_once(node))
                }
            }
            NodeKind::EnumEntryExit { entry } => match self.declared(*entry).and_then(|s| self.event(s)) {
                Some(e) => data.overwrite_range(e, RangeAtNode::exactly_once(node)),
                None => data,
            },
            _ => data,
        }
    }
}

/// What `VariableInitializationCheckProcessor` reads from the declaration of a variable.
struct VariableFacts {
    is_val: bool,
    is_lateinit: bool,
    is_external: bool,
    is_const: bool,
    /// `resolvedInitializer != null`.
    has_initializer: bool,
    /// `source?.kind == KtRealSourceElementKind`.
    has_real_source: bool,
    is_destructuring_container: bool,
}

fn variable_facts(t: &BodyResolver, symbol: CallableSymbol) -> Option<VariableFacts> {
    let status = symbol.data().status.get()?;
    let decl = t.cfa_variable_decl(symbol)?;
    let (has_initializer, is_destructuring_container) = match &decl.kind {
        DeclKind::Property(p) => (p.initializer.is_some(), decl.origin == DeclOrigin::DestructuringDeclarationContainer || p.is_destructuring_container),
        _ => (false, false),
    };
    Some(VariableFacts {
        is_val: !status.has(sf::IS_VAR),
        is_lateinit: status.has(sf::LATEINIT),
        is_external: status.has(sf::EXTERNAL),
        is_const: status.has(sf::CONST),
        has_initializer,
        has_real_source: decl.source.is_real(),
        is_destructuring_container,
    })
}

/// `VariableInitializationCheckProcessor` (`PropertyInitializationCheckProcessor`).
struct Check<'a> {
    data: &'a InitializationData<'a>,
    cfg: &'a Cfg,
    values: &'a FxHashMap<NodeId, PathInfo>,
    is_for_initialization: bool,
    /// The scope each `val` may be initialized in (`scopes`).
    scopes: FxHashMap<Event, GraphOwner>,
    out: Vec<Diagnostic>,
}

impl Check<'_> {
    fn value(&self, node: NodeId) -> Option<&PathInfo> {
        self.values.get(&node)
    }

    fn report(&mut self, source: ktrs_sema::hir::Source, name: &'static str, symbol: CallableSymbol) {
        self.out.extend(self.data.t.cfa_diagnostic(source, name, vec![symbol.name().as_str().to_string()]));
    }

    /// `runCheck`.
    fn run(&mut self, graph: GraphId, scope: Option<GraphOwner>, do_not_report_uninitialized_variable: bool, do_not_report_constant_uninitialized: bool) {
        let cfg = self.cfg;
        for &node in &cfg.graph(graph).nodes {
            if cfg.is_union(node) {
                self.process_union_node(node);
            }
            match cfg.kind(node) {
                NodeKind::VariableDeclarationExit { property } => self.process_variable_declaration(*property, scope),
                NodeKind::VariableAssignment { expr } => self.process_variable_assignment(node, *expr, scope),
                NodeKind::QualifiedAccess { expr } => {
                    if let Some(access) = self.data.t.cfa_access(*expr).filter(|a| !a.is_invoke_receiver) {
                        // `expression is FirWhenSubjectExpression` has a node kind of its own.
                        self.process_qualified_access(node, access, do_not_report_uninitialized_variable, do_not_report_constant_uninitialized);
                    }
                }
                NodeKind::FunctionCallEnter { call } => self.process_implicit_invoke(node, *call, do_not_report_uninitialized_variable, do_not_report_constant_uninitialized),
                _ => self.process_sub_graphs(graph, node, scope, do_not_report_uninitialized_variable, do_not_report_constant_uninitialized),
            }
        }
    }

    /// The receiver of an implicit `invoke` call has no node of its own (KT-76534).
    fn process_implicit_invoke(&mut self, node: NodeId, call: ExprRef, do_not_report_uninitialized_variable: bool, do_not_report_constant_uninitialized: bool) {
        let Some(access) = implicit_invoke_receiver(self.data.t, call) else { return };
        let Some(&(mut previous)) = self.cfg.node(node).previous_nodes.first() else { return };
        // Here the receiver created by resolution has a node between the arguments and the call.
        if let NodeKind::QualifiedAccess { expr } = self.cfg.kind(previous) {
            if self.data.t.cfa_access(*expr).is_some_and(|a| a.is_invoke_receiver) {
                let Some(&before) = self.cfg.node(previous).previous_nodes.first() else { return };
                previous = before;
            }
        }
        if !matches!(self.cfg.kind(previous), NodeKind::FunctionCallArgumentsExit { .. }) {
            return;
        }
        let Some(receiver_exit) = self.cfg.node(previous).explicit_receiver_exit_node else { return };
        self.process_qualified_access(receiver_exit, access, do_not_report_uninitialized_variable, do_not_report_constant_uninitialized);
    }

    /// `processUnionNode`.
    fn process_union_node(&mut self, node: NodeId) {
        let Some(value) = self.value(node).cloned() else { return };
        for (path, data) in value.iter() {
            // The captured-by-value path does not contain enough information.
            if path == EdgeLabel::CapturedByValue {
                continue;
            }
            for (event, range) in data.iter() {
                let symbol = self.data.tracked[event as usize];
                if !range.range.can_be_revisited() || !variable_facts(self.data.t, symbol).is_some_and(|f| f.is_val) {
                    continue;
                }
                // Something like `f({ x = 1 }, { x = 2 })` where `f` calls both lambdas in place:
                // each assignment was fine in isolation, but merged they clash.
                let revisited_before = |p: NodeId| self.value(p).and_then(|v| v.get(path)).and_then(|i| i.get(event)).is_some_and(|r| r.range.can_be_revisited());
                if previous_cfg_nodes(self.cfg, node).all(|p| !revisited_before(p)) {
                    self.report_errors_on_initializations_in_inputs(node, event, path, &mut Vec::new());
                }
            }
        }
    }

    /// `reportErrorsOnInitializationsInInputs`.
    fn report_errors_on_initializations_in_inputs(&mut self, node: NodeId, event: Event, path: EdgeLabel, visited: &mut Vec<NodeId>) {
        assert!(!visited.contains(&node), "node {:?} has already been visited and could result in infinite recursion", self.cfg.kind(node));
        visited.push(node);
        let previous: Vec<NodeId> = previous_cfg_nodes(self.cfg, node).collect();
        for p in previous {
            if self.cfg.edge_from(node, p).kind.is_back() {
                continue;
            }
            let location = self.value(p).and_then(|v| v.get(path)).and_then(|i| i.get(event)).and_then(|r| r.location);
            let Some(location) = location else { continue };
            match self.cfg.kind(location) {
                // `val`s with initializers do not require hindsight.
                NodeKind::VariableDeclarationExit { .. } => {}
                NodeKind::VariableAssignment { expr } => {
                    let expr = *expr;
                    self.report_captured_initialization(expr, self.data.tracked[event as usize]);
                }
                // The merge node of a branching construct: report on all branches.
                _ => self.report_errors_on_initializations_in_inputs(location, event, path, visited),
            }
        }
        visited.pop();
    }

    /// `processVariableDeclaration`.
    fn process_variable_declaration(&mut self, property: DeclKey, scope: Option<GraphOwner>) {
        let Some(scope) = scope else { return };
        if self.data.receiver.is_some() {
            return;
        }
        let Some(symbol) = self.data.declared(property) else { return };
        let Some(event) = self.data.event(symbol) else { return };
        if variable_facts(self.data.t, symbol).is_some_and(|f| f.is_val) {
            // It is fine to initialize this variable from a nested called-in-place function, but
            // not from a function that is not, nor from the initializer of a class that is not
            // an anonymous object.
            self.scopes.insert(event, scope);
        }
    }

    /// `processVariableAssignment`.
    fn process_variable_assignment(&mut self, node: NodeId, assignment: ExprRef, scope: Option<GraphOwner>) {
        let Some((access, Some(symbol), source)) = self.data.t.cfa_assignment(assignment) else { return };
        let Some(event) = self.data.event(symbol) else { return };
        let Some(facts) = variable_facts(self.data.t, symbol) else { return };
        if !facts.is_val || !access.is_some_and(|a| a.receiver.matches(self.data.receiver)) {
            return;
        }
        let is_revisited = self.value(node).is_some_and(|v| v.iter().any(|(_, i)| i.get(event).is_some_and(|r| r.range.can_be_revisited())));
        // With an initializer a revisited assignment is definitely a reassignment. Otherwise a
        // captured or non-inline initialization is reported in preference to a reassignment.
        if is_revisited && facts.has_initializer {
            self.report(source, "VAL_REASSIGNMENT", symbol);
        } else if scope != self.scopes.get(&event).copied() {
            self.report_captured_initialization(assignment, symbol);
        } else if symbol.kind() == CallableKind::Property && !self.is_inline(self.cfg.node(node).owner) {
            // An assignment inside a lambda that is called once but not inlined would initialize
            // a final field outside of the constructors.
            self.report(source, "NON_INLINE_MEMBER_VAL_INITIALIZATION", symbol);
        } else if is_revisited {
            self.report(source, "VAL_REASSIGNMENT", symbol);
        }
    }

    /// `reportCapturedInitialization` on the left-hand side of `assignment`.
    fn report_captured_initialization(&mut self, assignment: ExprRef, symbol: CallableSymbol) {
        let Some((_, _, source)) = self.data.t.cfa_assignment(assignment) else { return };
        let factory = if self.data.receiver.is_some() { "CAPTURED_MEMBER_VAL_INITIALIZATION" } else { "CAPTURED_VAL_INITIALIZATION" };
        self.report(source, factory, symbol);
    }

    /// `ControlFlowGraph.isInline(until)`: the graph and all graphs it is nested in, up to the
    /// declaration the property is a member of, are inlined.
    fn is_inline(&self, graph: GraphId) -> bool {
        let declaration = self.cfg.graph(graph).declaration;
        if Some(declaration) == self.data.container {
            return true;
        }
        if declaration == GraphOwner::None || !self.data.t.cfa_evaluated_inline(declaration) {
            return false;
        }
        let enter = self.cfg.graph(graph).enter_node;
        self.cfg.node(enter).previous_nodes.iter().all(|p| self.is_inline(self.cfg.node(*p).owner))
    }

    /// `processQualifiedAccess`.
    fn process_qualified_access(&mut self, node: NodeId, access: super::AccessFacts, do_not_report_uninitialized_variable: bool, do_not_report_constant_uninitialized: bool) {
        if do_not_report_uninitialized_variable {
            return;
        }
        if access.ty.is_some_and(|t| matches!(t.kind(), TypeKind::Error { kind, .. } if **kind == ErrorKind::RecursionInImplicitTypes)) {
            return;
        }
        // A reference resolved with an error has its own diagnostic; whether the access is one
        // of the analyzed receiver is not reliable then (e.g. an instance member used in a
        // constructor header).
        if access.is_error {
            return;
        }
        // `toResolvedVariableSymbol()` that is one of the tracked properties.
        let Some(symbol) = access.symbol else { return };
        let Some(event) = self.data.event(symbol) else { return };
        let Some(facts) = variable_facts(self.data.t, symbol) else { return };
        if do_not_report_constant_uninitialized && facts.is_const {
            return;
        }
        if !facts.has_real_source {
            return;
        }
        // Only the entries read the container, right after it.
        if facts.is_destructuring_container {
            return;
        }
        if !facts.is_lateinit && !facts.is_external && access.receiver.matches(self.data.receiver) && !self.is_initialized_at(symbol, event, facts.is_val, node) {
            self.report(access.source, "UNINITIALIZED_VARIABLE", symbol);
        }
    }

    /// `isInitializedAt`.
    fn is_initialized_at(&self, symbol: CallableSymbol, event: Event, is_val: bool, node: NodeId) -> bool {
        // `isCapturedByValue`
        let is_captured_by_value = is_val && symbol.kind() == CallableKind::LocalVariable;
        let Some(value) = self.value(node) else { return true };
        value.iter().all(|(path, info)| (path == EdgeLabel::CapturedByValue && !is_captured_by_value) || info.get(event).is_some_and(|r| r.range.is_definitely_visited()))
    }

    /// `processSubGraphs`.
    fn process_sub_graphs(&mut self, graph: GraphId, node: NodeId, scope: Option<GraphOwner>, do_not_report_uninitialized_variable: bool, do_not_report_constant_uninitialized: bool) {
        // The subgraphs of a class exit node are member functions, which are not part of the
        // initialization: any `val` is considered initialized there.
        if self.data.receiver.is_some() && self.cfg.graph(graph).exit_node == node {
            return;
        }
        for sub in self.cfg.sub_graphs(node) {
            let sub_graph = self.cfg.graph(sub);
            // Reads in lambdas that are not called in place are allowed in a class initializer:
            // such a lambda is most likely called after the object is initialized.
            let do_not_report_for_sub_graph = self.is_for_initialization && matches!(sub_graph.kind, GraphKind::Function | GraphKind::AnonymousFunction | GraphKind::LocalFunction);
            // Regular properties may reference constant properties out of order, constants not.
            let is_const_property = match sub_graph.declaration {
                GraphOwner::Decl(key) if matches!(self.data.t.cfa_decl(key).kind, DeclKind::Property(_)) => {
                    self.data.t.cfa_symbol(key).and_then(|s| s.data().status.get()).is_some_and(|s| s.has(sf::CONST))
                }
                _ => false,
            };
            let new_scope = match sub_graph.declaration {
                GraphOwner::None => scope,
                declaration if !self.data.t.cfa_evaluated_in_place(declaration) => Some(declaration),
                _ => scope,
            };
            self.run(sub, new_scope, do_not_report_uninitialized_variable || do_not_report_for_sub_graph, do_not_report_constant_uninitialized && !is_const_property);
        }
    }
}

/// `(call.dispatchReceiver ?: call.explicitReceiver) as? FirQualifiedAccessExpression` of a
/// `FirImplicitInvokeCall`.
fn implicit_invoke_receiver(t: &BodyResolver, call: ExprRef) -> Option<super::AccessFacts> {
    let (body, id) = t.deref_xref(call);
    let arena = t.cfa_arena(body)?;
    let ExprKind::Call { is_implicit_invoke: true, callee, explicit_receiver, resolved, .. } = &arena.exprs.get(id.idx())?.kind else { return None };
    let receiver = resolved.as_ref().and_then(|r| r.dispatch_receiver).or(*explicit_receiver)?;
    let mut access = super::access_facts(arena, receiver)?;
    // The receiver of `f(x)` is the name `f`, which is where the callee reference of the call
    // is (the receiver expression itself is created by resolution with the source of the call).
    let name = match callee {
        ktrs_sema::hir::Reference::ResolvedNamed { source, .. } | ktrs_sema::hir::Reference::Named { source, .. } => *source,
        ktrs_sema::hir::Reference::ResolvedError(e) => e.source,
        _ => ktrs_sema::hir::Source::NONE,
    };
    if !name.node.is_none() {
        access.source = name.real_element();
    }
    Some(access)
}

/// `PropertyInitializationCheckProcessor.check(data, isForInitialization)` on `graph`: the
/// diagnostics and the info of every node.
fn check(data: &InitializationData<'_>, cfg: &Cfg, graph: GraphId, is_for_initialization: bool) -> (Vec<Diagnostic>, FxHashMap<NodeId, PathInfo>) {
    let values = traverse_to_fixed_point(cfg, graph, data);
    let mut check = Check { data, cfg, values: &values, is_for_initialization, scopes: FxHashMap::default(), out: Vec::new() };
    check.run(graph, None, false, true);
    let out = check.out;
    (out, values)
}

/// `FirPropertyInitializationAnalyzer` for the local variables `candidates` of the root `graph`.
pub(super) fn analyze_local_variables(t: &BodyResolver, cfg: &Cfg, graph: GraphId, candidates: &[CallableSymbol], declared_in_repeatable: &[(Repeatable, CallableSymbol)]) -> Vec<Diagnostic> {
    let data = InitializationData::new(t, None, candidates, declared_in_repeatable, None);
    check(&data, cfg, graph, false).0
}

/// `collectInitializationInfo` + the facts of `checkMemberPropertyInitialization` for the class
/// `owner` (`None`: the top-level properties of the file) with initialization graph `graph`.
pub(super) fn analyze_member_properties(t: &mut BodyResolver, cfg: &Cfg, owner: InitializationOwner, receiver: Option<ClassSymbol>, graph: GraphId) {
    let unknown = t.cfa.unknown_initialization.iter().position(|o| *o == owner).map(|i| t.cfa.unknown_initialization.swap_remove(i)).is_some();
    if unknown {
        return;
    }
    let members: Vec<DeclId> = match owner {
        Some(class) => match &t.cfa_decl(class).kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => c.declarations.clone(),
            _ => return,
        },
        None => t.file.declarations.clone(),
    };
    let body = owner.and_then(|c| c.body);
    let key = |d: DeclId| DeclKey { body, decl: d };
    // `memberPropertySymbols`: the declared properties with
    // `requiresInitialization(isForInitialization = true)` (members of companion blocks belong
    // to the static graph).
    let mut tracked: Vec<CallableSymbol> = Vec::new();
    let mut tracked_decls: Vec<DeclId> = Vec::new();
    // Properties for which `isDefinitelyAssigned` and `reachable` decide something.
    let mut has_uninitialized_declaration = false;
    for &m in &members {
        let decl = t.cfa_decl(key(m));
        let DeclKind::Property(p) = &decl.kind else { continue };
        if decl.modifiers.has(ktrs_sema::hir::Modifiers::IN_COMPANION_BLOCK) {
            continue;
        }
        let has_delegate = p.delegate.is_some();
        has_uninitialized_declaration |= p.initializer.is_none() && !has_delegate;
        let Some(symbol) = t.cfa_symbol(key(m)) else { continue };
        if has_delegate || t.cfa_has_backing_field(key(m), symbol) {
            tracked.push(symbol);
            tracked_decls.push(m);
        }
    }
    if tracked.is_empty() {
        return;
    }
    let container = match owner {
        Some(class) => GraphOwner::Decl(class),
        None => GraphOwner::File(t.file.id),
    };
    let data = InitializationData::new(t, receiver, &tracked, &[], Some(container));
    // Without an assignment or read of a tracked property the graph initializes exactly the
    // properties with an initializer, and nothing can be reported.
    let touches_tracked = initialization_nodes(cfg, graph, receiver.is_some()).into_iter().any(|n| match cfg.kind(n) {
        NodeKind::VariableAssignment { expr } => t.cfa_assignment(*expr).is_some_and(|(_, s, _)| s.is_some_and(|s| data.event(s).is_some())),
        NodeKind::QualifiedAccess { expr } => t.cfa_access(*expr).is_some_and(|a| !a.is_invoke_receiver && a.symbol.is_some_and(|s| data.event(s).is_some())),
        NodeKind::FunctionCallEnter { call } => implicit_invoke_receiver(t, *call).is_some_and(|a| a.symbol.is_some_and(|s| data.event(s).is_some())),
        _ => false,
    });
    let mut definitely_assigned = Vec::new();
    let mut diagnostics = Vec::new();
    if touches_tracked {
        let (found, values) = check(&data, cfg, graph, true);
        diagnostics = found;
        let exit = values.get(&cfg.graph(graph).exit_node).and_then(|v| v.get(EdgeLabel::NormalPath).cloned());
        if let Some(exit) = exit {
            for (event, range) in exit.iter() {
                let symbol = tracked[event as usize];
                let is_lateinit = symbol.data().status.get().is_some_and(|s| s.has(sf::LATEINIT));
                if range.range.is_definitely_visited() && (!is_lateinit || !range.must_be_lateinit) {
                    definitely_assigned.push(tracked_decls[event as usize]);
                }
            }
        }
    }
    drop(data);
    if !diagnostics.is_empty() {
        t.phase.record_cfa_diagnostics(t.file.id, super::CfaUnit { owner, analysis: CfaAnalysis::Properties, implicit_phase: t.cfa.implicit_phase }, diagnostics);
    }
    if !has_uninitialized_declaration {
        return;
    }
    // `reachedDeadEnd`: the first property, `init` block or constructor whose graph never exits.
    let mut dead_end = cfg.is_dead(cfg.graph(graph).enter_node).then_some(DeadEnd::Enter);
    if dead_end.is_none() {
        for &m in &members {
            if !matches!(t.cfa_decl(key(m)).kind, DeclKind::Property(_) | DeclKind::AnonymousInitializer { .. } | DeclKind::Constructor(_)) {
                continue;
            }
            let exit_is_dead = cfg.graph_refs.get(&key(m)).is_some_and(|g| cfg.is_dead(cfg.graph(*g).exit_node));
            if exit_is_dead {
                dead_end = Some(DeadEnd::After(m));
                break;
            }
        }
    }
    t.phase.record_property_initialization(t.file.id, owner, PropertyInitialization { definitely_assigned, dead_end });
}
