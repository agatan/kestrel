package dfa

// Port of ControlFlowGraphBuilder.kt and ControlFlowGraphNodeBuilder.kt
// (compiler/fir/resolve .../resolve/dfa/cfg) of kotlinc 2.4.21 (Kotlin project, Apache License
// 2.0), via crates/kestrel_resolve/src/dfa/cfg/builder.rs.
//
// FIR facts the builder reads from elements are method parameters (passed by body resolution,
// e.g. isProperlyExhaustive, booleanLiteralValue of conditions) or read from the HIR of
// declarations and the Host.
//
// Not ported: scripts, code fragments, snapshots (Analysis API only) and
// updateCollectionLiteralNodes (ExprRefs stay valid when a collection literal is resolved).

import (
	"fmt"
	"slices"
	"sort"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ReturnedExpressionKind is the kind of the returned expression of
// FirAnonymousFunctionReturnExpressionInfo.
type ReturnedExpressionKind uint8

const (
	ReturnedExpr ReturnedExpressionKind = iota
	// ReturnedUnit is buildUnitExpression { source = last statement or block } (Expr: the block).
	ReturnedUnit
	// ReturnedStub is FirStub (Nothing-returning stub).
	ReturnedStub
)

// AnonymousFunctionReturnExpressionInfo is FirAnonymousFunctionReturnExpressionInfo;
// ContainingStatement is the FirReturnExpression for explicit returns, the FirBlock for the
// last statement of a lambda.
type AnonymousFunctionReturnExpressionInfo struct {
	Kind                ReturnedExpressionKind
	Expr                ExprRef
	IsExplicit          bool
	ContainingStatement ExprRef
}

// CfgExitClassResult is CfgExitClassResult (StaticGraph unsetGraph when none).
type CfgExitClassResult struct {
	MemberGraph GraphId
	StaticGraph GraphId
	HasStatic   bool
}

type lambdaExit struct {
	node NodeId
	kind EdgeKind
}

// postponedLambdas is PostponedLambdas.
type postponedLambdas struct {
	lambdas    []DeclKey
	exits      []lambdaExit
	mergeNodes []NodeId
}

func (p *postponedLambdas) addLambdas(l []DeclKey) {
	for _, x := range l {
		if !slices.Contains(p.lambdas, x) {
			p.lambdas = append(p.lambdas, x)
		}
	}
}

// orderedNodes is an insertion ordered small map to nodes (IndexMap).
type orderedNodes[K comparable] struct {
	keys  []K
	nodes []NodeId
}

func (m *orderedNodes[K]) get(k K) (NodeId, bool) {
	for i, x := range m.keys {
		if x == k {
			return m.nodes[i], true
		}
	}
	return 0, false
}

func (m *orderedNodes[K]) insert(k K, n NodeId) {
	for i, x := range m.keys {
		if x == k {
			m.nodes[i] = n
			return
		}
	}
	m.keys = append(m.keys, k)
	m.nodes = append(m.nodes, n)
}

func (m *orderedNodes[K]) remove(k K) (NodeId, bool) {
	for i, x := range m.keys {
		if x == k {
			n := m.nodes[i]
			m.keys = slices.Delete(m.keys, i, i+1)
			m.nodes = slices.Delete(m.nodes, i, i+1)
			return n, true
		}
	}
	return 0, false
}

// pick are the values that are labels of the incoming edges.
func (m *orderedNodes[K]) pick(incoming []EdgeLabel) []NodeId {
	var out []NodeId
	for _, n := range m.nodes {
		if slices.Contains(incoming, nodeLabel(n)) {
			out = append(out, n)
		}
	}
	return out
}

type edgeSource struct {
	node NodeId
	kind EdgeKind
}

type postponedFunctionNodes struct{ split, exit NodeId } // exit unsetNode: none

type pendingCall struct {
	node NodeId
	call ExprRef
}

// ControlFlowGraphBuilder is ControlFlowGraphBuilder.
type ControlFlowGraphBuilder struct {
	Cfg                             Cfg
	graphs                          []GraphId
	lastNodes                       []NodeId
	exitTargetsForReturn            orderedNodes[DeclKey]
	enterToLocalClassesMembers      map[DeclKey]edgeSource
	nonDirectJumps                  map[NodeId][]NodeId
	argumentListSplitNodes          []NodeId // unsetNode: none
	postponedAnonymousFunctionNodes map[DeclKey]postponedFunctionNodes
	anonymousFunctionCaptureNodes   map[DeclKey]NodeId
	postponedLambdaExits            []postponedLambdas
	loopConditionEnterNodes         orderedNodes[ExprRef]
	loopExitNodes                   orderedNodes[ExprRef]
	whenExitNodes                   []NodeId
	tryExitNodes                    []NodeId
	tryHasFinally                   []bool
	catchNodes                      [][]NodeId
	catchBlocksInProgress           []NodeId
	finallyEnterNodes               []NodeId
	finallyBlocksInProgress         []NodeId
	finallyBlocksInProgressSet      map[ExprRef]struct{}
	exitFunctionCallArgumentsNodes  []NodeId // unsetNode: none
	exitSafeCallNodes               []NodeId
	exitElvisExpressionNodes        []NodeId
	// elvisRhsEnterNodes: (rhs enter node, elvis lhs expression).
	elvisRhsEnterNodes []struct {
		rhs NodeId
		lhs ExprRef
	}
	equalityOperatorCallLhsExitNodes []NodeId
	notCompletedFunctionCalls        [][]pendingCall
}

func NewControlFlowGraphBuilder() *ControlFlowGraphBuilder {
	return &ControlFlowGraphBuilder{
		Cfg:                             Cfg{Nodes: takeNodes(), GraphRefs: map[DeclKey]GraphId{}},
		enterToLocalClassesMembers:      map[DeclKey]edgeSource{},
		nonDirectJumps:                  map[NodeId][]NodeId{},
		postponedAnonymousFunctionNodes: map[DeclKey]postponedFunctionNodes{},
		anonymousFunctionCaptureNodes:   map[DeclKey]NodeId{},
		finallyBlocksInProgressSet:      map[ExprRef]struct{}{},
	}
}

func (b *ControlFlowGraphBuilder) IsTopLevel() bool {
	return len(b.graphs) == 0 || b.Cfg.Graph(b.graphs[len(b.graphs)-1]).Kind == GraphFile
}

func (b *ControlFlowGraphBuilder) CurrentGraph() GraphId {
	if len(b.graphs) == 0 {
		panic("dfa: no current graph")
	}
	return b.graphs[len(b.graphs)-1]
}

func (b *ControlFlowGraphBuilder) bodyBuildingMode() bool {
	return len(b.graphs) > 0 && b.Cfg.Graph(b.CurrentGraph()).Kind != GraphClass
}

// LevelCounter is levelCounter: try expressions increase the level to tell which nodes are
// inside.
func (b *ControlFlowGraphBuilder) LevelCounter() uint32 {
	return uint32(len(b.graphs) + len(b.tryExitNodes))
}

func (b *ControlFlowGraphBuilder) LastNode() NodeId {
	if len(b.lastNodes) == 0 {
		panic("dfa: no last node")
	}
	return b.lastNodes[len(b.lastNodes)-1]
}

func (b *ControlFlowGraphBuilder) LastNodeOrNull() (NodeId, bool) {
	if len(b.lastNodes) == 0 {
		return 0, false
	}
	return b.lastNodes[len(b.lastNodes)-1], true
}

func (b *ControlFlowGraphBuilder) popLast() NodeId {
	n := b.LastNode()
	b.lastNodes = b.lastNodes[:len(b.lastNodes)-1]
	return n
}

func (b *ControlFlowGraphBuilder) create(kind Node) NodeId {
	return b.Cfg.newNode(b.CurrentGraph(), kind, b.LevelCounter())
}

func (b *ControlFlowGraphBuilder) createSimple(kind Node) NodeId {
	n := b.create(kind)
	b.addNewSimpleNode(n, false)
	return n
}

// ----------------------------------- Public API -----------------------------------

func (b *ControlFlowGraphBuilder) WithinFinallyBlock(try ExprRef) bool {
	_, ok := b.finallyBlocksInProgressSet[try]
	return ok
}

// ReturnExpressionsOfAnonymousFunction is returnExpressionsOfAnonymousFunction (false when the
// function has no graph yet).
func (b *ControlFlowGraphBuilder) ReturnExpressionsOfAnonymousFunction(h Host, function DeclKey) ([]AnonymousFunctionReturnExpressionInfo, bool) {
	graph, ok := b.Cfg.GraphRefs[function]
	if !ok {
		return nil, false
	}
	exitNode := b.Cfg.Graph(graph).ExitNode
	isLambda, hasSingleExpressionBody := true, false
	if f, ok := HirDecl(h.HirFile(), function).Kind.(*hir.AnonymousFunctionDecl); ok {
		isLambda, hasSingleExpressionBody = f.IsLambda, f.HasExpressionBody
	}
	returnExpression := func(n NodeId) (AnonymousFunctionReturnExpressionInfo, bool) {
		node := b.Cfg.Kind(n)
		switch node.Kind {
		case NBlockExit:
			block := node.Expr
			if isLambda {
				// lambda@{ x } -> x ; lambda@{ class C } -> Unit-returning stub
				last := h.AnonymousFunctionLastStatement(function)
				switch last.Kind {
				case LastExplicitReturnToSelf:
					// Skip last return statement: it would add a Nothing constraint on the
					// return type.
					return AnonymousFunctionReturnExpressionInfo{}, false
				case LastExpression:
					return AnonymousFunctionReturnExpressionInfo{Kind: ReturnedExpr, Expr: last.Expr, ContainingStatement: block}, true
				}
				return AnonymousFunctionReturnExpressionInfo{Kind: ReturnedUnit, Expr: block, ContainingStatement: block}, true
			}
			if hasSingleExpressionBody {
				return AnonymousFunctionReturnExpressionInfo{}, false
			}
			for _, p := range b.Cfg.N(n).PreviousNodes {
				if b.Cfg.Kind(p).Kind != NStub {
					return AnonymousFunctionReturnExpressionInfo{}, false
				}
			}
			// fun() { throw } or fun() { returnsNothing() } -> Nothing-returning stub
			return AnonymousFunctionReturnExpressionInfo{Kind: ReturnedStub, ContainingStatement: block}, true
		case NJump:
			// lambda@{ return@lambda x } -> x
			if target := b.Cfg.JumpTarget(n); target.Kind == JumpReturn && target.Function == function {
				if r, ok := h.ReturnResult(node.Expr); ok {
					return AnonymousFunctionReturnExpressionInfo{Kind: ReturnedExpr, Expr: r, IsExplicit: true, ContainingStatement: node.Expr}, true
				}
			}
		}
		return AnonymousFunctionReturnExpressionInfo{}, false
	}
	var result []AnonymousFunctionReturnExpressionInfo
	push := func(x AnonymousFunctionReturnExpressionInfo) {
		if !slices.Contains(result, x) {
			result = append(result, x)
		}
	}
	for _, p := range b.Cfg.N(exitNode).PreviousNodes {
		e := b.Cfg.EdgeFrom(exitNode, p)
		if e.Kind.UsedInCfa() && e.Label == labelNormal {
			if x, ok := returnExpression(p); ok {
				push(x)
			}
		}
	}
	for _, j := range b.nonDirectJumps[exitNode] {
		if x, ok := returnExpression(j); ok {
			push(x)
		}
	}
	return result, true
}

// ----------------------------------- Utils -----------------------------------

func (b *ControlFlowGraphBuilder) enterGraph(owner GraphOwner, name string, kind GraphKind, enter, exit Node) NodeId {
	g := b.Cfg.newGraph(owner, name, kind)
	b.graphs = append(b.graphs, g)
	enterNode := b.create(enter)
	exitNode := b.create(exit)
	b.Cfg.setEnterExit(g, enterNode, exitNode)
	b.lastNodes = append(b.lastNodes, enterNode)
	return enterNode
}

func (b *ControlFlowGraphBuilder) popGraph() GraphId {
	g := b.CurrentGraph()
	b.graphs = b.graphs[:len(b.graphs)-1]
	b.Cfg.complete(g)
	return g
}

func (b *ControlFlowGraphBuilder) exitGraph() (NodeId, GraphId) {
	g := b.CurrentGraph()
	b.graphs = b.graphs[:len(b.graphs)-1]
	exitNode := b.Cfg.Graph(g).ExitNode
	b.popAndAddEdge(exitNode, Forward)
	if len(b.Cfg.N(exitNode).PreviousNodes) > 1 {
		b.Cfg.updateDeadStatus(exitNode)
	}
	b.Cfg.complete(g)
	return exitNode, g
}

func (b *ControlFlowGraphBuilder) registerGraph(d DeclKey, g GraphId) { b.Cfg.GraphRefs[d] = g }

func declOwner(d DeclKey) GraphOwner { return GraphOwner{Kind: OwnerDecl, Decl: d} }

// ----------------------------------- Regular function -----------------------------------

// EnterFunction is enterFunction (named functions, accessors, constructors): (local function
// node or unsetNode, enter node).
func (b *ControlFlowGraphBuilder) EnterFunction(h Host, function DeclKey) (NodeId, NodeId) {
	decl := HirDecl(h.HirFile(), function)
	var name string
	isLocalNamed, isConstructor := false, false
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		// status.visibility == Visibilities.Local: the HIR of members of local classes is local
		// too (a member resolved on demand is entered inside another body).
		name = decl.Name.String()
		local := k.IsLocal
		if local {
			if s, ok := h.LocalPropertySymbol(function); ok {
				if st, ok := s.Data().Status.Get(); ok && st.Visibility != sema.LocalVisibility {
					local = false
				}
			}
		}
		isLocalNamed = local
	case *hir.AccessorDecl:
		name = "<setter>"
		if k.IsGetter {
			name = "<getter>"
		}
	case *hir.ConstructorDecl:
		name, isConstructor = "<init>", true
	default:
		panic(fmt.Sprintf("dfa: unknown function: %T", decl.Kind))
	}
	localFunctionNode := unsetNode
	if isLocalNamed && b.bodyBuildingMode() {
		localFunctionNode = b.createSimple(declNode(NLocalFunctionDeclaration, function))
	}
	kind := GraphFunction
	if localFunctionNode != unsetNode {
		kind = GraphLocalFunction
	} else if isConstructor {
		kind = GraphConstructor
	}
	enter := b.enterGraph(declOwner(function), name, kind, declNode(NFunctionEnter, function), declNode(NFunctionExit, function))
	exit := b.Cfg.Graph(b.CurrentGraph()).ExitNode
	b.exitTargetsForReturn.insert(function, exit)
	if localFunctionNode != unsetNode {
		b.addEdge(localFunctionNode, enter, true, false, Forward, labelNormal)
		// Local functions can be called repeatedly.
		b.addBackEdge(exit, enter, false, labelNormal)
	} else {
		b.addEdgeIfLocalClassMember(function, enter)
	}
	return localFunctionNode, enter
}

