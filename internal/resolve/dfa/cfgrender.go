package dfa

// Port of CFGNodeRenderer.kt and ControlFlowGraphRenderer.kt (compiler/fir/semantics.api
// .../resolve/dfa/cfg) of kotlinc 2.4.21 (Kotlin project, Apache License 2.0), via
// crates/kestrel_resolve/src/dfa/cfg/render.rs.
//
// Produces the .dot dumps of // DUMP_CFG tests. Rendering of FIR elements inside labels
// (FirRenderer output such as R|<local>/s|) belongs to body resolution: it is asked through
// CfgRenderHost.

import (
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// CfgRenderHost renders the FIR elements of nodes.
type CfgRenderHost interface {
	HirFile() *hir.File
	// FileName is FirFile.name (foo.kt).
	FileName(file sema.FileId) string
	// RenderElement is FirRenderer(annotationRenderer = null, callArgumentsRenderer =
	// FirCallNoArgumentsRenderer()).renderElementAsString(e).
	RenderElement(e ExprRef) string
	// RenderCalleeReference is the same renderer applied to calleeReference (false when there
	// is no callee reference).
	RenderCalleeReference(e ExprRef) (string, bool)
	// Render is e.render() (default FirRenderer).
	Render(e ExprRef) string
	// RenderCallableDeclaration is renderAsCallableDeclarationString(property).
	RenderCallableDeclaration(d DeclKey) string
	// ResolvedQualifierClassId is FirResolvedQualifier.classId.
	ResolvedQualifierClassId(e ExprRef) (sema.ClassId, bool)
	// OperatorToken is operation.operator of a comparison or equality operator call.
	OperatorToken(e ExprRef) string
	// LoopLabel is the label name of a loop.
	LoopLabel(l LoopRef) (string, bool)
	// RenderCallableId is fir.symbol.callableId of a function (FunctionExitNode.label).
	RenderCallableId(function DeclKey) string
}

// RenderOptions is ControlFlowGraphRenderOptions.
type RenderOptions struct {
	RenderLevels bool
	RenderFlow   bool
}

func orNull(s string, ok bool) string {
	if !ok {
		return "null"
	}
	return s
}

// RenderNode is CFGNode.render().
func RenderNode(cfg *Cfg, r CfgRenderHost, n NodeId) string {
	ownerName := func() string { return cfg.Graph(cfg.N(n).Owner).Name }
	op := func(isAnd bool) string {
		if isAnd {
			return "&&"
		}
		return "||"
	}
	loopType := func(l LoopRef) string {
		if l.IsDoWhile {
			return "do-while"
		}
		return "while"
	}
	k := cfg.Kind(n)
	switch k.Kind {
	case NFunctionEnter:
		return "Enter function " + ownerName()
	case NFunctionExit:
		return "Exit function " + ownerName()
	case NLocalFunctionDeclaration:
		return "Local function declaration"
	case NBlockEnter:
		return "Enter block"
	case NBlockExit:
		return "Exit block"
	case NWhenEnter:
		return "Enter when"
	case NWhenBranchConditionEnter:
		if k.Flag {
			return "Enter when branch condition \"else\""
		}
		return "Enter when branch condition "
	case NWhenBranchConditionExit:
		return "Exit when branch condition"
	case NWhenBranchResultEnter:
		return "Enter when branch result"
	case NWhenBranchResultExit:
		return "Exit when branch result"
	case NWhenSyntheticElseBranch:
		return "Synthetic else branch"
	case NWhenExit:
		return "Exit when"
	case NLoopEnter:
		return "Enter " + loopType(k.Loop) + " loop"
	case NLoopBlockEnter:
		return "Enter loop block"
	case NLoopBlockExit:
		return "Exit loop block"
	case NLoopConditionEnter:
		return "Enter loop condition"
	case NLoopConditionExit:
		return "Exit loop condition"
	case NLoopExit:
		return "Exit " + loopType(k.Loop) + " loop"
	case NQualifiedAccess:
		return "Access variable " + orNull(r.RenderCalleeReference(k.Expr))
	case NResolvedQualifier:
		c, ok := r.ResolvedQualifierClassId(k.Expr)
		if !ok {
			return "Access qualifier null"
		}
		return "Access qualifier " + c.String()
	case NComparisonExpression:
		return "Comparison " + r.OperatorToken(k.Expr)
	case NTypeOperatorCall:
		return "Type operator: \"" + r.RenderElement(k.Expr) + "\""
	case NSmartCastExpressionExit:
		return "Smart cast: \"" + r.RenderElement(k.Expr) + "\""
	case NEqualityOperatorCall:
		return "Equality operator " + r.OperatorToken(k.Expr)
	case NJump:
		return "Jump: " + r.Render(k.Expr)
	case NStub:
		return "Stub"
	case NCheckNotNullCall:
		return "Check not null: " + r.RenderElement(k.Expr)
	case NLiteralExpression:
		return "Const: " + r.Render(k.Expr)
	case NVariableDeclarationEnter:
		return "Enter variable declaration: " + r.RenderCallableDeclaration(k.Decl)
	case NVariableDeclarationExit:
		return "Exit variable declaration: " + r.RenderCallableDeclaration(k.Decl)
	case NVariableAssignment:
		return "Assignment: " + orNull(r.RenderCalleeReference(k.Expr))
	case NFunctionCallArgumentsEnter:
		return "Function call arguments enter"
	case NFunctionCallArgumentsExit:
		return "Function call arguments exit"
	case NFunctionCallEnter:
		return "Function call enter: " + r.RenderElement(k.Expr)
	case NFunctionCallExit:
		return "Function call exit: " + r.RenderElement(k.Expr)
	case NDelegatedConstructorCall:
		return "Delegated constructor call: " + r.RenderElement(k.Expr)
	case NStringConcatenationCall:
		return "String concatenation call: " + r.RenderElement(k.Expr)
	case NThrowException:
		return "Throw: " + r.RenderElement(k.Expr)
	case NTryExpressionEnter:
		return "Try expression enter"
	case NTryMainBlockEnter:
		return "Try main block enter"
	case NTryMainBlockExit:
		return "Try main block exit"
	case NCatchClauseEnter:
		return "Catch enter"
	case NCatchClauseExit:
		return "Catch exit"
	case NFinallyBlockEnter:
		return "Enter finally"
	case NFinallyBlockExit:
		return "Exit finally"
	case NTryExpressionExit:
		return "Try expression exit"
	case NBooleanOperatorEnter:
		return "Enter " + op(k.Flag)
	case NBooleanOperatorExitLeftOperand:
		return "Exit left part of " + op(k.Flag)
	case NBooleanOperatorEnterRightOperand:
		return "Enter right part of " + op(k.Flag)
	case NBooleanOperatorExit:
		return "Exit " + op(k.Flag)
	case NPropertyInitializerEnter:
		return "Enter property"
	case NPropertyInitializerExit:
		return "Exit property"
	case NDelegateExpressionExit:
		return "Exit property delegate"
	case NFieldInitializerEnter:
		return "Enter field"
	case NFieldInitializerExit:
		return "Exit field"
	case NInitBlockEnter:
		return "Enter init block"
	case NInitBlockExit:
		return "Exit init block"
	case NEnterSafeCall:
		return "Enter safe call"
	case NExitSafeCall:
		return "Exit safe call"
	case NWhenSubjectExpressionExit:
		return "Exit $subj"
	case NSplitPostponedLambdas:
		return "Postponed enter to lambda"
	case NPostponedLambdaExit:
		return "Postponed exit from lambda"
	case NMergePostponedLambdaExits:
		return "Merge postponed lambda exits"
	case NAnonymousFunctionExpression:
		return "Exit anonymous function expression"
	case NAnonymousFunctionCapture:
		return "Anonymous function capture"
	case NFileEnter:
		return "Enter file " + r.FileName(k.File)
	case NFileExit:
		return "Exit file " + r.FileName(k.File)
	case NClassEnter:
		return "Enter class " + ownerName()
	case NClassExit:
		return "Exit class " + ownerName()
	case NStaticEnter:
		return "Enter static " + ownerName()
	case NStaticExit:
		return "Exit static " + ownerName()
	case NLocalClassExit:
		return "Local class declaration"
	case NEnumEntryEnter:
		return "Enter enum entry " + ownerName()
	case NEnumEntryExit:
		return "Exit enum entry " + ownerName()
	case NAnonymousObjectEnter:
		return "Enter anonymous object"
	case NAnonymousObjectExpressionExit:
		return "Exit anonymous object expression"
	case NFakeExpressionTerminal:
		return "Enter or exit fake expression"
	case NEnterValueParameter, NEnterDefaultArguments:
		return "Enter default value of " + HirDecl(r.HirFile(), k.Decl).Name.String()
	case NExitDefaultArguments, NExitValueParameter:
		return "Exit default value of " + HirDecl(r.HirFile(), k.Decl).Name.String()
	case NElvisLhsExit:
		return "Exit lhs of ?:"
	case NElvisLhsIsNotNull:
		return "Lhs of ?: is not null"
	case NElvisRhsEnter:
		return "Enter rhs of ?:"
	case NElvisExit:
		return "Exit ?:"
	case NCallableReference:
		return "Callable reference: " + r.RenderElement(k.Expr)
	case NGetClassCall:
		return "::class call"
	}
	panic(fmt.Sprintf("dfa: unknown node kind %d", k.Kind))
}

// RenderEdgeLabel is EdgeLabel.label (false: no label).
func RenderEdgeLabel(cfg *Cfg, r CfgRenderHost, label EdgeLabel) (string, bool) {
	switch label.Kind {
	case NormalPath:
		return "", false
	case UncaughtExceptionPath:
		return "onUncaughtException", true
	case PostponedPath:
		return "Postponed", true
	case CapturedByValue:
		return "CapturedByValue", true
	}
	k := cfg.Kind(label.Node)
	switch k.Kind {
	case NFunctionExit:
		return "return@" + r.RenderCallableId(k.Decl), true
	case NLoopConditionEnter:
		if l, ok := r.LoopLabel(k.Loop); ok {
			return "continue@" + l, true
		}
		return "continue", true
	case NLoopExit:
		if l, ok := r.LoopLabel(k.Loop); ok {
			return "break@" + l, true
		}
		return "break", true
	}
	panic(fmt.Sprintf("dfa: not an edge label: %d", k.Kind))
}

type cfgRenderer struct {
	cfg              *Cfg
	r                CfgRenderHost
	options          RenderOptions
	out              strings.Builder
	indent           int
	nodeCounter      int
	clusterCounter   int
	syntheticIndices map[ExprRef]int
}

func (rd *cfgRenderer) line(s string) {
	for range rd.indent {
		rd.out.WriteString("    ")
	}
	rd.out.WriteString(s)
	rd.out.WriteByte('\n')
}

type indexedNode struct {
	node  NodeId
	index int
}

func (rd *cfgRenderer) renderPartialGraph(g GraphId) {
	topo := Topological(rd.cfg, g)
	nodes := make(map[NodeId]int, len(topo))
	ordered := make([]indexedNode, 0, len(topo))
	for _, n := range topo {
		nodes[n] = rd.nodeCounter
		ordered = append(ordered, indexedNode{n, rd.nodeCounter})
		rd.nodeCounter++
	}
	minLevel := rd.cfg.N(rd.cfg.Graph(g).EnterNode).Level
	var renderable []indexedNode
	for _, x := range ordered {
		if rd.cfg.N(x.node).Level >= minLevel {
			renderable = append(renderable, x)
		}
	}
	rd.renderNodes(renderable)
	rd.renderEdges(ordered, nodes)
	rd.out.WriteByte('\n')
}

func (rd *cfgRenderer) renderNodes(nodes []indexedNode) {
	color := "red"
	for _, x := range nodes {
		kind := rd.cfg.Kind(x.node)
		if kind.IsEnterNodeMarker() {
			rd.line(fmt.Sprintf("subgraph cluster_%d {", rd.clusterCounter))
			rd.clusterCounter++
			rd.indent++
			rd.line("color=" + color)
			color = "blue"
		}
		var attributes []string
		header := RenderNode(rd.cfg, rd.r, x.node)
		if rd.options.RenderLevels {
			header = fmt.Sprintf("%s [%d]", header, rd.cfg.N(x.node).Level)
		}
		flowInfo := ""
		if rd.options.RenderFlow && rd.cfg.FlowInitialized(x.node) {
			flowInfo = rd.renderFlow(x.node)
		}
		if flowInfo != "" {
			attributes = append(attributes, fmt.Sprintf("label=< <TABLE BORDER=\"0\"><TR><TD>%s</TD></TR><TR><TD ALIGN=\"LEFT\" BALIGN=\"LEFT\">%s</TD></TR></TABLE> >", html(header), flowInfo))
		} else {
			attributes = append(attributes, "label=\""+strings.ReplaceAll(header, "\"", "")+"\"")
		}
		graph := rd.cfg.Graph(rd.cfg.N(x.node).Owner)
		fill := ""
		switch {
		case rd.cfg.IsDead(x.node):
			fill = "gray"
		case x.node == graph.EnterNode || x.node == graph.ExitNode:
			fill = "red"
		case kind.IsUnion():
			fill = "yellow"
		}
		if fill != "" {
			attributes = append(attributes, "style=\"filled\"", "fillcolor="+fill)
		}
		rd.line(fmt.Sprintf("%d [%s];", x.index, strings.Join(attributes, " ")))
		if kind.IsExitNodeMarker() {
			rd.indent--
			rd.line("}")
		}
	}
}

// edgeStyle: "" when the edge has no style.
func (rd *cfgRenderer) edgeStyle(e Edge) string {
	var parts []string
	if !e.Kind.UsedInDfa() && !e.Kind.UsedInDeadDfa() {
		parts = append(parts, "color=green")
	} else if !e.Kind.UsedInCfa() {
		parts = append(parts, "color=red")
	}
	if e.Kind.IsDead() {
		parts = append(parts, "style=dotted")
	} else if e.Kind.IsBack() {
		parts = append(parts, "style=dashed")
	}
	if l, ok := RenderEdgeLabel(rd.cfg, rd.r, e.Label); ok {
		parts = append(parts, "label=\""+l+"\"")
	}
	if len(parts) == 0 {
		return ""
	}
	return "[" + strings.Join(parts, " ") + "]"
}

func joinInts(xs []int) string {
	s := make([]string, len(xs))
	for i, x := range xs {
		s[i] = strconv.Itoa(x)
	}
	return strings.Join(s, " ")
}

func (rd *cfgRenderer) renderEdges(ordered []indexedNode, nodes map[NodeId]int) {
	type group struct {
		style   string
		indices []int
	}
	for _, x := range ordered {
		var groups []group
		for _, next := range rd.cfg.N(x.node).FollowingNodes {
			style := rd.edgeStyle(rd.cfg.EdgeTo(x.node, next))
			idx, ok := nodes[next]
			if !ok {
				panic("dfa: following node not rendered")
			}
			found := false
			for i := range groups {
				if groups[i].style == style {
					groups[i].indices = append(groups[i].indices, idx)
					found = true
					break
				}
			}
			if !found {
				groups = append(groups, group{style, []int{idx}})
			}
		}
		// sortedBy { it.key }: nulls (no style) first, then string order.
		slices.SortStableFunc(groups, func(a, b group) int { return strings.Compare(a.style, b.style) })
		for _, g := range groups {
			slices.Sort(g.indices)
			if g.style != "" {
				rd.line(fmt.Sprintf("%d -> {%s} %s;", x.index, joinInts(g.indices), g.style))
			} else {
				rd.line(fmt.Sprintf("%d -> {%s};", x.index, joinInts(g.indices)))
			}
		}
		var sub []int
		for _, g := range rd.cfg.SubGraphs(x.node) {
			if i, ok := nodes[rd.cfg.Graph(g).EnterNode]; ok {
				sub = append(sub, i)
			}
		}
		if len(sub) > 0 {
			slices.Sort(sub)
			rd.line(fmt.Sprintf("%d -> {%s} [style=dashed];", x.index, joinInts(sub)))
		}
	}
}

func (rd *cfgRenderer) variableName(v DataFlowVariable) string {
	if v.Real != nil {
		return html(v.Real.String())
	}
	i, ok := rd.syntheticIndices[v.Synthetic]
	if !ok {
		i = len(rd.syntheticIndices)
		rd.syntheticIndices[v.Synthetic] = i
	}
	return "#" + strconv.Itoa(i)
}

type namedText struct{ name, text string }

func compareNamed(a, b namedText) int {
	if c := strings.Compare(a.name, b.name); c != 0 {
		return c
	}
	return strings.Compare(a.text, b.text)
}

// renderFlow is PersistentFlow.renderHtmlLike().
func (rd *cfgRenderer) renderFlow(node NodeId) string {
	flow := &rd.cfg.Flow(node).Flow
	var outputs []namedText
	for _, variable := range flow.AllVariablesForDebug() {
		name := rd.variableName(variable)
		var text strings.Builder
		text.WriteString("<BR/><B>" + name + "</B>")
		if variable.Real != nil {
			if aliased := flow.UnwrapRealVariable(variable.Real); !aliased.Equal(variable.Real) {
				text.WriteString(" = " + html(aliased.String()))
			} else if s, ok := flow.TypeStatement(variable); ok {
				text.WriteString(": " + html(s.RenderType()))
			}
		} else {
			text.WriteString(" = '" + html(rd.r.Render(variable.Synthetic)) + "'")
		}
		var imps []namedText
		if list, ok := flow.Implications(variable); ok {
			for _, i := range list.Items() {
				effectName := rd.variableName(i.Effect.Variable())
				var effect string
				if i.Effect.IsType {
					effect = effectName + ": " + html(i.Effect.Type.RenderType())
				} else {
					effect = effectName + " " + html(i.Effect.Operation.Operation.String())
				}
				imps = append(imps, namedText{effectName, "<BR/> " + html(i.Condition.Operation.String()) + " =&gt; " + effect})
			}
		}
		slices.SortFunc(imps, compareNamed)
		for _, t := range imps {
			text.WriteString(t.text)
		}
		text.WriteString("<BR/>")
		outputs = append(outputs, namedText{name, text.String()})
	}
	slices.SortFunc(outputs, compareNamed)
	var out strings.Builder
	for _, t := range outputs {
		out.WriteString(t.text)
	}
	return out.String()
}

func html(s string) string {
	return strings.NewReplacer("&", "&amp;", ">", "&gt;", "<", "&lt;", "\n", "<BR/>").Replace(s)
}

// Topological is ControlFlowGraph.topological(): all nodes reachable from the enter node
// (subgraphs included), in topological order (non-recursive DFS).
func Topological(cfg *Cfg, g GraphId) []NodeId {
	const (
		visiting = 1
		visited  = 2
	)
	states := map[NodeId]uint8{}
	stack := []NodeId{cfg.Graph(g).EnterNode}
	var out []NodeId
	for len(stack) > 0 {
		node := stack[len(stack)-1]
		switch states[node] {
		case 0:
			states[node] = visiting
			following := cfg.N(node).FollowingNodes
			for i := len(following) - 1; i >= 0; i-- {
				if states[following[i]] == 0 {
					stack = append(stack, following[i])
				}
			}
		case visiting:
			states[node] = visited
			stack = stack[:len(stack)-1]
			out = append(out, node)
		default:
			stack = stack[:len(stack)-1]
		}
	}
	slices.Reverse(out)
	return out
}

// RenderGraphs is renderCompleteGraph + renderPartialGraph for each root graph
// (FirElement.renderControlFlowGraphTo: roots are the graphs that are not subgraphs, in FIR
// tree order).
func RenderGraphs(cfg *Cfg, r CfgRenderHost, graphName string, roots []GraphId, options RenderOptions) string {
	sanitized := strings.ReplaceAll(graphName, ".", "_")
	if sanitized != "" && sanitized[0] >= '0' && sanitized[0] <= '9' {
		sanitized = "_" + sanitized
	}
	rd := &cfgRenderer{cfg: cfg, r: r, options: options, syntheticIndices: map[ExprRef]int{}}
	rd.line("digraph " + sanitized + " {")
	rd.indent++
	rd.line("graph [nodesep=3]")
	rd.line("node [shape=box penwidth=2]")
	rd.line("edge [penwidth=2]")
	rd.out.WriteByte('\n')
	for _, g := range roots {
		rd.renderPartialGraph(g)
	}
	rd.indent--
	rd.line("}")
	return rd.out.String()
}

// RootGraphs are the root graphs (not subgraphs, not discarded/fake) in creation order.
func RootGraphs(cfg *Cfg) []GraphId {
	var out []GraphId
	for i := range cfg.Graphs {
		g := GraphId(i)
		graph := cfg.Graph(g)
		if graph.Declaration.Kind != OwnerNone && len(graph.Nodes) > 0 && !cfg.IsSubGraph(g) {
			out = append(out, g)
		}
	}
	return out
}
