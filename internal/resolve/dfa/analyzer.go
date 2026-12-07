package dfa

// Port of FirDataFlowAnalyzer.kt (DataFlowAnalyzerContext and FirDataFlowAnalyzer,
// compiler/fir/resolve .../resolve/dfa) of kotlinc 2.4.21 (Kotlin project, Apache License 2.0),
// via crates/kestrel_resolve/src/dfa/analyzer.rs.
//
// DataFlowAnalyzer holds the state of DataFlowAnalyzerContext (graph builder, assignment
// analyzer, assignment counter) and the current smart cast position. Body resolution calls its
// methods at the same points FirExpressionsResolveTransformer/FirDeclarationsResolveTransformer
// call dataFlowAnalyzer.*; the FIR facts those methods read from elements are passed as
// arguments or read through Host.
//
// Rich errors (ConeUnionType, RichError/NonError classes, error-safe calls) are not modeled:
// their branches are omitted, IsNullableNonError statements are still produced for !. safe
// calls.

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// SmartCastStatement is FirDataFlowAnalyzer.SmartCastStatement.
type SmartCastStatement struct {
	UpperTypes          []sema.TypeId
	UpperTypesStability hir.SmartcastStability
	LowerTypes          []DfaType
	LowerTypesStability hir.SmartcastStability
}

// flowBuilder adds statements to the flow being built for a path.
type flowBuilder func(path FlowPath, flow *MutableFlow)

// DataFlowAnalyzer is DataFlowAnalyzerContext + FirDataFlowAnalyzer.
type DataFlowAnalyzer struct {
	GraphBuilder               *ControlFlowGraphBuilder
	VariableAssignmentAnalyzer LocalVariableAssignmentAnalyzer
	assignmentCounter          int32
	// currentSmartCastPosition: the flow type statements are taken from during resolution.
	currentSmartCastPosition *PersistentFlow
	// flows is the slab of the analyzer's flows (its own, or a worker's: UseFlows).
	flows *FlowSlab
	// implicitValues is the buffer of updateImplicits (nil while in use).
	implicitValues []ImplicitValueInfo
	// implicitVariables are the variables of the implicit values updateImplicits looked up
	// (variables are compared by value: one per symbol and type is shared).
	implicitVariables []implicitVariable
	// positionIsBuilding: the current position is the flow being built by buildDefaultFlow
	// (currentSmartCastPosition === mutableFlow).
	positionIsBuilding bool
	// branchConditions are FirWhenBranch.condition of branches whose condition was exited.
	branchConditions map[BranchRef]ExprRef
}

func NewDataFlowAnalyzer() *DataFlowAnalyzer {
	return &DataFlowAnalyzer{GraphBuilder: NewControlFlowGraphBuilder(), branchConditions: map[BranchRef]ExprRef{}, flows: &FlowSlab{}}
}

// UseFlows makes the analyzer allocate its flows from s (a worker's slab, reset by its owner
// once the analyzer is done), before it makes any.
func (a *DataFlowAnalyzer) UseFlows(s *FlowSlab) { a.flows = s }

func isBoolean(t sema.TypeId) bool {
	d := t.Value()
	return d.Kind == sema.KClass && !d.Nullable && d.Class == sema.StandardClassIDs().Boolean
}

func isBooleanOrNullableBoolean(t sema.TypeId) bool {
	d := t.Value()
	return d.Kind == sema.KClass && d.Class == sema.StandardClassIDs().Boolean
}

// isSmartcastPrimitive is isSmartcastPrimitive.
func isSmartcastPrimitive(t sema.TypeId) bool { return t.ClassId() == sema.StandardClassIDs().String }

// Reset is DataFlowAnalyzerContext.reset.
func (a *DataFlowAnalyzer) Reset() {
	a.GraphBuilder.Reset()
	a.VariableAssignmentAnalyzer.Reset()
}

// newAssignmentIndex is newAssignmentIndex.
func (a *DataFlowAnalyzer) newAssignmentIndex() int32 {
	i := a.assignmentCounter
	a.assignmentCounter++
	return i
}

