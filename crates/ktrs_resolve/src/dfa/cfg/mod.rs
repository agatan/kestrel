//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/cfg/CFGNode.kt,
//! ControlFlowGraph.kt, FirControlFlowGraphOwners.kt and ../FlowPath.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Nodes and graphs live in one arena (`Cfg`) per `DataFlowAnalyzerContext`; FIR references of
//! the nodes are `ExprRef`/`DeclKey`s. The upstream node class hierarchy is the `NodeKind` enum;
//! marker interfaces are predicates on it.

pub mod builder;
pub mod render;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::FileId;

use super::flow::PersistentFlow;
use super::host::{DeclKey, ExprRef};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct GraphId(pub u32);

/// `FirWhenBranch` of a `when` expression.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BranchRef {
    pub when_expr: ExprRef,
    pub index: u32,
}

/// `FirCatch` of a `try` expression.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CatchRef {
    pub try_expr: ExprRef,
    pub index: u32,
}

/// `FirLoop`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LoopRef {
    pub expr: ExprRef,
    pub is_do_while: bool,
}

/// `FirJump` kinds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JumpTarget {
    /// `FirReturnExpression`; `is_anonymous` when the target is a `FirAnonymousFunction`.
    Return { function: DeclKey, is_anonymous: bool },
    Continue(LoopRef),
    Break(LoopRef),
    /// Jump to an error target (no CFG edge).
    Error,
}

/// The FIR element a graph belongs to (`ControlFlowGraph.declaration`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GraphOwner {
    Decl(DeclKey),
    File(FileId),
    None,
}

/// `ControlFlowGraph.Kind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GraphKind {
    File,
    Static,
    Class,
    EnumEntry,
    Constructor,
    Function,
    Script,
    LocalFunction,
    AnonymousFunction,
    AnonymousFunctionCalledInPlace,
    PropertyInitializer,
    ClassInitializer,
    FieldInitializer,
    FakeCall,
    DefaultArgument,
}

