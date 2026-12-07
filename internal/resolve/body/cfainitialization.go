package body

// Port of crates/kestrel_resolve/src/body/cfa/initialization.rs, itself a port of
// compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/cfa/
// {FirPropertyInitializationAnalyzer,VariableInitializationCheckProcessor}.kt and
// cfa/util/PropertyInitializationInfoCollector.kt of kotlinc 2.4.21 (Kotlin project, Apache
// License 2.0). The collector only tracks the variables that are checked (filterProperties): the
// ranges of different variables do not influence each other. declaredVariablesInLoop is recorded
// while the declarations are resolved instead of being collected from the tree afterwards.

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// unsetCfgNode is an unset node reference of the graph (ExplicitReceiverExitNode).
const unsetCfgNode = ^dfa.NodeId(0)

// initializationData is PropertyInitializationInfoData + PropertyInitializationInfoCollector.
type initializationData struct {
	b *Transformer
	// receiver is the class whose members are tracked; 0 for local variables and top-level
	// properties.
	receiver sema.ClassSymbol
	// tracked are the tracked variables (filterProperties).
	tracked              []sema.CallableSymbol
	index                map[sema.CallableSymbol]event
	declaredInRepeatable []declaredIn
	// container is the declaration the tracked properties are members of
	// (getContainingSymbol), as the declaration of its graph; hasContainer false for local
	// variables.
	container    dfa.GraphOwner
	hasContainer bool
}

func newInitializationData(b *Transformer, receiver sema.ClassSymbol, tracked []sema.CallableSymbol, declared []declaredIn, container dfa.GraphOwner, hasContainer bool) *initializationData {
	index := make(map[sema.CallableSymbol]event, len(tracked))
	for i, s := range tracked {
		index[s] = event(i)
	}
	return &initializationData{b: b, receiver: receiver, tracked: tracked, index: index, declaredInRepeatable: declared, container: container, hasContainer: hasContainer}
}

func (d *initializationData) event(symbol sema.CallableSymbol) (event, bool) {
	e, ok := d.index[symbol]
	return e, ok
}

// symbolIfOurs is toSymbolIfOurs.
func (d *initializationData) symbolIfOurs(access accessFacts, hasAccess bool, symbol sema.CallableSymbol) (event, bool) {
	if symbol == 0 || !isPropertySymbol(symbol) {
		return 0, false
	}
	receiver := receiverFacts{kind: receiverOther}
	if hasAccess {
		receiver = access.receiver
	}
	if !receiver.isThisOf(d.receiver) {
		return 0, false
	}
	return d.event(symbol)
}

// declaredEvent is the event of the declaration of a node (node.fir.symbol).
func (d *initializationData) declaredEvent(key dfa.DeclKey) (event, bool) {
	s := d.b.cfaSymbol(key)
	if s == 0 {
		return 0, false
	}
	return d.event(s)
}

func (d *initializationData) removeDeclaredIn(r repeatable, data pathInfo) pathInfo {
	for _, x := range d.declaredInRepeatable {
		if x.repeatable == r {
			if e, ok := d.event(x.symbol); ok {
				data = data.removeRange(e)
			}
		}
	}
	return data
}

// visitSubGraph: when looking for initializations of member properties, the subgraphs of member
// functions are skipped: all properties are assumed to be initialized there.
func (d *initializationData) visitSubGraph(cfg *dfa.Cfg, node dfa.NodeId, _ dfa.GraphId) bool {
	return d.receiver == 0 || cfg.Kind(node).Kind != dfa.NClassExit || cfg.Graph(cfg.N(node).Owner).ExitNode != node
}

func (d *initializationData) visitEdge(cfg *dfa.Cfg, from, to dfa.NodeId, metadata dfa.Edge, data pathInfo) pathInfo {
	result := pathAwareVisitEdge(cfg, from, to, metadata, data)
	if !metadata.Kind.IsBack() {
		return result
	}
	var r repeatable
	switch f, t := cfg.Kind(from), cfg.Kind(to); {
	case f.Kind == dfa.NPostponedLambdaExit:
		r = lambdaRepeatable(f.Decl)
	case t.Kind == dfa.NLoopEnter || t.Kind == dfa.NLoopBlockEnter || t.Kind == dfa.NLoopConditionEnter:
		r = loopRepeatable(t.Loop.Expr)
	default:
		// The above handles all possible back edges.
		return result
	}
	// Upstream filters the data of the source node, not the result of the edge.
	return d.removeDeclaredIn(r, data)
}