func (a *DataFlowAnalyzer) Cfg() *Cfg { return &a.GraphBuilder.Cfg }

// ----------------------------------- Requests -----------------------------------

// ComputeEffectiveStability is RealVariable.computeEffectiveStability (targetTypes nil with
// hasTargets false for none).
func (a *DataFlowAnalyzer) ComputeEffectiveStability(h Host, v *RealVariable, flow *Flow, targetTypes []sema.TypeId, hasTargets bool) hir.SmartcastStability {
	stability := v.Stability(flow, h)
	if stability == hir.CapturedVariable && !a.isUnstableLocalVariable(h, v, targetTypes, hasTargets) {
		return hir.StableValue
	}
	return stability
}

// isUnstableLocalVariable is RealVariable.isUnstableLocalVariable.
func (a *DataFlowAnalyzer) isUnstableLocalVariable(h Host, v *RealVariable, types []sema.TypeId, hasTypes bool) bool {
	if s := v.Symbol(); s.Kind == SymCallable {
		if info := h.VariableDeclInfo(s); info.Kind == DeclProperty && info.Property.IsEffectivelyLocal && info.Property.IsVar {
			if d, ok := h.LocalPropertyDecl(s.Callable); ok && a.VariableAssignmentAnalyzer.IsUnstableInCurrentScope(h.Ctx(), d, types, hasTypes) {
				return true
			}
		}
	}
	r := v.DispatchReceiver()
	return r != nil && a.isUnstableLocalVariable(h, r, nil, false)
}

func (a *DataFlowAnalyzer) stabilityOf(h Host, v DataFlowVariable, flow *Flow, targetTypes []sema.TypeId, hasTargets bool) hir.SmartcastStability {
	if v.Real != nil {
		return a.ComputeEffectiveStability(h, v.Real, flow, targetTypes, hasTargets)
	}
	return hir.StableValue
}

func (a *DataFlowAnalyzer) CurrentSmartCastPosition() *PersistentFlow {
	return a.currentSmartCastPosition
}

// TypeUsingSmartcastInfo is getTypeUsingSmartcastInfo(expression).
func (a *DataFlowAnalyzer) TypeUsingSmartcastInfo(h Host, expression ExprRef) (SmartCastStatement, bool) {
	return a.TypeUsingSmartcastInfoWithUpperType(h, expression, 0)
}

// TypeUsingSmartcastInfoWithUpperType is getTypeUsingSmartcastInfo(expression,
// augmentTypeStatement) with an augmentation adding extraUpper (0: none) to the upper types of
// the statement (the type of an explicit backing field for the receiver of an implicit invoke,
// which gets no CFG node).
func (a *DataFlowAnalyzer) TypeUsingSmartcastInfoWithUpperType(h Host, expression ExprRef, extraUpper sema.TypeId) (SmartCastStatement, bool) {
	flow := a.currentSmartCastPosition
	if flow == nil {
		return SmartCastStatement{}, false
	}
	augment := func(variable DataFlowVariable, s TypeStatement, ok bool) (TypeStatement, bool) {
		if extraUpper == 0 {
			return s, ok && !s.IsEmpty()
		}
		if !ok {
			s = NewTypeStatement(variable)
		}
		s.Upper = pvecOwned[sema.TypeId, byValue[sema.TypeId]](append(slices.Clone(s.Upper.Items()), extraUpper))
		return s, !s.IsEmpty()
	}
	variable := SyntheticDFV(expression)
	s, ok := flow.TypeStatementWithOneWayData(variable)
	statement, has := augment(variable, s, ok)
	if !has {
		// Can have an unstable alias to a stable variable, so don't resolve aliases here.
		v, ok := a.KnownVariableWithoutUnwrappingAlias(h, &flow.Flow, expression)
		if !ok {
			return SmartCastStatement{}, false
		}
		variable = v
		s, ok := flow.TypeStatementWithOneWayData(variable)
		statement, has = augment(variable, s, ok)
	}
	var sp *TypeStatement
	if has {
		sp = &statement
	}
	return a.BuildSmartCastStatement(h, &flow.Flow, variable, sp)
}