func (b *ControlFlowGraphBuilder) ExitFunction(function DeclKey) (NodeId, GraphId) {
	b.exitTargetsForReturn.remove(function)
	n, g := b.exitGraph()
	b.registerGraph(function, g)
	return n, g
}

// ----------------------------------- Anonymous function -----------------------------------

// EnterAnonymousFunctionExpression is enterAnonymousFunctionExpression: (expression node if not
// an argument, capture node); unsetNode for none.
func (b *ControlFlowGraphBuilder) EnterAnonymousFunctionExpression(expr ExprRef, function DeclKey) (NodeId, NodeId) {
	nodes, ok := b.postponedAnonymousFunctionNodes[function]
	if !ok {
		n := b.createSimple(Node{Kind: NAnonymousFunctionExpression, Expr: expr, Decl: function})
		// Not in an argument list, won't be called in-place, don't need an exit node.
		b.postponedAnonymousFunctionNodes[function] = postponedFunctionNodes{n, unsetNode}
		return n, unsetNode
	}
	capture := b.createSimple(Node{Kind: NAnonymousFunctionCapture, Expr: expr, Decl: function})
	b.anonymousFunctionCaptureNodes[function] = capture
	exitNode := b.create(Node{Kind: NPostponedLambdaExit, Expr: expr, Decl: function})
	// An edge right now to enforce ordering; marked as dead later if needed.
	b.addEdge(nodes.split, exitNode, true, false, Forward, labelNormal)
	b.postponedAnonymousFunctionNodes[function] = postponedFunctionNodes{nodes.split, exitNode}
	top := b.topPostponed()
	top.exits = append(top.exits, lambdaExit{exitNode, Forward})
	return unsetNode, capture
}

func (b *ControlFlowGraphBuilder) topPostponed() *postponedLambdas {
	if len(b.postponedLambdaExits) == 0 {
		panic("dfa: no postponed lambda level")
	}
	return &b.postponedLambdaExits[len(b.postponedLambdaExits)-1]
}

func (b *ControlFlowGraphBuilder) EnterAnonymousFunction(h Host, function DeclKey) NodeId {
	kind := GraphAnonymousFunction
	if isInPlace(h.InvocationKind(function)) {
		kind = GraphAnonymousFunctionCalledInPlace
	}
	enter := b.enterGraph(declOwner(function), "<anonymous>", kind, declNode(NFunctionEnter, function), declNode(NFunctionExit, function))
	exit := b.Cfg.Graph(b.CurrentGraph()).ExitNode
	b.exitTargetsForReturn.insert(function, exit)
	if capture, ok := b.anonymousFunctionCaptureNodes[function]; ok {
		b.addEdge(capture, enter, true, false, CfgForward, EdgeLabel{Kind: CapturedByValue})
	}
	nodes, ok := b.postponedAnonymousFunctionNodes[function]
	if !ok {
		panic("dfa: anonymous function entered before its expression")
	}
	b.addEdge(nodes.split, enter, true, false, Forward, labelNormal)
	return enter
}

func (b *ControlFlowGraphBuilder) exitPostponedLambda(h Host, function DeclKey) NodeId {
	nodes, ok := b.postponedAnonymousFunctionNodes[function]
	if !ok {
		panic("dfa: postponed lambda")
	}
	delete(b.postponedAnonymousFunctionNodes, function)
	splitNode, postponedExit := nodes.split, nodes.exit
	if postponedExit == unsetNode {
		panic("dfa: postponed exit node for lambda was not found")
	}
	graph, ok := b.Cfg.GraphRefs[function]
	if !ok {
		panic("dfa: control flow graph for anonymous function must be present")
	}
	graphEnter, graphExit := b.Cfg.Graph(graph).EnterNode, b.Cfg.Graph(graph).ExitNode

	// Lambdas not called in-place behave as if called never, but with extra invalidation of
	// smart casts.
	kind, hasKind := h.InvocationKind(function)
	isDefinitelyVisited := hasKind && kind.IsDefinitelyVisited()
	if isDefinitelyVisited || b.Cfg.IsDead(splitNode) {
		b.Cfg.killEdge(splitNode, postponedExit, !isDefinitelyVisited)
	}
	if hasKind {
		if kind.CanBeVisited() {
			b.addEdge(graphExit, postponedExit, isDefinitelyVisited, false, Forward, labelNormal)
			if kind.CanBeRevisited() {
				b.addBackEdge(postponedExit, splitNode, false, labelNormal)
			}
		}
	} else {
		// Non-in-place lambdas could be invoked repeatedly.
		b.addBackEdge(graphExit, graphEnter, false, labelNormal)
	}
	// Lambdas called inline do not capture any variables.
	if capture, ok := b.anonymousFunctionCaptureNodes[function]; ok {
		delete(b.anonymousFunctionCaptureNodes, function)
		if s := h.InlineStatus(function); s == Inline || s == CrossInline {
			b.Cfg.killEdge(capture, graphEnter, false)
		}
	}
	b.propagateDeadnessForward(postponedExit)
	return postponedExit
}

func (b *ControlFlowGraphBuilder) splitDataFlowForPostponedLambdas(lambdas []DeclKey) {
	b.postponedLambdaExits = append(b.postponedLambdaExits, postponedLambdas{lambdas: slices.Clone(lambdas)})
}

func (b *ControlFlowGraphBuilder) popPostponed() postponedLambdas {
	current := *b.topPostponed()
	b.postponedLambdaExits = b.postponedLambdaExits[:len(b.postponedLambdaExits)-1]
	if len(current.exits) == 0 && len(current.lambdas) != 0 {
		panic("dfa: expected no lambdas for empty exits list")
	}
	return current
}

// jumpDataFlowFromPostponedLambdas is jumpDataFlowFromPostponedLambdas.
func (b *ControlFlowGraphBuilder) jumpDataFlowFromPostponedLambdas(function DeclKey) {
	current := b.popPostponed()
	if len(current.exits) == 0 {
		return
	}
	for i := len(b.postponedLambdaExits) - 1; i >= 0; i-- {
		next := &b.postponedLambdaExits[i]
		if slices.Contains(next.lambdas, function) {
			next.addLambdas(current.lambdas)
			next.exits = append(next.exits, current.exits...)
			next.mergeNodes = append(next.mergeNodes, current.mergeNodes...)
			break
		}
	}
}

func (b *ControlFlowGraphBuilder) exitPostponedLambdas(h Host, current *postponedLambdas) []NodeId {
	result := make([]NodeId, 0, len(current.lambdas)+len(current.mergeNodes))
	for _, l := range current.lambdas {
		result = append(result, b.exitPostponedLambda(h, l))
	}
	return result
}

func (b *ControlFlowGraphBuilder) unifyDataFlowFromPostponedLambdas(h Host, node NodeId, callCompleted bool) []NodeId {
	current := b.popPostponed()
	if len(current.exits) == 0 {
		return nil
	}
	if !callCompleted && len(b.postponedLambdaExits) > 0 {
		// Call is incomplete, don't pass data flow from lambdas inside it to lambdas in the
		// outer call.
		for _, e := range current.exits {
			if e.kind.UsedInCfa() {
				b.addEdge(e.node, node, true, false, CfgForward, labelNormal)
			}
		}
		next := b.topPostponed()
		for _, e := range current.exits {
			next.exits = append(next.exits, lambdaExit{e.node, DfgForward})
		}
		next.addLambdas(current.lambdas)
		next.mergeNodes = append(next.mergeNodes, current.mergeNodes...)
		return nil
	}
	result := b.exitPostponedLambdas(h, &current)
	for _, e := range current.exits {
		// Do not add data flow edges from non-terminating lambdas.
		if e.kind.UsedInCfa() || !b.Cfg.IsDead(e.node) {
			b.addEdge(e.node, node, true, false, e.kind, labelPostponed)
		}
	}
	return append(result, current.mergeNodes...)
}