/// `CFGNode` subclasses with their `fir`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum NodeKind {
    FunctionEnter { function: DeclKey },
    FunctionExit { function: DeclKey },
    LocalFunctionDeclaration { function: DeclKey },
    EnterValueParameter { parameter: DeclKey },
    EnterDefaultArguments { parameter: DeclKey },
    ExitDefaultArguments { parameter: DeclKey },
    ExitValueParameter { parameter: DeclKey },
    SplitPostponedLambdas { call: ExprRef, lambdas: Vec<DeclKey> },
    PostponedLambdaExit { expr: ExprRef, function: DeclKey },
    /// `fir` is the node the merge belongs to (its `fir`).
    MergePostponedLambdaExits { fir: Box<NodeKind> },
    AnonymousFunctionCapture { expr: ExprRef, function: DeclKey },
    AnonymousFunctionExpression { expr: ExprRef, function: DeclKey },
    FileEnter { file: FileId },
    FileExit { file: FileId },
    ClassEnter { class: DeclKey },
    ClassExit { class: DeclKey, is_anonymous_object: bool },
    StaticEnter { class: DeclKey },
    StaticExit { class: DeclKey },
    LocalClassExit { class: DeclKey },
    EnumEntryEnter { entry: DeclKey },
    EnumEntryExit { entry: DeclKey },
    AnonymousObjectEnter { class: DeclKey },
    AnonymousObjectExpressionExit { expr: ExprRef },
    PropertyInitializerEnter { property: DeclKey },
    PropertyInitializerExit { property: DeclKey },
    DelegateExpressionExit { expr: ExprRef },
    FieldInitializerEnter { field: DeclKey },
    FieldInitializerExit { field: DeclKey },
    InitBlockEnter { init: DeclKey },
    InitBlockExit { init: DeclKey },
    BlockEnter { block: ExprRef },
    BlockExit { block: ExprRef },
    WhenEnter { when_expr: ExprRef },
    WhenExit { when_expr: ExprRef },
    WhenBranchConditionEnter { branch: BranchRef, is_else: bool },
    WhenBranchConditionExit { branch: BranchRef },
    WhenBranchResultEnter { branch: BranchRef },
    WhenBranchResultExit { branch: BranchRef },
    WhenSyntheticElseBranch { when_expr: ExprRef },
    LoopEnter { loop_: LoopRef },
    LoopBlockEnter { loop_: LoopRef },
    LoopBlockExit { loop_: LoopRef },
    LoopConditionEnter { condition: ExprRef, loop_: LoopRef },
    LoopConditionExit { condition: ExprRef, loop_: LoopRef },
    LoopExit { loop_: LoopRef },
    TryExpressionEnter { try_expr: ExprRef },
    TryMainBlockEnter { try_expr: ExprRef },
    TryMainBlockExit { try_expr: ExprRef },
    CatchClauseEnter { catch: CatchRef },
    CatchClauseExit { catch: CatchRef },
    FinallyBlockEnter { try_expr: ExprRef },
    FinallyBlockExit { try_expr: ExprRef, enter: NodeId },
    TryExpressionExit { try_expr: ExprRef },
    BooleanOperatorEnter { expr: ExprRef, is_and: bool },
    BooleanOperatorExitLeftOperand { expr: ExprRef, is_and: bool },
    BooleanOperatorEnterRightOperand { expr: ExprRef, is_and: bool },
    BooleanOperatorExit { expr: ExprRef, is_and: bool, left_operand_node: NodeId, right_operand_node: NodeId },
    TypeOperatorCall { expr: ExprRef },
    ComparisonExpression { expr: ExprRef },
    EqualityOperatorCall { expr: ExprRef },
    Jump { expr: ExprRef, target: JumpTarget },
    LiteralExpression { expr: ExprRef },
    CheckNotNullCall { expr: ExprRef },
    QualifiedAccess { expr: ExprRef },
    ResolvedQualifier { expr: ExprRef },
    FunctionCallArgumentsEnter { call: ExprRef },
    FunctionCallArgumentsExit { call: ExprRef, explicit_receiver_exit_node: NodeId },
    FunctionCallEnter { call: ExprRef },
    FunctionCallExit { call: ExprRef },
    CallableReference { expr: ExprRef },
    GetClassCall { expr: ExprRef },
    DelegatedConstructorCall { expr: ExprRef },
    StringConcatenationCall { expr: ExprRef },
    ThrowException { expr: ExprRef },
    Stub,
    VariableDeclarationEnter { property: DeclKey },
    VariableDeclarationExit { property: DeclKey },
    VariableAssignment { expr: ExprRef },
    EnterSafeCall { expr: ExprRef },
    ExitSafeCall { expr: ExprRef },
    ElvisLhsExit { expr: ExprRef },
    ElvisLhsIsNotNull { expr: ExprRef },
    ElvisRhsEnter { expr: ExprRef },
    ElvisExit { expr: ExprRef },
    WhenSubjectExpressionExit { expr: ExprRef },
    FakeExpressionTerminal,
    SmartCastExpressionExit { expr: ExprRef },
}

impl NodeKind {
    /// `isUnion`.
    pub fn is_union(&self) -> bool {
        matches!(
            self,
            NodeKind::ClassExit { is_anonymous_object: true, .. }
                | NodeKind::DelegateExpressionExit { .. }
                | NodeKind::EqualityOperatorCall { .. }
                | NodeKind::CheckNotNullCall { .. }
                | NodeKind::FunctionCallExit { .. }
                | NodeKind::DelegatedConstructorCall { .. }
                | NodeKind::StringConcatenationCall { .. }
        )
    }

    /// `EnterNodeMarker` (includes `GraphEnterNodeMarker`).
    pub fn is_enter_node_marker(&self) -> bool {
        self.is_graph_enter_node_marker()
            || matches!(
                self,
                NodeKind::BlockEnter { .. }
                    | NodeKind::WhenEnter { .. }
                    | NodeKind::WhenBranchConditionEnter { .. }
                    | NodeKind::LoopEnter { .. }
                    | NodeKind::LoopBlockEnter { .. }
                    | NodeKind::LoopConditionEnter { .. }
                    | NodeKind::TryExpressionEnter { .. }
                    | NodeKind::TryMainBlockEnter { .. }
                    | NodeKind::CatchClauseEnter { .. }
                    | NodeKind::FinallyBlockEnter { .. }
                    | NodeKind::BooleanOperatorEnter { .. }
                    | NodeKind::FunctionCallArgumentsEnter { .. }
            )
    }