// BuildSmartCastStatement is buildSmartCastStatement (statement nil for none).
func (a *DataFlowAnalyzer) BuildSmartCastStatement(h Host, flow *Flow, variable DataFlowVariable, statement *TypeStatement) (SmartCastStatement, bool) {
	var upper []sema.TypeId
	var lower []DfaType
	upperStability := hir.StableValue
	if statement != nil {
		upper = slices.Clone(statement.Upper.Items())
		upperStability = a.stabilityOf(h, variable, flow, upper, true)
		lower = slices.Clone(statement.Lower.Items())
	}
	// If there are any assignments to local variables, we can no longer guarantee that the
	// lower type bound is correct.
	stabilityWithNoTargetTypes := a.stabilityOf(h, variable, flow, nil, false)
	var lowerFromVariable []DfaType
	if unwrapped := flow.UnwrapVariable(variable); !unwrapped.Equal(variable) {
		lowerFromVariable = a.inferLowerTypesFromVariable(h, unwrapped)
	}
	if len(upper) == 0 && len(lower) == 0 && len(lowerFromVariable) == 0 {
		return SmartCastStatement{}, false
	}
	for _, t := range lowerFromVariable {
		if !slices.Contains(lower, t) {
			lower = append(lower, t)
		}
	}
	return SmartCastStatement{UpperTypes: upper, UpperTypesStability: upperStability, LowerTypes: lower, LowerTypesStability: stabilityWithNoTargetTypes}, true
}

func (a *DataFlowAnalyzer) inferLowerTypesFromVariable(h Host, v DataFlowVariable) []DfaType {
	if v.Real == nil || v.Real.Symbol().Kind != SymCallable || h.VariableDeclInfo(v.Real.Symbol()).Kind != DeclEnumEntry {
		return nil
	}
	siblings := h.EnumSiblings(v.Real.Symbol().Callable)
	out := make([]DfaType, len(siblings))
	for i, s := range siblings {
		out[i] = DfaType{Kind: DfaSymbolType, Symbol: s}
	}
	return out
}

// ReturnExpressionsOfAnonymousFunction is returnExpressionsOfAnonymousFunction.
func (a *DataFlowAnalyzer) ReturnExpressionsOfAnonymousFunction(h Host, function DeclKey) []AnonymousFunctionReturnExpressionInfo {
	r, ok := a.GraphBuilder.ReturnExpressionsOfAnonymousFunction(h, function)
	if !ok {
		panic(fmt.Sprintf("dfa: anonymous function %v not analyzed", function))
	}
	return r
}

// OrCreateVariable is getOrCreateVariable.
func (a *DataFlowAnalyzer) OrCreateVariable(h Host, fir ExprRef) (DataFlowVariable, bool) {
	flow := a.currentSmartCastPosition
	if flow == nil {
		return DataFlowVariable{}, false
	}
	return flow.Variable(h, fir, a.unwrapAliasIfStable(h))
}

// ------------------------------------------------------ Utils ------------------------------------------------------

func (a *DataFlowAnalyzer) mergeLambdaExits(h Host, nodes []NodeId) {
	for _, n := range nodes {
		a.mergeIncomingFlow(h, n, nil)
	}
}

// buildDefaultFlow is buildDefaultFlow.
func (a *DataFlowAnalyzer) buildDefaultFlow(h Host, node NodeId, builder flowBuilder) *MutableFlow {
	cfg := a.Cfg()
	var previousFlows, statementFlows []*PersistentFlow
	for _, p := range cfg.N(node).PreviousNodes {
		edge := cfg.EdgeFrom(node, p)
		if !cfg.UsedInDfa(node, edge) {
			continue
		}
		// For nodes that end alternate flows, use the alternate flow associated with the edge
		// label.
		flow := cfg.Flow(p)
		if k := cfg.Kind(p); k.Kind == NFinallyBlockExit {
			if f := cfg.AlternateFlow(p, FlowPath{IsCfgEdge: true, Label: edge.Label, Fir: k.Expr}); f != nil {
				flow = f
			}
		}
		if edge.Label != labelPostponed {
			statementFlows = append(statementFlows, flow)
		}
		previousFlows = append(previousFlows, flow)
	}
	result := JoinFlow(h, a.flows, previousFlows, statementFlows, cfg.IsUnion(node))
	if last, ok := a.GraphBuilder.LastNodeOrNull(); ok && last == node {
		unchanged := len(previousFlows) == 1 && a.currentSmartCastPosition == previousFlows[0]
		if !unchanged {
			// Force-update the receiver stack as merging flows might have changed receivers'
			// type statements.
			a.updateImplicitReceivers(h, &result.Flow)
		}
		a.positionIsBuilding = true
	}
	if builder != nil {
		builder(FlowPath{}, result)
	}
	return result
}