func (b *ControlFlowGraphBuilder) mergeDataFlowFromPostponedLambdas(h Host, node NodeId, callCompleted bool) []NodeId {
	current := b.popPostponed()
	if len(current.exits) == 0 {
		return nil
	}
	if !callCompleted && len(b.postponedLambdaExits) > 0 {
		b.Cfg.updateDeadStatus(node)
		merge := b.create(Node{Kind: NMergePostponedLambdaExits})
		b.addEdge(node, merge, true, false, Forward, labelNormal) // copy liveness from node
		for _, e := range current.exits {
			if e.kind.UsedInCfa() {
				b.addEdge(e.node, node, false, false, CfgForward, labelNormal)
			}
			b.addEdge(e.node, merge, false, false, DfgForward, labelNormal)
		}
		next := b.topPostponed()
		next.exits = append(next.exits, lambdaExit{merge, DfgForward})
		next.addLambdas(current.lambdas)
		next.mergeNodes = append(next.mergeNodes, current.mergeNodes...)
		next.mergeNodes = append(next.mergeNodes, merge)
		return nil
	}
	result := b.exitPostponedLambdas(h, &current)
	for _, e := range current.exits {
		b.addEdge(e.node, node, false, false, e.kind, labelPostponed)
	}
	return append(result, current.mergeNodes...)
}

// ----------------------------------- Files -----------------------------------

// EnterFile: unsetNode when the graph is discarded.
func (b *ControlFlowGraphBuilder) EnterFile(file sema.FileId, buildGraph bool) NodeId {
	if !buildGraph {
		b.graphs = append(b.graphs, b.Cfg.newGraph(GraphOwner{}, "<discarded file graph>", GraphFile))
		return unsetNode
	}
	return b.enterGraph(GraphOwner{Kind: OwnerFile, File: file}, "FILE_GRAPH", GraphFile, Node{Kind: NFileEnter, File: file}, Node{Kind: NFileExit, File: file})
}

// ExitFile is exitFile: (exit node, graph), false when discarded.
func (b *ControlFlowGraphBuilder) ExitFile(h Host) (NodeId, GraphId, bool) {
	g := b.CurrentGraph()
	if b.Cfg.Graph(g).Kind != GraphFile {
		panic("dfa: not a file graph")
	}
	if b.Cfg.Graph(g).Declaration.Kind == OwnerNone {
		b.graphs = b.graphs[:len(b.graphs)-1]
		return 0, 0, false
	}
	// Properties of a file can be visited in any order: recreate the control flow after the
	// fact.
	enterNode := b.popLast()
	exitNode := b.Cfg.Graph(g).ExitNode
	file := h.HirFile()
	var properties []GraphId
	forEachGraphOwner(file, 0, file.Declarations, func(d DeclKey) {
		if graph, ok := b.Cfg.GraphRefs[d]; ok {
			if _, isProperty := HirDecl(file, d).Kind.(*hir.PropertyDecl); isProperty {
				properties = append(properties, graph)
			}
		}
	})
	last := enterNode
	for _, p := range properties {
		// Top-level property CFGs should never be linked with dead edges.
		b.Cfg.addEdgeRaw(last, b.Cfg.Graph(p).EnterNode, CfgForward, false, labelNormal)
		last = b.Cfg.Graph(p).ExitNode
	}
	b.addEdge(last, exitNode, false, false, CfgForward, labelNormal)
	if len(properties) > 0 {
		// Fake edge to enforce ordering.
		b.addEdge(enterNode, exitNode, false, false, DeadForward, labelNormal)
	}
	b.Cfg.setExplicitSubGraphs(enterNode, properties)
	return exitNode, b.popGraph(), true
}

// ----------------------------------- Classes -----------------------------------

func (b *ControlFlowGraphBuilder) addEdgeIfLocalClassMember(member DeclKey, enter NodeId) {
	if s, ok := b.enterToLocalClassesMembers[member]; ok {
		delete(b.enterToLocalClassesMembers, member)
		b.addEdge(s.node, enter, true, false, s.kind, labelNormal)
	}
}

func classDeclOf(d *hir.Decl) *hir.ClassDecl {
	c, ok := d.Kind.(*hir.ClassDecl)
	if !ok {
		panic(fmt.Sprintf("dfa: not a class: %T", d.Kind))
	}
	return c
}

// EnterClass is enterClass: (local class / anonymous object node, class enter node); unsetNode
// for none.
func (b *ControlFlowGraphBuilder) EnterClass(h Host, class DeclKey, buildGraph bool) (NodeId, NodeId) {
	if !buildGraph {
		b.graphs = append(b.graphs, b.Cfg.newGraph(GraphOwner{}, "<discarded class graph>", GraphClass))
		return unsetNode, unsetNode
	}
	file := h.HirFile()
	decl := HirDecl(file, class)
	classDecl := classDeclOf(decl)
	isAnonymous := classDecl.IsAnonymousObject
	localNode := unsetNode
	if isAnonymous {
		localNode = b.createSimple(declNode(NAnonymousObjectEnter, class))
	} else if classDecl.IsLocal && b.bodyBuildingMode() {
		// Local classes are only initialized on first use, so they look like named functions.
		localNode = b.createSimple(declNode(NLocalClassExit, class))
	}
	name := "<anonymous object>"
	if !isAnonymous {
		name = decl.Name.String()
	}
	enter := b.enterGraph(declOwner(class), name, GraphClass, declNode(NClassEnter, class), Node{Kind: NClassExit, Decl: class, Flag: isAnonymous})
	if localNode != unsetNode {
		b.addEdge(localNode, enter, true, false, Forward, labelNormal)
	} else {
		b.addEdgeIfLocalClassMember(class, enter)
	}

	if len(b.Cfg.N(enter).PreviousNodes) > 0 {
		// Entry points: primary constructor; this-delegating constructors; if there is no
		// primary constructor, first in-place initialized member; else any constructor.
		member := func(d sema.DeclId) DeclKey { return DeclKey{class.Body, d} }
		primaryOrFirstInPlace, hasFirst := DeclKey{}, false
		for _, d := range classDecl.Declarations {
			if c, ok := HirDecl(file, member(d)).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
				primaryOrFirstInPlace, hasFirst = member(d), true
				break
			}
		}
		if !hasFirst {
			for _, d := range classDecl.Declarations {
				dd := HirDecl(file, member(d))
				_, isCtor := dd.Kind.(*hir.ConstructorDecl)
				if isGraphOwner(dd) && !isCtor && isUsedForClass(dd) {
					primaryOrFirstInPlace, hasFirst = member(d), true
					break
				}
			}
		}
		forEachGraphOwner(file, class.Body, classDecl.Declarations, func(d DeclKey) {
			dd := HirDecl(file, d)
			// It is already an error to create a static element nested within a local class.
			if isUsedForStatic(dd) {
				return
			}
			_, isCtor := dd.Kind.(*hir.ConstructorDecl)
			isFirst := (hasFirst && d == primaryOrFirstInPlace) || (isCtor && (!hasFirst || isThisDelegating(file, d)))
			kind := DfgForward
			if isFirst {
				kind = Forward
			}
			b.enterToLocalClassesMembers[d] = edgeSource{enter, kind}
		})
	}
	return localNode, enter
}

type ctorGraph struct {
	ctor  DeclKey
	graph GraphId
}

// ExitClass is exitClass (false when the graph is discarded or already built).
func (b *ControlFlowGraphBuilder) ExitClass(h Host) (CfgExitClassResult, bool) {
	g := b.CurrentGraph()
	if b.Cfg.Graph(g).Kind != GraphClass {
		panic("dfa: not a class graph")
	}
	owner := b.Cfg.Graph(g).Declaration
	if owner.Kind != OwnerDecl {
		b.graphs = b.graphs[:len(b.graphs)-1]
		return CfgExitClassResult{}, false
	}
	class := owner.Decl
	// Members of a class can be visited in any order: recreate the control flow after the fact.
	b.popLast()
	if _, ok := b.Cfg.GraphRefs[class]; ok {
		b.graphs = b.graphs[:len(b.graphs)-1]
		return CfgExitClassResult{}, false
	}
	file := h.HirFile()
	classDecl := classDeclOf(HirDecl(file, class))
	isAnonymous := classDecl.IsAnonymousObject
	isLocal := classDecl.IsLocal || isAnonymous
	var primary DeclKey
	hasPrimary := false
	var secondary []ctorGraph
	var calledInPlace, calledLater, statics []GraphId
	forEachGraphOwner(file, class.Body, classDecl.Declarations, func(d DeclKey) {
		graph, ok := b.Cfg.GraphRefs[d]
		if !ok {
			return
		}
		dd := HirDecl(file, d)
		switch k := dd.Kind.(type) {
		case *hir.ConstructorDecl:
			if k.IsPrimary {
				calledInPlace = append(calledInPlace, graph)
				primary, hasPrimary = d, true
			} else {
				secondary = append(secondary, ctorGraph{d, graph})
			}
		case *hir.PropertyDecl:
			if dd.Modifiers&hir.ModInCompanionBlock != 0 {
				statics = append(statics, graph)
			} else {
				calledInPlace = append(calledInPlace, graph)
			}
		case *hir.ClassDecl:
			if !k.IsAnonymousObject && dd.Modifiers&hir.ModCompanion != 0 {
				statics = append(statics, graph)
			} else if isLocal {
				calledLater = append(calledLater, graph)
			}
		case *hir.EnumEntryDecl:
			statics = append(statics, graph)
		case *hir.AccessorDecl, *hir.FunctionDecl:
			if isLocal {
				calledLater = append(calledLater, graph)
			}
		default:
			calledInPlace = append(calledInPlace, graph)
		}
	})
	memberGraph := b.createClassMemberGraph(h, isLocal, primary, hasPrimary, secondary, calledInPlace, calledLater)
	result := CfgExitClassResult{MemberGraph: memberGraph}
	if classDecl.ClassKind != sema.KindObject && classDecl.ClassKind != sema.KindEnumEntry {
		name := "anonymous object"
		if !isAnonymous {
			name = HirDecl(file, class).Name.String()
		}
		result.StaticGraph, result.HasStatic = b.createClassStaticGraph(class, name, statics), true
	}
	return result, true
}

