package dfa

// Port of CFGNode.kt, ControlFlowGraph.kt, FirControlFlowGraphOwners.kt and FlowPath.kt
// (compiler/fir/semantics.api .../resolve/dfa) of kotlinc 2.4.21 (Kotlin project, Apache License
// 2.0), via crates/kestrel_resolve/src/dfa/cfg/mod.rs.
//
// Nodes and graphs live in one arena (Cfg) per data flow analyzer; FIR references of nodes are
// ExprRefs/DeclKeys. The upstream node class hierarchy is NodeKind; marker interfaces are
// predicates on it.

import (
	"fmt"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

// NodeId is a node of the arena; GraphId a graph.
type (
	NodeId  uint32
	GraphId uint32
)

const unsetNode = ^NodeId(0)

// BranchRef is a FirWhenBranch of a when expression; CatchRef a FirCatch of a try.
type (
	BranchRef struct {
		When  ExprRef
		Index uint32
	}
	CatchRef struct {
		Try   ExprRef
		Index uint32
	}
)

// LoopRef is a FirLoop.
type LoopRef struct {
	Expr      ExprRef
	IsDoWhile bool
}

// JumpKind is the kind of a FirJump target.
type JumpKind uint8

const (
	// JumpReturn is FirReturnExpression (Function; IsAnonymous when the target is an anonymous
	// function).
	JumpReturn JumpKind = iota
	JumpContinue
	JumpBreak
	// JumpError is a jump to an error target (no CFG edge).
	JumpError
)

type JumpTarget struct {
	Kind        JumpKind
	Function    DeclKey
	IsAnonymous bool
	Loop        LoopRef
}

// GraphOwnerKind: the FIR element a graph belongs to (ControlFlowGraph.declaration).
type GraphOwnerKind uint8

const (
	OwnerNone GraphOwnerKind = iota
	OwnerDecl
	OwnerFile
)

type GraphOwner struct {
	Kind GraphOwnerKind
	Decl DeclKey
	File sema.FileId
}

// GraphKind is ControlFlowGraph.Kind.
type GraphKind uint8

const (
	GraphFile GraphKind = iota
	GraphStatic
	GraphClass
	GraphEnumEntry
	GraphConstructor
	GraphFunction
	GraphScript
	GraphLocalFunction
	GraphAnonymousFunction
	GraphAnonymousFunctionCalledInPlace
	GraphPropertyInitializer
	GraphClassInitializer
	GraphFieldInitializer
	GraphFakeCall
	GraphDefaultArgument
)

// NodeKind is the CFGNode subclass.
type NodeKind uint8

const (
	NFunctionEnter NodeKind = iota // Decl
	NFunctionExit
	NLocalFunctionDeclaration
	NEnterValueParameter
	NEnterDefaultArguments
	NExitDefaultArguments
	NExitValueParameter
	NSplitPostponedLambdas       // Expr (call), Lambdas
	NPostponedLambdaExit         // Expr, Decl
	NMergePostponedLambdaExits   // (the merge of the node it follows)
	NAnonymousFunctionCapture    // Expr, Decl
	NAnonymousFunctionExpression // Expr, Decl
	NFileEnter                   // File
	NFileExit
	NClassEnter // Decl
	NClassExit  // Decl, Flag: is anonymous object
	NStaticEnter
	NStaticExit
	NLocalClassExit
	NEnumEntryEnter
	NEnumEntryExit
	NAnonymousObjectEnter
	NAnonymousObjectExpressionExit // Expr
	NPropertyInitializerEnter      // Decl
	NPropertyInitializerExit
	NDelegateExpressionExit // Expr
	NFieldInitializerEnter  // Decl
	NFieldInitializerExit
	NInitBlockEnter
	NInitBlockExit
	NBlockEnter // Expr
	NBlockExit
	NWhenEnter
	NWhenExit
	NWhenBranchConditionEnter // Expr (when), Index, Flag: is else
	NWhenBranchConditionExit  // Expr (when), Index
	NWhenBranchResultEnter
	NWhenBranchResultExit
	NWhenSyntheticElseBranch // Expr
	NLoopEnter               // Loop
	NLoopBlockEnter
	NLoopBlockExit
	NLoopConditionEnter // Expr (condition), Loop
	NLoopConditionExit
	NLoopExit           // Loop
	NTryExpressionEnter // Expr
	NTryMainBlockEnter
	NTryMainBlockExit
	NCatchClauseEnter // Expr (try), Index
	NCatchClauseExit
	NFinallyBlockEnter // Expr
	NFinallyBlockExit  // Expr, Left: the enter node
	NTryExpressionExit
	NBooleanOperatorEnter // Expr, Flag: is and
	NBooleanOperatorExitLeftOperand
	NBooleanOperatorEnterRightOperand
	NBooleanOperatorExit // Expr, Flag, Left/Right operand nodes
	NTypeOperatorCall    // Expr
	NComparisonExpression
	NEqualityOperatorCall
	NJump // Expr, Target
	NLiteralExpression
	NCheckNotNullCall
	NQualifiedAccess
	NResolvedQualifier
	NFunctionCallArgumentsEnter
	NFunctionCallArgumentsExit
	NFunctionCallEnter
	NFunctionCallExit
	NCallableReference
	NGetClassCall
	NDelegatedConstructorCall
	NStringConcatenationCall
	NThrowException
	NStub
	NVariableDeclarationEnter // Decl
	NVariableDeclarationExit
	NVariableAssignment // Expr
	NEnterSafeCall
	NExitSafeCall
	NElvisLhsExit
	NElvisLhsIsNotNull
	NElvisRhsEnter
	NElvisExit
	NWhenSubjectExpressionExit
	NFakeExpressionTerminal
	NSmartCastExpressionExit
)

// Node is a CFGNode's kind with its fir.
type Node struct {
	Kind        NodeKind
	Flag        bool
	Index       uint32
	Expr        ExprRef
	Decl        DeclKey
	File        sema.FileId
	Loop        LoopRef
	Left, Right NodeId
}

func (n *Node) Branch() BranchRef { return BranchRef{n.Expr, n.Index} }
func (n *Node) Catch() CatchRef   { return CatchRef{n.Expr, n.Index} }

func exprNode(k NodeKind, e ExprRef) Node { return Node{Kind: k, Expr: e} }
func declNode(k NodeKind, d DeclKey) Node { return Node{Kind: k, Decl: d} }
func loopNode(k NodeKind, l LoopRef) Node { return Node{Kind: k, Loop: l} }

// IsUnion is isUnion.
func (n *Node) IsUnion() bool {
	switch n.Kind {
	case NClassExit:
		return n.Flag
	case NDelegateExpressionExit, NEqualityOperatorCall, NCheckNotNullCall, NFunctionCallExit, NDelegatedConstructorCall, NStringConcatenationCall:
		return true
	}
	return false
}

// IsEnterNodeMarker is EnterNodeMarker (GraphEnterNodeMarker included).
func (n *Node) IsEnterNodeMarker() bool {
	switch n.Kind {
	case NBlockEnter, NWhenEnter, NWhenBranchConditionEnter, NLoopEnter, NLoopBlockEnter, NLoopConditionEnter, NTryExpressionEnter,
		NTryMainBlockEnter, NCatchClauseEnter, NFinallyBlockEnter, NBooleanOperatorEnter, NFunctionCallArgumentsEnter:
		return true
	}
	return n.IsGraphEnterNodeMarker()
}

// IsExitNodeMarker is ExitNodeMarker (GraphExitNodeMarker included).
func (n *Node) IsExitNodeMarker() bool {
	switch n.Kind {
	case NBlockExit, NWhenExit, NWhenBranchConditionExit, NLoopBlockExit, NLoopConditionExit, NLoopExit, NTryMainBlockExit,
		NCatchClauseExit, NFinallyBlockExit, NTryExpressionExit, NBooleanOperatorExit, NFunctionCallArgumentsExit:
		return true
	}
	return n.IsGraphExitNodeMarker()
}

func (n *Node) IsGraphEnterNodeMarker() bool {
	switch n.Kind {
	case NFunctionEnter, NEnterDefaultArguments, NFileEnter, NClassEnter, NStaticEnter, NEnumEntryEnter, NPropertyInitializerEnter,
		NFieldInitializerEnter, NInitBlockEnter, NFakeExpressionTerminal:
		return true
	}
	return false
}

func (n *Node) IsGraphExitNodeMarker() bool {
	switch n.Kind {
	case NFunctionExit, NExitDefaultArguments, NFileExit, NClassExit, NStaticExit, NEnumEntryExit, NPropertyInitializerExit,
		NFieldInitializerExit, NInitBlockExit, NFakeExpressionTerminal:
		return true
	}
	return false
}

// IsAlwaysReachable is AlwaysReachableNodeMarker (enter/exit markers included).
func (n *Node) IsAlwaysReachable() bool {
	switch n.Kind {
	case NSplitPostponedLambdas, NPostponedLambdaExit, NMergePostponedLambdaExits, NWhenBranchResultEnter, NWhenBranchResultExit,
		NWhenSyntheticElseBranch, NBooleanOperatorExitLeftOperand, NBooleanOperatorEnterRightOperand, NFunctionCallExit, NStub,
		NExitSafeCall, NElvisLhsExit, NElvisLhsIsNotNull, NElvisExit:
		return true
	}
	return n.IsEnterNodeMarker() || n.IsExitNodeMarker()
}

// MustBeReachable is MustBeReachableNodeMarker.
func (n *Node) MustBeReachable() bool {
	return n.Kind == NLoopEnter || n.Kind == NLoopBlockEnter || n.Kind == NTryExpressionEnter
}

// IsTailrecExit is TailrecExitNodeMarker.
func (n *Node) IsTailrecExit() bool {
	switch n.Kind {
	case NMergePostponedLambdaExits, NBlockExit, NWhenExit, NWhenBranchResultExit, NBooleanOperatorExit, NJump, NExitSafeCall, NElvisExit:
		return true
	}
	return false
}

// TryExpr is node.fir as a FlowPath element (only try expressions are used).
func (n *Node) TryExpr() (ExprRef, bool) {
	if n.Kind == NFinallyBlockEnter || n.Kind == NFinallyBlockExit {
		return n.Expr, true
	}
	return 0, false
}

// IsEdgeLabel: FunctionExitNode, LoopConditionEnterNode and LoopExitNode are EdgeLabels.
func (n *Node) IsEdgeLabel() bool {
	return n.Kind == NFunctionExit || n.Kind == NLoopConditionEnter || n.Kind == NLoopExit
}

// EdgeLabelKind is EdgeLabel.
type EdgeLabelKind uint8

const (
	NormalPath EdgeLabelKind = iota
	UncaughtExceptionPath
	PostponedPath
	CapturedByValue
	// LabelNode is a node acting as a label (return/continue/break target).
	LabelNode
)

type EdgeLabel struct {
	Kind EdgeLabelKind
	Node NodeId
}

var (
	labelNormal    = EdgeLabel{Kind: NormalPath}
	labelUncaught  = EdgeLabel{Kind: UncaughtExceptionPath}
	labelPostponed = EdgeLabel{Kind: PostponedPath}
)

func nodeLabel(n NodeId) EdgeLabel { return EdgeLabel{Kind: LabelNode, Node: n} }

// EdgeKind is EdgeKind.
type EdgeKind uint8

const (
	Forward EdgeKind = iota
	DfgForward
	CfgForward
	DeadForward
	DeadDfgForward
	DeadCfgForward
	CfgBackward
	DeadCfgBackward
)

func (k EdgeKind) UsedInDfa() bool { return k == Forward || k == DfgForward }
func (k EdgeKind) UsedInDeadDfa() bool {
	return k == Forward || k == DfgForward || k == DeadForward || k == DeadDfgForward
}
func (k EdgeKind) UsedInCfa() bool { return k != DfgForward && k != DeadDfgForward }
func (k EdgeKind) IsBack() bool    { return k == CfgBackward || k == DeadCfgBackward }
func (k EdgeKind) IsDead() bool {
	return k == DeadForward || k == DeadDfgForward || k == DeadCfgForward || k == DeadCfgBackward
}

func (k EdgeKind) ToDead() EdgeKind {
	switch k {
	case Forward, DeadForward:
		return DeadForward
	case DfgForward, DeadDfgForward:
		return DeadDfgForward
	case CfgForward, DeadCfgForward:
		return DeadCfgForward
	}
	return DeadCfgBackward
}

// forwardEdgeKind is EdgeKind.forward(usedInCfa, usedInDfa).
func forwardEdgeKind(usedInCfa, usedInDfa bool) (EdgeKind, bool) {
	switch {
	case usedInCfa && usedInDfa:
		return Forward, true
	case usedInCfa:
		return CfgForward, true
	case usedInDfa:
		return DfgForward, true
	}
	return 0, false
}

type Edge struct {
	Label EdgeLabel
	Kind  EdgeKind
}

var normalForward = Edge{labelNormal, Forward}

// FlowPath is FlowPath: Default or CfgEdge(label, fir) where fir is the try expression of the
// finally block.
type FlowPath struct {
	IsCfgEdge bool
	Label     EdgeLabel
	Fir       ExprRef
}

type incomingEdge struct {
	from NodeId
	edge Edge
}

type alternateFlow struct {
	path FlowPath
	flow *PersistentFlow
}

// CfgNode is CFGNode.
type CfgNode struct {
	Node  Node
	Owner GraphId
	// Id is the index within the owner graph.
	Id             uint32
	Level          uint32
	PreviousNodes  []NodeId
	FollowingNodes []NodeId
	incomingEdges  []incomingEdge
	// hasIncomingMap is _incomingEdges != null.
	hasIncomingMap bool
	isDead         bool
	flow           *PersistentFlow
}

// ControlFlowGraph is ControlFlowGraph.
type ControlFlowGraph struct {
	Declaration GraphOwner
	Name        string
	Kind        GraphKind
	NodeCount   uint32
	// Nodes are set by complete.
	Nodes     []NodeId
	EnterNode NodeId
	ExitNode  NodeId
}

// Cfg is the node/graph arena with the controlFlowGraphReferences of declarations.
type Cfg struct {
	Nodes     []CfgNode
	Graphs    []ControlFlowGraph
	GraphRefs map[DeclKey]GraphId
	// explicitSubGraphs are CFGNodeWithExplicitSubgraphs.
	explicitSubGraphs map[NodeId][]GraphId
	// The fields only a few nodes have, out of CfgNode (a node was 240 bytes with them; every
	// map is nil until its first entry):
	// lambdas are the anonymous functions of NSplitPostponedLambdas nodes.
	lambdas map[NodeId][]DeclKey
	// jumpTargets are the targets of NJump nodes.
	jumpTargets map[NodeId]JumpTarget
	// alternateFlows are the alternate flows of flow owners (finally paths).
	alternateFlows map[NodeId][]alternateFlow
	// incomingIndex maps a previous node to its position in a node's incomingEdges once the
	// node has many labeled incoming edges (absent: scan; a finally block entered by many jumps
	// would make every edge lookup linear).
	incomingIndex map[NodeId]map[NodeId]int32
	// explicitReceiverExit is ExplicitReceiverExitNode of FunctionCallArgumentsExitNode
	// (mutable upstream).
	explicitReceiverExit map[NodeId]NodeId
}

func setSide[V any](m *map[NodeId]V, n NodeId, v V) {
	if *m == nil {
		*m = map[NodeId]V{}
	}
	(*m)[n] = v
}

// Lambdas are the anonymous functions of a NSplitPostponedLambdas node.
func (c *Cfg) Lambdas(n NodeId) []DeclKey { return c.lambdas[n] }

// JumpTarget is the target of a NJump node.
func (c *Cfg) JumpTarget(n NodeId) JumpTarget { return c.jumpTargets[n] }

// ExplicitReceiverExitNode is explicitReceiverExitNode of a FunctionCallArgumentsExitNode
// (unset: none).
func (c *Cfg) ExplicitReceiverExitNode(n NodeId) NodeId {
	if r, ok := c.explicitReceiverExit[n]; ok {
		return r
	}
	return unsetNode
}

// SetExplicitReceiverExitNode sets explicitReceiverExitNode of a FunctionCallArgumentsExitNode.
func (c *Cfg) SetExplicitReceiverExitNode(n, receiverExit NodeId) {
	setSide(&c.explicitReceiverExit, n, receiverExit)
}

func (c *Cfg) N(n NodeId) *CfgNode               { return &c.Nodes[n] }
func (c *Cfg) Graph(g GraphId) *ControlFlowGraph { return &c.Graphs[g] }
func (c *Cfg) Kind(n NodeId) *Node               { return &c.Nodes[n].Node }

func (c *Cfg) GraphRef(d DeclKey) (GraphId, bool) {
	g, ok := c.GraphRefs[d]
	return g, ok
}

func (c *Cfg) newGraph(declaration GraphOwner, name string, kind GraphKind) GraphId {
	id := GraphId(len(c.Graphs))
	c.Graphs = append(c.Graphs, ControlFlowGraph{Declaration: declaration, Name: name, Kind: kind, EnterNode: unsetNode, ExitNode: unsetNode})
	return id
}

func (c *Cfg) setEnterExit(g GraphId, enter, exit NodeId) {
	c.Graphs[g].EnterNode, c.Graphs[g].ExitNode = enter, exit
}

func (c *Cfg) newNode(owner GraphId, kind Node, level uint32) NodeId {
	graph := &c.Graphs[owner]
	id := graph.NodeCount
	graph.NodeCount++
	n := NodeId(len(c.Nodes))
	node := CfgNode{Node: kind, Owner: owner, Id: id, Level: level,
		isDead: kind.Kind == NStub || kind.Kind == NFakeExpressionTerminal}
	if len(c.Nodes) < cap(c.Nodes) {
		// A slot of a recycled array: keep the capacity of its edge lists (see releaseNodes).
		c.Nodes = c.Nodes[:n+1]
		slot := &c.Nodes[n]
		node.PreviousNodes, node.FollowingNodes, node.incomingEdges = slot.PreviousNodes[:0], slot.FollowingNodes[:0], slot.incomingEdges[:0]
		*slot = node
	} else {
		c.Nodes = append(c.Nodes, node)
	}
	return n
}

// nodeArrays recycles the node arrays of finished graphs: a cold check builds a graph per
// file and per on-demand declaration, and growing each node array (and each node's edge lists)
// from nothing was the largest allocation site of the body phase.
var nodeArrays sync.Pool // *[]CfgNode

// takeNodes is an empty node array, recycled when one is available.
func takeNodes() []CfgNode {
	if p, ok := nodeArrays.Get().(*[]CfgNode); ok {
		return (*p)[:0]
	}
	return nil
}

// releaseNodes recycles nodes: the edge lists (pointer-free) keep their capacity, everything
// that references other memory is dropped so that the pool retains no flows or lambdas. Only
// the used slots are reset: the node array only grows (newNode), so the slots past its length
// are fresh or were reset when the array was released before (a pooled array of a large graph
// is not walked whole for each small one).
func releaseNodes(nodes []CfgNode) {
	if cap(nodes) == 0 {
		return
	}
	for i := range nodes {
		n := &nodes[i]
		*n = CfgNode{PreviousNodes: n.PreviousNodes[:0], FollowingNodes: n.FollowingNodes[:0], incomingEdges: n.incomingEdges[:0]}
	}
	nodes = nodes[:0]
	nodeArrays.Put(&nodes)
}

// ------------------------------------------------------------------ edges

// addEdgeRaw is CFGNode.addEdge.
func (c *Cfg) addEdgeRaw(from, to NodeId, kind EdgeKind, propagateDeadness bool, label EdgeLabel) {
	c.Nodes[from].FollowingNodes = append(c.Nodes[from].FollowingNodes, to)
	c.Nodes[to].PreviousNodes = append(c.Nodes[to].PreviousNodes, from)
	if kind != Forward || label != labelNormal {
		c.insertIncomingEdge(to, from, Edge{label, kind})
	}
	if propagateDeadness && kind.IsDead() && !kind.IsBack() {
		c.Nodes[to].isDead = true
	}
}

const incomingIndexThreshold = 16

// incomingEdgeIndex is the position of the labeled edge from from in to's incoming edges (-1:
// none).
func (c *Cfg) incomingEdgeIndex(to, from NodeId) int {
	node := &c.Nodes[to]
	if index := c.incomingIndex[to]; index != nil {
		if i, ok := index[from]; ok {
			return int(i)
		}
		return -1
	}
	for i := range node.incomingEdges {
		if node.incomingEdges[i].from == from {
			return i
		}
	}
	return -1
}

func (c *Cfg) insertIncomingEdge(to, from NodeId, e Edge) {
	node := &c.Nodes[to]
	node.hasIncomingMap = true
	if i := c.incomingEdgeIndex(to, from); i >= 0 {
		node.incomingEdges[i].edge = e
		return
	}
	node.incomingEdges = append(node.incomingEdges, incomingEdge{from, e})
	switch index := c.incomingIndex[to]; {
	case index != nil:
		index[from] = int32(len(node.incomingEdges) - 1)
	case len(node.incomingEdges) > incomingIndexThreshold:
		index = make(map[NodeId]int32, 2*len(node.incomingEdges))
		for i, x := range node.incomingEdges {
			index[x.from] = int32(i)
		}
		setSide(&c.incomingIndex, to, index)
	}
}

// killEdge is CFGNode.killEdge.
func (c *Cfg) killEdge(from, to NodeId, propagateDeadness bool) bool {
	old := c.EdgeFrom(to, from)
	if old.Kind.IsDead() {
		return false
	}
	c.insertIncomingEdge(to, from, Edge{old.Label, old.Kind.ToDead()})
	if propagateDeadness {
		c.Nodes[to].isDead = true
	}
	return true
}

func removeFirst(s []NodeId, x NodeId) []NodeId {
	for i, n := range s {
		if n == x {
			return append(s[:i], s[i+1:]...)
		}
	}
	return s
}

// removeAllOutgoingEdges is CFGNode.removeAllOutgoingEdges.
func (c *Cfg) removeAllOutgoingEdges(from NodeId) {
	following := c.Nodes[from].FollowingNodes
	c.Nodes[from].FollowingNodes = nil
	for _, to := range following {
		t := &c.Nodes[to]
		t.PreviousNodes = removeFirst(t.PreviousNodes, from)
		out := t.incomingEdges[:0]
		for _, e := range t.incomingEdges {
			if e.from != from {
				out = append(out, e)
			}
		}
		t.incomingEdges = out
		delete(c.incomingIndex, to)
	}
}

// removeAllIncomingEdges is CFGNode.removeAllIncomingEdges.
func (c *Cfg) removeAllIncomingEdges(to NodeId) {
	previous := c.Nodes[to].PreviousNodes
	c.Nodes[to].PreviousNodes = nil
	for _, from := range previous {
		c.Nodes[from].FollowingNodes = removeFirst(c.Nodes[from].FollowingNodes, to)
	}
	c.Nodes[to].incomingEdges = c.Nodes[to].incomingEdges[:0]
	delete(c.incomingIndex, to)
}

// EdgeFrom is to.edgeFrom(from).
func (c *Cfg) EdgeFrom(to, from NodeId) Edge {
	if i := c.incomingEdgeIndex(to, from); i >= 0 {
		return c.Nodes[to].incomingEdges[i].edge
	}
	return normalForward
}

// EdgeTo is from.edgeTo(to).
func (c *Cfg) EdgeTo(from, to NodeId) Edge { return c.EdgeFrom(to, from) }

// ------------------------------------------------------------------ node state

func (c *Cfg) IsDead(n NodeId) bool  { return c.Nodes[n].isDead }
func (c *Cfg) IsUnion(n NodeId) bool { return c.Nodes[n].Node.IsUnion() }

// updateDeadStatus is updateDeadStatus.
func (c *Cfg) updateDeadStatus(n NodeId) {
	node := &c.Nodes[n]
	var dead bool
	if node.Node.IsUnion() {
		for _, e := range node.incomingEdges {
			if e.edge.Kind.IsDead() {
				dead = true
				break
			}
		}
	} else if node.hasIncomingMap && len(node.incomingEdges) == len(node.PreviousNodes) {
		dead = true
		for _, e := range node.incomingEdges {
			if !e.edge.Kind.IsDead() && e.edge.Kind.UsedInCfa() {
				dead = false
				break
			}
		}
	}
	node.isDead = dead
}

// UsedInDfa is usedInDfa(edge) of node n.
func (c *Cfg) UsedInDfa(n NodeId, e Edge) bool {
	if c.IsDead(n) {
		return e.Kind.UsedInDeadDfa()
	}
	return e.Kind.UsedInDfa()
}

// PreviousLiveNodes is previousLiveNodes.
func (c *Cfg) PreviousLiveNodes(n NodeId) []NodeId {
	node := &c.Nodes[n]
	if node.isDead {
		return node.PreviousNodes
	}
	var out []NodeId
	for _, p := range node.PreviousNodes {
		if !c.IsDead(p) {
			out = append(out, p)
		}
	}
	return out
}

// flowOwner resolves StubNode's delegation of flows to its first previous node.
func (c *Cfg) flowOwner(n NodeId) NodeId {
	for c.Nodes[n].Node.Kind == NStub {
		n = c.Nodes[n].PreviousNodes[0]
	}
	return n
}

// FlowInitialized is flowInitialized.
func (c *Cfg) FlowInitialized(n NodeId) bool { return c.Nodes[c.flowOwner(n)].flow != nil }

// Flow is flow.
func (c *Cfg) Flow(n NodeId) *PersistentFlow {
	f := c.Nodes[c.flowOwner(n)].flow
	if f == nil {
		panic(fmt.Sprintf("dfa: flow for %v not initialized - traversing nodes in wrong order?", c.Nodes[n].Node.Kind))
	}
	return f
}

func (c *Cfg) setFlow(n NodeId, f *PersistentFlow) {
	node := &c.Nodes[n]
	if node.Node.Kind == NStub {
		panic("dfa: can't set flow for stub node")
	}
	if node.flow != nil {
		panic(fmt.Sprintf("dfa: reassigning flow for %v", node.Node.Kind))
	}
	node.flow = f
}

// AlternateFlowPaths is alternateFlowPaths.
func (c *Cfg) AlternateFlowPaths(n NodeId) []FlowPath {
	flows := c.alternateFlows[c.flowOwner(n)]
	out := make([]FlowPath, len(flows))
	for i, f := range flows {
		out[i] = f.path
	}
	return out
}

// AlternateFlow is getAlternateFlow.
func (c *Cfg) AlternateFlow(n NodeId, path FlowPath) *PersistentFlow {
	for _, f := range c.alternateFlows[c.flowOwner(n)] {
		if f.path == path {
			return f.flow
		}
	}
	return nil
}

func (c *Cfg) addAlternateFlow(n NodeId, path FlowPath, f *PersistentFlow) {
	if !path.IsCfgEdge {
		panic("dfa: cannot add default flow path as alternate")
	}
	owner := c.flowOwner(n)
	if c.AlternateFlow(owner, path) != nil {
		panic(fmt.Sprintf("dfa: reassigning %v flow", path))
	}
	setSide(&c.alternateFlows, owner, append(c.alternateFlows[owner], alternateFlow{path, f}))
}

// ------------------------------------------------------------------ graphs

// AllNodes is ControlFlowGraph.allNodes() of UnreachableCodeChecker: the nodes of root and of
// its subgraphs, recursively.
func (c *Cfg) AllNodes(root GraphId) []NodeId {
	var out []NodeId
	seen := map[GraphId]bool{}
	stack := []GraphId{root}
	for len(stack) > 0 {
		g := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if seen[g] {
			continue
		}
		seen[g] = true
		for _, n := range c.Graphs[g].Nodes {
			out = append(out, n)
			stack = append(stack, c.SubGraphs(n)...)
		}
	}
	return out
}

// SubGraphs are subGraphs of a node (CFGNodeWithSubgraphs).
func (c *Cfg) SubGraphs(n NodeId) []GraphId {
	if g, ok := c.explicitSubGraphs[n]; ok {
		return g
	}
	node := &c.Nodes[n].Node
	switch node.Kind {
	case NLocalFunctionDeclaration, NEnterValueParameter, NLocalClassExit, NAnonymousObjectEnter, NVariableDeclarationEnter, NAnonymousFunctionExpression:
		if g, ok := c.GraphRefs[node.Decl]; ok {
			return []GraphId{g}
		}
	case NSplitPostponedLambdas:
		var out []GraphId
		for _, l := range c.lambdas[n] {
			if g, ok := c.GraphRefs[l]; ok {
				out = append(out, g)
			}
		}
		return out
	}
	return nil
}

func (c *Cfg) setExplicitSubGraphs(n NodeId, graphs []GraphId) {
	if c.explicitSubGraphs == nil {
		c.explicitSubGraphs = map[NodeId][]GraphId{}
	}
	c.explicitSubGraphs[n] = graphs
}

// IsSubGraph is isSubGraph.
func (c *Cfg) IsSubGraph(g GraphId) bool {
	return len(c.Nodes[c.Graphs[g].EnterNode].PreviousNodes) > 0
}

// complete is ControlFlowGraph.complete.
func (c *Cfg) complete(g GraphId) { c.Graphs[g].Nodes = c.OrderNodes(g) }

// OrderNodes is ControlFlowGraph.orderNodes (BFS order). Upstream asserts (disabled in kotlinc)
// that all nodes are ordered: e.g. the exit of an exhaustive when without branches is not.
func (c *Cfg) OrderNodes(g GraphId) []NodeId {
	graph := &c.Graphs[g]
	result := make([]NodeId, 0, graph.NodeCount)
	result = append(result, graph.EnterNode)
	countdowns := make([]uint32, graph.NodeCount)
	for i := 0; i < len(result); i++ {
		node := result[i]
		for _, next := range c.Nodes[node].FollowingNodes {
			nextNode := &c.Nodes[next]
			switch {
			case nextNode.Owner != g:
				// Assume nodes in this graph can be ordered in isolation.
			case len(nextNode.PreviousNodes) == 1:
				result = append(result, next)
			case !c.EdgeTo(node, next).Kind.IsBack():
				cd := countdowns[nextNode.Id]
				if cd == 0 {
					cd = c.previousNodeCount(next)
				}
				cd--
				if cd == 0 {
					result = append(result, next)
				}
				countdowns[nextNode.Id] = cd
			}
		}
	}
	return result
}

func (c *Cfg) previousNodeCount(n NodeId) uint32 {
	node := &c.Nodes[n]
	var count uint32
	for _, p := range node.PreviousNodes {
		if c.Nodes[p].Owner == node.Owner && !c.EdgeFrom(n, p).Kind.IsBack() {
			count++
		}
	}
	return count
}