func (d *initializationData) visitNode(cfg *dfa.Cfg, node dfa.NodeId, data pathInfo) pathInfo {
	n := cfg.Kind(node)
	switch n.Kind {
	case dfa.NVariableAssignment:
		a, ok := d.b.cfaAssignment(n.Expr)
		if !ok {
			return data
		}
		if e, ok := d.symbolIfOurs(a.access, a.hasAccess, a.symbol); ok {
			return data.addRange(e, exactlyOnceAt(node))
		}
	case dfa.NQualifiedAccess:
		access, ok := d.b.cfaAccess(n.Expr)
		if !ok || access.isInvokeReceiver {
			return data
		}
		if e, ok := d.symbolIfOurs(access, true, access.symbol); ok {
			return data.addRangeIfEmpty(e, rangeAtNode{rng: contract.Zero, location: noLocation, mustBeLateinit: true})
		}
	case dfa.NVariableDeclarationExit:
		e, ok := d.declaredEvent(n.Decl)
		if !ok {
			return data
		}
		if p, ok := d.b.cfaDecl(n.Decl).Kind.(*hir.PropertyDecl); ok && (p.Initializer != nil || p.Delegate != nil) {
			return data.overwriteRange(e, exactlyOnceAt(node))
		}
		return data.removeRange(e)
	case dfa.NPropertyInitializerExit:
		e, ok := d.declaredEvent(n.Decl)
		if !ok {
			return data
		}
		// A member property without nodes between the enter and exit node of its initializer is
		// not initialized by its declaration, unless its initializer was resolved before this
		// graph was built (see cfa "Implicit types").
		previous := cfg.N(node).PreviousNodes
		empty := len(previous) > 0 && cfg.Kind(previous[0]).Kind == dfa.NPropertyInitializerEnter
		opaque := false
		if p, ok := d.b.cfaDecl(n.Decl).Kind.(*hir.PropertyDecl); ok {
			opaque = p.Initializer != nil || p.Delegate != nil
		}
		if empty && !opaque {
			return data
		}
		return data.overwriteRange(e, exactlyOnceAt(node))
	case dfa.NEnumEntryExit:
		if e, ok := d.declaredEvent(n.Decl); ok {
			return data.overwriteRange(e, exactlyOnceAt(node))
		}
	}
	return data
}

// variableFacts is what VariableInitializationCheckProcessor reads from the declaration of a
// variable.
type variableFacts struct {
	isVal, isLateinit, isExternal, isConst bool
	// hasInitializer is resolvedInitializer != null.
	hasInitializer bool
	// hasRealSource is source?.kind == KtRealSourceElementKind.
	hasRealSource            bool
	isDestructuringContainer bool
}

func variableFactsOf(b *Transformer, symbol sema.CallableSymbol) (variableFacts, bool) {
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return variableFacts{}, false
	}
	decl := b.cfaVariableDecl(symbol)
	if decl == nil {
		return variableFacts{}, false
	}
	f := variableFacts{
		isVal: !status.Has(sema.StatusIsVar), isLateinit: status.Has(sema.StatusLateinit), isExternal: status.Has(sema.StatusExternal),
		isConst: status.Has(sema.StatusConst), hasRealSource: decl.Source.IsReal(),
	}
	if p, ok := decl.Kind.(*hir.PropertyDecl); ok {
		f.hasInitializer = p.Initializer != nil
		f.isDestructuringContainer = decl.Origin == hir.OriginDestructuringDeclarationContainer || p.IsDestructuringContainer
	}
	return f, true
}

// initializationCheck is VariableInitializationCheckProcessor
// (PropertyInitializationCheckProcessor).
type initializationCheck struct {
	data                *initializationData
	cfg                 *dfa.Cfg
	values              map[dfa.NodeId]pathInfo
	isForInitialization bool
	scopes              map[event]dfa.GraphOwner
	out                 []resolver.Diagnostic
}

// checkScope is the scope a node is checked in: the innermost enclosing declaration that is not
// evaluated in place (ok false: none, the root).
type checkScope struct {
	owner dfa.GraphOwner
	ok    bool
}