func (b *ControlFlowGraphBuilder) createClassMemberGraph(h Host, isLocalClass bool, primary DeclKey, hasPrimary bool, secondary []ctorGraph, calledInPlace, calledLater []GraphId) GraphId {
	g := b.CurrentGraph()
	enterNode, exitNode := b.Cfg.Graph(g).EnterNode, b.Cfg.Graph(g).ExitNode

	// Link in-place initializers into a chain.
	firstInPlaceEnter, hasFirstInPlace := NodeId(0), len(calledInPlace) > 0
	if hasFirstInPlace {
		firstInPlaceEnter = b.Cfg.Graph(calledInPlace[0]).EnterNode
	}
	lastInPlaceExit := enterNode
	for _, graph := range calledInPlace {
		if lastInPlaceExit != enterNode || !isLocalClass {
			b.addEdgeToSubGraph(lastInPlaceExit, b.Cfg.Graph(graph).EnterNode)
		}
		lastInPlaceExit = b.Cfg.Graph(graph).ExitNode
	}
	exitIsUnion := b.Cfg.IsUnion(exitNode)
	for _, graph := range calledInPlace {
		gexit := b.Cfg.Graph(graph).ExitNode
		if kind, ok := forwardEdgeKind(hasPrimary && gexit == lastInPlaceExit, exitIsUnion); ok {
			b.addEdge(gexit, exitNode, true, false, kind, labelNormal)
		}
	}

	// Secondary constructor edges.
	delegation := map[DeclKey]DeclKey{}
	levels := map[DeclKey]int32{}
	var computeLevel func(ctor DeclKey) int32
	computeLevel = func(ctor DeclKey) int32 {
		if l, ok := levels[ctor]; ok {
			return l
		}
		// Break cycles in some way; there will be errors on delegated constructor calls in
		// that case.
		levels[ctor] = -1
		level := int32(0)
		if target, ok := h.ThisDelegationTarget(ctor); ok {
			l := computeLevel(target)
			if l != -1 {
				delegation[ctor] = target
			}
			level = l + 1
		}
		levels[ctor] = level
		return level
	}
	for _, s := range secondary {
		computeLevel(s.ctor)
		delegatesTo, delegates := delegation[s.ctor]
		var delegatedEnter, delegatedExit NodeId
		hasRange := false
		var target *ctorGraph
		if delegates {
			for i := range secondary {
				if secondary[i].ctor == delegatesTo {
					target = &secondary[i]
					break
				}
			}
		}
		if target != nil {
			_, hasParent := delegation[target.ctor]
			te, tx := b.Cfg.Graph(target.graph).EnterNode, b.Cfg.Graph(target.graph).ExitNode
			delegatedEnter, delegatedExit, hasRange = te, tx, true
			if !hasParent && hasFirstInPlace {
				delegatedEnter = firstInPlaceEnter
			}
		} else if delegates && hasPrimary && primary == delegatesTo {
			if !hasFirstInPlace {
				panic("dfa: primary constructor graph")
			}
			delegatedEnter, delegatedExit, hasRange = firstInPlaceEnter, lastInPlaceExit, true
		}
		genter := b.Cfg.Graph(s.graph).EnterNode
		if hasRange {
			if !isLocalClass {
				b.addEdgeToSubGraph(enterNode, genter)
			}
			call := unsetNode
			for _, n := range b.Cfg.Graph(s.graph).Nodes {
				if b.Cfg.Kind(n).Kind == NDelegatedConstructorCall {
					call = n
					break
				}
			}
			if call == unsetNode {
				panic("dfa: delegated constructor call node")
			}
			following := slices.Clone(b.Cfg.N(call).FollowingNodes)
			b.Cfg.removeAllOutgoingEdges(call)
			b.addEdge(call, delegatedEnter, false, false, CfgForward, labelNormal)
			for _, n := range following {
				b.addEdgeToSubGraph(delegatedExit, n)
				b.addEdge(call, n, true, false, DfgForward, labelNormal)
			}
		} else if lastInPlaceExit != enterNode || !isLocalClass {
			b.addEdgeToSubGraph(lastInPlaceExit, genter)
		}
		kind := CfgForward
		if exitIsUnion {
			kind = Forward
		}
		b.addEdge(b.Cfg.Graph(s.graph).ExitNode, exitNode, true, false, kind, labelNormal)
	}

	if !hasPrimary && len(secondary) == 0 {
		// Interfaces have no constructors, add an edge from enter to exit so that methods
		// aren't marked as dead.
		b.addEdge(enterNode, exitNode, true, false, CfgForward, labelNormal)
	} else {
		// Fake edge to enforce ordering.
		b.addEdge(enterNode, exitNode, false, false, DeadForward, labelNormal)
	}
	for _, graph := range calledLater {
		b.addEdgeToSubGraph(exitNode, b.Cfg.Graph(graph).EnterNode)
	}
	// Constructor graphs are visited such that delegated constructors go before delegating
	// ones.
	type levelGraph struct {
		level int32
		graph GraphId
	}
	sorted := make([]levelGraph, len(secondary))
	for i, s := range secondary {
		sorted[i] = levelGraph{computeLevel(s.ctor), s.graph}
	}
	sort.SliceStable(sorted, func(i, j int) bool { return sorted[i].level < sorted[j].level })
	enterSubs := slices.Clone(calledInPlace)
	for _, s := range sorted {
		enterSubs = append(enterSubs, s.graph)
	}
	b.Cfg.setExplicitSubGraphs(enterNode, enterSubs)
	b.Cfg.setExplicitSubGraphs(exitNode, slices.Clone(calledLater))
	return b.popGraph()
}

func (b *ControlFlowGraphBuilder) createClassStaticGraph(class DeclKey, name string, statics []GraphId) GraphId {
	g := b.Cfg.newGraph(declOwner(class), "<static of "+name+">", GraphStatic)
	b.graphs = append(b.graphs, g)
	enter := b.create(declNode(NStaticEnter, class))
	exit := b.create(declNode(NStaticExit, class))
	b.Cfg.setEnterExit(g, enter, exit)
	last := enter
	for _, s := range statics {
		b.addEdgeToSubGraph(last, b.Cfg.Graph(s).EnterNode)
		last = b.Cfg.Graph(s).ExitNode
	}
	b.addEdge(last, exit, true, false, CfgForward, labelNormal)
	if last != enter {
		b.addEdge(enter, exit, false, false, DeadForward, labelNormal)
	}
	b.Cfg.setExplicitSubGraphs(enter, slices.Clone(statics))
	b.Cfg.setExplicitSubGraphs(exit, nil)
	return b.popGraph()
}

func (b *ControlFlowGraphBuilder) EnterEnumEntry(h Host, entry DeclKey) NodeId {
	name := HirDecl(h.HirFile(), entry).Name.String()
	return b.enterGraph(declOwner(entry), name, GraphEnumEntry, declNode(NEnumEntryEnter, entry), declNode(NEnumEntryExit, entry))
}

func (b *ControlFlowGraphBuilder) ExitEnumEntry(entry DeclKey) (NodeId, GraphId) {
	g := b.CurrentGraph()
	if b.Cfg.Graph(g).Kind != GraphEnumEntry {
		panic("dfa: not an enum entry graph")
	}
	exit := b.Cfg.Graph(g).ExitNode
	b.addEdge(b.popLast(), exit, true, false, Forward, labelNormal)
	g = b.popGraph()
	b.registerGraph(entry, g)
	return exit, g
}

func (b *ControlFlowGraphBuilder) ExitAnonymousObjectExpression(expr ExprRef, class DeclKey) NodeId {
	n := b.create(exprNode(NAnonymousObjectExpressionExit, expr))
	if g, ok := b.Cfg.GraphRefs[class]; ok && b.Cfg.Kind(b.LastNode()).Kind == NAnonymousObjectEnter {
		b.addEdge(b.Cfg.Graph(g).ExitNode, n, true, false, Forward, labelNormal)
		// Fake edge to enforce ordering.
		b.addEdge(b.popLast(), n, false, false, DeadForward, labelNormal)
		b.lastNodes = append(b.lastNodes, n)
	} else {
		b.addNewSimpleNode(n, false)
	}
	return n
}

// RegisterClassGraph registers the member graph of a class (controlFlowGraphReference).
func (b *ControlFlowGraphBuilder) RegisterClassGraph(class DeclKey, g GraphId) {
	b.registerGraph(class, g)
}

// ----------------------------------- Value parameters -----------------------------------

// EnterValueParameter is enterValueParameter; false when the parameter has no default value
// (or is not regular).
func (b *ControlFlowGraphBuilder) EnterValueParameter(h Host, parameter DeclKey) (outer, enter NodeId, ok bool) {
	if !hasRegularDefaultValue(h, parameter) {
		return 0, 0, false
	}
	outer = b.createSimple(declNode(NEnterValueParameter, parameter))
	name := "default value of " + HirDecl(h.HirFile(), parameter).Name.String()
	enter = b.enterGraph(declOwner(parameter), name, GraphDefaultArgument, declNode(NEnterDefaultArguments, parameter), declNode(NExitDefaultArguments, parameter))
	b.addEdge(outer, enter, true, false, Forward, labelNormal)
	return outer, enter, true
}

func (b *ControlFlowGraphBuilder) ExitValueParameter(h Host, parameter DeclKey) (exit, outer NodeId, g GraphId, ok bool) {
	if !hasRegularDefaultValue(h, parameter) {
		return 0, 0, 0, false
	}
	exit, g = b.exitGraph()
	b.registerGraph(parameter, g)
	outer = b.createSimple(declNode(NExitValueParameter, parameter))
	b.addEdge(exit, outer, false, false, Forward, labelNormal)
	return exit, outer, g, true
}

// ----------------------------------- Block -----------------------------------

func (b *ControlFlowGraphBuilder) EnterBlock(block ExprRef) NodeId {
	return b.createSimple(exprNode(NBlockEnter, block))
}

func (b *ControlFlowGraphBuilder) ExitBlock(block ExprRef) NodeId {
	return b.createSimple(exprNode(NBlockExit, block))
}

// ----------------------------------- Property / field -----------------------------------

func (b *ControlFlowGraphBuilder) EnterProperty(h Host, property DeclKey) (NodeId, bool) {
	d := HirDecl(h.HirFile(), property)
	if !memberShouldHaveGraph(h.HirFile(), property.Body, d) {
		return 0, false
	}
	n := b.enterGraph(declOwner(property), "val "+d.Name.String(), GraphPropertyInitializer, declNode(NPropertyInitializerEnter, property), declNode(NPropertyInitializerExit, property))
	b.addEdgeIfLocalClassMember(property, n)
	return n, true
}

func (b *ControlFlowGraphBuilder) ExitProperty(h Host, property DeclKey) (NodeId, GraphId, bool) {
	if !memberShouldHaveGraph(h.HirFile(), property.Body, HirDecl(h.HirFile(), property)) {
		return 0, 0, false
	}
	n, g := b.exitGraph()
	b.registerGraph(property, g)
	return n, g, true
}

func (b *ControlFlowGraphBuilder) EnterField(h Host, field DeclKey) (NodeId, bool) {
	d := HirDecl(h.HirFile(), field)
	if !memberShouldHaveGraph(h.HirFile(), field.Body, d) {
		return 0, false
	}
	n := b.enterGraph(declOwner(field), "val "+d.Name.String(), GraphFieldInitializer, declNode(NFieldInitializerEnter, field), declNode(NFieldInitializerExit, field))
	b.addEdgeIfLocalClassMember(field, n)
	return n, true
}

func (b *ControlFlowGraphBuilder) ExitField(h Host, field DeclKey) (NodeId, GraphId, bool) {
	if !memberShouldHaveGraph(h.HirFile(), field.Body, HirDecl(h.HirFile(), field)) {
		return 0, 0, false
	}
	n, g := b.exitGraph()
	b.registerGraph(field, g)
	return n, g, true
}

// ----------------------------------- Delegate -----------------------------------

func (b *ControlFlowGraphBuilder) EnterDelegateExpression() { b.splitDataFlowForPostponedLambdas(nil) }

// ExitDelegateExpression: (node, lambda exit nodes).
func (b *ControlFlowGraphBuilder) ExitDelegateExpression(h Host, expr ExprRef) (NodeId, []NodeId) {
	n := b.create(exprNode(NDelegateExpressionExit, expr))
	exits := b.unifyDataFlowFromPostponedLambdas(h, n, true)
	b.addNewSimpleNode(n, false)
	return n, exits
}

// ----------------------------------- Operator call -----------------------------------

func (b *ControlFlowGraphBuilder) ExitTypeOperatorCall(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NTypeOperatorCall, expr))
}