// buildAlternateFlow is buildAlternateFlow.
func (a *DataFlowAnalyzer) buildAlternateFlow(h Host, node NodeId, path FlowPath, builder flowBuilder) *MutableFlow {
	cfg := a.Cfg()
	alternateFlowStart := cfg.Kind(node).Kind == NFinallyBlockEnter
	nodeFir, hasNodeFir := cfg.Kind(node).TryExpr()
	sameFir := hasNodeFir && nodeFir == path.Fir
	var previousFlows, statementFlows []*PersistentFlow
	for _, p := range cfg.N(node).PreviousNodes {
		edge := cfg.EdgeFrom(node, p)
		if !cfg.UsedInDfa(node, edge) {
			continue
		}
		// At nodes that start alternate flows only edges with matching labels are merged; when
		// an alternate flow is propagated through them (other try), only normal edges are.
		if alternateFlowStart {
			if sameFir && edge.Label != path.Label {
				continue
			} else if !sameFir && edge.Label != labelNormal {
				continue
			}
		}
		flow := cfg.AlternateFlow(p, path)
		if flow == nil {
			flow = cfg.Flow(p)
		}
		if edge.Label != labelPostponed {
			statementFlows = append(statementFlows, flow)
		}
		previousFlows = append(previousFlows, flow)
	}
	result := JoinFlow(h, a.flows, previousFlows, statementFlows, cfg.IsUnion(node))
	wasBuilding := a.positionIsBuilding
	a.positionIsBuilding = false
	if builder != nil {
		builder(path, result)
	}
	a.positionIsBuilding = wasBuilding
	return result
}

// mergeIncomingFlow is mergeIncomingFlow.
func (a *DataFlowAnalyzer) mergeIncomingFlow(h Host, node NodeId, builder flowBuilder) {
	frozen := a.buildDefaultFlow(h, node, builder).Freeze()
	a.Cfg().setFlow(node, frozen)
	if a.positionIsBuilding {
		a.positionIsBuilding = false
		a.currentSmartCastPosition = frozen
	}
	a.propagateAlternateFlows(h, node, builder)
}

func (a *DataFlowAnalyzer) propagateAlternateFlows(h Host, node NodeId, builder flowBuilder) {
	cfg := a.Cfg()
	var propagated []FlowPath
	for _, p := range slices.Clone(cfg.N(node).PreviousNodes) {
		paths := cfg.AlternateFlowPaths(p)
		if len(paths) == 0 {
			continue
		}
		edge := cfg.EdgeFrom(node, p)
		// Only propagate alternate flows which originate along a normal path edge and are used
		// in DFA.
		if edge.Label != labelNormal || !cfg.UsedInDfa(node, edge) {
			continue
		}
		for _, path := range paths {
			// If the source node ends alternate flows, do not propagate the ones which have
			// ended.
			if !path.IsCfgEdge || !a.GraphBuilder.WithinFinallyBlock(path.Fir) {
				continue
			}
			if !slices.Contains(propagated, path) {
				propagated = append(propagated, path)
				f := a.buildAlternateFlow(h, node, path, builder).Freeze()
				cfg.addAlternateFlow(node, path, f)
			}
		}
	}
}