func (c *initializationCheck) report(source sema.Source, name string, symbol sema.CallableSymbol) {
	if d, ok := c.data.b.cfaDiagnostic(source, name, symbol.Name().String()); ok {
		c.out = append(c.out, d)
	}
}

// valueRange is the range of event at node on path (false: none).
func (c *initializationCheck) valueRange(node dfa.NodeId, path dfa.EdgeLabel, e event) (rangeAtNode, bool) {
	v, ok := c.values[node]
	if !ok {
		return rangeAtNode{}, false
	}
	info := v.get(path)
	if info == nil {
		return rangeAtNode{}, false
	}
	return info.get(e)
}

// run is runCheck.
func (c *initializationCheck) run(graph dfa.GraphId, scope checkScope, doNotReportUninitializedVariable, doNotReportConstantUninitialized bool) {
	cfg := c.cfg
	for _, node := range cfg.Graph(graph).Nodes {
		if cfg.IsUnion(node) {
			c.processUnionNode(node)
		}
		n := cfg.Kind(node)
		switch n.Kind {
		case dfa.NVariableDeclarationExit:
			c.processVariableDeclaration(n.Decl, scope)
		case dfa.NVariableAssignment:
			c.processVariableAssignment(node, n.Expr, scope)
		case dfa.NQualifiedAccess:
			// `expression is FirWhenSubjectExpression` has a node kind of its own.
			if access, ok := c.data.b.cfaAccess(n.Expr); ok && !access.isInvokeReceiver {
				c.processQualifiedAccess(node, access, doNotReportUninitializedVariable, doNotReportConstantUninitialized)
			}
		case dfa.NFunctionCallEnter:
			c.processImplicitInvoke(node, n.Expr, doNotReportUninitializedVariable, doNotReportConstantUninitialized)
		default:
			c.processSubGraphs(graph, node, scope, doNotReportUninitializedVariable, doNotReportConstantUninitialized)
		}
	}
}

// processImplicitInvoke: the receiver of an implicit invoke call has no node of its own
// (KT-76534).
func (c *initializationCheck) processImplicitInvoke(node dfa.NodeId, call dfa.ExprRef, doNotReportUninitializedVariable, doNotReportConstantUninitialized bool) {
	access, ok := implicitInvokeReceiver(c.data.b, call)
	if !ok {
		return
	}
	previousNodes := c.cfg.N(node).PreviousNodes
	if len(previousNodes) == 0 {
		return
	}
	previous := previousNodes[0]
	// Here the receiver created by resolution has a node between the arguments and the call.
	if p := c.cfg.Kind(previous); p.Kind == dfa.NQualifiedAccess {
		if a, ok := c.data.b.cfaAccess(p.Expr); ok && a.isInvokeReceiver {
			before := c.cfg.N(previous).PreviousNodes
			if len(before) == 0 {
				return
			}
			previous = before[0]
		}
	}
	if c.cfg.Kind(previous).Kind != dfa.NFunctionCallArgumentsExit {
		return
	}
	receiverExit := c.cfg.ExplicitReceiverExitNode(previous)
	if receiverExit == unsetCfgNode {
		return
	}
	c.processQualifiedAccess(receiverExit, access, doNotReportUninitializedVariable, doNotReportConstantUninitialized)
}

// processUnionNode is processUnionNode.
func (c *initializationCheck) processUnionNode(node dfa.NodeId) {
	value, ok := c.values[node]
	if !ok {
		return
	}
	for _, l := range value {
		path := l.label
		// The captured-by-value path does not contain enough information.
		if path.Kind == dfa.CapturedByValue {
			continue
		}
		for _, x := range *l.info {
			e, r := x.e, x.r
			symbol := c.data.tracked[e]
			if !r.rng.CanBeRevisited() {
				continue
			}
			if f, ok := variableFactsOf(c.data.b, symbol); !ok || !f.isVal {
				continue
			}
			// Something like `f({ x = 1 }, { x = 2 })` where `f` calls both lambdas in place: each
			// assignment was fine in isolation, but merged they clash.
			revisitedBefore := false
			for _, p := range previousCfgNodes(c.cfg, node) {
				if pr, ok := c.valueRange(p, path, e); ok && pr.rng.CanBeRevisited() {
					revisitedBefore = true
					break
				}
			}
			if !revisitedBefore {
				c.reportErrorsOnInitializationsInInputs(node, e, path, nil)
			}
		}
	}
}