func (b *ControlFlowGraphBuilder) ExitComparisonExpression(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NComparisonExpression, expr))
}

func (b *ControlFlowGraphBuilder) ExitEqualityOperatorLhs() {
	b.equalityOperatorCallLhsExitNodes = append(b.equalityOperatorCallLhsExitNodes, b.LastNode())
}

// ExitEqualityOperatorCall: (last node of the LHS, equality node, lambda exit nodes).
func (b *ControlFlowGraphBuilder) ExitEqualityOperatorCall(h Host, expr ExprRef, callCompleted bool) (NodeId, NodeId, []NodeId) {
	lhsExit := b.equalityOperatorCallLhsExitNodes[len(b.equalityOperatorCallLhsExitNodes)-1]
	b.equalityOperatorCallLhsExitNodes = b.equalityOperatorCallLhsExitNodes[:len(b.equalityOperatorCallLhsExitNodes)-1]
	n := b.create(exprNode(NEqualityOperatorCall, expr))
	exits := b.unifyDataFlowFromPostponedLambdas(h, n, callCompleted)
	b.addNewSimpleNode(n, false)
	return lhsExit, n, exits
}

// ----------------------------------- Jump -----------------------------------

func (b *ControlFlowGraphBuilder) EnterJump(target JumpTarget) {
	if target.Kind == JumpReturn && target.IsAnonymous {
		b.splitDataFlowForPostponedLambdas(nil)
	}
}

func (b *ControlFlowGraphBuilder) ExitJump(expr ExprRef, target JumpTarget) NodeId {
	node := b.create(Node{Kind: NJump, Expr: expr})
	setSide(&b.Cfg.jumpTargets, node, target)
	b.addNonSuccessfullyTerminatingNode(node)
	if target.Kind == JumpReturn && target.IsAnonymous {
		b.jumpDataFlowFromPostponedLambdas(target.Function)
	}
	var next NodeId
	ok := false
	switch target.Kind {
	case JumpReturn:
		next, ok = b.exitTargetsForReturn.get(target.Function)
	case JumpContinue:
		next, ok = b.loopConditionEnterNodes.get(target.Loop.Expr)
	case JumpBreak:
		next, ok = b.loopExitNodes.get(target.Loop.Expr)
	}
	if !ok {
		return node
	}
	nextLevel := b.Cfg.N(next).Level
	if f, ok := b.lastFinallyAbove(nextLevel); ok {
		b.addEdge(node, f, false, false, Forward, nodeLabel(next))
		b.nonDirectJumps[next] = append(b.nonDirectJumps[next], node)
	} else if b.returnPathIsBackwards(next) {
		b.addBackEdge(node, next, false, labelNormal)
	} else {
		b.addEdge(node, next, false, false, Forward, labelNormal)
	}
	return node
}

func (b *ControlFlowGraphBuilder) lastFinallyAbove(level uint32) (NodeId, bool) {
	if len(b.finallyEnterNodes) == 0 {
		return 0, false
	}
	f := b.finallyEnterNodes[len(b.finallyEnterNodes)-1]
	return f, b.Cfg.N(f).Level > level
}

// while (x) { continue }      -> back
// do { continue } while (x)   -> forward
// do { x } while (continue)   -> back
func (b *ControlFlowGraphBuilder) returnPathIsBackwards(n NodeId) bool {
	node := b.Cfg.Kind(n)
	if node.Kind != NLoopConditionEnter {
		return false
	}
	if !node.Loop.IsDoWhile {
		return true
	}
	for _, p := range b.Cfg.N(n).PreviousNodes {
		if b.Cfg.Kind(p).Kind == NLoopBlockExit {
			return true
		}
	}
	return false
}

// ----------------------------------- When -----------------------------------

func (b *ControlFlowGraphBuilder) EnterWhenExpression(when ExprRef) NodeId {
	n := b.createSimple(exprNode(NWhenEnter, when))
	b.whenExitNodes = append(b.whenExitNodes, b.create(exprNode(NWhenExit, when)))
	b.notCompletedFunctionCalls = append(b.notCompletedFunctionCalls, nil)
	b.splitDataFlowForPostponedLambdas(nil)
	return n
}

func (b *ControlFlowGraphBuilder) ExitWhenSubjectExpression(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NWhenSubjectExpressionExit, expr))
}

func (b *ControlFlowGraphBuilder) EnterWhenBranchCondition(branch BranchRef, isElse bool) NodeId {
	return b.createSimple(Node{Kind: NWhenBranchConditionEnter, Expr: branch.When, Index: branch.Index, Flag: isElse})
}

func (b *ControlFlowGraphBuilder) ExitWhenBranchCondition(branch BranchRef) (NodeId, NodeId) {
	condExit := b.createSimple(Node{Kind: NWhenBranchConditionExit, Expr: branch.When, Index: branch.Index})
	b.lastNodes = append(b.lastNodes, condExit) // keep one for next condition entry
	resultEnter := b.createSimple(Node{Kind: NWhenBranchResultEnter, Expr: branch.When, Index: branch.Index})
	return condExit, resultEnter
}

func (b *ControlFlowGraphBuilder) ExitWhenBranchResult(branch BranchRef) NodeId {
	n := b.create(Node{Kind: NWhenBranchResultExit, Expr: branch.When, Index: branch.Index})
	b.popAndAddEdge(n, Forward)
	b.addEdge(n, b.whenExitNodes[len(b.whenExitNodes)-1], false, false, Forward, labelNormal)
	return n
}

// ExitWhenExpression is exitWhenExpression: (when exit node, synthetic else node or unsetNode,
// lambda exit nodes).
func (b *ControlFlowGraphBuilder) ExitWhenExpression(h Host, when ExprRef, isProperlyExhaustive, callCompleted bool) (NodeId, NodeId, []NodeId) {
	whenExit := b.whenExitNodes[len(b.whenExitNodes)-1]
	b.whenExitNodes = b.whenExitNodes[:len(b.whenExitNodes)-1]
	b.completePendingCalls(h)
	// exit from last condition node still on stack
	lastConditionExit := b.popLast()
	syntheticElse := unsetNode
	if !isProperlyExhaustive {
		syntheticElse = b.create(exprNode(NWhenSyntheticElseBranch, when))
		b.addEdge(lastConditionExit, syntheticElse, true, false, Forward, labelNormal)
		b.addEdge(syntheticElse, whenExit, true, false, Forward, labelNormal)
	}
	exits := b.mergeDataFlowFromPostponedLambdas(h, whenExit, callCompleted)
	b.Cfg.updateDeadStatus(whenExit)
	b.lastNodes = append(b.lastNodes, whenExit)
	return whenExit, syntheticElse, exits
}

// completePendingCalls completes the not completed function calls of the current level;
// reports whether any of them returned Nothing.
func (b *ControlFlowGraphBuilder) completePendingCalls(h Host) bool {
	calls := b.notCompletedFunctionCalls[len(b.notCompletedFunctionCalls)-1]
	b.notCompletedFunctionCalls = b.notCompletedFunctionCalls[:len(b.notCompletedFunctionCalls)-1]
	nothing := false
	for _, c := range calls {
		nothing = b.completeFunctionCall(h, c.node, c.call) || nothing
	}
	return nothing
}

// ----------------------------------- While Loop -----------------------------------

func (b *ControlFlowGraphBuilder) EnterWhileLoop(loop LoopRef, condition ExprRef) (NodeId, NodeId) {
	enter := b.createSimple(loopNode(NLoopEnter, loop))
	b.loopExitNodes.insert(loop.Expr, b.create(loopNode(NLoopExit, loop)))
	cond := b.createSimple(Node{Kind: NLoopConditionEnter, Expr: condition, Loop: loop})
	b.loopConditionEnterNodes.insert(loop.Expr, cond)
	return enter, cond
}

func boolIs(v bool, known bool, want bool) bool { return known && v == want }

// ExitWhileLoopCondition: value is loop.condition.booleanLiteralValue.
func (b *ControlFlowGraphBuilder) ExitWhileLoopCondition(loop LoopRef, condition ExprRef, value, known bool) (NodeId, NodeId) {
	condExit := b.createSimple(Node{Kind: NLoopConditionExit, Expr: condition, Loop: loop})
	exit, _ := b.loopExitNodes.get(loop.Expr)
	b.addEdge(condExit, exit, false, boolIs(value, known, true), Forward, labelNormal)
	blockEnter := b.create(loopNode(NLoopBlockEnter, loop))
	b.addNewSimpleNode(blockEnter, boolIs(value, known, false))
	return condExit, blockEnter
}

func (b *ControlFlowGraphBuilder) ExitWhileLoop(loop LoopRef) (NodeId, NodeId, NodeId) {
	blockExit := b.create(loopNode(NLoopBlockExit, loop))
	b.popAndAddEdge(blockExit, Forward)
	condEnter, ok := b.loopConditionEnterNodes.remove(loop.Expr)
	if !ok {
		panic("dfa: loop condition enter")
	}
	b.addBackEdge(blockExit, condEnter, false, labelNormal)
	exit, ok := b.loopExitNodes.remove(loop.Expr)
	if !ok {
		panic("dfa: loop exit")
	}
	b.Cfg.updateDeadStatus(exit)
	b.lastNodes = append(b.lastNodes, exit)
	return condEnter, blockExit, exit
}

// ----------------------------------- Do while Loop -----------------------------------

func (b *ControlFlowGraphBuilder) EnterDoWhileLoop(loop LoopRef, condition ExprRef) (NodeId, NodeId) {
	enter := b.createSimple(loopNode(NLoopEnter, loop))
	b.loopExitNodes.insert(loop.Expr, b.create(loopNode(NLoopExit, loop)))
	blockEnter := b.createSimple(loopNode(NLoopBlockEnter, loop))
	b.lastNodes = append(b.lastNodes, blockEnter) // to add back edge at the end
	b.loopConditionEnterNodes.insert(loop.Expr, b.create(Node{Kind: NLoopConditionEnter, Expr: condition, Loop: loop}))
	return enter, blockEnter
}

func (b *ControlFlowGraphBuilder) EnterDoWhileLoopCondition(loop LoopRef) (NodeId, NodeId) {
	blockExit := b.createSimple(loopNode(NLoopBlockExit, loop))
	// do...while conditions can continue to themselves, so don't pop the node.
	condEnter, _ := b.loopConditionEnterNodes.get(loop.Expr)
	b.addNewSimpleNode(condEnter, false)
	// Might have had live continues with an unreachable block exit, so recompute deadness.
	b.Cfg.updateDeadStatus(condEnter)
	return blockExit, condEnter
}

func (b *ControlFlowGraphBuilder) ExitDoWhileLoop(loop LoopRef, condition ExprRef, value, known bool) (NodeId, NodeId) {
	b.loopConditionEnterNodes.remove(loop.Expr)
	condExit := b.create(Node{Kind: NLoopConditionExit, Expr: condition, Loop: loop})
	b.popAndAddEdge(condExit, Forward)
	blockEnter := b.popLast()
	if b.Cfg.Kind(blockEnter).Kind != NLoopBlockEnter {
		panic("dfa: expected loop block enter")
	}
	b.addBackEdge(condExit, blockEnter, boolIs(value, known, false), labelNormal)
	exit, ok := b.loopExitNodes.remove(loop.Expr)
	if !ok {
		panic("dfa: loop exit")
	}
	b.addEdge(condExit, exit, false, boolIs(value, known, true), Forward, labelNormal)
	b.Cfg.updateDeadStatus(exit)
	b.lastNodes = append(b.lastNodes, exit)
	return condExit, exit
}