    /// `ExitNodeMarker` (includes `GraphExitNodeMarker`).
    pub fn is_exit_node_marker(&self) -> bool {
        self.is_graph_exit_node_marker()
            || matches!(
                self,
                NodeKind::BlockExit { .. }
                    | NodeKind::WhenExit { .. }
                    | NodeKind::WhenBranchConditionExit { .. }
                    | NodeKind::LoopBlockExit { .. }
                    | NodeKind::LoopConditionExit { .. }
                    | NodeKind::LoopExit { .. }
                    | NodeKind::TryMainBlockExit { .. }
                    | NodeKind::CatchClauseExit { .. }
                    | NodeKind::FinallyBlockExit { .. }
                    | NodeKind::TryExpressionExit { .. }
                    | NodeKind::BooleanOperatorExit { .. }
                    | NodeKind::FunctionCallArgumentsExit { .. }
            )
    }

    pub fn is_graph_enter_node_marker(&self) -> bool {
        matches!(
            self,
            NodeKind::FunctionEnter { .. }
                | NodeKind::EnterDefaultArguments { .. }
                | NodeKind::FileEnter { .. }
                | NodeKind::ClassEnter { .. }
                | NodeKind::StaticEnter { .. }
                | NodeKind::EnumEntryEnter { .. }
                | NodeKind::PropertyInitializerEnter { .. }
                | NodeKind::FieldInitializerEnter { .. }
                | NodeKind::InitBlockEnter { .. }
                | NodeKind::FakeExpressionTerminal
        )
    }

    pub fn is_graph_exit_node_marker(&self) -> bool {
        matches!(
            self,
            NodeKind::FunctionExit { .. }
                | NodeKind::ExitDefaultArguments { .. }
                | NodeKind::FileExit { .. }
                | NodeKind::ClassExit { .. }
                | NodeKind::StaticExit { .. }
                | NodeKind::EnumEntryExit { .. }
                | NodeKind::PropertyInitializerExit { .. }
                | NodeKind::FieldInitializerExit { .. }
                | NodeKind::InitBlockExit { .. }
                | NodeKind::FakeExpressionTerminal
        )
    }

    /// `AlwaysReachableNodeMarker` (enter/exit markers included).
    pub fn is_always_reachable(&self) -> bool {
        self.is_enter_node_marker()
            || self.is_exit_node_marker()
            || matches!(
                self,
                NodeKind::SplitPostponedLambdas { .. }
                    | NodeKind::PostponedLambdaExit { .. }
                    | NodeKind::MergePostponedLambdaExits { .. }
                    | NodeKind::WhenBranchResultEnter { .. }
                    | NodeKind::WhenBranchResultExit { .. }
                    | NodeKind::WhenSyntheticElseBranch { .. }
                    | NodeKind::BooleanOperatorExitLeftOperand { .. }
                    | NodeKind::BooleanOperatorEnterRightOperand { .. }
                    | NodeKind::FunctionCallExit { .. }
                    | NodeKind::Stub
                    | NodeKind::ExitSafeCall { .. }
                    | NodeKind::ElvisLhsExit { .. }
                    | NodeKind::ElvisLhsIsNotNull { .. }
                    | NodeKind::ElvisExit { .. }
            )
    }

    /// `MustBeReachableNodeMarker`.
    pub fn must_be_reachable(&self) -> bool {
        matches!(self, NodeKind::LoopEnter { .. } | NodeKind::LoopBlockEnter { .. } | NodeKind::TryExpressionEnter { .. })
    }

    /// `TailrecExitNodeMarker`.
    pub fn is_tailrec_exit(&self) -> bool {
        matches!(
            self,
            NodeKind::MergePostponedLambdaExits { .. }
                | NodeKind::BlockExit { .. }
                | NodeKind::WhenExit { .. }
                | NodeKind::WhenBranchResultExit { .. }
                | NodeKind::BooleanOperatorExit { .. }
                | NodeKind::Jump { .. }
                | NodeKind::ExitSafeCall { .. }
                | NodeKind::ElvisExit { .. }
        )
    }

    /// `node.fir` as a `FlowPath` element (only `try` expressions are used).
    pub fn try_expr(&self) -> Option<ExprRef> {
        match self {
            NodeKind::FinallyBlockEnter { try_expr } | NodeKind::FinallyBlockExit { try_expr, .. } => Some(*try_expr),
            _ => None,
        }
    }

