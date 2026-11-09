//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/dfa/cfg/ControlFlowGraphBuilder.kt
//! and ControlFlowGraphNodeBuilder.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! FIR facts the builder reads from elements are either method parameters (passed by body
//! resolution, e.g. `isProperlyExhaustive`, `booleanLiteralValue` of conditions) or read from the
//! HIR of declarations (names, class members, modifiers) and the `DfaHost`.
//!
//! Not ported: scripts, code fragments, snapshots (`createSnapshot`, Analysis API only) and
//! `updateCollectionLiteralNodes` (`ExprRef`s stay valid when a collection literal is resolved).

use indexmap::IndexMap;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use ktrs_sema::hir::{self, ClassKind, Decl, DeclKind, FileId, Modifiers};

use super::super::contracts::is_in_place;
use super::super::host::{DeclKey, DfaHost, ExprRef, InlineStatus};
use super::*;

/// What `returnExpressionsOfAnonymousFunction` needs about the last statement of a lambda
/// (`FirAnonymousFunction.lastStatement()`, blocks unwrapped).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LambdaLastStatement {
    /// No statements.
    None,
    /// An explicit `return@lambda` that is the last statement (not an implicit return of the
    /// last statement).
    ExplicitReturnToSelf,
    /// An expression.
    Expression(ExprRef),
    /// A non-expression statement (declaration, ...): a Unit expression is built.
    NonExpression,
}

/// The returned expression of `FirAnonymousFunctionReturnExpressionInfo`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReturnedExpression {
    Expr(ExprRef),
    /// `buildUnitExpression { source = last statement or block }` for the block `block`.
    Unit { block: ExprRef },
    /// `FirStub` (Nothing-returning stub).
    Stub,
}

/// `FirAnonymousFunctionReturnExpressionInfo`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AnonymousFunctionReturnExpressionInfo {
    pub expression: ReturnedExpression,
    pub is_explicit: bool,
    /// `FirReturnExpression` for explicit returns, `FirBlock` for the last statement of a lambda.
    pub containing_statement: ExprRef,
}

/// `LambdaExitLayer`.
pub struct LambdaExitLayer<T> {
    pub value: T,
    pub lambda_exit_nodes: Vec<NodeId>,
}

/// `CfgExitClassResult`.
pub struct CfgExitClassResult {
    pub member_graph: GraphId,
    pub static_graph: Option<GraphId>,
}

/// `PostponedLambdas`.
#[derive(Default)]
struct PostponedLambdas {
    lambdas: Vec<DeclKey>,
    exits: Vec<(NodeId, EdgeKind)>,
    merge_nodes: Vec<NodeId>,
}

impl PostponedLambdas {
    fn add_lambdas(&mut self, l: &[DeclKey]) {
        for x in l {
            if !self.lambdas.contains(x) {
                self.lambdas.push(*x);
            }
        }
    }
}

pub(crate) fn hir_decl(file: &hir::HirFile, k: DeclKey) -> &Decl {
    match k.body {
        Some(b) => file.body(b).decl(k.decl),
        None => file.decl(k.decl),
    }
}

/// `ControlFlowGraphBuilder`.
#[derive(Default)]
pub struct ControlFlowGraphBuilder {
    pub cfg: Cfg,
    graphs: Vec<GraphId>,
    last_nodes: Vec<NodeId>,
    exit_targets_for_return: IndexMap<DeclKey, NodeId, FxBuildHasher>,
    enter_to_local_classes_members: FxHashMap<DeclKey, (NodeId, EdgeKind)>,
    /// return jumps via finally blocks, target -> jumps
    non_direct_jumps: IndexMap<NodeId, Vec<NodeId>, FxBuildHasher>,
    argument_list_split_nodes: Vec<Option<NodeId>>,
    postponed_anonymous_function_nodes: FxHashMap<DeclKey, (NodeId, Option<NodeId>)>,
    anonymous_function_capture_nodes: FxHashMap<DeclKey, NodeId>,
    postponed_lambda_exits: Vec<PostponedLambdas>,
    loop_condition_enter_nodes: IndexMap<ExprRef, NodeId, FxBuildHasher>,
    loop_exit_nodes: IndexMap<ExprRef, NodeId, FxBuildHasher>,
    when_exit_nodes: Vec<NodeId>,
    try_exit_nodes: Vec<NodeId>,
    /// (try expression, has finally) of `tryExitNodes`.
    try_has_finally: Vec<bool>,
    catch_nodes: Vec<Vec<NodeId>>,
    catch_blocks_in_progress: Vec<NodeId>,
    finally_enter_nodes: Vec<NodeId>,
    finally_blocks_in_progress: Vec<NodeId>,
    finally_blocks_in_progress_set: FxHashSet<ExprRef>,
    exit_function_call_arguments_nodes: Vec<Option<NodeId>>,
    exit_safe_call_nodes: Vec<NodeId>,
    exit_elvis_expression_nodes: Vec<NodeId>,
    /// (rhs enter node, elvis lhs expression).
    elvis_rhs_enter_nodes: Vec<(NodeId, ExprRef)>,
    equality_operator_call_lhs_exit_nodes: Vec<NodeId>,
    not_completed_function_calls: Vec<Vec<(NodeId, ExprRef)>>,
}