// reportErrorsOnInitializationsInInputs is reportErrorsOnInitializationsInInputs.
func (c *initializationCheck) reportErrorsOnInitializationsInInputs(node dfa.NodeId, e event, path dfa.EdgeLabel, visited []dfa.NodeId) {
	if slices.Contains(visited, node) {
		panic(fmt.Sprintf("body: node %v has already been visited and could result in infinite recursion", c.cfg.Kind(node).Kind))
	}
	visited = append(visited, node)
	for _, p := range previousCfgNodes(c.cfg, node) {
		if c.cfg.EdgeFrom(node, p).Kind.IsBack() {
			continue
		}
		r, ok := c.valueRange(p, path, e)
		if !ok || r.location == noLocation {
			continue
		}
		switch l := c.cfg.Kind(r.location); l.Kind {
		case dfa.NVariableDeclarationExit:
			// `val`s with initializers do not require hindsight.
		case dfa.NVariableAssignment:
			c.reportCapturedInitialization(l.Expr, c.data.tracked[e])
		default:
			// The merge node of a branching construct: report on all branches.
			c.reportErrorsOnInitializationsInInputs(r.location, e, path, visited)
		}
	}
}

// processVariableDeclaration is processVariableDeclaration.
func (c *initializationCheck) processVariableDeclaration(property dfa.DeclKey, scope checkScope) {
	if !scope.ok || c.data.receiver != 0 {
		return
	}
	symbol := c.data.b.cfaSymbol(property)
	if symbol == 0 {
		return
	}
	e, ok := c.data.event(symbol)
	if !ok {
		return
	}
	if f, ok := variableFactsOf(c.data.b, symbol); ok && f.isVal {
		// It is fine to initialize this variable from a nested called-in-place function, but not
		// from a function that is not, nor from the initializer of a class that is not an
		// anonymous object.
		c.scopes[e] = scope.owner
	}
}

// processVariableAssignment is processVariableAssignment.
func (c *initializationCheck) processVariableAssignment(node dfa.NodeId, assignment dfa.ExprRef, scope checkScope) {
	a, ok := c.data.b.cfaAssignment(assignment)
	if !ok || a.symbol == 0 {
		return
	}
	symbol := a.symbol
	e, ok := c.data.event(symbol)
	if !ok {
		return
	}
	facts, ok := variableFactsOf(c.data.b, symbol)
	if !ok || !facts.isVal || !a.hasAccess || !a.access.receiver.matches(c.data.receiver) {
		return
	}
	isRevisited := false
	if v, ok := c.values[node]; ok {
		for _, l := range v {
			if r, ok := l.info.get(e); ok && r.rng.CanBeRevisited() {
				isRevisited = true
				break
			}
		}
	}
	declared, hasDeclared := c.scopes[e]
	sameScope := scope.ok == hasDeclared && (!scope.ok || scope.owner == declared)
	// With an initializer a revisited assignment is definitely a reassignment. Otherwise a
	// captured or non-inline initialization is reported in preference to a reassignment.
	switch {
	case isRevisited && facts.hasInitializer:
		c.report(a.source, "VAL_REASSIGNMENT", symbol)
	case !sameScope:
		c.reportCapturedInitialization(assignment, symbol)
	case symbol.Kind() == sema.CallableProperty && !c.isInline(c.cfg.N(node).Owner):
		// An assignment inside a lambda that is called once but not inlined would initialize a
		// final field outside of the constructors.
		c.report(a.source, "NON_INLINE_MEMBER_VAL_INITIALIZATION", symbol)
	case isRevisited:
		c.report(a.source, "VAL_REASSIGNMENT", symbol)
	}
}

// reportCapturedInitialization is reportCapturedInitialization on the left-hand side of
// assignment.
func (c *initializationCheck) reportCapturedInitialization(assignment dfa.ExprRef, symbol sema.CallableSymbol) {
	a, ok := c.data.b.cfaAssignment(assignment)
	if !ok {
		return
	}
	factory := "CAPTURED_VAL_INITIALIZATION"
	if c.data.receiver != 0 {
		factory = "CAPTURED_MEMBER_VAL_INITIALIZATION"
	}
	c.report(a.source, factory, symbol)
}