    /// Is this node an `EdgeLabel` (`FunctionExitNode`, `LoopConditionEnterNode`, `LoopExitNode`)?
    pub fn is_edge_label(&self) -> bool {
        matches!(self, NodeKind::FunctionExit { .. } | NodeKind::LoopConditionEnter { .. } | NodeKind::LoopExit { .. })
    }
}

/// `EdgeLabel`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EdgeLabel {
    NormalPath,
    UncaughtExceptionPath,
    PostponedPath,
    CapturedByValue,
    /// A node acting as a label (return/continue/break target).
    Node(NodeId),
}

/// `EdgeKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EdgeKind {
    Forward,
    DfgForward,
    CfgForward,
    DeadForward,
    DeadDfgForward,
    DeadCfgForward,
    CfgBackward,
    DeadCfgBackward,
}

impl EdgeKind {
    pub fn used_in_dfa(self) -> bool {
        matches!(self, EdgeKind::Forward | EdgeKind::DfgForward)
    }
    pub fn used_in_dead_dfa(self) -> bool {
        matches!(self, EdgeKind::Forward | EdgeKind::DfgForward | EdgeKind::DeadForward | EdgeKind::DeadDfgForward)
    }
    pub fn used_in_cfa(self) -> bool {
        !matches!(self, EdgeKind::DfgForward | EdgeKind::DeadDfgForward)
    }
    pub fn is_back(self) -> bool {
        matches!(self, EdgeKind::CfgBackward | EdgeKind::DeadCfgBackward)
    }
    pub fn is_dead(self) -> bool {
        matches!(self, EdgeKind::DeadForward | EdgeKind::DeadDfgForward | EdgeKind::DeadCfgForward | EdgeKind::DeadCfgBackward)
    }
    pub fn to_dead(self) -> EdgeKind {
        match self {
            EdgeKind::Forward | EdgeKind::DeadForward => EdgeKind::DeadForward,
            EdgeKind::DfgForward | EdgeKind::DeadDfgForward => EdgeKind::DeadDfgForward,
            EdgeKind::CfgForward | EdgeKind::DeadCfgForward => EdgeKind::DeadCfgForward,
            EdgeKind::CfgBackward | EdgeKind::DeadCfgBackward => EdgeKind::DeadCfgBackward,
        }
    }
    /// `EdgeKind.forward(usedInCfa, usedInDfa)`.
    pub fn forward(used_in_cfa: bool, used_in_dfa: bool) -> Option<EdgeKind> {
        match (used_in_cfa, used_in_dfa) {
            (true, true) => Some(EdgeKind::Forward),
            (true, false) => Some(EdgeKind::CfgForward),
            (false, true) => Some(EdgeKind::DfgForward),
            (false, false) => None,
        }
    }
}

/// `Edge`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Edge {
    pub label: EdgeLabel,
    pub kind: EdgeKind,
}

impl Edge {
    pub const NORMAL_FORWARD: Edge = Edge { label: EdgeLabel::NormalPath, kind: EdgeKind::Forward };
}

/// `FlowPath`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FlowPath {
    Default,
    /// `CfgEdge(label, fir)`: `fir` is the `try` expression of the `finally` block.
    CfgEdge(EdgeLabel, ExprRef),
}

/// `CFGNode`.
pub struct CfgNode {
    pub kind: NodeKind,
    pub owner: GraphId,
    /// `id`: index within the owner graph.
    pub id: u32,
    pub level: u32,
    pub previous_nodes: SmallVec<[NodeId; 2]>,
    pub following_nodes: SmallVec<[NodeId; 2]>,
    incoming_edges: SmallVec<[(NodeId, Edge); 1]>,
    /// `_incomingEdges != null`.
    has_incoming_map: bool,
    is_dead: bool,
    flow: Option<PersistentFlow>,
    alternate_flows: Vec<(FlowPath, PersistentFlow)>,
    /// `explicitReceiverExitNode` of `FunctionCallArgumentsExitNode` (mutable upstream).
    pub explicit_receiver_exit_node: Option<NodeId>,
}

/// `ControlFlowGraph`.
pub struct ControlFlowGraph {
    pub declaration: GraphOwner,
    pub name: String,
    pub kind: GraphKind,
    pub node_count: u32,
    /// `nodes` (set by `complete`).
    pub nodes: Vec<NodeId>,
    pub enter_node: NodeId,
    pub exit_node: NodeId,
}