func (a *DataFlowAnalyzer) createAlternateFlows(h Host, node NodeId) {
	cfg := a.Cfg()
	var created []EdgeLabel
	try, ok := cfg.Kind(node).TryExpr()
	if !ok {
		panic("dfa: finally enter node")
	}
	for _, p := range slices.Clone(cfg.N(node).PreviousNodes) {
		edge := cfg.EdgeFrom(node, p)
		if edge.Label == labelUncaught || !cfg.UsedInDfa(node, edge) {
			continue
		}
		if !slices.Contains(created, edge.Label) {
			created = append(created, edge.Label)
			path := FlowPath{IsCfgEdge: true, Label: edge.Label, Fir: try}
			f := a.buildAlternateFlow(h, node, path, nil).Freeze()
			cfg.addAlternateFlow(node, path, f)
		}
	}
}

func (a *DataFlowAnalyzer) flowOf(node NodeId, path FlowPath) *PersistentFlow {
	if !path.IsCfgEdge {
		return a.Cfg().Flow(node)
	}
	f := a.Cfg().AlternateFlow(node, path)
	if f == nil {
		panic(fmt.Sprintf("dfa: no alternate flow for %v", path))
	}
	return f
}

// ResetSmartCastPosition is resetSmartCastPosition: roll back to the state of the last node.
func (a *DataFlowAnalyzer) ResetSmartCastPosition(h Host) {
	var flow *PersistentFlow
	if n, ok := a.GraphBuilder.LastNodeOrNull(); ok && a.Cfg().FlowInitialized(n) {
		flow = a.Cfg().Flow(n)
	}
	a.resetSmartCastPositionTo(h, flow)
}

func statementOf(f *Flow, v DataFlowVariable) (TypeStatement, bool) {
	if f == nil {
		return TypeStatement{}, false
	}
	return f.TypeStatement(v)
}

func sameStatement(a TypeStatement, hasA bool, b TypeStatement, hasB bool) bool {
	return hasA == hasB && (!hasA || a.Equal(b))
}

// updateImplicits reports the implicit receivers whose type statements differ between previous
// and flow (nil for none).
func (a *DataFlowAnalyzer) updateImplicits(h Host, previous, flow *Flow) {
	buf := a.implicitValues
	a.implicitValues = nil
	values := h.ImplicitValues(buf[:0])
	defer func() { a.implicitValues = values }()
	for _, iv := range values {
		variable := RealDFV(a.implicitVariable(iv.Symbol, iv.Type))
		s, has := statementOf(flow, variable)
		old, hadOld := statementOf(previous, variable)
		if !sameStatement(s, has, old, hadOld) {
			if !has {
				s = NewTypeStatement(variable)
			}
			h.ImplicitUpdated(iv.Symbol, s.SmartCastedType(h.Ctx(), iv.Type))
		}
	}
}

type implicitVariable struct {
	symbol DfaSymbol
	t      sema.TypeId
	v      *RealVariable
}

// implicitVariable is ImplicitRealVariable(symbol, t), made once per analyzer (a body has a few
// implicit values; updateImplicits looks them up at every change of the smart cast position).
func (a *DataFlowAnalyzer) implicitVariable(symbol DfaSymbol, t sema.TypeId) *RealVariable {
	for _, x := range a.implicitVariables {
		if x.symbol == symbol && x.t == t {
			return x.v
		}
	}
	v := ImplicitRealVariable(symbol, t)
	if len(a.implicitVariables) < 32 {
		a.implicitVariables = append(a.implicitVariables, implicitVariable{symbol, t, v})
	}
	return v
}

func persistentFlowPart(p *PersistentFlow) *Flow {
	if p == nil {
		return nil
	}
	return &p.Flow
}

func (a *DataFlowAnalyzer) resetSmartCastPositionTo(h Host, flow *PersistentFlow) {
	if a.currentSmartCastPosition == flow {
		return
	}
	previous := a.currentSmartCastPosition
	a.currentSmartCastPosition = nil
	a.updateImplicits(h, persistentFlowPart(previous), persistentFlowPart(flow))
	a.currentSmartCastPosition = flow
}