// isInline is ControlFlowGraph.isInline(until): the graph and all graphs it is nested in, up to
// the declaration the property is a member of, are inlined.
func (c *initializationCheck) isInline(graph dfa.GraphId) bool {
	declaration := c.cfg.Graph(graph).Declaration
	if c.data.hasContainer && declaration == c.data.container {
		return true
	}
	if declaration.Kind == dfa.OwnerNone || !c.data.b.cfaEvaluatedInline(declaration) {
		return false
	}
	enter := c.cfg.Graph(graph).EnterNode
	for _, p := range c.cfg.N(enter).PreviousNodes {
		if !c.isInline(c.cfg.N(p).Owner) {
			return false
		}
	}
	return true
}

// processQualifiedAccess is processQualifiedAccess.
func (c *initializationCheck) processQualifiedAccess(node dfa.NodeId, access accessFacts, doNotReportUninitializedVariable, doNotReportConstantUninitialized bool) {
	if doNotReportUninitializedVariable {
		return
	}
	if t := access.ty; t != 0 && t.Kind() == sema.KError && t.Data().Error().Tag == sema.ErrRecursionInImplicitTypes {
		return
	}
	// A reference resolved with an error has its own diagnostic; whether the access is one of
	// the analyzed receiver is not reliable then (e.g. an instance member used in a constructor
	// header).
	if access.isError {
		return
	}
	// toResolvedVariableSymbol() that is one of the tracked properties.
	symbol := access.symbol
	if symbol == 0 {
		return
	}
	e, ok := c.data.event(symbol)
	if !ok {
		return
	}
	facts, ok := variableFactsOf(c.data.b, symbol)
	if !ok || (doNotReportConstantUninitialized && facts.isConst) || !facts.hasRealSource {
		return
	}
	// Only the entries read the container, right after it.
	if facts.isDestructuringContainer {
		return
	}
	if !facts.isLateinit && !facts.isExternal && access.receiver.matches(c.data.receiver) && !c.isInitializedAt(symbol, e, facts.isVal, node) {
		c.report(access.source, "UNINITIALIZED_VARIABLE", symbol)
	}
}

// isInitializedAt is isInitializedAt.
func (c *initializationCheck) isInitializedAt(symbol sema.CallableSymbol, e event, isVal bool, node dfa.NodeId) bool {
	// isCapturedByValue
	isCapturedByValue := isVal && symbol.Kind() == sema.CallableLocalVariable
	value, ok := c.values[node]
	if !ok {
		return true
	}
	for _, l := range value {
		if l.label.Kind == dfa.CapturedByValue && !isCapturedByValue {
			continue
		}
		if r, ok := l.info.get(e); !ok || !r.rng.IsDefinitelyVisited() {
			return false
		}
	}
	return true
}

// processSubGraphs is processSubGraphs.
func (c *initializationCheck) processSubGraphs(graph dfa.GraphId, node dfa.NodeId, scope checkScope, doNotReportUninitializedVariable, doNotReportConstantUninitialized bool) {
	// The subgraphs of a class exit node are member functions, which are not part of the
	// initialization: any `val` is considered initialized there.
	if c.data.receiver != 0 && c.cfg.Graph(graph).ExitNode == node {
		return
	}
	for _, sub := range c.cfg.SubGraphs(node) {
		subGraph := c.cfg.Graph(sub)
		// Reads in lambdas that are not called in place are allowed in a class initializer: such a
		// lambda is most likely called after the object is initialized.
		doNotReportForSubGraph := c.isForInitialization && (subGraph.Kind == dfa.GraphFunction || subGraph.Kind == dfa.GraphAnonymousFunction || subGraph.Kind == dfa.GraphLocalFunction)
		// Regular properties may reference constant properties out of order, constants not.
		isConstProperty := false
		if subGraph.Declaration.Kind == dfa.OwnerDecl {
			key := subGraph.Declaration.Decl
			if _, ok := c.data.b.cfaDecl(key).Kind.(*hir.PropertyDecl); ok {
				if s := c.data.b.cfaSymbol(key); s != 0 {
					st, ok := s.Data().Status.Get()
					isConstProperty = ok && st.Has(sema.StatusConst)
				}
			}
		}
		newScope := scope
		if d := subGraph.Declaration; d.Kind != dfa.OwnerNone && !c.data.b.cfaEvaluatedInPlace(d) {
			newScope = checkScope{owner: d, ok: true}
		}
		c.run(sub, newScope, doNotReportUninitializedVariable || doNotReportForSubGraph, doNotReportConstantUninitialized && !isConstProperty)
	}
}