/// The node/graph arena with the `FirControlFlowGraphReference`s of declarations.
#[derive(Default)]
pub struct Cfg {
    pub nodes: Vec<CfgNode>,
    pub graphs: Vec<ControlFlowGraph>,
    /// `controlFlowGraphReference` of declarations.
    pub graph_refs: FxHashMap<DeclKey, GraphId>,
    /// Explicit `subGraphs` (`CFGNodeWithExplicitSubgraphs`).
    explicit_sub_graphs: FxHashMap<NodeId, Vec<GraphId>>,
}

const UNSET: NodeId = NodeId(u32::MAX);

impl Cfg {
    #[inline]
    pub fn node(&self, n: NodeId) -> &CfgNode {
        &self.nodes[n.0 as usize]
    }
    #[inline]
    fn node_mut(&mut self, n: NodeId) -> &mut CfgNode {
        &mut self.nodes[n.0 as usize]
    }
    #[inline]
    pub fn graph(&self, g: GraphId) -> &ControlFlowGraph {
        &self.graphs[g.0 as usize]
    }
    #[inline]
    pub fn kind(&self, n: NodeId) -> &NodeKind {
        &self.node(n).kind
    }

    pub(crate) fn new_graph(&mut self, declaration: GraphOwner, name: String, kind: GraphKind) -> GraphId {
        let id = GraphId(self.graphs.len() as u32);
        self.graphs.push(ControlFlowGraph { declaration, name, kind, node_count: 0, nodes: Vec::new(), enter_node: UNSET, exit_node: UNSET });
        id
    }

    pub(crate) fn set_enter_exit(&mut self, g: GraphId, enter: NodeId, exit: NodeId) {
        let graph = &mut self.graphs[g.0 as usize];
        graph.enter_node = enter;
        graph.exit_node = exit;
    }

    pub(crate) fn new_node(&mut self, owner: GraphId, kind: NodeKind, level: u32) -> NodeId {
        let graph = &mut self.graphs[owner.0 as usize];
        let id = graph.node_count;
        graph.node_count += 1;
        let is_dead = matches!(kind, NodeKind::Stub | NodeKind::FakeExpressionTerminal);
        let n = NodeId(self.nodes.len() as u32);
        self.nodes.push(CfgNode {
            kind,
            owner,
            id,
            level,
            previous_nodes: SmallVec::new(),
            following_nodes: SmallVec::new(),
            incoming_edges: SmallVec::new(),
            has_incoming_map: false,
            is_dead,
            flow: None,
            alternate_flows: Vec::new(),
            explicit_receiver_exit_node: None,
        });
        n
    }

    // ------------------------------------------------------------------ edges

    /// `CFGNode.addEdge`.
    pub(crate) fn add_edge_raw(&mut self, from: NodeId, to: NodeId, kind: EdgeKind, propagate_deadness: bool, label: EdgeLabel) {
        self.node_mut(from).following_nodes.push(to);
        self.node_mut(to).previous_nodes.push(from);
        if kind != EdgeKind::Forward || label != EdgeLabel::NormalPath {
            self.insert_incoming_edge(to, from, Edge { label, kind });
        }
        if propagate_deadness && kind.is_dead() && !kind.is_back() {
            self.node_mut(to).is_dead = true;
        }
    }

    fn insert_incoming_edge(&mut self, to: NodeId, from: NodeId, edge: Edge) {
        let node = self.node_mut(to);
        node.has_incoming_map = true;
        let edges = &mut node.incoming_edges;
        if let Some(e) = edges.iter_mut().find(|(n, _)| *n == from) {
            e.1 = edge;
        } else {
            edges.push((from, edge));
        }
    }

    /// `CFGNode.killEdge`.
    pub(crate) fn kill_edge(&mut self, from: NodeId, to: NodeId, propagate_deadness: bool) -> bool {
        let old = self.edge_from(to, from);
        if old.kind.is_dead() {
            return false;
        }
        self.insert_incoming_edge(to, from, Edge { label: old.label, kind: old.kind.to_dead() });
        if propagate_deadness {
            self.node_mut(to).is_dead = true;
        }
        true
    }