// ----------------------------------- Boolean operators -----------------------------------

func (b *ControlFlowGraphBuilder) EnterBooleanOperatorExpression(expr ExprRef, isAnd bool) NodeId {
	return b.createSimple(Node{Kind: NBooleanOperatorEnter, Expr: expr, Flag: isAnd})
}

// ExitLeftBooleanOperatorExpressionArgument: left is leftOperand.booleanLiteralValue.
func (b *ControlFlowGraphBuilder) ExitLeftBooleanOperatorExpressionArgument(expr ExprRef, isAnd bool, left, known bool) (NodeId, NodeId) {
	leftExit := b.create(Node{Kind: NBooleanOperatorExitLeftOperand, Expr: expr, Flag: isAnd})
	rightEnter := b.create(Node{Kind: NBooleanOperatorEnterRightOperand, Expr: expr, Flag: isAnd})
	b.addNewSimpleNode(leftExit, false)
	b.lastNodes = append(b.lastNodes, leftExit) // to create an exit edge later
	b.addNewSimpleNode(rightEnter, boolIs(left, known, !isAnd))
	return leftExit, rightEnter
}

func (b *ControlFlowGraphBuilder) ExitBooleanOperatorExpression(expr ExprRef, isAnd bool, left, known bool) NodeId {
	right := b.popLast()
	leftNode := b.popLast()
	exit := b.create(Node{Kind: NBooleanOperatorExit, Expr: expr, Flag: isAnd, Left: leftNode, Right: right})
	if boolIs(left, known, isAnd) {
		// The RHS is always executed.
		b.addEdge(right, exit, true, false, Forward, labelNormal)
	} else {
		b.addEdge(leftNode, exit, true, false, Forward, labelNormal)
		b.addEdge(right, exit, false, false, Forward, labelNormal)
	}
	b.lastNodes = append(b.lastNodes, exit)
	return exit
}

// ----------------------------------- Try-catch-finally -----------------------------------

func (b *ControlFlowGraphBuilder) EnterTryExpression(try ExprRef, catchCount uint32, hasFinally bool) (NodeId, NodeId) {
	enter := b.createSimple(exprNode(NTryExpressionEnter, try))
	b.tryExitNodes = append(b.tryExitNodes, b.create(exprNode(NTryExpressionExit, try)))
	b.tryHasFinally = append(b.tryHasFinally, hasFinally)
	mainEnter := b.createSimple(exprNode(NTryMainBlockEnter, try))
	catches := make([]NodeId, catchCount)
	for i := range catches {
		catches[i] = b.create(Node{Kind: NCatchClauseEnter, Expr: try, Index: uint32(i)})
	}
	b.catchNodes = append(b.catchNodes, slices.Clone(catches))
	if hasFinally {
		b.finallyEnterNodes = append(b.finallyEnterNodes, b.create(exprNode(NFinallyBlockEnter, try)))
	}
	for _, c := range catches {
		b.addEdge(enter, c, true, false, Forward, labelNormal)
	}
	if hasFinally {
		b.addEdge(enter, b.finallyEnterNodes[len(b.finallyEnterNodes)-1], true, false, Forward, labelUncaught)
	}
	b.notCompletedFunctionCalls = append(b.notCompletedFunctionCalls, nil)
	b.splitDataFlowForPostponedLambdas(nil)
	return enter, mainEnter
}

func (b *ControlFlowGraphBuilder) nextAfterTryPart() NodeId {
	if b.tryHasFinally[len(b.tryHasFinally)-1] {
		return b.finallyEnterNodes[len(b.finallyEnterNodes)-1]
	}
	return b.tryExitNodes[len(b.tryExitNodes)-1]
}

func (b *ControlFlowGraphBuilder) ExitTryMainBlock() NodeId {
	tryExit := b.tryExitNodes[len(b.tryExitNodes)-1]
	n := b.create(exprNode(NTryMainBlockExit, b.Cfg.Kind(tryExit).Expr))
	b.popAndAddEdge(n, Forward)
	b.addEdge(n, b.nextAfterTryPart(), false, false, Forward, labelNormal)
	catches := b.catchNodes[len(b.catchNodes)-1]
	b.catchNodes = b.catchNodes[:len(b.catchNodes)-1]
	for i := len(catches) - 1; i >= 0; i-- {
		b.catchBlocksInProgress = append(b.catchBlocksInProgress, catches[i])
		b.addEdge(n, catches[i], false, false, Forward, labelNormal)
	}
	return n
}

func (b *ControlFlowGraphBuilder) EnterCatchClause(catch CatchRef) NodeId {
	if len(b.catchBlocksInProgress) == 0 {
		panic("dfa: no catch in progress")
	}
	n := b.catchBlocksInProgress[len(b.catchBlocksInProgress)-1]
	b.catchBlocksInProgress = b.catchBlocksInProgress[:len(b.catchBlocksInProgress)-1]
	if k := b.Cfg.Kind(n); k.Kind != NCatchClauseEnter || k.Catch() != catch {
		panic("dfa: unexpected catch clause")
	}
	if b.tryHasFinally[len(b.tryHasFinally)-1] {
		b.addEdge(n, b.finallyEnterNodes[len(b.finallyEnterNodes)-1], false, false, Forward, labelUncaught)
	}
	b.lastNodes = append(b.lastNodes, n)
	return n
}

func (b *ControlFlowGraphBuilder) ExitCatchClause(catch CatchRef) NodeId {
	n := b.create(Node{Kind: NCatchClauseExit, Expr: catch.Try, Index: catch.Index})
	b.popAndAddEdge(n, Forward)
	b.addEdge(n, b.nextAfterTryPart(), false, false, Forward, labelNormal)
	return n
}

func (b *ControlFlowGraphBuilder) EnterFinallyBlock() NodeId {
	n := b.finallyEnterNodes[len(b.finallyEnterNodes)-1]
	b.finallyEnterNodes = b.finallyEnterNodes[:len(b.finallyEnterNodes)-1]
	b.lastNodes = append(b.lastNodes, n)
	b.finallyBlocksInProgress = append(b.finallyBlocksInProgress, n)
	b.finallyBlocksInProgressSet[b.Cfg.Kind(n).Expr] = struct{}{}
	return n
}

func (b *ControlFlowGraphBuilder) ExitFinallyBlock() NodeId {
	enter := b.finallyBlocksInProgress[len(b.finallyBlocksInProgress)-1]
	tryExit := b.tryExitNodes[len(b.tryExitNodes)-1]
	exit := b.create(Node{Kind: NFinallyBlockExit, Expr: b.Cfg.Kind(enter).Expr, Left: enter})
	b.popAndAddEdge(exit, Forward)
	b.addEdge(exit, tryExit, true, b.allNormalInputsAreDead(enter), Forward, labelNormal)
	nextExitLevel := b.levelOfNextExceptionCatchingGraph()
	nextFinally, hasNextFinally := b.lastFinallyAbove(nextExitLevel)
	if hasNextFinally {
		b.addEdge(exit, nextFinally, false, false, Forward, labelUncaught)
	}
	// Make sure only incoming edge labels are matched when exiting
	var incoming []EdgeLabel
	for _, p := range b.Cfg.N(enter).PreviousNodes {
		incoming = append(incoming, b.Cfg.EdgeTo(p, enter).Label)
	}
	minLevel := nextExitLevel
	if hasNextFinally {
		minLevel = b.Cfg.N(nextFinally).Level
	}
	returns := b.exitTargetsForReturn.pick(incoming)
	continues := b.loopConditionEnterNodes.pick(incoming)
	breaks := b.loopExitNodes.pick(incoming)
	for _, nodes := range [][]NodeId{returns, continues, breaks} {
		b.addReturnEdges(exit, nodes, minLevel)
	}
	return exit
}

func (b *ControlFlowGraphBuilder) allNormalInputsAreDead(finallyEnter NodeId) bool {
	for _, p := range b.Cfg.N(finallyEnter).PreviousNodes {
		e := b.Cfg.EdgeFrom(finallyEnter, p)
		if !e.Kind.IsDead() && e.Label == labelNormal {
			return false
		}
	}
	return true
}

func (b *ControlFlowGraphBuilder) addReturnEdges(from NodeId, nodes []NodeId, minLevel uint32) {
	for _, node := range nodes {
		if _, ok := b.nonDirectJumps[node]; b.Cfg.N(node).Level < minLevel || !ok {
			continue
		}
		if b.returnPathIsBackwards(node) {
			b.addBackEdge(from, node, false, nodeLabel(node))
		} else {
			b.addEdge(from, node, false, false, Forward, nodeLabel(node))
		}
	}
}

// ExitTryExpression: (try exit node, lambda exit nodes).
func (b *ControlFlowGraphBuilder) ExitTryExpression(h Host, callCompleted bool) (NodeId, []NodeId) {
	haveNothingReturnCall := b.completePendingCalls(h)
	node := b.tryExitNodes[len(b.tryExitNodes)-1]
	b.tryExitNodes = b.tryExitNodes[:len(b.tryExitNodes)-1]
	hasFinally := b.tryHasFinally[len(b.tryHasFinally)-1]
	b.tryHasFinally = b.tryHasFinally[:len(b.tryHasFinally)-1]
	if hasFinally {
		enterFinally := b.finallyBlocksInProgress[len(b.finallyBlocksInProgress)-1]
		b.finallyBlocksInProgress = b.finallyBlocksInProgress[:len(b.finallyBlocksInProgress)-1]
		delete(b.finallyBlocksInProgressSet, b.Cfg.Kind(enterFinally).Expr)
		// If after completion the try main expression returns nothing, the edge from finally
		// exit to try exit must be dead.
		if haveNothingReturnCall && b.allNormalInputsAreDead(enterFinally) {
			exitFinally := b.Cfg.N(node).PreviousNodes[0]
			if b.Cfg.Kind(exitFinally).Kind != NFinallyBlockExit {
				panic("dfa: expected finally block exit")
			}
			b.Cfg.removeAllIncomingEdges(node)
			b.addEdge(exitFinally, node, true, true, Forward, labelNormal)
		}
	}
	exits := b.mergeDataFlowFromPostponedLambdas(h, node, callCompleted)
	b.Cfg.updateDeadStatus(node)
	b.lastNodes = append(b.lastNodes, node)
	return node, exits
}

// levelOfNextExceptionCatchingGraph: called-in-place function graphs are effectively inlined,
// exceptions go to the enclosing function.
func (b *ControlFlowGraphBuilder) levelOfNextExceptionCatchingGraph() uint32 {
	for i := len(b.graphs) - 1; i >= 0; i-- {
		if g := b.Cfg.Graph(b.graphs[i]); g.Kind != GraphAnonymousFunctionCalledInPlace {
			return b.Cfg.N(g.ExitNode).Level
		}
	}
	panic("dfa: no exception catching graph")
}