// implicitInvokeReceiver is (call.dispatchReceiver ?: call.explicitReceiver) as?
// FirQualifiedAccessExpression of a FirImplicitInvokeCall.
func implicitInvokeReceiver(b *Transformer, call dfa.ExprRef) (accessFacts, bool) {
	body, id := b.DerefXref(call)
	arena := b.cfaArena(body)
	e := exprAt(arena, id)
	if e == nil {
		return accessFacts{}, false
	}
	k, ok := e.Kind.(*hir.Call)
	if !ok || !k.IsImplicitInvoke {
		return accessFacts{}, false
	}
	receiver := k.ExplicitReceiver
	if k.Resolved != nil && k.Resolved.DispatchReceiver != 0 {
		receiver = k.Resolved.DispatchReceiver
	}
	if receiver == 0 {
		return accessFacts{}, false
	}
	access, ok := accessFactsOf(arena, receiver)
	if !ok {
		return accessFacts{}, false
	}
	// The receiver of `f(x)` is the name `f`, which is where the callee reference of the call is
	// (the receiver expression itself is created by resolution with the source of the call).
	name := sema.SourceNone
	switch k.Callee.Kind {
	case hir.RefResolvedNamed, hir.RefNamed:
		name = k.Callee.Source
	case hir.RefResolvedError:
		if k.Callee.ResolvedError != nil {
			name = k.Callee.ResolvedError.Source
		}
	}
	if !name.Src.IsNone() {
		access.source = name.RealElement()
	}
	return access, true
}

// checkInitialization is PropertyInitializationCheckProcessor.check(data, isForInitialization)
// on graph: the diagnostics and the info of every node.
func checkInitialization(data *initializationData, cfg *dfa.Cfg, graph dfa.GraphId, isForInitialization bool) ([]resolver.Diagnostic, map[dfa.NodeId]pathInfo) {
	values := traverseToFixedPoint(cfg, graph, data)
	c := &initializationCheck{data: data, cfg: cfg, values: values, isForInitialization: isForInitialization, scopes: map[event]dfa.GraphOwner{}}
	c.run(graph, checkScope{}, false, true)
	return c.out, values
}

// analyzeLocalVariables is FirPropertyInitializationAnalyzer for the local variables candidates
// of the root graph.
func analyzeLocalVariables(b *Transformer, cfg *dfa.Cfg, graph dfa.GraphId, candidates []sema.CallableSymbol, declared []declaredIn) []resolver.Diagnostic {
	data := newInitializationData(b, 0, candidates, declared, dfa.GraphOwner{}, false)
	out, _ := checkInitialization(data, cfg, graph, false)
	return out
}