    /// `CFGNode.removeAllOutgoingEdges`.
    pub(crate) fn remove_all_outgoing_edges(&mut self, from: NodeId) {
        let following = std::mem::take(&mut self.node_mut(from).following_nodes);
        for to in following {
            let t = self.node_mut(to);
            if let Some(p) = t.previous_nodes.iter().position(|n| *n == from) {
                t.previous_nodes.remove(p);
            }
            t.incoming_edges.retain(|(n, _)| *n != from);
        }
    }

    /// `CFGNode.removeAllIncomingEdges`.
    pub(crate) fn remove_all_incoming_edges(&mut self, to: NodeId) {
        let previous = std::mem::take(&mut self.node_mut(to).previous_nodes);
        for from in previous {
            let f = self.node_mut(from);
            if let Some(p) = f.following_nodes.iter().position(|n| *n == to) {
                f.following_nodes.remove(p);
            }
        }
        self.node_mut(to).incoming_edges.clear();
    }

    /// `to.edgeFrom(from)`.
    pub fn edge_from(&self, to: NodeId, from: NodeId) -> Edge {
        self.node(to).incoming_edges.iter().find(|(n, _)| *n == from).map(|(_, e)| *e).unwrap_or(Edge::NORMAL_FORWARD)
    }

    /// `from.edgeTo(to)`.
    #[inline]
    pub fn edge_to(&self, from: NodeId, to: NodeId) -> Edge {
        self.edge_from(to, from)
    }

    // ------------------------------------------------------------------ node state

    #[inline]
    pub fn is_dead(&self, n: NodeId) -> bool {
        self.node(n).is_dead
    }

    #[inline]
    pub fn is_union(&self, n: NodeId) -> bool {
        self.node(n).kind.is_union()
    }

    /// `updateDeadStatus`.
    pub(crate) fn update_dead_status(&mut self, n: NodeId) {
        let node = self.node(n);
        let dead = if node.kind.is_union() {
            node.incoming_edges.iter().any(|(_, e)| e.kind.is_dead())
        } else {
            node.has_incoming_map
                && node.incoming_edges.len() == node.previous_nodes.len()
                && node.incoming_edges.iter().all(|(_, e)| e.kind.is_dead() || !e.kind.used_in_cfa())
        };
        self.node_mut(n).is_dead = dead;
    }

    /// `usedInDfa(edge)` of node `n`.
    #[inline]
    pub fn used_in_dfa(&self, n: NodeId, edge: Edge) -> bool {
        if self.is_dead(n) {
            edge.kind.used_in_dead_dfa()
        } else {
            edge.kind.used_in_dfa()
        }
    }

    /// `previousLiveNodes`.
    pub fn previous_live_nodes(&self, n: NodeId) -> Vec<NodeId> {
        let node = self.node(n);
        if node.is_dead {
            node.previous_nodes.to_vec()
        } else {
            node.previous_nodes.iter().copied().filter(|p| !self.is_dead(*p)).collect()
        }
    }

    /// Resolves `StubNode`'s delegation of flows to its first previous node.
    fn flow_owner(&self, mut n: NodeId) -> NodeId {
        while let NodeKind::Stub = self.node(n).kind {
            n = self.node(n).previous_nodes[0];
        }
        n
    }

    /// `flowInitialized`.
    pub fn flow_initialized(&self, n: NodeId) -> bool {
        self.node(self.flow_owner(n)).flow.is_some()
    }

    /// `flow`.
    pub fn flow(&self, n: NodeId) -> &PersistentFlow {
        let owner = self.flow_owner(n);
        self.node(owner).flow.as_ref().unwrap_or_else(|| panic!("flow for {:?} not initialized - traversing nodes in wrong order?", self.node(n).kind))
    }

    pub(crate) fn set_flow(&mut self, n: NodeId, flow: PersistentFlow) {
        assert!(!matches!(self.node(n).kind, NodeKind::Stub), "can't set flow for stub node");
        let node = self.node_mut(n);
        assert!(node.flow.is_none(), "reassigning flow for {:?}", node.kind);
        node.flow = Some(flow);
    }

    /// `alternateFlowPaths`.
    pub fn alternate_flow_paths(&self, n: NodeId) -> Vec<FlowPath> {
        self.node(self.flow_owner(n)).alternate_flows.iter().map(|(p, _)| *p).collect()
    }