// completeFunctionCall makes a function call dead when it is completed after building its node
// (last call in try/catch blocks). Reports whether the node actually returned Nothing.
func (b *ControlFlowGraphBuilder) completeFunctionCall(h Host, node NodeId, call ExprRef) bool {
	if !hasNothingType(h, call) {
		return false
	}
	stub := b.Cfg.newNode(b.Cfg.N(node).Owner, Node{Kind: NStub}, b.Cfg.N(node).Level)
	following := b.Cfg.N(node).FollowingNodes
	edges := make([]incomingEdge, len(following))
	for i, t := range following {
		edges[i] = incomingEdge{t, b.Cfg.EdgeTo(node, t)}
	}
	b.Cfg.removeAllOutgoingEdges(node)
	b.Cfg.addEdgeRaw(node, stub, DeadForward, false, labelNormal)
	for _, e := range edges {
		kind := DeadForward
		if e.edge.Kind.IsBack() {
			kind = DeadCfgBackward
		}
		b.Cfg.addEdgeRaw(stub, e.from, kind, false, e.edge.Label)
		b.Cfg.updateDeadStatus(e.from)
		b.propagateDeadnessForward(e.from)
	}
	return true
}

// ----------------------------------- Resolvable call -----------------------------------

func (b *ControlFlowGraphBuilder) ExitQualifiedAccessExpression(h Host, expr ExprRef) NodeId {
	n := b.create(exprNode(NQualifiedAccess, expr))
	if hasNothingType(h, expr) {
		b.addNonSuccessfullyTerminatingNode(n)
	} else {
		b.addNewSimpleNode(n, false)
	}
	return n
}

func (b *ControlFlowGraphBuilder) ExitSmartCastExpression(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NSmartCastExpressionExit, expr))
}

func (b *ControlFlowGraphBuilder) ExitResolvedQualifierNode(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NResolvedQualifier, expr))
}

func (b *ControlFlowGraphBuilder) EnterCall(lambdas []DeclKey) {
	b.splitDataFlowForPostponedLambdas(lambdas)
}

// EnterCallArguments is enterCallArguments; isFunctionCall is call is FirFunctionCall ||
// call is FirCollectionLiteral. Returns the arguments enter node or unsetNode.
func (b *ControlFlowGraphBuilder) EnterCallArguments(call ExprRef, isFunctionCall bool, anonymousFunctions []DeclKey) NodeId {
	if len(anonymousFunctions) == 0 {
		b.argumentListSplitNodes = append(b.argumentListSplitNodes, unsetNode)
	} else {
		split := b.create(Node{Kind: NSplitPostponedLambdas, Expr: call})
		setSide(&b.Cfg.lambdas, split, slices.Clone(anonymousFunctions))
		for _, f := range anonymousFunctions {
			b.postponedAnonymousFunctionNodes[f] = postponedFunctionNodes{split, unsetNode}
		}
		b.argumentListSplitNodes = append(b.argumentListSplitNodes, split)
	}
	if !isFunctionCall {
		b.exitFunctionCallArgumentsNodes = append(b.exitFunctionCallArgumentsNodes, unsetNode)
		return unsetNode
	}
	enter := b.create(exprNode(NFunctionCallArgumentsEnter, call))
	exit := b.create(exprNode(NFunctionCallArgumentsExit, call))
	b.Cfg.SetExplicitReceiverExitNode(exit, enter)
	b.exitFunctionCallArgumentsNodes = append(b.exitFunctionCallArgumentsNodes, exit)
	b.addNewSimpleNode(enter, false)
	return enter
}

// ExitCallArguments: (split node, arguments exit node); unsetNode for none.
func (b *ControlFlowGraphBuilder) ExitCallArguments() (NodeId, NodeId) {
	split := b.argumentListSplitNodes[len(b.argumentListSplitNodes)-1]
	b.argumentListSplitNodes = b.argumentListSplitNodes[:len(b.argumentListSplitNodes)-1]
	if split != unsetNode {
		b.addNewSimpleNode(split, false)
	}
	exit := b.exitFunctionCallArgumentsNodes[len(b.exitFunctionCallArgumentsNodes)-1]
	b.exitFunctionCallArgumentsNodes = b.exitFunctionCallArgumentsNodes[:len(b.exitFunctionCallArgumentsNodes)-1]
	if exit != unsetNode {
		b.addNewSimpleNode(exit, false)
	}
	return split, exit
}

// ExitCallExplicitReceiver saves the last node as the explicit receiver exit of the current
// call arguments.
func (b *ControlFlowGraphBuilder) ExitCallExplicitReceiver() {
	if n := len(b.exitFunctionCallArgumentsNodes); n > 0 && b.exitFunctionCallArgumentsNodes[n-1] != unsetNode {
		b.Cfg.SetExplicitReceiverExitNode(b.exitFunctionCallArgumentsNodes[n-1], b.LastNode())
	}
}

func (b *ControlFlowGraphBuilder) EnterFunctionCall(call ExprRef) NodeId {
	return b.createSimple(exprNode(NFunctionCallEnter, call))
}

// ExitFunctionCall: isFunctionCall is functionCall is FirFunctionCall (for the Nothing check).
func (b *ControlFlowGraphBuilder) ExitFunctionCall(h Host, call ExprRef, isFunctionCall, callCompleted bool) (NodeId, []NodeId) {
	returnsNothing := isFunctionCall && hasNothingType(h, call)
	n := b.create(exprNode(NFunctionCallExit, call))
	exits := b.unifyDataFlowFromPostponedLambdas(h, n, callCompleted)
	if returnsNothing {
		b.addNonSuccessfullyTerminatingNode(n)
	} else {
		b.addNewSimpleNode(n, false)
	}
	if !returnsNothing && !callCompleted && len(b.notCompletedFunctionCalls) > 0 {
		l := &b.notCompletedFunctionCalls[len(b.notCompletedFunctionCalls)-1]
		*l = append(*l, pendingCall{n, call})
	}
	return n, exits
}

func (b *ControlFlowGraphBuilder) ExitAnnotationCall(h Host) (NodeId, []NodeId) {
	n := b.Cfg.Graph(b.CurrentGraph()).ExitNode
	return n, b.unifyDataFlowFromPostponedLambdas(h, n, true)
}

func (b *ControlFlowGraphBuilder) ExitDelegatedConstructorCall(h Host, call ExprRef, callCompleted bool) (NodeId, []NodeId) {
	n := b.create(exprNode(NDelegatedConstructorCall, call))
	exits := b.unifyDataFlowFromPostponedLambdas(h, n, callCompleted)
	b.addNewSimpleNode(n, false)
	return n, exits
}

func (b *ControlFlowGraphBuilder) ExitStringConcatenationCall(h Host, call ExprRef) (NodeId, []NodeId) {
	n := b.create(exprNode(NStringConcatenationCall, call))
	exits := b.unifyDataFlowFromPostponedLambdas(h, n, true)
	b.addNewSimpleNode(n, false)
	return n, exits
}

func (b *ControlFlowGraphBuilder) ExitLiteralExpression(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NLiteralExpression, expr))
}

func (b *ControlFlowGraphBuilder) EnterVariableDeclaration(property DeclKey) NodeId {
	return b.createSimple(declNode(NVariableDeclarationEnter, property))
}

func (b *ControlFlowGraphBuilder) ExitVariableDeclaration(property DeclKey) NodeId {
	return b.createSimple(declNode(NVariableDeclarationExit, property))
}

func (b *ControlFlowGraphBuilder) ExitVariableAssignment(expr ExprRef) NodeId {
	n := b.createSimple(exprNode(NVariableAssignment, expr))
	// Edges from each assignment to catch/finally blocks: assignment is the only thing which
	// can downgrade smart casts, and exceptions can be thrown almost anywhere.
	var nextCatch []NodeId
	if len(b.catchNodes) > 0 {
		nextCatch = b.catchNodes[len(b.catchNodes)-1]
	}
	nextExitLevel := uint32(0)
	if len(nextCatch) > 0 || len(b.finallyEnterNodes) > 0 {
		nextExitLevel = b.levelOfNextExceptionCatchingGraph()
	}
	if len(nextCatch) > 0 {
		kind := DfgForward
		if b.Cfg.N(nextCatch[0]).Level > nextExitLevel {
			kind = Forward
		}
		for _, c := range slices.Clone(nextCatch) {
			b.addEdge(n, c, false, false, kind, labelNormal)
		}
	}
	if len(b.finallyEnterNodes) > 0 {
		f := b.finallyEnterNodes[len(b.finallyEnterNodes)-1]
		kind := DfgForward
		if b.Cfg.N(f).Level > nextExitLevel {
			kind = Forward
		}
		b.addEdge(n, f, false, false, kind, labelUncaught)
	}
	return n
}

func (b *ControlFlowGraphBuilder) ExitThrowExceptionNode(expr ExprRef) NodeId {
	n := b.create(exprNode(NThrowException, expr))
	b.addNonSuccessfullyTerminatingNode(n)
	return n
}

func (b *ControlFlowGraphBuilder) ExitCheckNotNullCall(h Host, expr ExprRef, callCompleted bool) (NodeId, []NodeId) {
	n := b.create(exprNode(NCheckNotNullCall, expr))
	exits := b.unifyDataFlowFromPostponedLambdas(h, n, callCompleted)
	if hasNothingType(h, expr) {
		b.addNonSuccessfullyTerminatingNode(n)
	} else {
		b.addNewSimpleNode(n, false)
	}
	return n, exits
}

// ----------------------------------- Fake expressions -----------------------------------

// EnterFakeExpression: annotations and contract { } are resolved like calls but never
// evaluated: nodes go into a stub graph that is thrown away.
func (b *ControlFlowGraphBuilder) EnterFakeExpression() NodeId {
	return b.enterGraph(GraphOwner{}, "<compile-time expression graph>", GraphFakeCall, Node{Kind: NFakeExpressionTerminal}, Node{Kind: NFakeExpressionTerminal})
}

func (b *ControlFlowGraphBuilder) ExitFakeExpression() {
	b.popLast()
	g := b.CurrentGraph()
	b.graphs = b.graphs[:len(b.graphs)-1]
	if b.Cfg.Graph(g).Kind != GraphFakeCall {
		panic("dfa: not a fake call graph")
	}
}

// ----------------------------------- Callable references -----------------------------------

func (b *ControlFlowGraphBuilder) ExitCallableReference(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NCallableReference, expr))
}

func (b *ControlFlowGraphBuilder) ExitGetClassCall(expr ExprRef) NodeId {
	return b.createSimple(exprNode(NGetClassCall, expr))
}

// ----------------------------------- Init block -----------------------------------

func (b *ControlFlowGraphBuilder) EnterInitBlock(init DeclKey) NodeId {
	n := b.enterGraph(declOwner(init), "init block", GraphClassInitializer, declNode(NInitBlockEnter, init), declNode(NInitBlockExit, init))
	b.addEdgeIfLocalClassMember(init, n)
	return n
}

func (b *ControlFlowGraphBuilder) ExitInitBlock(init DeclKey) (NodeId, GraphId) {
	n, g := b.exitGraph()
	b.registerGraph(init, g)
	return n, g
}

// ----------------------------------- Safe calls -----------------------------------

func (b *ControlFlowGraphBuilder) EnterSafeCall(expr ExprRef) NodeId {
	enter := b.create(exprNode(NEnterSafeCall, expr))
	exit := b.create(exprNode(NExitSafeCall, expr))
	b.exitSafeCallNodes = append(b.exitSafeCallNodes, exit)
	last := b.popLast()
	if b.Cfg.Kind(last).Kind == NExitSafeCall {
		// Only the non-null branch of the previous safe call can enter this one.
		prev := b.Cfg.N(last).PreviousNodes
		b.addEdge(prev[len(prev)-1], enter, true, false, Forward, labelNormal)
	} else {
		b.addEdge(last, enter, true, false, Forward, labelNormal)
	}
	if n := len(b.elvisRhsEnterNodes); n > 0 && b.elvisRhsEnterNodes[n-1].lhs == expr {
		// Can skip the null edge directly to elvis RHS.
		b.addEdge(last, b.elvisRhsEnterNodes[n-1].rhs, true, false, Forward, labelNormal)
	} else {
		b.addEdge(last, exit, true, false, Forward, labelNormal)
	}
	b.lastNodes = append(b.lastNodes, enter)
	b.splitDataFlowForPostponedLambdas(nil)
	return enter
}