impl ControlFlowGraphBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_top_level(&self) -> bool {
        self.graphs.last().is_none_or(|g| self.cfg.graph(*g).kind == GraphKind::File)
    }

    pub fn current_graph(&self) -> GraphId {
        *self.graphs.last().expect("no current graph")
    }

    fn body_building_mode(&self) -> bool {
        !self.graphs.is_empty() && self.cfg.graph(self.current_graph()).kind != GraphKind::Class
    }

    /// `levelCounter`: `try` expressions increase the level to tell which nodes are inside.
    pub fn level_counter(&self) -> u32 {
        (self.graphs.len() + self.try_exit_nodes.len()) as u32
    }

    pub fn last_node(&self) -> NodeId {
        *self.last_nodes.last().expect("no last node")
    }

    pub fn last_node_or_null(&self) -> Option<NodeId> {
        self.last_nodes.last().copied()
    }

    fn create(&mut self, kind: NodeKind) -> NodeId {
        let level = self.level_counter();
        let g = self.current_graph();
        self.cfg.new_node(g, kind, level)
    }

    // ----------------------------------- Public API -----------------------------------

    pub fn within_finally_block(&self, try_expr: ExprRef) -> bool {
        self.finally_blocks_in_progress_set.contains(&try_expr)
    }

    /// `returnExpressionsOfAnonymousFunction`.
    pub fn return_expressions_of_anonymous_function<H: DfaHost + ?Sized>(
        &self,
        host: &H,
        function: DeclKey,
    ) -> Option<Vec<AnonymousFunctionReturnExpressionInfo>> {
        let graph = *self.cfg.graph_refs.get(&function)?;
        let exit_node = self.cfg.graph(graph).exit_node;
        let (is_lambda, has_single_expression_body) = match &hir_decl(host.hir_file(), function).kind {
            DeclKind::AnonymousFunction(f) => (f.is_lambda, f.has_expression_body),
            _ => (true, false),
        };
        let return_expression = |n: NodeId| -> Option<AnonymousFunctionReturnExpressionInfo> {
            match self.cfg.kind(n) {
                NodeKind::BlockExit { block } => {
                    if is_lambda {
                        // lambda@{ x } -> x ; lambda@{ class C } -> Unit-returning stub
                        match host.anonymous_function_last_statement(function) {
                            // Skip last return statement: it would add a Nothing constraint on the return type.
                            LambdaLastStatement::ExplicitReturnToSelf => None,
                            LambdaLastStatement::Expression(e) => {
                                Some(AnonymousFunctionReturnExpressionInfo { expression: ReturnedExpression::Expr(e), is_explicit: false, containing_statement: *block })
                            }
                            LambdaLastStatement::None | LambdaLastStatement::NonExpression => Some(AnonymousFunctionReturnExpressionInfo {
                                expression: ReturnedExpression::Unit { block: *block },
                                is_explicit: false,
                                containing_statement: *block,
                            }),
                        }
                    } else if has_single_expression_body {
                        None
                    } else if self.cfg.node(n).previous_nodes.iter().all(|p| matches!(self.cfg.kind(*p), NodeKind::Stub)) {
                        // fun() { throw } or fun() { returnsNothing() } -> Nothing-returning stub
                        Some(AnonymousFunctionReturnExpressionInfo { expression: ReturnedExpression::Stub, is_explicit: false, containing_statement: *block })
                    } else {
                        None
                    }
                }
                // lambda@{ return@lambda x } -> x
                NodeKind::Jump { expr, target: JumpTarget::Return { function: f, .. } } if *f == function => {
                    host.return_result(*expr).map(|r| AnonymousFunctionReturnExpressionInfo { expression: ReturnedExpression::Expr(r), is_explicit: true, containing_statement: *expr })
                }
                _ => None,
            }
        };
        let mut result: Vec<AnonymousFunctionReturnExpressionInfo> = Vec::new();
        let mut push = |x: AnonymousFunctionReturnExpressionInfo| {
            if !result.contains(&x) {
                result.push(x);
            }
        };
        for &p in &self.cfg.node(exit_node).previous_nodes {
            let edge = self.cfg.edge_from(exit_node, p);
            if edge.kind.used_in_cfa() && edge.label == EdgeLabel::NormalPath {
                if let Some(x) = return_expression(p) {
                    push(x);
                }
            }
        }
        if let Some(jumps) = self.non_direct_jumps.get(&exit_node) {
            for &j in jumps {
                if let Some(x) = return_expression(j) {
                    push(x);
                }
            }
        }
        Some(result)
    }

    // ----------------------------------- Utils -----------------------------------

    fn enter_graph(&mut self, owner: GraphOwner, name: String, kind: GraphKind, enter: NodeKind, exit: NodeKind) -> NodeId {
        let g = self.cfg.new_graph(owner, name, kind);
        self.graphs.push(g);
        let enter_node = self.create(enter);
        let exit_node = self.create(exit);
        self.cfg.set_enter_exit(g, enter_node, exit_node);
        self.last_nodes.push(enter_node);
        enter_node
    }

    fn pop_graph(&mut self) -> GraphId {
        let g = self.graphs.pop().expect("no graph");
        self.cfg.complete(g);
        g
    }

    fn exit_graph(&mut self) -> (NodeId, GraphId) {
        let g = self.graphs.pop().expect("no graph");
        let exit_node = self.cfg.graph(g).exit_node;
        self.pop_and_add_edge(exit_node, EdgeKind::Forward);
        if self.cfg.node(exit_node).previous_nodes.len() > 1 {
            self.cfg.update_dead_status(exit_node);
        }
        self.cfg.complete(g);
        (exit_node, g)
    }

    fn register_graph(&mut self, d: DeclKey, g: GraphId) {
        self.cfg.graph_refs.insert(d, g);
    }

    // ----------------------------------- Regular function -----------------------------------

    /// `enterFunction` (named functions, accessors, constructors).
    pub fn enter_function<H: DfaHost + ?Sized>(&mut self, host: &H, function: DeclKey) -> (Option<NodeId>, NodeId) {
        let decl = hir_decl(host.hir_file(), function);
        let (name, is_local_named) = match &decl.kind {
            // `status.visibility == Visibilities.Local`: the HIR of members of local classes is
            // local too (a member resolved on demand is entered inside another body).
            DeclKind::Function(f) => {
                let status = host.local_property_symbol(function).and_then(|s| s.data().status.get().copied());
                (decl.name.as_str().to_string(), f.is_local && status.is_none_or(|s| s.visibility == hir::Visibility::Local))
            }
            DeclKind::PropertyAccessor(a) => ((if a.is_getter { "<getter>" } else { "<setter>" }).to_string(), false),
            DeclKind::Constructor(_) => ("<init>".to_string(), false),
            k => panic!("Unknown function: {:?}", k),
        };
        let is_constructor = matches!(decl.kind, DeclKind::Constructor(_));
        let local_function_node = if is_local_named && self.body_building_mode() {
            let n = self.create(NodeKind::LocalFunctionDeclaration { function });
            self.add_new_simple_node(n, false);
            Some(n)
        } else {
            None
        };
        let kind = if local_function_node.is_some() {
            GraphKind::LocalFunction
        } else if is_constructor {
            GraphKind::Constructor
        } else {
            GraphKind::Function
        };
        let enter = self.enter_graph(GraphOwner::Decl(function), name, kind, NodeKind::FunctionEnter { function }, NodeKind::FunctionExit { function });
        let exit = self.cfg.graph(self.current_graph()).exit_node;
        self.exit_targets_for_return.insert(function, exit);
        if let Some(local) = local_function_node {
            self.add_edge(local, enter, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
            // Local functions can be called repeatedly.
            self.add_back_edge(exit, enter, false, EdgeLabel::NormalPath);
        } else {
            self.add_edge_if_local_class_member(function, enter);
        }
        (local_function_node, enter)
    }

    pub fn exit_function(&mut self, function: DeclKey) -> (NodeId, GraphId) {
        self.exit_targets_for_return.shift_remove(&function);
        let (n, g) = self.exit_graph();
        self.register_graph(function, g);
        (n, g)
    }

    // ----------------------------------- Anonymous function -----------------------------------

    /// `enterAnonymousFunctionExpression`: (expression node if not an argument, capture node).
    pub fn enter_anonymous_function_expression(&mut self, expr: ExprRef, function: DeclKey) -> (Option<NodeId>, Option<NodeId>) {
        let Some(&(enter_node, _)) = self.postponed_anonymous_function_nodes.get(&function) else {
            let n = self.create(NodeKind::AnonymousFunctionExpression { expr, function });
            self.add_new_simple_node(n, false);
            // Not in an argument list, won't be called in-place, don't need an exit node.
            self.postponed_anonymous_function_nodes.insert(function, (n, None));
            return (Some(n), None);
        };
        let capture = self.create(NodeKind::AnonymousFunctionCapture { expr, function });
        self.add_new_simple_node(capture, false);
        self.anonymous_function_capture_nodes.insert(function, capture);

        let exit_node = self.create(NodeKind::PostponedLambdaExit { expr, function });
        // An edge right now to enforce ordering; marked as dead later if needed.
        self.add_edge(enter_node, exit_node, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        self.postponed_anonymous_function_nodes.insert(function, (enter_node, Some(exit_node)));
        self.postponed_lambda_exits.last_mut().expect("no postponed lambda level").exits.push((exit_node, EdgeKind::Forward));
        (None, Some(capture))
    }

    pub fn enter_anonymous_function<H: DfaHost + ?Sized>(&mut self, host: &H, function: DeclKey) -> NodeId {
        let kind = if is_in_place(host.invocation_kind(function)) { GraphKind::AnonymousFunctionCalledInPlace } else { GraphKind::AnonymousFunction };
        let enter = self.enter_graph(GraphOwner::Decl(function), "<anonymous>".into(), kind, NodeKind::FunctionEnter { function }, NodeKind::FunctionExit { function });
        let exit = self.cfg.graph(self.current_graph()).exit_node;
        self.exit_targets_for_return.insert(function, exit);
        if let Some(&capture) = self.anonymous_function_capture_nodes.get(&function) {
            self.add_edge(capture, enter, true, false, EdgeKind::CfgForward, EdgeLabel::CapturedByValue);
        }
        let split = self.postponed_anonymous_function_nodes.get(&function).expect("anonymous function entered before its expression").0;
        self.add_edge(split, enter, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        enter
    }

    fn exit_postponed_lambda<H: DfaHost + ?Sized>(&mut self, host: &H, function: DeclKey) -> NodeId {
        let (split_node, postponed_exit) = self.postponed_anonymous_function_nodes.remove(&function).expect("postponed lambda");
        let postponed_exit = postponed_exit.expect("postponed exit node for lambda was not found");
        let graph = *self.cfg.graph_refs.get(&function).expect("control flow graph for anonymous function must be present");
        let (graph_enter, graph_exit) = (self.cfg.graph(graph).enter_node, self.cfg.graph(graph).exit_node);

        // Lambdas not called in-place behave as if called never, but with extra invalidation of smart casts.
        let invocation_kind = host.invocation_kind(function);
        let is_definitely_visited = invocation_kind.is_some_and(|k| k.is_definitely_visited());
        if is_definitely_visited || self.cfg.is_dead(split_node) {
            self.cfg.kill_edge(split_node, postponed_exit, !is_definitely_visited);
        }
        match invocation_kind {
            Some(kind) => {
                if kind.can_be_visited() {
                    self.add_edge(graph_exit, postponed_exit, is_definitely_visited, false, EdgeKind::Forward, EdgeLabel::NormalPath);
                    if kind.can_be_revisited() {
                        self.add_back_edge(postponed_exit, split_node, false, EdgeLabel::NormalPath);
                    }
                }
            }
            // Non-in-place lambdas could be invoked repeatedly.
            None => self.add_back_edge(graph_exit, graph_enter, false, EdgeLabel::NormalPath),
        }
        // Lambdas called inline do not capture any variables.
        if let Some(capture) = self.anonymous_function_capture_nodes.remove(&function) {
            if matches!(host.inline_status(function), InlineStatus::Inline | InlineStatus::CrossInline) {
                self.cfg.kill_edge(capture, graph_enter, false);
            }
        }
        self.propagate_deadness_forward(postponed_exit);
        postponed_exit
    }

    fn split_data_flow_for_postponed_lambdas(&mut self, lambdas: &[DeclKey]) {
        self.postponed_lambda_exits.push(PostponedLambdas { lambdas: lambdas.to_vec(), ..Default::default() });
    }

    /// `jumpDataFlowFromPostponedLambdas`.
    fn jump_data_flow_from_postponed_lambdas(&mut self, function: DeclKey) {
        let current = self.postponed_lambda_exits.pop().expect("postponed lambda level");
        if current.exits.is_empty() {
            assert!(current.lambdas.is_empty(), "expected no lambdas for empty exits list");
            return;
        }
        for next in self.postponed_lambda_exits.iter_mut().rev() {
            if next.lambdas.contains(&function) {
                next.add_lambdas(&current.lambdas);
                next.exits.extend(current.exits.iter().copied());
                next.merge_nodes.extend(current.merge_nodes.iter().copied());
                break;
            }
        }
    }

    fn unify_data_flow_from_postponed_lambdas<H: DfaHost + ?Sized>(&mut self, host: &H, node: NodeId, call_completed: bool) -> Vec<NodeId> {
        let current = self.postponed_lambda_exits.pop().expect("postponed lambda level");
        if current.exits.is_empty() {
            assert!(current.lambdas.is_empty(), "expected no lambdas for empty exits list");
            return Vec::new();
        }
        if !call_completed && !self.postponed_lambda_exits.is_empty() {
            // Call is incomplete, don't pass data flow from lambdas inside it to lambdas in the outer call.
            for &(exit, kind) in &current.exits {
                if kind.used_in_cfa() {
                    self.add_edge(exit, node, true, false, EdgeKind::CfgForward, EdgeLabel::NormalPath);
                }
            }
            let next = self.postponed_lambda_exits.last_mut().unwrap();
            for &(exit, _) in &current.exits {
                next.exits.push((exit, EdgeKind::DfgForward));
            }
            next.add_lambdas(&current.lambdas);
            next.merge_nodes.extend(current.merge_nodes);
            Vec::new()
        } else {
            let mut result: Vec<NodeId> = current.lambdas.iter().map(|l| self.exit_postponed_lambda(host, *l)).collect();
            for &(exit, kind) in &current.exits {
                // Do not add data flow edges from non-terminating lambdas.
                if kind.used_in_cfa() || !self.cfg.is_dead(exit) {
                    self.add_edge(exit, node, true, false, kind, EdgeLabel::PostponedPath);
                }
            }
            result.extend(current.merge_nodes);
            result
        }
    }

    fn merge_data_flow_from_postponed_lambdas<H: DfaHost + ?Sized>(&mut self, host: &H, node: NodeId, call_completed: bool) -> Vec<NodeId> {
        let current = self.postponed_lambda_exits.pop().expect("postponed lambda level");
        if current.exits.is_empty() {
            assert!(current.lambdas.is_empty(), "expected no lambdas for empty exits list");
            return Vec::new();
        }
        if !call_completed && !self.postponed_lambda_exits.is_empty() {
            self.cfg.update_dead_status(node);
            let fir = Box::new(self.cfg.kind(node).clone());
            let merge = self.create(NodeKind::MergePostponedLambdaExits { fir });
            self.add_edge(node, merge, true, false, EdgeKind::Forward, EdgeLabel::NormalPath); // copy liveness from `node`
            for &(exit, kind) in &current.exits {
                if kind.used_in_cfa() {
                    self.add_edge(exit, node, false, false, EdgeKind::CfgForward, EdgeLabel::NormalPath);
                }
                self.add_edge(exit, merge, false, false, EdgeKind::DfgForward, EdgeLabel::NormalPath);
            }
            let next = self.postponed_lambda_exits.last_mut().unwrap();
            next.exits.push((merge, EdgeKind::DfgForward));
            next.add_lambdas(&current.lambdas);
            next.merge_nodes.extend(current.merge_nodes);
            next.merge_nodes.push(merge);
            Vec::new()
        } else {
            let mut result: Vec<NodeId> = current.lambdas.iter().map(|l| self.exit_postponed_lambda(host, *l)).collect();
            for &(exit, kind) in &current.exits {
                self.add_edge(exit, node, false, false, kind, EdgeLabel::PostponedPath);
            }
            result.extend(current.merge_nodes);
            result
        }
    }

    // ----------------------------------- Files -----------------------------------

    pub fn enter_file(&mut self, file: FileId, build_graph: bool) -> Option<NodeId> {
        if !build_graph {
            let g = self.cfg.new_graph(GraphOwner::None, "<discarded file graph>".into(), GraphKind::File);
            self.graphs.push(g);
            return None;
        }
        Some(self.enter_graph(GraphOwner::File(file), "FILE_GRAPH".into(), GraphKind::File, NodeKind::FileEnter { file }, NodeKind::FileExit { file }))
    }

    /// `exitFile`.
    pub fn exit_file<H: DfaHost + ?Sized>(&mut self, host: &H) -> (Option<NodeId>, Option<GraphId>) {
        let g = self.current_graph();
        assert_eq!(self.cfg.graph(g).kind, GraphKind::File);
        if self.cfg.graph(g).declaration == GraphOwner::None {
            self.graphs.pop();
            return (None, None);
        }
        // Properties of a file can be visited in any order: recreate the control flow after the fact.
        let enter_node = self.last_nodes.pop().expect("file enter node");
        let exit_node = self.cfg.graph(g).exit_node;
        let file = host.hir_file();
        let mut properties = Vec::new();
        for_each_graph_owner(file, None, &file.declarations, &mut |d| {
            if let Some(&graph) = self.cfg.graph_refs.get(&d) {
                if matches!(hir_decl(file, d).kind, DeclKind::Property(_)) {
                    properties.push(graph);
                }
            }
        });
        let mut last = enter_node;
        for &p in &properties {
            // Top-level property CFGs should never be linked with dead edges.
            let enter = self.cfg.graph(p).enter_node;
            self.cfg.add_edge_raw(last, enter, EdgeKind::CfgForward, false, EdgeLabel::NormalPath);
            last = self.cfg.graph(p).exit_node;
        }
        self.add_edge(last, exit_node, false, false, EdgeKind::CfgForward, EdgeLabel::NormalPath);
        if !properties.is_empty() {
            // Fake edge to enforce ordering.
            self.add_edge(enter_node, exit_node, false, false, EdgeKind::DeadForward, EdgeLabel::NormalPath);
        }
        self.cfg.set_explicit_sub_graphs(enter_node, properties);
        (Some(exit_node), Some(self.pop_graph()))
    }

    // ----------------------------------- Classes -----------------------------------

    fn add_edge_if_local_class_member(&mut self, member: DeclKey, enter: NodeId) {
        if let Some((source, kind)) = self.enter_to_local_classes_members.remove(&member) {
            self.add_edge(source, enter, true, false, kind, EdgeLabel::NormalPath);
        }
    }

    /// `enterClass`: (local class / anonymous object node, class enter node).
    pub fn enter_class<H: DfaHost + ?Sized>(&mut self, host: &H, class: DeclKey, build_graph: bool) -> (Option<NodeId>, Option<NodeId>) {
        if !build_graph {
            let g = self.cfg.new_graph(GraphOwner::None, "<discarded class graph>".into(), GraphKind::Class);
            self.graphs.push(g);
            return (None, None);
        }
        let file = host.hir_file();
        let decl = hir_decl(file, class);
        let (class_decl, is_anonymous) = match &decl.kind {
            DeclKind::Class(c) => (c, false),
            DeclKind::AnonymousObject(c) => (c, true),
            k => panic!("not a class: {:?}", k),
        };
        let local_node = if is_anonymous {
            Some(self.create(NodeKind::AnonymousObjectEnter { class }))
        } else if class_decl.is_local && self.body_building_mode() {
            // Local classes are only initialized on first use, so they look like named functions.
            Some(self.create(NodeKind::LocalClassExit { class }))
        } else {
            None
        };
        if let Some(n) = local_node {
            self.add_new_simple_node(n, false);
        }
        let name = if is_anonymous { "<anonymous object>".to_string() } else { decl.name.as_str().to_string() };
        let enter = self.enter_graph(
            GraphOwner::Decl(class),
            name,
            GraphKind::Class,
            NodeKind::ClassEnter { class },
            NodeKind::ClassExit { class, is_anonymous_object: is_anonymous },
        );
        match local_node {
            Some(n) => self.add_edge(n, enter, true, false, EdgeKind::Forward, EdgeLabel::NormalPath),
            None => self.add_edge_if_local_class_member(class, enter),
        }

        if !self.cfg.node(enter).previous_nodes.is_empty() {
            // Entry points: primary constructor; this-delegating constructors; if there is no primary
            // constructor, first in-place initialized member; else any constructor.
            let member = |d: DeclId| DeclKey { body: class.body, decl: d };
            let primary = class_decl
                .declarations
                .iter()
                .copied()
                .find(|d| matches!(&hir_decl(file, member(*d)).kind, DeclKind::Constructor(c) if c.is_primary))
                .map(member);
            let primary_or_first_in_place = primary.or_else(|| {
                class_decl.declarations.iter().copied().map(member).find(|d| {
                    let dd = hir_decl(file, *d);
                    is_graph_owner(dd) && !matches!(dd.kind, DeclKind::Constructor(_)) && is_used_for_class(dd)
                })
            });
            let mut entries = Vec::new();
            for_each_graph_owner(file, class.body, &class_decl.declarations, &mut |d| entries.push(d));
            for d in entries {
                let dd = hir_decl(file, d);
                // It is already an error to create a static element nested within a local class.
                if is_used_for_static(dd) {
                    continue;
                }
                let is_first = Some(d) == primary_or_first_in_place
                    || matches!(&dd.kind, DeclKind::Constructor(_))
                        && (primary_or_first_in_place.is_none() || is_this_delegating(file, d));
                let kind = if is_first { EdgeKind::Forward } else { EdgeKind::DfgForward };
                self.enter_to_local_classes_members.insert(d, (enter, kind));
            }
        }
        (local_node, Some(enter))
    }

    /// `exitClass`.
    pub fn exit_class<H: DfaHost + ?Sized>(&mut self, host: &H) -> Option<CfgExitClassResult> {
        let g = self.current_graph();
        assert_eq!(self.cfg.graph(g).kind, GraphKind::Class);
        let GraphOwner::Decl(class) = self.cfg.graph(g).declaration else {
            self.graphs.pop();
            return None;
        };
        // Members of a class can be visited in any order: recreate the control flow after the fact.
        self.last_nodes.pop().expect("class enter node");
        if self.cfg.graph_refs.contains_key(&class) {
            self.graphs.pop();
            return None;
        }
        let file = host.hir_file();
        let (class_decl, is_anonymous) = match &hir_decl(file, class).kind {
            DeclKind::Class(c) => (c, false),
            DeclKind::AnonymousObject(c) => (c, true),
            _ => unreachable!(),
        };
        let is_local = class_decl.is_local || is_anonymous;
        let mut primary: Option<DeclKey> = None;
        let mut secondary: Vec<(DeclKey, GraphId)> = Vec::new();
        let mut called_in_place = Vec::new();
        let mut called_later = Vec::new();
        let mut statics = Vec::new();
        let mut owners = Vec::new();
        for_each_graph_owner(file, class.body, &class_decl.declarations, &mut |d| owners.push(d));
        for d in owners {
            let Some(&graph) = self.cfg.graph_refs.get(&d) else { continue };
            let dd = hir_decl(file, d);
            match &dd.kind {
                DeclKind::Constructor(c) => {
                    if c.is_primary {
                        called_in_place.push(graph);
                        primary = Some(d);
                    } else {
                        secondary.push((d, graph));
                    }
                }
                DeclKind::Property(_) if dd.modifiers.has(Modifiers::IN_COMPANION_BLOCK) => statics.push(graph),
                DeclKind::Class(_) if dd.modifiers.has(Modifiers::COMPANION) => statics.push(graph),
                DeclKind::EnumEntry { .. } => statics.push(graph),
                DeclKind::PropertyAccessor(_) | DeclKind::Function(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) => {
                    if is_local {
                        called_later.push(graph);
                    }
                }
                _ => called_in_place.push(graph),
            }
        }
        let member_graph = self.create_class_member_graph(host, is_local, primary, &secondary, &called_in_place, &called_later);
        let is_singleton = matches!(class_decl.class_kind, ClassKind::Object | ClassKind::EnumEntry);
        let static_graph = if is_singleton {
            None
        } else {
            let name = if is_anonymous { "anonymous object".to_string() } else { hir_decl(file, class).name.as_str().to_string() };
            Some(self.create_class_static_graph(class, name, &statics))
        };
        Some(CfgExitClassResult { member_graph, static_graph })
    }

    fn create_class_member_graph<H: DfaHost + ?Sized>(
        &mut self,
        host: &H,
        is_local_class: bool,
        primary: Option<DeclKey>,
        secondary: &[(DeclKey, GraphId)],
        called_in_place: &[GraphId],
        called_later: &[GraphId],
    ) -> GraphId {
        let g = self.current_graph();
        let enter_node = self.cfg.graph(g).enter_node;
        let exit_node = self.cfg.graph(g).exit_node;

        // Link in-place initializers into a chain.
        let first_in_place_enter = called_in_place.first().map(|g| self.cfg.graph(*g).enter_node);
        let mut last_in_place_exit = enter_node;
        for &graph in called_in_place {
            if last_in_place_exit != enter_node || !is_local_class {
                let to = self.cfg.graph(graph).enter_node;
                self.add_edge_to_sub_graph(last_in_place_exit, to);
            }
            last_in_place_exit = self.cfg.graph(graph).exit_node;
        }
        let exit_is_union = self.cfg.is_union(exit_node);
        for &graph in called_in_place {
            let gexit = self.cfg.graph(graph).exit_node;
            if let Some(kind) = EdgeKind::forward(primary.is_some() && gexit == last_in_place_exit, exit_is_union) {
                self.add_edge(gexit, exit_node, true, false, kind, EdgeLabel::NormalPath);
            }
        }

        // Secondary constructor edges.
        let mut delegation: FxHashMap<DeclKey, DeclKey> = FxHashMap::default();
        let mut levels: FxHashMap<DeclKey, i32> = FxHashMap::default();
        fn compute_level<H: DfaHost + ?Sized>(
            host: &H,
            ctor: DeclKey,
            levels: &mut FxHashMap<DeclKey, i32>,
            delegation: &mut FxHashMap<DeclKey, DeclKey>,
        ) -> i32 {
            if let Some(l) = levels.get(&ctor) {
                return *l;
            }
            // Break cycles in some way; there will be errors on delegated constructor calls in that case.
            levels.insert(ctor, -1);
            let level = match host.this_delegation_target(ctor) {
                None => 0,
                Some(target) => {
                    let l = compute_level(host, target, levels, delegation);
                    if l != -1 {
                        delegation.insert(ctor, target);
                    }
                    l + 1
                }
            };
            levels.insert(ctor, level);
            level
        }
        for &(ctor, graph) in secondary {
            compute_level(host, ctor, &mut levels, &mut delegation);
            let delegates_to = delegation.get(&ctor).copied();
            let range = match delegates_to.and_then(|t| secondary.iter().find(|(c, _)| *c == t)) {
                Some(&(target, tg)) => {
                    let has_parent = delegation.contains_key(&target);
                    let (te, tx) = (self.cfg.graph(tg).enter_node, self.cfg.graph(tg).exit_node);
                    Some(if has_parent { (te, tx) } else { (first_in_place_enter.unwrap_or(te), tx) })
                }
                None => {
                    if delegates_to.is_some() && primary == delegates_to {
                        Some((first_in_place_enter.expect("primary constructor graph"), last_in_place_exit))
                    } else {
                        None
                    }
                }
            };
            let genter = self.cfg.graph(graph).enter_node;
            if let Some((delegated_enter, delegated_exit)) = range {
                if !is_local_class {
                    self.add_edge_to_sub_graph(enter_node, genter);
                }
                let call = *self
                    .cfg
                    .graph(graph)
                    .nodes
                    .iter()
                    .find(|n| matches!(self.cfg.kind(**n), NodeKind::DelegatedConstructorCall { .. }))
                    .expect("delegated constructor call node");
                let following: Vec<NodeId> = self.cfg.node(call).following_nodes.to_vec();
                self.cfg.remove_all_outgoing_edges(call);
                self.add_edge(call, delegated_enter, false, false, EdgeKind::CfgForward, EdgeLabel::NormalPath);
                for n in following {
                    self.add_edge_to_sub_graph(delegated_exit, n);
                    self.add_edge(call, n, true, false, EdgeKind::DfgForward, EdgeLabel::NormalPath);
                }
            } else if last_in_place_exit != enter_node || !is_local_class {
                self.add_edge_to_sub_graph(last_in_place_exit, genter);
            }
            let gexit = self.cfg.graph(graph).exit_node;
            self.add_edge(gexit, exit_node, true, false, if exit_is_union { EdgeKind::Forward } else { EdgeKind::CfgForward }, EdgeLabel::NormalPath);
        }

        if primary.is_none() && secondary.is_empty() {
            // Interfaces have no constructors, add an edge from enter to exit so that methods aren't marked as dead.
            self.add_edge(enter_node, exit_node, true, false, EdgeKind::CfgForward, EdgeLabel::NormalPath);
        } else {
            // Fake edge to enforce ordering.
            self.add_edge(enter_node, exit_node, false, false, EdgeKind::DeadForward, EdgeLabel::NormalPath);
        }
        for &graph in called_later {
            let to = self.cfg.graph(graph).enter_node;
            self.add_edge_to_sub_graph(exit_node, to);
        }
        // Constructor graphs are visited such that delegated constructors go before delegating ones.
        let mut sorted: Vec<(i32, GraphId)> = secondary.iter().map(|(c, g)| (compute_level(host, *c, &mut levels, &mut delegation), *g)).collect();
        sorted.sort_by_key(|(l, _)| *l);
        let mut enter_subs = called_in_place.to_vec();
        enter_subs.extend(sorted.into_iter().map(|(_, g)| g));
        self.cfg.set_explicit_sub_graphs(enter_node, enter_subs);
        self.cfg.set_explicit_sub_graphs(exit_node, called_later.to_vec());
        self.pop_graph()
    }

    fn create_class_static_graph(&mut self, class: DeclKey, name: String, statics: &[GraphId]) -> GraphId {
        let g = self.cfg.new_graph(GraphOwner::Decl(class), format!("<static of {}>", name), GraphKind::Static);
        self.graphs.push(g);
        let enter = self.create(NodeKind::StaticEnter { class });
        let exit = self.create(NodeKind::StaticExit { class });
        self.cfg.set_enter_exit(g, enter, exit);
        let mut last = enter;
        for &s in statics {
            let to = self.cfg.graph(s).enter_node;
            self.add_edge_to_sub_graph(last, to);
            last = self.cfg.graph(s).exit_node;
        }
        self.add_edge(last, exit, true, false, EdgeKind::CfgForward, EdgeLabel::NormalPath);
        if last != enter {
            self.add_edge(enter, exit, false, false, EdgeKind::DeadForward, EdgeLabel::NormalPath);
        }
        self.cfg.set_explicit_sub_graphs(enter, statics.to_vec());
        self.cfg.set_explicit_sub_graphs(exit, Vec::new());
        self.pop_graph()
    }

    pub fn enter_enum_entry<H: DfaHost + ?Sized>(&mut self, host: &H, entry: DeclKey) -> NodeId {
        let name = hir_decl(host.hir_file(), entry).name.as_str().to_string();
        self.enter_graph(GraphOwner::Decl(entry), name, GraphKind::EnumEntry, NodeKind::EnumEntryEnter { entry }, NodeKind::EnumEntryExit { entry })
    }

    pub fn exit_enum_entry(&mut self, entry: DeclKey) -> (NodeId, GraphId) {
        let g = self.current_graph();
        assert_eq!(self.cfg.graph(g).kind, GraphKind::EnumEntry);
        let exit = self.cfg.graph(g).exit_node;
        let last = self.last_nodes.pop().unwrap();
        self.add_edge(last, exit, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        let g = self.pop_graph();
        self.register_graph(entry, g);
        (exit, g)
    }

    pub fn exit_anonymous_object_expression(&mut self, expr: ExprRef, class: DeclKey) -> NodeId {
        let n = self.create(NodeKind::AnonymousObjectExpressionExit { expr });
        let exit = self.cfg.graph_refs.get(&class).map(|g| self.cfg.graph(*g).exit_node);
        match exit {
            Some(exit) if matches!(self.cfg.kind(self.last_node()), NodeKind::AnonymousObjectEnter { .. }) => {
                self.add_edge(exit, n, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
                let last = self.last_nodes.pop().unwrap();
                // Fake edge to enforce ordering.
                self.add_edge(last, n, false, false, EdgeKind::DeadForward, EdgeLabel::NormalPath);
                self.last_nodes.push(n);
            }
            _ => self.add_new_simple_node(n, false),
        }
        n
    }

    /// Registers the member graph of a class (`controlFlowGraphReference` of the class).
    pub fn register_class_graph(&mut self, class: DeclKey, g: GraphId) {
        self.register_graph(class, g);
    }

    // ----------------------------------- Value parameters -----------------------------------

    /// `enterValueParameter`; `None` when the parameter has no default value (or is not regular).
    pub fn enter_value_parameter<H: DfaHost + ?Sized>(&mut self, host: &H, parameter: DeclKey) -> Option<(NodeId, NodeId)> {
        if !has_regular_default_value(host, parameter) {
            return None;
        }
        let outer = self.create(NodeKind::EnterValueParameter { parameter });
        self.add_new_simple_node(outer, false);
        let name = format!("default value of {}", hir_decl(host.hir_file(), parameter).name);
        let enter = self.enter_graph(
            GraphOwner::Decl(parameter),
            name,
            GraphKind::DefaultArgument,
            NodeKind::EnterDefaultArguments { parameter },
            NodeKind::ExitDefaultArguments { parameter },
        );
        self.add_edge(outer, enter, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        Some((outer, enter))
    }

    pub fn exit_value_parameter<H: DfaHost + ?Sized>(&mut self, host: &H, parameter: DeclKey) -> Option<(NodeId, NodeId, GraphId)> {
        if !has_regular_default_value(host, parameter) {
            return None;
        }
        let (exit, g) = self.exit_graph();
        self.register_graph(parameter, g);
        let outer = self.create(NodeKind::ExitValueParameter { parameter });
        self.add_new_simple_node(outer, false);
        self.add_edge(exit, outer, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        Some((exit, outer, g))
    }

    // ----------------------------------- Block -----------------------------------

    pub fn enter_block(&mut self, block: ExprRef) -> NodeId {
        let n = self.create(NodeKind::BlockEnter { block });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_block(&mut self, block: ExprRef) -> NodeId {
        let n = self.create(NodeKind::BlockExit { block });
        self.add_new_simple_node(n, false);
        n
    }

    // ----------------------------------- Property -----------------------------------

    pub fn enter_property<H: DfaHost + ?Sized>(&mut self, host: &H, property: DeclKey) -> Option<NodeId> {
        let d = hir_decl(host.hir_file(), property);
        if !member_should_have_graph(host.hir_file(), property.body, d) {
            return None;
        }
        let n = self.enter_graph(
            GraphOwner::Decl(property),
            format!("val {}", d.name),
            GraphKind::PropertyInitializer,
            NodeKind::PropertyInitializerEnter { property },
            NodeKind::PropertyInitializerExit { property },
        );
        self.add_edge_if_local_class_member(property, n);
        Some(n)
    }

    pub fn exit_property<H: DfaHost + ?Sized>(&mut self, host: &H, property: DeclKey) -> Option<(NodeId, GraphId)> {
        let d = hir_decl(host.hir_file(), property);
        if !member_should_have_graph(host.hir_file(), property.body, d) {
            return None;
        }
        let (n, g) = self.exit_graph();
        self.register_graph(property, g);
        Some((n, g))
    }

    // ----------------------------------- Field -----------------------------------

    pub fn enter_field<H: DfaHost + ?Sized>(&mut self, host: &H, field: DeclKey) -> Option<NodeId> {
        let d = hir_decl(host.hir_file(), field);
        if !member_should_have_graph(host.hir_file(), field.body, d) {
            return None;
        }
        let n = self.enter_graph(
            GraphOwner::Decl(field),
            format!("val {}", d.name),
            GraphKind::FieldInitializer,
            NodeKind::FieldInitializerEnter { field },
            NodeKind::FieldInitializerExit { field },
        );
        self.add_edge_if_local_class_member(field, n);
        Some(n)
    }

    pub fn exit_field<H: DfaHost + ?Sized>(&mut self, host: &H, field: DeclKey) -> Option<(NodeId, GraphId)> {
        let d = hir_decl(host.hir_file(), field);
        if !member_should_have_graph(host.hir_file(), field.body, d) {
            return None;
        }
        let (n, g) = self.exit_graph();
        self.register_graph(field, g);
        Some((n, g))
    }

    // ----------------------------------- Delegate -----------------------------------

    pub fn enter_delegate_expression(&mut self) {
        self.split_data_flow_for_postponed_lambdas(&[]);
    }

    pub fn exit_delegate_expression<H: DfaHost + ?Sized>(&mut self, host: &H, expr: ExprRef) -> LambdaExitLayer<NodeId> {
        let n = self.create(NodeKind::DelegateExpressionExit { expr });
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, true);
        self.add_new_simple_node(n, false);
        LambdaExitLayer { value: n, lambda_exit_nodes }
    }

    // ----------------------------------- Operator call -----------------------------------

    pub fn exit_type_operator_call(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::TypeOperatorCall { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_comparison_expression(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::ComparisonExpression { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_equality_operator_lhs(&mut self) {
        let last = self.last_node();
        self.equality_operator_call_lhs_exit_nodes.push(last);
    }

    /// Returns (last node of the LHS, equality node).
    pub fn exit_equality_operator_call<H: DfaHost + ?Sized>(&mut self, host: &H, expr: ExprRef, call_completed: bool) -> LambdaExitLayer<(NodeId, NodeId)> {
        let lhs_exit = self.equality_operator_call_lhs_exit_nodes.pop().expect("lhs exit node");
        let n = self.create(NodeKind::EqualityOperatorCall { expr });
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, call_completed);
        self.add_new_simple_node(n, false);
        LambdaExitLayer { value: (lhs_exit, n), lambda_exit_nodes }
    }

    // ----------------------------------- Jump -----------------------------------

    pub fn enter_jump(&mut self, target: JumpTarget) {
        if let JumpTarget::Return { is_anonymous: true, .. } = target {
            self.split_data_flow_for_postponed_lambdas(&[]);
        }
    }

    pub fn exit_jump(&mut self, expr: ExprRef, target: JumpTarget) -> NodeId {
        let node = self.create(NodeKind::Jump { expr, target });
        self.add_non_successfully_terminating_node(node);
        if let JumpTarget::Return { function, is_anonymous: true } = target {
            self.jump_data_flow_from_postponed_lambdas(function);
        }
        let next = match target {
            JumpTarget::Return { function, .. } => self.exit_targets_for_return.get(&function).copied(),
            JumpTarget::Continue(l) => self.loop_condition_enter_nodes.get(&l.expr).copied(),
            JumpTarget::Break(l) => self.loop_exit_nodes.get(&l.expr).copied(),
            JumpTarget::Error => None,
        };
        let Some(next) = next else { return node };
        let next_level = self.cfg.node(next).level;
        let next_finally = self.finally_enter_nodes.last().copied().filter(|f| self.cfg.node(*f).level > next_level);
        if let Some(f) = next_finally {
            self.add_edge(node, f, false, false, EdgeKind::Forward, EdgeLabel::Node(next));
            self.non_direct_jumps.entry(next).or_default().push(node);
        } else if self.return_path_is_backwards(next) {
            self.add_back_edge(node, next, false, EdgeLabel::NormalPath);
        } else {
            self.add_edge(node, next, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        }
        node
    }

    // while (x) { continue }      -> back
    // do { continue } while (x)   -> forward
    // do { x } while (continue)   -> back
    fn return_path_is_backwards(&self, n: NodeId) -> bool {
        match self.cfg.kind(n) {
            NodeKind::LoopConditionEnter { loop_, .. } => {
                !loop_.is_do_while || self.cfg.node(n).previous_nodes.iter().any(|p| matches!(self.cfg.kind(*p), NodeKind::LoopBlockExit { .. }))
            }
            _ => false,
        }
    }

    // ----------------------------------- When -----------------------------------

    pub fn enter_when_expression(&mut self, when_expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::WhenEnter { when_expr });
        self.add_new_simple_node(n, false);
        let exit = self.create(NodeKind::WhenExit { when_expr });
        self.when_exit_nodes.push(exit);
        self.not_completed_function_calls.push(Vec::new());
        self.split_data_flow_for_postponed_lambdas(&[]);
        n
    }

    pub fn exit_when_subject_expression(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::WhenSubjectExpressionExit { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn enter_when_branch_condition(&mut self, branch: BranchRef, is_else: bool) -> NodeId {
        let n = self.create(NodeKind::WhenBranchConditionEnter { branch, is_else });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_when_branch_condition(&mut self, branch: BranchRef) -> (NodeId, NodeId) {
        let cond_exit = self.create(NodeKind::WhenBranchConditionExit { branch });
        self.add_new_simple_node(cond_exit, false);
        self.last_nodes.push(cond_exit); // keep one for next condition entry
        let result_enter = self.create(NodeKind::WhenBranchResultEnter { branch });
        self.add_new_simple_node(result_enter, false);
        (cond_exit, result_enter)
    }

    pub fn exit_when_branch_result(&mut self, branch: BranchRef) -> NodeId {
        let n = self.create(NodeKind::WhenBranchResultExit { branch });
        self.pop_and_add_edge(n, EdgeKind::Forward);
        let exit = *self.when_exit_nodes.last().unwrap();
        self.add_edge(n, exit, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        n
    }

    /// `exitWhenExpression`: (when exit node, synthetic else node).
    pub fn exit_when_expression<H: DfaHost + ?Sized>(
        &mut self,
        host: &H,
        when_expr: ExprRef,
        is_properly_exhaustive: bool,
        call_completed: bool,
    ) -> LambdaExitLayer<(NodeId, Option<NodeId>)> {
        let when_exit = self.when_exit_nodes.pop().expect("when exit");
        for (n, call) in self.not_completed_function_calls.pop().expect("not completed calls") {
            self.complete_function_call(host, n, call);
        }
        // exit from last condition node still on stack
        let last_condition_exit = self.last_nodes.pop().expect("last condition exit");
        let synthetic_else = if !is_properly_exhaustive {
            let n = self.create(NodeKind::WhenSyntheticElseBranch { when_expr });
            self.add_edge(last_condition_exit, n, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
            self.add_edge(n, when_exit, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
            Some(n)
        } else {
            None
        };
        let lambda_exit_nodes = self.merge_data_flow_from_postponed_lambdas(host, when_exit, call_completed);
        self.cfg.update_dead_status(when_exit);
        self.last_nodes.push(when_exit);
        LambdaExitLayer { value: (when_exit, synthetic_else), lambda_exit_nodes }
    }

    // ----------------------------------- While Loop -----------------------------------

    pub fn enter_while_loop(&mut self, loop_: LoopRef, condition: ExprRef) -> (NodeId, NodeId) {
        let enter = self.create(NodeKind::LoopEnter { loop_ });
        self.add_new_simple_node(enter, false);
        let exit = self.create(NodeKind::LoopExit { loop_ });
        self.loop_exit_nodes.insert(loop_.expr, exit);
        let cond = self.create(NodeKind::LoopConditionEnter { condition, loop_ });
        self.add_new_simple_node(cond, false);
        self.loop_condition_enter_nodes.insert(loop_.expr, cond);
        (enter, cond)
    }

    /// `condition_value` is `loop.condition.booleanLiteralValue`.
    pub fn exit_while_loop_condition(&mut self, loop_: LoopRef, condition: ExprRef, condition_value: Option<bool>) -> (NodeId, NodeId) {
        let cond_exit = self.create(NodeKind::LoopConditionExit { condition, loop_ });
        self.add_new_simple_node(cond_exit, false);
        let exit = self.loop_exit_nodes[&loop_.expr];
        self.add_edge(cond_exit, exit, false, condition_value == Some(true), EdgeKind::Forward, EdgeLabel::NormalPath);
        let block_enter = self.create(NodeKind::LoopBlockEnter { loop_ });
        self.add_new_simple_node(block_enter, condition_value == Some(false));
        (cond_exit, block_enter)
    }

    pub fn exit_while_loop(&mut self, loop_: LoopRef) -> (NodeId, NodeId, NodeId) {
        let block_exit = self.create(NodeKind::LoopBlockExit { loop_ });
        self.pop_and_add_edge(block_exit, EdgeKind::Forward);
        let cond_enter = self.loop_condition_enter_nodes.shift_remove(&loop_.expr).expect("loop condition enter");
        self.add_back_edge(block_exit, cond_enter, false, EdgeLabel::NormalPath);
        let exit = self.loop_exit_nodes.shift_remove(&loop_.expr).expect("loop exit");
        self.cfg.update_dead_status(exit);
        self.last_nodes.push(exit);
        (cond_enter, block_exit, exit)
    }

    // ----------------------------------- Do while Loop -----------------------------------

    pub fn enter_do_while_loop(&mut self, loop_: LoopRef, condition: ExprRef) -> (NodeId, NodeId) {
        let enter = self.create(NodeKind::LoopEnter { loop_ });
        self.add_new_simple_node(enter, false);
        let exit = self.create(NodeKind::LoopExit { loop_ });
        self.loop_exit_nodes.insert(loop_.expr, exit);
        let block_enter = self.create(NodeKind::LoopBlockEnter { loop_ });
        self.add_new_simple_node(block_enter, false);
        self.last_nodes.push(block_enter); // to add back edge at the end
        let cond = self.create(NodeKind::LoopConditionEnter { condition, loop_ });
        self.loop_condition_enter_nodes.insert(loop_.expr, cond);
        (enter, block_enter)
    }

    pub fn enter_do_while_loop_condition(&mut self, loop_: LoopRef) -> (NodeId, NodeId) {
        let block_exit = self.create(NodeKind::LoopBlockExit { loop_ });
        self.add_new_simple_node(block_exit, false);
        // `do...while` conditions can `continue` to themselves, so don't pop the node.
        let cond_enter = self.loop_condition_enter_nodes[&loop_.expr];
        self.add_new_simple_node(cond_enter, false);
        // Might have had live `continue`s with an unreachable block exit, so recompute deadness.
        self.cfg.update_dead_status(cond_enter);
        (block_exit, cond_enter)
    }

    pub fn exit_do_while_loop(&mut self, loop_: LoopRef, condition: ExprRef, condition_value: Option<bool>) -> (NodeId, NodeId) {
        self.loop_condition_enter_nodes.shift_remove(&loop_.expr);
        let cond_exit = self.create(NodeKind::LoopConditionExit { condition, loop_ });
        self.pop_and_add_edge(cond_exit, EdgeKind::Forward);
        let block_enter = self.last_nodes.pop().unwrap();
        assert!(matches!(self.cfg.kind(block_enter), NodeKind::LoopBlockEnter { .. }));
        self.add_back_edge(cond_exit, block_enter, condition_value == Some(false), EdgeLabel::NormalPath);
        let exit = self.loop_exit_nodes.shift_remove(&loop_.expr).expect("loop exit");
        self.add_edge(cond_exit, exit, false, condition_value == Some(true), EdgeKind::Forward, EdgeLabel::NormalPath);
        self.cfg.update_dead_status(exit);
        self.last_nodes.push(exit);
        (cond_exit, exit)
    }

    // ----------------------------------- Boolean operators -----------------------------------

    pub fn enter_boolean_operator_expression(&mut self, expr: ExprRef, is_and: bool) -> NodeId {
        let n = self.create(NodeKind::BooleanOperatorEnter { expr, is_and });
        self.add_new_simple_node(n, false);
        n
    }

    /// `left_value` is `leftOperand.booleanLiteralValue`.
    pub fn exit_left_boolean_operator_expression_argument(&mut self, expr: ExprRef, is_and: bool, left_value: Option<bool>) -> (NodeId, NodeId) {
        let left_exit = self.create(NodeKind::BooleanOperatorExitLeftOperand { expr, is_and });
        let right_enter = self.create(NodeKind::BooleanOperatorEnterRightOperand { expr, is_and });
        self.add_new_simple_node(left_exit, false);
        self.last_nodes.push(left_exit); // to create an exit edge later
        let rhs_never_executed = left_value == Some(!is_and);
        self.add_new_simple_node(right_enter, rhs_never_executed);
        (left_exit, right_enter)
    }

    pub fn exit_boolean_operator_expression(&mut self, expr: ExprRef, is_and: bool, left_value: Option<bool>) -> NodeId {
        let right = self.last_nodes.pop().unwrap();
        let left = self.last_nodes.pop().unwrap();
        let exit = self.create(NodeKind::BooleanOperatorExit { expr, is_and, left_operand_node: left, right_operand_node: right });
        let rhs_always_executed = left_value == Some(is_and);
        if rhs_always_executed {
            self.add_edge(right, exit, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        } else {
            self.add_edge(left, exit, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
            self.add_edge(right, exit, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        }
        self.last_nodes.push(exit);
        exit
    }

    // ----------------------------------- Try-catch-finally -----------------------------------

    pub fn enter_try_expression(&mut self, try_expr: ExprRef, catch_count: u32, has_finally: bool) -> (NodeId, NodeId) {
        let enter = self.create(NodeKind::TryExpressionEnter { try_expr });
        self.add_new_simple_node(enter, false);
        let exit = self.create(NodeKind::TryExpressionExit { try_expr });
        self.try_exit_nodes.push(exit);
        self.try_has_finally.push(has_finally);
        let main_enter = self.create(NodeKind::TryMainBlockEnter { try_expr });
        self.add_new_simple_node(main_enter, false);
        let catches: Vec<NodeId> = (0..catch_count).map(|i| self.create(NodeKind::CatchClauseEnter { catch: CatchRef { try_expr, index: i } })).collect();
        self.catch_nodes.push(catches.clone());
        if has_finally {
            let f = self.create(NodeKind::FinallyBlockEnter { try_expr });
            self.finally_enter_nodes.push(f);
        }
        for c in catches {
            self.add_edge(enter, c, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        }
        if has_finally {
            let f = *self.finally_enter_nodes.last().unwrap();
            self.add_edge(enter, f, true, false, EdgeKind::Forward, EdgeLabel::UncaughtExceptionPath);
        }
        self.not_completed_function_calls.push(Vec::new());
        self.split_data_flow_for_postponed_lambdas(&[]);
        (enter, main_enter)
    }

    pub fn exit_try_main_block(&mut self) -> NodeId {
        let try_exit = *self.try_exit_nodes.last().unwrap();
        let NodeKind::TryExpressionExit { try_expr } = *self.cfg.kind(try_exit) else { unreachable!() };
        let n = self.create(NodeKind::TryMainBlockExit { try_expr });
        self.pop_and_add_edge(n, EdgeKind::Forward);
        let next = if *self.try_has_finally.last().unwrap() { *self.finally_enter_nodes.last().unwrap() } else { try_exit };
        self.add_edge(n, next, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        for c in self.catch_nodes.pop().unwrap().into_iter().rev() {
            self.catch_blocks_in_progress.push(c);
            self.add_edge(n, c, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        }
        n
    }

    pub fn enter_catch_clause(&mut self, catch: CatchRef) -> NodeId {
        let n = self.catch_blocks_in_progress.pop().expect("catch in progress");
        assert!(matches!(self.cfg.kind(n), NodeKind::CatchClauseEnter { catch: c } if *c == catch));
        if *self.try_has_finally.last().unwrap() {
            let f = *self.finally_enter_nodes.last().unwrap();
            self.add_edge(n, f, false, false, EdgeKind::Forward, EdgeLabel::UncaughtExceptionPath);
        }
        self.last_nodes.push(n);
        n
    }

    pub fn exit_catch_clause(&mut self, catch: CatchRef) -> NodeId {
        let try_exit = *self.try_exit_nodes.last().unwrap();
        let n = self.create(NodeKind::CatchClauseExit { catch });
        self.pop_and_add_edge(n, EdgeKind::Forward);
        let next = if *self.try_has_finally.last().unwrap() { *self.finally_enter_nodes.last().unwrap() } else { try_exit };
        self.add_edge(n, next, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        n
    }

    pub fn enter_finally_block(&mut self) -> NodeId {
        let n = self.finally_enter_nodes.pop().expect("finally enter");
        self.last_nodes.push(n);
        self.finally_blocks_in_progress.push(n);
        let NodeKind::FinallyBlockEnter { try_expr } = *self.cfg.kind(n) else { unreachable!() };
        self.finally_blocks_in_progress_set.insert(try_expr);
        n
    }

    pub fn exit_finally_block(&mut self) -> NodeId {
        let enter = *self.finally_blocks_in_progress.last().unwrap();
        let try_exit = *self.try_exit_nodes.last().unwrap();
        let NodeKind::FinallyBlockEnter { try_expr } = *self.cfg.kind(enter) else { unreachable!() };
        let exit = self.create(NodeKind::FinallyBlockExit { try_expr, enter });
        self.pop_and_add_edge(exit, EdgeKind::Forward);
        let dead = self.all_normal_inputs_are_dead(enter);
        self.add_edge(exit, try_exit, true, dead, EdgeKind::Forward, EdgeLabel::NormalPath);
        let next_exit_level = self.level_of_next_exception_catching_graph();
        let next_finally = self.finally_enter_nodes.last().copied().filter(|f| self.cfg.node(*f).level > next_exit_level);
        if let Some(f) = next_finally {
            self.add_edge(exit, f, false, false, EdgeKind::Forward, EdgeLabel::UncaughtExceptionPath);
        }
        // Make sure only incoming edge labels are matched when exiting
        let incoming: Vec<EdgeLabel> = self.cfg.node(enter).previous_nodes.iter().map(|p| self.cfg.edge_to(*p, enter).label).collect();
        let min_level = next_finally.map(|f| self.cfg.node(f).level).unwrap_or(next_exit_level);
        let pick = |m: &IndexMap<_, NodeId, FxBuildHasher>| -> Vec<NodeId> { m.values().copied().filter(|n| incoming.contains(&EdgeLabel::Node(*n))).collect() };
        let returns = pick_values(&self.exit_targets_for_return, &incoming);
        let continues = pick(&self.loop_condition_enter_nodes);
        let breaks = pick(&self.loop_exit_nodes);
        for nodes in [returns, continues, breaks] {
            self.add_return_edges(exit, &nodes, min_level);
        }
        exit
    }

    fn all_normal_inputs_are_dead(&self, finally_enter: NodeId) -> bool {
        self.cfg.node(finally_enter).previous_nodes.iter().all(|p| {
            let e = self.cfg.edge_from(finally_enter, *p);
            e.kind.is_dead() || e.label != EdgeLabel::NormalPath
        })
    }

    fn add_return_edges(&mut self, from: NodeId, nodes: &[NodeId], min_level: u32) {
        for &node in nodes {
            if self.cfg.node(node).level < min_level || !self.non_direct_jumps.contains_key(&node) {
                continue;
            }
            if self.return_path_is_backwards(node) {
                self.add_back_edge(from, node, false, EdgeLabel::Node(node));
            } else {
                self.add_edge(from, node, false, false, EdgeKind::Forward, EdgeLabel::Node(node));
            }
        }
    }

    pub fn exit_try_expression<H: DfaHost + ?Sized>(&mut self, host: &H, call_completed: bool) -> LambdaExitLayer<NodeId> {
        let mut have_nothing_return_call = false;
        for (n, call) in self.not_completed_function_calls.pop().unwrap() {
            have_nothing_return_call = self.complete_function_call(host, n, call) || have_nothing_return_call;
        }
        let node = self.try_exit_nodes.pop().unwrap();
        let has_finally = self.try_has_finally.pop().unwrap();
        if has_finally {
            let enter_finally = self.finally_blocks_in_progress.pop().unwrap();
            if let NodeKind::FinallyBlockEnter { try_expr } = *self.cfg.kind(enter_finally) {
                self.finally_blocks_in_progress_set.remove(&try_expr);
            }
            // If after completion the try main expression returns nothing, the edge from finally exit to try
            // exit must be dead.
            if have_nothing_return_call && self.all_normal_inputs_are_dead(enter_finally) {
                let exit_finally = self.cfg.node(node).previous_nodes[0];
                assert!(matches!(self.cfg.kind(exit_finally), NodeKind::FinallyBlockExit { .. }));
                self.cfg.remove_all_incoming_edges(node);
                self.add_edge(exit_finally, node, true, true, EdgeKind::Forward, EdgeLabel::NormalPath);
            }
        }
        let lambda_exit_nodes = self.merge_data_flow_from_postponed_lambdas(host, node, call_completed);
        self.cfg.update_dead_status(node);
        self.last_nodes.push(node);
        LambdaExitLayer { value: node, lambda_exit_nodes }
    }

    /// Called-in-place function graphs are effectively inlined, exceptions go to the enclosing function.
    fn level_of_next_exception_catching_graph(&self) -> u32 {
        let g = self.graphs.iter().rev().find(|g| self.cfg.graph(**g).kind != GraphKind::AnonymousFunctionCalledInPlace).expect("graph");
        self.cfg.node(self.cfg.graph(*g).exit_node).level
    }

    /// Makes a function call dead when it is completed after building its node (last call in
    /// try/catch blocks). Returns `true` if the node actually returned Nothing.
    fn complete_function_call<H: DfaHost + ?Sized>(&mut self, host: &H, node: NodeId, call: ExprRef) -> bool {
        if !has_nothing_type(host, call) {
            return false;
        }
        let (owner, level) = (self.cfg.node(node).owner, self.cfg.node(node).level);
        let stub = self.cfg.new_node(owner, NodeKind::Stub, level);
        let edges: Vec<(NodeId, Edge)> = self.cfg.node(node).following_nodes.iter().map(|t| (*t, self.cfg.edge_to(node, *t))).collect();
        self.cfg.remove_all_outgoing_edges(node);
        self.cfg.add_edge_raw(node, stub, EdgeKind::DeadForward, false, EdgeLabel::NormalPath);
        for (to, edge) in edges {
            let kind = if edge.kind.is_back() { EdgeKind::DeadCfgBackward } else { EdgeKind::DeadForward };
            self.cfg.add_edge_raw(stub, to, kind, false, edge.label);
            self.cfg.update_dead_status(to);
            self.propagate_deadness_forward(to);
        }
        true
    }

    // ----------------------------------- Resolvable call -----------------------------------

    pub fn exit_qualified_access_expression<H: DfaHost + ?Sized>(&mut self, host: &H, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::QualifiedAccess { expr });
        if has_nothing_type(host, expr) {
            self.add_non_successfully_terminating_node(n);
        } else {
            self.add_new_simple_node(n, false);
        }
        n
    }

    pub fn exit_smart_cast_expression(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::SmartCastExpressionExit { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_resolved_qualifier_node(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::ResolvedQualifier { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn enter_call(&mut self, lambdas: &[DeclKey]) {
        self.split_data_flow_for_postponed_lambdas(lambdas);
    }

    /// `enterCallArguments`; `is_function_call` is `call is FirFunctionCall || call is FirCollectionLiteral`.
    pub fn enter_call_arguments(&mut self, call: ExprRef, is_function_call: bool, anonymous_functions: &[DeclKey]) -> Option<NodeId> {
        if anonymous_functions.is_empty() {
            self.argument_list_split_nodes.push(None);
        } else {
            let split = self.create(NodeKind::SplitPostponedLambdas { call, lambdas: anonymous_functions.to_vec() });
            for f in anonymous_functions {
                self.postponed_anonymous_function_nodes.insert(*f, (split, None));
            }
            self.argument_list_split_nodes.push(Some(split));
        }
        if is_function_call {
            let enter = self.create(NodeKind::FunctionCallArgumentsEnter { call });
            let exit = self.create(NodeKind::FunctionCallArgumentsExit { call, explicit_receiver_exit_node: enter });
            self.cfg.nodes[exit.0 as usize].explicit_receiver_exit_node = Some(enter);
            self.exit_function_call_arguments_nodes.push(Some(exit));
            self.add_new_simple_node(enter, false);
            Some(enter)
        } else {
            self.exit_function_call_arguments_nodes.push(None);
            None
        }
    }

    pub fn exit_call_arguments(&mut self) -> (Option<NodeId>, Option<NodeId>) {
        let split = self.argument_list_split_nodes.pop().expect("split node level");
        if let Some(s) = split {
            self.add_new_simple_node(s, false);
        }
        let exit = self.exit_function_call_arguments_nodes.pop().expect("arguments exit level");
        if let Some(e) = exit {
            self.add_new_simple_node(e, false);
        }
        (split, exit)
    }

    /// Saves the last node as the explicit receiver exit of the current call arguments.
    pub fn exit_call_explicit_receiver(&mut self) {
        if let Some(Some(exit)) = self.exit_function_call_arguments_nodes.last().copied() {
            let last = self.last_node();
            self.cfg.nodes[exit.0 as usize].explicit_receiver_exit_node = Some(last);
        }
    }

    pub fn enter_function_call(&mut self, call: ExprRef) -> NodeId {
        let n = self.create(NodeKind::FunctionCallEnter { call });
        self.add_new_simple_node(n, false);
        n
    }

    /// `is_function_call` is `functionCall is FirFunctionCall` (for the Nothing check).
    pub fn exit_function_call<H: DfaHost + ?Sized>(&mut self, host: &H, call: ExprRef, is_function_call: bool, call_completed: bool) -> LambdaExitLayer<NodeId> {
        let returns_nothing = is_function_call && has_nothing_type(host, call);
        let n = self.create(NodeKind::FunctionCallExit { call });
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, call_completed);
        if returns_nothing {
            self.add_non_successfully_terminating_node(n);
        } else {
            self.add_new_simple_node(n, false);
        }
        if !returns_nothing && !call_completed {
            if let Some(l) = self.not_completed_function_calls.last_mut() {
                l.push((n, call));
            }
        }
        LambdaExitLayer { value: n, lambda_exit_nodes }
    }

    pub fn exit_annotation_call<H: DfaHost + ?Sized>(&mut self, host: &H) -> LambdaExitLayer<NodeId> {
        let n = self.cfg.graph(self.current_graph()).exit_node;
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, true);
        LambdaExitLayer { value: n, lambda_exit_nodes }
    }

    pub fn exit_delegated_constructor_call<H: DfaHost + ?Sized>(&mut self, host: &H, call: ExprRef, call_completed: bool) -> LambdaExitLayer<NodeId> {
        let n = self.create(NodeKind::DelegatedConstructorCall { expr: call });
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, call_completed);
        self.add_new_simple_node(n, false);
        LambdaExitLayer { value: n, lambda_exit_nodes }
    }

    pub fn exit_string_concatenation_call<H: DfaHost + ?Sized>(&mut self, host: &H, call: ExprRef) -> LambdaExitLayer<NodeId> {
        let n = self.create(NodeKind::StringConcatenationCall { expr: call });
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, true);
        self.add_new_simple_node(n, false);
        LambdaExitLayer { value: n, lambda_exit_nodes }
    }

    pub fn exit_literal_expression(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::LiteralExpression { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn enter_variable_declaration(&mut self, property: DeclKey) -> NodeId {
        let n = self.create(NodeKind::VariableDeclarationEnter { property });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_variable_declaration(&mut self, property: DeclKey) -> NodeId {
        let n = self.create(NodeKind::VariableDeclarationExit { property });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_variable_assignment(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::VariableAssignment { expr });
        self.add_new_simple_node(n, false);
        // Edges from each assignment to catch/finally blocks: assignment is the only thing which can
        // downgrade smart casts, and exceptions can be thrown almost anywhere.
        let next_exit_level = if self.catch_nodes.last().is_some_and(|c| !c.is_empty()) || !self.finally_enter_nodes.is_empty() {
            self.level_of_next_exception_catching_graph()
        } else {
            0
        };
        if let Some(next_catch) = self.catch_nodes.last().filter(|c| !c.is_empty()).cloned() {
            let kind = if self.cfg.node(next_catch[0]).level > next_exit_level { EdgeKind::Forward } else { EdgeKind::DfgForward };
            for c in next_catch {
                self.add_edge(n, c, false, false, kind, EdgeLabel::NormalPath);
            }
        }
        if let Some(&f) = self.finally_enter_nodes.last() {
            let kind = if self.cfg.node(f).level > next_exit_level { EdgeKind::Forward } else { EdgeKind::DfgForward };
            self.add_edge(n, f, false, false, kind, EdgeLabel::UncaughtExceptionPath);
        }
        n
    }

    pub fn exit_throw_exception_node(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::ThrowException { expr });
        self.add_non_successfully_terminating_node(n);
        n
    }

    pub fn exit_check_not_null_call<H: DfaHost + ?Sized>(&mut self, host: &H, expr: ExprRef, call_completed: bool) -> LambdaExitLayer<NodeId> {
        let n = self.create(NodeKind::CheckNotNullCall { expr });
        let lambda_exit_nodes = self.unify_data_flow_from_postponed_lambdas(host, n, call_completed);
        if has_nothing_type(host, expr) {
            self.add_non_successfully_terminating_node(n);
        } else {
            self.add_new_simple_node(n, false);
        }
        LambdaExitLayer { value: n, lambda_exit_nodes }
    }

    // ----------------------------------- Fake expressions -----------------------------------

    /// Annotations and `contract { }` are resolved like calls but never evaluated: nodes go into a
    /// stub graph that is thrown away.
    pub fn enter_fake_expression(&mut self) -> NodeId {
        self.enter_graph(GraphOwner::None, "<compile-time expression graph>".into(), GraphKind::FakeCall, NodeKind::FakeExpressionTerminal, NodeKind::FakeExpressionTerminal)
    }

    pub fn exit_fake_expression(&mut self) {
        self.last_nodes.pop();
        let g = self.graphs.pop().unwrap();
        assert_eq!(self.cfg.graph(g).kind, GraphKind::FakeCall);
    }

    // ----------------------------------- Callable references -----------------------------------

    pub fn exit_callable_reference(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::CallableReference { expr });
        self.add_new_simple_node(n, false);
        n
    }

    pub fn exit_get_class_call(&mut self, expr: ExprRef) -> NodeId {
        let n = self.create(NodeKind::GetClassCall { expr });
        self.add_new_simple_node(n, false);
        n
    }

    // ----------------------------------- Init block -----------------------------------

    pub fn enter_init_block(&mut self, init: DeclKey) -> NodeId {
        let n = self.enter_graph(GraphOwner::Decl(init), "init block".into(), GraphKind::ClassInitializer, NodeKind::InitBlockEnter { init }, NodeKind::InitBlockExit { init });
        self.add_edge_if_local_class_member(init, n);
        n
    }

    pub fn exit_init_block(&mut self, init: DeclKey) -> (NodeId, GraphId) {
        let (n, g) = self.exit_graph();
        self.register_graph(init, g);
        (n, g)
    }

    // ----------------------------------- Safe calls -----------------------------------

    pub fn enter_safe_call(&mut self, expr: ExprRef) -> NodeId {
        let enter = self.create(NodeKind::EnterSafeCall { expr });
        let exit = self.create(NodeKind::ExitSafeCall { expr });
        self.exit_safe_call_nodes.push(exit);
        let last = self.last_nodes.pop().unwrap();
        if matches!(self.cfg.kind(last), NodeKind::ExitSafeCall { .. }) {
            // Only the non-null branch of the previous safe call can enter this one.
            let lp = *self.cfg.node(last).previous_nodes.last().unwrap();
            self.add_edge(lp, enter, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        } else {
            self.add_edge(last, enter, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        }
        match self.elvis_rhs_enter_nodes.last().copied() {
            // Can skip the null edge directly to elvis RHS.
            Some((rhs, lhs)) if lhs == expr => self.add_edge(last, rhs, true, false, EdgeKind::Forward, EdgeLabel::NormalPath),
            _ => self.add_edge(last, exit, true, false, EdgeKind::Forward, EdgeLabel::NormalPath),
        }
        self.last_nodes.push(enter);
        self.split_data_flow_for_postponed_lambdas(&[]);
        enter
    }

    pub fn exit_safe_call<H: DfaHost + ?Sized>(&mut self, host: &H) -> LambdaExitLayer<NodeId> {
        let exit = self.exit_safe_call_nodes.pop().unwrap();
        self.add_new_simple_node(exit, false);
        // Safe calls only have one user-specified branch, so if any lambdas were postponed, they still are.
        let lambda_exit_nodes = self.merge_data_flow_from_postponed_lambdas(host, exit, false);
        self.cfg.update_dead_status(exit);
        LambdaExitLayer { value: exit, lambda_exit_nodes }
    }

    // ----------------------------------- Elvis -----------------------------------

    pub fn enter_elvis(&mut self, expr: ExprRef, lhs: ExprRef) {
        let rhs = self.create(NodeKind::ElvisRhsEnter { expr });
        self.elvis_rhs_enter_nodes.push((rhs, lhs));
        self.split_data_flow_for_postponed_lambdas(&[]);
    }

    /// Returns (lhs exit, lhs is not null, rhs enter).
    pub fn exit_elvis_lhs<H: DfaHost + ?Sized>(&mut self, host: &H, expr: ExprRef, lhs: ExprRef) -> (NodeId, NodeId, NodeId) {
        let exit = self.create(NodeKind::ElvisExit { expr });
        self.exit_elvis_expression_nodes.push(exit);
        let lhs_exit = self.create(NodeKind::ElvisLhsExit { expr });
        self.pop_and_add_edge(lhs_exit, EdgeKind::Forward);
        let not_null = self.create(NodeKind::ElvisLhsIsNotNull { expr });
        let lhs_is_null = host.resolved_type(lhs).is_some_and(ktrs_sema::typesystem::type_utils::is_nullable_nothing);
        self.add_edge(lhs_exit, not_null, true, lhs_is_null, EdgeKind::Forward, EdgeLabel::NormalPath);
        self.add_edge(not_null, exit, false, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        let (rhs_enter, _) = self.elvis_rhs_enter_nodes.pop().unwrap();
        // Can only have a previous node if the LHS is a safe call.
        let propagate = self.cfg.node(rhs_enter).previous_nodes.is_empty();
        self.add_edge(lhs_exit, rhs_enter, propagate, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        self.last_nodes.push(rhs_enter);
        (lhs_exit, not_null, rhs_enter)
    }

    pub fn exit_elvis<H: DfaHost + ?Sized>(&mut self, host: &H, lhs_is_not_null: bool, call_completed: bool) -> LambdaExitLayer<NodeId> {
        let exit = self.exit_elvis_expression_nodes.pop().unwrap();
        let NodeKind::ElvisExit { expr } = *self.cfg.kind(exit) else { unreachable!() };
        let returns_nothing = call_completed && has_nothing_type(host, expr);
        if returns_nothing {
            self.add_non_successfully_terminating_node(exit);
        } else {
            self.add_new_simple_node(exit, lhs_is_not_null);
        }
        let lambda_exit_nodes = self.merge_data_flow_from_postponed_lambdas(host, exit, call_completed);
        if !returns_nothing {
            self.cfg.update_dead_status(exit);
        }
        LambdaExitLayer { value: exit, lambda_exit_nodes }
    }

    // -------------------------------------------------------------------------------------------

    pub fn reset(&mut self) {
        self.enter_to_local_classes_members.clear();
        self.postponed_lambda_exits.clear();
        self.last_nodes.clear();
    }

    // ----------------------------------- Edge utils -----------------------------------

    fn add_new_simple_node(&mut self, node: NodeId, is_dead: bool) {
        let last = self.last_nodes.pop().expect("no last node");
        self.add_edge(last, node, true, false, if is_dead { EdgeKind::DeadForward } else { EdgeKind::Forward }, EdgeLabel::NormalPath);
        self.last_nodes.push(node);
    }

    fn add_non_successfully_terminating_node(&mut self, node: NodeId) {
        self.pop_and_add_edge(node, EdgeKind::Forward);
        let stub = self.create(NodeKind::Stub);
        self.add_edge(node, stub, true, false, EdgeKind::Forward, EdgeLabel::NormalPath);
        self.last_nodes.push(stub);
    }

    fn pop_and_add_edge(&mut self, to: NodeId, preferred_kind: EdgeKind) {
        let last = self.last_nodes.pop().expect("no last node");
        self.add_edge(last, to, true, false, preferred_kind, EdgeLabel::NormalPath);
    }

    fn add_edge(&mut self, from: NodeId, to: NodeId, propagate_deadness: bool, is_dead: bool, preferred_kind: EdgeKind, label: EdgeLabel) {
        let kind = if is_dead || self.cfg.is_dead(from) || self.cfg.is_dead(to) { preferred_kind.to_dead() } else { preferred_kind };
        self.cfg.add_edge_raw(from, to, kind, propagate_deadness, label);
    }

    fn add_edge_to_sub_graph(&mut self, from: NodeId, to: NodeId) {
        let was_dead = self.cfg.is_dead(to);
        let is_dead = was_dead || self.cfg.is_dead(from);
        // Can only add control flow since data flow for every node that follows `to` has already been computed.
        self.cfg.add_edge_raw(from, to, if is_dead { EdgeKind::DeadForward } else { EdgeKind::CfgForward }, true, EdgeLabel::NormalPath);
        if is_dead && !was_dead {
            self.propagate_deadness_forward(to);
        }
    }

    fn add_back_edge(&mut self, from: NodeId, to: NodeId, is_dead: bool, label: EdgeLabel) {
        let kind = if is_dead || self.cfg.is_dead(from) || self.cfg.is_dead(to) { EdgeKind::DeadCfgBackward } else { EdgeKind::CfgBackward };
        self.cfg.add_edge_raw(from, to, kind, false, label);
    }

    /// Recursive upstream; an explicit stack keeps the same visiting order without deep recursion.
    fn propagate_deadness_forward(&mut self, node: NodeId) {
        if !self.cfg.is_dead(node) {
            return;
        }
        let mut stack: Vec<(Vec<NodeId>, usize, NodeId)> = vec![(self.cfg.node(node).following_nodes.to_vec(), 0, node)];
        while let Some((following, i, from)) = stack.last_mut() {
            let Some(&next) = following.get(*i) else {
                stack.pop();
                continue;
            };
            *i += 1;
            let from = *from;
            let kind = self.cfg.edge_to(from, next).kind;
            if self.cfg.kill_edge(from, next, false) && !kind.is_back() && kind.used_in_cfa() {
                self.cfg.update_dead_status(next);
                if self.cfg.is_dead(next) {
                    stack.push((self.cfg.node(next).following_nodes.to_vec(), 0, next));
                }
            }
        }
    }
}

fn pick_values(m: &IndexMap<DeclKey, NodeId, FxBuildHasher>, incoming: &[EdgeLabel]) -> Vec<NodeId> {
    m.values().copied().filter(|n| incoming.contains(&EdgeLabel::Node(*n))).collect()
}

/// `FirExpression.hasNothingType`.
fn has_nothing_type<H: DfaHost + ?Sized>(host: &H, e: ExprRef) -> bool {
    host.resolved_type(e).is_some_and(ktrs_sema::typesystem::type_utils::is_nothing)
}

fn has_regular_default_value<H: DfaHost + ?Sized>(host: &H, parameter: DeclKey) -> bool {
    matches!(&hir_decl(host.hir_file(), parameter).kind,
        DeclKind::ValueParameter(p) if p.default_value.is_some() && p.kind == hir::ValueParameterKind::Regular)
}

use ktrs_sema::hir::DeclId;

/// Is `d` a `FirControlFlowGraphOwner`?
fn is_graph_owner(d: &Decl) -> bool {
    matches!(
        d.kind,
        DeclKind::Function(_)
            | DeclKind::Constructor(_)
            | DeclKind::PropertyAccessor(_)
            | DeclKind::Property(_)
            | DeclKind::Field { .. }
            | DeclKind::AnonymousInitializer { .. }
            | DeclKind::Class(_)
            | DeclKind::AnonymousObject(_)
            | DeclKind::EnumEntry { .. }
            | DeclKind::ValueParameter(_)
            | DeclKind::AnonymousFunction(_)
    )
}

/// `memberShouldHaveGraph`.
pub(crate) fn member_should_have_graph(file: &hir::HirFile, body: Option<hir::BodyId>, d: &Decl) -> bool {
    match &d.kind {
        DeclKind::Property(p) => {
            p.initializer.is_some()
                || p.delegate.is_some()
                || p.backing_field.is_some_and(|bf| {
                    matches!(hir_decl(file, DeclKey { body, decl: bf }).kind, DeclKind::BackingField { is_default: false, .. })
                })
        }
        DeclKind::Field { .. } => true,
        _ => true,
    }
}

/// `isUsedInControlFlowGraphBuilderForClass`.
fn is_used_for_class(d: &Decl) -> bool {
    match &d.kind {
        DeclKind::Property(_) if d.modifiers.has(Modifiers::IN_COMPANION_BLOCK) => false,
        DeclKind::Property(_) | DeclKind::Field { .. } => true, // memberShouldHaveGraph is checked by the caller's iteration
        DeclKind::Constructor(_) | DeclKind::AnonymousInitializer { .. } => true,
        DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) => false,
        DeclKind::EnumEntry { .. } => false,
        _ => true,
    }
}

/// `isUsedInControlFlowGraphBuilderForStatic`.
fn is_used_for_static(d: &Decl) -> bool {
    match &d.kind {
        DeclKind::Property(_) => d.modifiers.has(Modifiers::IN_COMPANION_BLOCK),
        DeclKind::Class(_) => d.modifiers.has(Modifiers::COMPANION),
        DeclKind::EnumEntry { .. } => true,
        _ => false,
    }
}

/// `List<FirElement>.forEachGraphOwner`.
fn for_each_graph_owner(file: &hir::HirFile, body: Option<hir::BodyId>, members: &[DeclId], f: &mut dyn FnMut(DeclKey)) {
    for &m in members {
        let key = DeclKey { body, decl: m };
        let d = hir_decl(file, key);
        if is_graph_owner(d) && member_should_have_graph(file, body, d) {
            f(key);
        }
        if let DeclKind::Property(p) = &d.kind {
            if let Some(g) = p.getter {
                f(DeclKey { body, decl: g });
            }
            if let Some(s) = p.setter {
                f(DeclKey { body, decl: s });
            }
        }
    }
}

/// `delegatedConstructor?.isThis == true` (syntactic).
fn is_this_delegating(file: &hir::HirFile, ctor: DeclKey) -> bool {
    let DeclKind::Constructor(c) = &hir_decl(file, ctor).kind else { return false };
    let Some(code) = c.delegated_call else { return false };
    matches!(file.body(code.body).expr(code.root).kind, hir::ExprKind::DelegatedConstructorCall { is_this: true, .. })
}