    /// `getAlternateFlow`.
    pub fn alternate_flow(&self, n: NodeId, path: FlowPath) -> Option<&PersistentFlow> {
        self.node(self.flow_owner(n)).alternate_flows.iter().find(|(p, _)| *p == path).map(|(_, f)| f)
    }

    pub(crate) fn add_alternate_flow(&mut self, n: NodeId, path: FlowPath, flow: PersistentFlow) {
        assert!(path != FlowPath::Default, "cannot add default flow path as alternate");
        let owner = self.flow_owner(n);
        assert!(self.alternate_flow(owner, path).is_none(), "reassigning {:?} flow", path);
        self.node_mut(owner).alternate_flows.push((path, flow));
    }

    // ------------------------------------------------------------------ graphs

    /// `subGraphs` of a node (`CFGNodeWithSubgraphs`).
    /// `ControlFlowGraph.allNodes()` of `UnreachableCodeChecker`: the nodes of `root` and of its
    /// subgraphs, recursively.
    pub fn all_nodes(&self, root: GraphId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut seen = rustc_hash::FxHashSet::default();
        let mut stack = vec![root];
        while let Some(g) = stack.pop() {
            if !seen.insert(g) {
                continue;
            }
            for &n in &self.graph(g).nodes {
                out.push(n);
                stack.extend(self.sub_graphs(n));
            }
        }
        out
    }

    pub fn sub_graphs(&self, n: NodeId) -> Vec<GraphId> {
        if let Some(g) = self.explicit_sub_graphs.get(&n) {
            return g.clone();
        }
        match &self.node(n).kind {
            NodeKind::LocalFunctionDeclaration { function: d }
            | NodeKind::EnterValueParameter { parameter: d }
            | NodeKind::LocalClassExit { class: d }
            | NodeKind::AnonymousObjectEnter { class: d }
            | NodeKind::VariableDeclarationEnter { property: d }
            | NodeKind::AnonymousFunctionExpression { function: d, .. } => self.graph_refs.get(d).copied().into_iter().collect(),
            NodeKind::SplitPostponedLambdas { lambdas, .. } => lambdas.iter().filter_map(|l| self.graph_refs.get(l).copied()).collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn set_explicit_sub_graphs(&mut self, n: NodeId, graphs: Vec<GraphId>) {
        self.explicit_sub_graphs.insert(n, graphs);
    }

    /// `isSubGraph`.
    pub fn is_sub_graph(&self, g: GraphId) -> bool {
        !self.node(self.graph(g).enter_node).previous_nodes.is_empty()
    }

    /// `ControlFlowGraph.complete`.
    pub(crate) fn complete(&mut self, g: GraphId) {
        let nodes = self.order_nodes(g, true);
        self.graphs[g.0 as usize].nodes = nodes;
    }

    /// `ControlFlowGraph.orderNodes` (BFS order).
    pub fn order_nodes(&self, g: GraphId, is_complete: bool) -> Vec<NodeId> {
        let graph = self.graph(g);
        let mut result = Vec::with_capacity(graph.node_count as usize);
        result.push(graph.enter_node);
        let mut countdowns = vec![0u32; graph.node_count as usize];
        let mut i = 0;
        while i < result.len() {
            let node = result[i];
            i += 1;
            for &next in &self.node(node).following_nodes {
                let next_node = self.node(next);
                if next_node.owner != g {
                    // Assume nodes in this graph can be ordered in isolation.
                } else if next_node.previous_nodes.len() == 1 {
                    result.push(next);
                } else if !self.edge_to(node, next).kind.is_back() {
                    let c = countdowns[next_node.id as usize];
                    let remaining = if c == 0 { self.previous_node_count(next) } else { c } - 1;
                    if remaining == 0 {
                        result.push(next);
                    }
                    countdowns[next_node.id as usize] = remaining;
                }
            }
        }
        if is_complete {
            // `assert` (disabled in kotlinc): e.g. the exit of an exhaustive `when` without branches.
            debug_assert_eq!(result.len(), graph.node_count as usize, "some nodes are not reachable or form loops in control flow graph {}", graph.name);
        }
        result
    }

    fn previous_node_count(&self, n: NodeId) -> u32 {
        let node = self.node(n);
        node.previous_nodes.iter().filter(|p| self.node(**p).owner == node.owner && !self.edge_from(n, **p).kind.is_back()).count() as u32
    }
}