func (b *ControlFlowGraphBuilder) ExitSafeCall(h Host) (NodeId, []NodeId) {
	exit := b.exitSafeCallNodes[len(b.exitSafeCallNodes)-1]
	b.exitSafeCallNodes = b.exitSafeCallNodes[:len(b.exitSafeCallNodes)-1]
	b.addNewSimpleNode(exit, false)
	// Safe calls only have one user-specified branch, so if any lambdas were postponed, they
	// still are.
	exits := b.mergeDataFlowFromPostponedLambdas(h, exit, false)
	b.Cfg.updateDeadStatus(exit)
	return exit, exits
}

// ----------------------------------- Elvis -----------------------------------

func (b *ControlFlowGraphBuilder) EnterElvis(expr, lhs ExprRef) {
	rhs := b.create(exprNode(NElvisRhsEnter, expr))
	b.elvisRhsEnterNodes = append(b.elvisRhsEnterNodes, struct {
		rhs NodeId
		lhs ExprRef
	}{rhs, lhs})
	b.splitDataFlowForPostponedLambdas(nil)
}

// ExitElvisLhs: (lhs exit, lhs is not null, rhs enter).
func (b *ControlFlowGraphBuilder) ExitElvisLhs(h Host, expr, lhs ExprRef) (NodeId, NodeId, NodeId) {
	exit := b.create(exprNode(NElvisExit, expr))
	b.exitElvisExpressionNodes = append(b.exitElvisExpressionNodes, exit)
	lhsExit := b.create(exprNode(NElvisLhsExit, expr))
	b.popAndAddEdge(lhsExit, Forward)
	notNull := b.create(exprNode(NElvisLhsIsNotNull, expr))
	t, ok := h.ResolvedType(lhs)
	lhsIsNull := ok && ts.IsNullableNothing(t)
	b.addEdge(lhsExit, notNull, true, lhsIsNull, Forward, labelNormal)
	b.addEdge(notNull, exit, false, false, Forward, labelNormal)
	rhsEnter := b.elvisRhsEnterNodes[len(b.elvisRhsEnterNodes)-1].rhs
	b.elvisRhsEnterNodes = b.elvisRhsEnterNodes[:len(b.elvisRhsEnterNodes)-1]
	// Can only have a previous node if the LHS is a safe call.
	propagate := len(b.Cfg.N(rhsEnter).PreviousNodes) == 0
	b.addEdge(lhsExit, rhsEnter, propagate, false, Forward, labelNormal)
	b.lastNodes = append(b.lastNodes, rhsEnter)
	return lhsExit, notNull, rhsEnter
}

func (b *ControlFlowGraphBuilder) ExitElvis(h Host, lhsIsNotNull, callCompleted bool) (NodeId, []NodeId) {
	exit := b.exitElvisExpressionNodes[len(b.exitElvisExpressionNodes)-1]
	b.exitElvisExpressionNodes = b.exitElvisExpressionNodes[:len(b.exitElvisExpressionNodes)-1]
	returnsNothing := callCompleted && hasNothingType(h, b.Cfg.Kind(exit).Expr)
	if returnsNothing {
		b.addNonSuccessfullyTerminatingNode(exit)
	} else {
		b.addNewSimpleNode(exit, lhsIsNotNull)
	}
	exits := b.mergeDataFlowFromPostponedLambdas(h, exit, callCompleted)
	if !returnsNothing {
		b.Cfg.updateDeadStatus(exit)
	}
	return exit, exits
}

// -------------------------------------------------------------------------------------------

// Release recycles the graph's nodes: b and every NodeId of its graph are unusable afterwards.
func (b *ControlFlowGraphBuilder) Release() {
	releaseNodes(b.Cfg.Nodes)
	b.Cfg.Nodes = nil
}

func (b *ControlFlowGraphBuilder) Reset() {
	clear(b.enterToLocalClassesMembers)
	b.postponedLambdaExits = b.postponedLambdaExits[:0]
	b.lastNodes = b.lastNodes[:0]
}

// ----------------------------------- Edge utils -----------------------------------

func (b *ControlFlowGraphBuilder) addNewSimpleNode(node NodeId, isDead bool) {
	kind := Forward
	if isDead {
		kind = DeadForward
	}
	b.addEdge(b.popLast(), node, true, false, kind, labelNormal)
	b.lastNodes = append(b.lastNodes, node)
}

func (b *ControlFlowGraphBuilder) addNonSuccessfullyTerminatingNode(node NodeId) {
	b.popAndAddEdge(node, Forward)
	stub := b.create(Node{Kind: NStub})
	b.addEdge(node, stub, true, false, Forward, labelNormal)
	b.lastNodes = append(b.lastNodes, stub)
}

func (b *ControlFlowGraphBuilder) popAndAddEdge(to NodeId, preferredKind EdgeKind) {
	b.addEdge(b.popLast(), to, true, false, preferredKind, labelNormal)
}

func (b *ControlFlowGraphBuilder) addEdge(from, to NodeId, propagateDeadness, isDead bool, preferredKind EdgeKind, label EdgeLabel) {
	kind := preferredKind
	if isDead || b.Cfg.IsDead(from) || b.Cfg.IsDead(to) {
		kind = preferredKind.ToDead()
	}
	b.Cfg.addEdgeRaw(from, to, kind, propagateDeadness, label)
}

func (b *ControlFlowGraphBuilder) addEdgeToSubGraph(from, to NodeId) {
	wasDead := b.Cfg.IsDead(to)
	isDead := wasDead || b.Cfg.IsDead(from)
	// Can only add control flow since data flow for every node that follows to has already
	// been computed.
	kind := CfgForward
	if isDead {
		kind = DeadForward
	}
	b.Cfg.addEdgeRaw(from, to, kind, true, labelNormal)
	if isDead && !wasDead {
		b.propagateDeadnessForward(to)
	}
}

func (b *ControlFlowGraphBuilder) addBackEdge(from, to NodeId, isDead bool, label EdgeLabel) {
	kind := CfgBackward
	if isDead || b.Cfg.IsDead(from) || b.Cfg.IsDead(to) {
		kind = DeadCfgBackward
	}
	b.Cfg.addEdgeRaw(from, to, kind, false, label)
}

// propagateDeadnessForward is recursive upstream; an explicit stack keeps the same visiting
// order without deep recursion.
func (b *ControlFlowGraphBuilder) propagateDeadnessForward(node NodeId) {
	if !b.Cfg.IsDead(node) {
		return
	}
	type frame struct {
		following []NodeId
		i         int
		from      NodeId
	}
	stack := []frame{{slices.Clone(b.Cfg.N(node).FollowingNodes), 0, node}}
	for len(stack) > 0 {
		top := &stack[len(stack)-1]
		if top.i >= len(top.following) {
			stack = stack[:len(stack)-1]
			continue
		}
		next, from := top.following[top.i], top.from
		top.i++
		kind := b.Cfg.EdgeTo(from, next).Kind
		if b.Cfg.killEdge(from, next, false) && !kind.IsBack() && kind.UsedInCfa() {
			b.Cfg.updateDeadStatus(next)
			if b.Cfg.IsDead(next) {
				stack = append(stack, frame{slices.Clone(b.Cfg.N(next).FollowingNodes), 0, next})
			}
		}
	}
}

// hasNothingType is FirExpression.hasNothingType.
func hasNothingType(h Host, e ExprRef) bool {
	t, ok := h.ResolvedType(e)
	return ok && ts.IsNothing(t)
}

func hasRegularDefaultValue(h Host, parameter DeclKey) bool {
	p, ok := HirDecl(h.HirFile(), parameter).Kind.(*hir.ValueParameterDecl)
	return ok && p.DefaultValue != nil && p.Kind == hir.ParamRegular
}

// isGraphOwner: is d a FirControlFlowGraphOwner?
func isGraphOwner(d *hir.Decl) bool {
	switch d.Kind.(type) {
	case *hir.FunctionDecl, *hir.ConstructorDecl, *hir.AccessorDecl, *hir.PropertyDecl, *hir.FieldDecl, *hir.AnonymousInitializerDecl,
		*hir.ClassDecl, *hir.EnumEntryDecl, *hir.ValueParameterDecl, *hir.AnonymousFunctionDecl:
		return true
	}
	return false
}

// memberShouldHaveGraph is memberShouldHaveGraph.
func memberShouldHaveGraph(file *hir.File, body sema.BodyId, d *hir.Decl) bool {
	if p, ok := d.Kind.(*hir.PropertyDecl); ok {
		if p.Initializer != nil || p.Delegate != nil {
			return true
		}
		if p.BackingField != 0 {
			bf, ok := HirDecl(file, DeclKey{body, p.BackingField}).Kind.(*hir.BackingFieldDecl)
			return ok && !bf.IsDefault
		}
		return false
	}
	return true
}

// isUsedForClass is isUsedInControlFlowGraphBuilderForClass.
func isUsedForClass(d *hir.Decl) bool {
	switch d.Kind.(type) {
	case *hir.PropertyDecl:
		return d.Modifiers&hir.ModInCompanionBlock == 0
	case *hir.FunctionDecl, *hir.AccessorDecl, *hir.ClassDecl, *hir.EnumEntryDecl:
		return false
	}
	return true
}

// isUsedForStatic is isUsedInControlFlowGraphBuilderForStatic.
func isUsedForStatic(d *hir.Decl) bool {
	switch k := d.Kind.(type) {
	case *hir.PropertyDecl:
		return d.Modifiers&hir.ModInCompanionBlock != 0
	case *hir.ClassDecl:
		return !k.IsAnonymousObject && d.Modifiers&hir.ModCompanion != 0
	case *hir.EnumEntryDecl:
		return true
	}
	return false
}

// forEachGraphOwner is List<FirElement>.forEachGraphOwner.
func forEachGraphOwner(file *hir.File, body sema.BodyId, members []sema.DeclId, f func(DeclKey)) {
	for _, m := range members {
		key := DeclKey{body, m}
		d := HirDecl(file, key)
		if isGraphOwner(d) && memberShouldHaveGraph(file, body, d) {
			f(key)
		}
		if p, ok := d.Kind.(*hir.PropertyDecl); ok {
			if p.Getter != 0 {
				f(DeclKey{body, p.Getter})
			}
			if p.Setter != 0 {
				f(DeclKey{body, p.Setter})
			}
		}
	}
}

// isThisDelegating is delegatedConstructor?.isThis == true (syntactic).
func isThisDelegating(file *hir.File, ctor DeclKey) bool {
	c, ok := HirDecl(file, ctor).Kind.(*hir.ConstructorDecl)
	if !ok || c.DelegatedCall == nil {
		return false
	}
	call, ok := hirBody(file, c.DelegatedCall.Body).Expr(c.DelegatedCall.Root).Kind.(*hir.DelegatedConstructorCall)
	return ok && call.IsThis
}