// updateImplicitReceivers is the receiver part of resetSmartCastPositionTo(result) for a flow
// being built.
func (a *DataFlowAnalyzer) updateImplicitReceivers(h Host, flow *Flow) {
	previous := a.currentSmartCastPosition
	a.currentSmartCastPosition = nil
	a.updateImplicits(h, persistentFlowPart(previous), flow)
	a.currentSmartCastPosition = previous
}

func (a *DataFlowAnalyzer) isSameValueIn(h Host, other *Flow, fir ExprRef, original *Flow) bool {
	if v, ok := a.KnownVariableWithoutUnwrappingAlias(h, other, fir); ok && v.Real != nil {
		return IsSameValueIn(other, original, v.Real)
	}
	return true
}

func (a *DataFlowAnalyzer) addTypeStatement(h Host, flow *MutableFlow, info TypeStatement) {
	n, ok := AddTypeStatement(flow, info)
	if !ok {
		return
	}
	if r := n.Variable.Real; r != nil && r.IsImplicit() && a.positionIsBuilding {
		h.ImplicitUpdated(r.Symbol(), n.SmartCastedType(h.Ctx(), r.OriginalType()))
	}
}

func (a *DataFlowAnalyzer) addAllStatements(h Host, flow *MutableFlow, statements *TypeStatements) {
	for _, s := range statements.Values() {
		a.addTypeStatement(h, flow, s)
	}
}

func addAllConditionally(flow *MutableFlow, condition OperationStatement, statements *TypeStatements) {
	for _, s := range statements.Values() {
		AddImplication(flow, implies(condition, typeEffect(s)))
	}
}

func (a *DataFlowAnalyzer) addAllConditionallyFrom(flow *MutableFlow, condition OperationStatement, from *Flow) {
	statements := typeStatementsNotInheritedFrom(&flow.Flow, from)
	addAllConditionally(flow, condition, &statements)
}

// typeStatementsNotInheritedFrom is getTypeStatementsNotInheritedFrom. Upstream visits all of
// parent.knownVariables; statements can only differ for variables whose statement or alias
// differs between the two flows (shared subtrees are skipped).
func typeStatementsNotInheritedFrom(flow, parent *Flow) TypeStatements {
	var candidates []DataFlowVariable
	parent.approvedTypeStatements.ForEachDiff(flow.approvedTypeStatements, eqStatement, func(v DataFlowVariable) { candidates = append(candidates, v) })
	parent.directAliasMap.ForEachDiff(flow.directAliasMap, eqRealVariable, func(v *RealVariable) { candidates = append(candidates, RealDFV(v)) })
	var out TypeStatements
	for _, v := range candidates {
		known := parent.approvedTypeStatements.Has(v) || (v.Real != nil && parent.directAliasMap.Has(v.Real))
		if !known || out.find(v) >= 0 {
			continue
		}
		if !flow.UnwrapVariable(v).Equal(v) {
			continue // will add a statement for the aliased variable instead
		}
		if s, ok := parent.TypeStatement(v); ok {
			if old, has := flow.TypeStatement(v); !has || !s.Equal(old) {
				out.Put(v, s)
			}
		}
	}
	return out
}

func (a *DataFlowAnalyzer) commitOperationStatement(h Host, flow *MutableFlow, statement OperationStatement) {
	statements := ApproveOperationStatement(flow, statement, true)
	a.addAllStatements(h, flow, &statements)
}

// unwrapAliasIfStable is unwrapVariableIfStable as an alias unwrapper.
func (a *DataFlowAnalyzer) unwrapAliasIfStable(h Host) aliasUnwrapFn {
	return func(f *Flow, v *RealVariable, _ bool) *RealVariable { return a.unwrapVariableIfStable(h, f, v) }
}

// unwrapAliasInReceiversIfStable unwraps aliases only in receivers.
func (a *DataFlowAnalyzer) unwrapAliasInReceiversIfStable(h Host) aliasUnwrapFn {
	return func(f *Flow, v *RealVariable, inReceivers bool) *RealVariable {
		if inReceivers {
			return a.unwrapVariableIfStable(h, f, v)
		}
		return v
	}
}