// analyzeMemberProperties is collectInitializationInfo + the facts of
// checkMemberPropertyInitialization for the class owner (or the top-level properties of the file)
// with initialization graph graph.
func analyzeMemberProperties(b *Transformer, cfg *dfa.Cfg, owner InitializationOwner, receiver sema.ClassSymbol, graph dfa.GraphId) {
	if i := slices.Index(b.Cfa.unknownInitialization, owner); i >= 0 {
		b.Cfa.unknownInitialization = slices.Delete(b.Cfa.unknownInitialization, i, i+1)
		return
	}
	var members []sema.DeclId
	var body sema.BodyId
	if owner.IsFile {
		members = b.File.Declarations
	} else {
		c, ok := b.cfaDecl(owner.Class).Kind.(*hir.ClassDecl)
		if !ok {
			return
		}
		members, body = c.Declarations, owner.Class.Body
	}
	key := func(d sema.DeclId) dfa.DeclKey { return dfa.DeclKey{Body: body, Decl: d} }
	// memberPropertySymbols: the declared properties with requiresInitialization(
	// isForInitialization = true) (members of companion blocks belong to the static graph).
	var tracked []sema.CallableSymbol
	var trackedDecls []sema.DeclId
	// hasUninitializedDeclaration: properties for which isDefinitelyAssigned and reachable decide
	// something.
	hasUninitializedDeclaration := false
	for _, m := range members {
		decl := b.cfaDecl(key(m))
		p, ok := decl.Kind.(*hir.PropertyDecl)
		if !ok || decl.Modifiers.Has(hir.ModInCompanionBlock) {
			continue
		}
		hasDelegate := p.Delegate != nil
		hasUninitializedDeclaration = hasUninitializedDeclaration || (p.Initializer == nil && !hasDelegate)
		symbol := b.cfaSymbol(key(m))
		if symbol == 0 {
			continue
		}
		if hasDelegate || b.cfaHasBackingField(key(m), symbol) {
			tracked = append(tracked, symbol)
			trackedDecls = append(trackedDecls, m)
		}
	}
	if len(tracked) == 0 {
		return
	}
	container := dfa.GraphOwner{Kind: dfa.OwnerFile, File: b.File.Id}
	if !owner.IsFile {
		container = dfa.GraphOwner{Kind: dfa.OwnerDecl, Decl: owner.Class}
	}
	data := newInitializationData(b, receiver, tracked, nil, container, true)
	isTracked := func(s sema.CallableSymbol) bool {
		_, ok := data.event(s)
		return s != 0 && ok
	}
	// Without an assignment or read of a tracked property the graph initializes exactly the
	// properties with an initializer, and nothing can be reported.
	touchesTracked := false
	for _, n := range initializationNodes(cfg, graph, receiver != 0) {
		k := cfg.Kind(n)
		switch k.Kind {
		case dfa.NVariableAssignment:
			if a, ok := b.cfaAssignment(k.Expr); ok && isTracked(a.symbol) {
				touchesTracked = true
			}
		case dfa.NQualifiedAccess:
			if a, ok := b.cfaAccess(k.Expr); ok && !a.isInvokeReceiver && isTracked(a.symbol) {
				touchesTracked = true
			}
		case dfa.NFunctionCallEnter:
			if a, ok := implicitInvokeReceiver(b, k.Expr); ok && isTracked(a.symbol) {
				touchesTracked = true
			}
		}
		if touchesTracked {
			break
		}
	}
	var definitelyAssigned []sema.DeclId
	var ds []resolver.Diagnostic
	if touchesTracked {
		var values map[dfa.NodeId]pathInfo
		ds, values = checkInitialization(data, cfg, graph, true)
		if v, ok := values[cfg.Graph(graph).ExitNode]; ok {
			if exit := v.get(normalLabel); exit != nil {
				for _, x := range *exit {
					symbol := tracked[x.e]
					st, ok := symbol.Data().Status.Get()
					isLateinit := ok && st.Has(sema.StatusLateinit)
					if x.r.rng.IsDefinitelyVisited() && (!isLateinit || !x.r.mustBeLateinit) {
						definitelyAssigned = append(definitelyAssigned, trackedDecls[x.e])
					}
				}
			}
		}
	}
	if len(ds) > 0 {
		b.Phase.recordCfaDiagnostics(b.File.Id, CfaUnit{Owner: owner.Class, HasOwner: !owner.IsFile, Analysis: CfaProperties, ImplicitPhase: b.Cfa.implicitPhase}, ds)
	}
	if !hasUninitializedDeclaration {
		return
	}
	// reachedDeadEnd: the first property, `init` block or constructor whose graph never exits.
	facts := PropertyInitialization{DefinitelyAssigned: definitelyAssigned}
	if cfg.IsDead(cfg.Graph(graph).EnterNode) {
		facts.DeadEnd = DeadEndEnter
	} else {
		for _, m := range members {
			switch b.cfaDecl(key(m)).Kind.(type) {
			case *hir.PropertyDecl, *hir.AnonymousInitializerDecl, *hir.ConstructorDecl:
			default:
				continue
			}
			if g, ok := cfg.GraphRef(key(m)); ok && cfg.IsDead(cfg.Graph(g).ExitNode) {
				facts.DeadEnd, facts.After = DeadEndAfter, m
				break
			}
		}
	}
	b.Phase.recordPropertyInitialization(b.File.Id, owner, facts)
}