// KnownVariableWithoutUnwrappingAlias is Flow.getKnownVariableWithoutUnwrappingAlias.
func (a *DataFlowAnalyzer) KnownVariableWithoutUnwrappingAlias(h Host, flow *Flow, fir ExprRef) (DataFlowVariable, bool) {
	return flow.VariableIfKnown(h, fir, a.unwrapAliasInReceiversIfStable(h))
}

func (a *DataFlowAnalyzer) rememberVariableWithoutUnwrappingAlias(h Host, flow *MutableFlow, fir ExprRef) (DataFlowVariable, bool) {
	return flow.Remember(h, fir, a.unwrapAliasInReceiversIfStable(h))
}

// knownVariableIfUsed is getKnownVariableIfUsed: for non-type statements (variable eq true).
func (a *DataFlowAnalyzer) knownVariableIfUsed(h Host, flow *Flow, fir ExprRef) (DataFlowVariable, bool) {
	v, ok := flow.VariableIfKnown(h, fir, a.unwrapAliasIfStable(h))
	if !ok {
		return DataFlowVariable{}, false
	}
	i, ok := flow.Implications(v)
	return v, ok && i.Len() > 0
}

// rememberVariableIfUsedOrReal is rememberVariableIfUsedOrReal: for type statements.
func (a *DataFlowAnalyzer) rememberVariableIfUsedOrReal(h Host, flow *MutableFlow, fir ExprRef) (DataFlowVariable, bool) {
	v, ok := a.rememberVariable(h, flow, fir)
	if !ok {
		return v, false
	}
	if v.Real != nil {
		return v, true
	}
	i, ok := flow.Implications(v)
	return v, ok && i.Len() > 0
}

// rememberVariable is rememberVariable: false only if the variable is an unstable alias.
func (a *DataFlowAnalyzer) rememberVariable(h Host, flow *MutableFlow, fir ExprRef) (DataFlowVariable, bool) {
	return flow.Remember(h, fir, a.unwrapAliasIfStable(h))
}

// unwrapVariableIfStable is Flow.unwrapVariableIfStable (nil: an unstable alias).
func (a *DataFlowAnalyzer) unwrapVariableIfStable(h Host, flow *Flow, variable *RealVariable) *RealVariable {
	unwrapped := flow.UnwrapRealVariable(variable)
	if !unwrapped.Equal(variable) && a.isUnstableLocalVariable(h, variable, nil, false) {
		return nil
	}
	return unwrapped
}

// local is MutableFlow.getLocal(symbol, create) for a local property declaration.
func (a *DataFlowAnalyzer) local(h Host, flow *MutableFlow, property DeclKey, create bool) (*RealVariable, bool) {
	symbol, ok := h.LocalPropertySymbol(property)
	if !ok {
		return nil, false
	}
	prototype := NewRealVariable(CallableSym(symbol), false, nil, nil, h.SymbolType(symbol))
	if create {
		return flow.RememberVariable(prototype), true
	}
	return flow.RealVariableIfKnown(prototype)
}

// NodeCount is the number of nodes of the analyzer's graph so far (a mark for ForgetFlows).
func (a *DataFlowAnalyzer) NodeCount() NodeId { return NodeId(len(a.GraphBuilder.Cfg.Nodes)) }

// ForgetFlows clears the flows of the nodes from first on, and the current smart cast position
// when it is one of them: their flow slab was reset to a mark taken when the graph had first
// nodes, so the flows are freed (a later read of one panics as uninitialized instead of
// reading reused memory).
func (a *DataFlowAnalyzer) ForgetFlows(first NodeId) {
	c := &a.GraphBuilder.Cfg
	for i := int(first); i < len(c.Nodes); i++ {
		if f := c.Nodes[i].flow; f != nil {
			if f == a.currentSmartCastPosition {
				a.currentSmartCastPosition = nil
				a.positionIsBuilding = false
			}
			c.Nodes[i].flow = nil
		}
	}
	for n := range c.alternateFlows {
		if n >= first {
			delete(c.alternateFlows, n)
		}
	}
}
