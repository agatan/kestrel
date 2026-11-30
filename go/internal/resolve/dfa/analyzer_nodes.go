package dfa

// The enter/exit methods of FirDataFlowAnalyzer (see analyzer.go).

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/contract"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// ----------------------------------- Named function -----------------------------------

func isDefaultAccessor(h Host, function DeclKey) bool {
	acc, ok := HirDecl(h.HirFile(), function).Kind.(*hir.AccessorDecl)
	return ok && acc.IsDefault
}

func (a *DataFlowAnalyzer) EnterFunction(h Host, function DeclKey) {
	if isDefaultAccessor(h, function) {
		return
	}
	_, isAnonymous := HirDecl(h.HirFile(), function).Kind.(*hir.AnonymousFunctionDecl)
	var kind contract.EventOccurrencesRange
	hasKind := false
	if isAnonymous {
		kind, hasKind = h.InvocationKind(function)
	}
	assignedInside := a.VariableAssignmentAnalyzer.EnterFunction(h.HirFile(), function, isAnonymous && isInPlace(kind, hasKind))
	localNode, enterNode := unsetNode, NodeId(0)
	if isAnonymous {
		enterNode = a.GraphBuilder.EnterAnonymousFunction(h, function)
	} else {
		localNode, enterNode = a.GraphBuilder.EnterFunction(h, function)
	}
	if localNode != unsetNode {
		a.mergeIncomingFlow(h, localNode, nil)
	}
	a.mergeIncomingFlow(h, enterNode, func(_ FlowPath, flow *MutableFlow) {
		if !isAnonymous {
			return
		}
		// Anonymous functions which can be revisited are treated as repeatable statements.
		if !hasKind || kind.CanBeRevisited() {
			a.enterRepeatableStatement(h, flow, assignedInside)
		}
		if parent, ok := h.LambdaArgumentParent(function); ok {
			a.processConditionalContract(h, flow, parent, nil, function, true)
		}
	})
}

func (a *DataFlowAnalyzer) ExitFunction(h Host, function DeclKey) (GraphId, bool) {
	if isDefaultAccessor(h, function) {
		return 0, false
	}
	a.VariableAssignmentAnalyzer.ExitFunction()
	node, graph := a.GraphBuilder.ExitFunction(function)
	a.mergeIncomingFlow(h, node, nil)
	a.ResetSmartCastPosition(h)
	return graph, true
}

// ----------------------------------- Anonymous function -----------------------------------

func (a *DataFlowAnalyzer) EnterAnonymousFunctionExpression(h Host, expr ExprRef, function DeclKey) {
	expressionNode, captureNode := a.GraphBuilder.EnterAnonymousFunctionExpression(expr, function)
	if captureNode != unsetNode {
		a.mergeIncomingFlow(h, captureNode, nil)
	}
	if expressionNode != unsetNode {
		a.mergeIncomingFlow(h, expressionNode, nil)
	}
}

// ----------------------------------- Files -----------------------------------

func (a *DataFlowAnalyzer) EnterFile(h Host, buildGraph bool) {
	if n := a.GraphBuilder.EnterFile(h.HirFile().Id, buildGraph); n != unsetNode {
		a.mergeIncomingFlow(h, n, nil)
	}
}

func (a *DataFlowAnalyzer) ExitFile(h Host) (GraphId, bool) {
	node, graph, ok := a.GraphBuilder.ExitFile(h)
	if ok {
		a.mergeIncomingFlow(h, node, nil)
	} else {
		a.ResetSmartCastPosition(h)
	}
	return graph, ok
}

// ----------------------------------- Classes -----------------------------------

func (a *DataFlowAnalyzer) EnterClass(h Host, class DeclKey, buildGraph bool) {
	outer, enter := a.GraphBuilder.EnterClass(h, class, buildGraph)
	if outer != unsetNode {
		a.mergeIncomingFlow(h, outer, nil)
	}
	if enter != unsetNode {
		a.mergeIncomingFlow(h, enter, nil)
	}
	c, ok := HirDecl(h.HirFile(), class).Kind.(*hir.ClassDecl)
	a.VariableAssignmentAnalyzer.EnterClass(h.HirFile(), class, ok && c.IsAnonymousObject)
}

// ExitClass is exitClass; the member graph is registered as the class' graph.
func (a *DataFlowAnalyzer) ExitClass(h Host, class DeclKey) (CfgExitClassResult, bool) {
	a.VariableAssignmentAnalyzer.ExitClass()
	r, ok := a.GraphBuilder.ExitClass(h)
	if ok {
		if r.HasStatic {
			g := a.Cfg().Graph(r.StaticGraph)
			enter, exit := g.EnterNode, g.ExitNode
			a.mergeIncomingFlow(h, enter, nil)
			a.mergeIncomingFlow(h, exit, nil)
		}
		a.mergeIncomingFlow(h, a.Cfg().Graph(r.MemberGraph).ExitNode, nil)
		a.GraphBuilder.RegisterClassGraph(class, r.MemberGraph)
	}
	if !ok || !a.Cfg().IsUnion(a.Cfg().Graph(r.MemberGraph).ExitNode) {
		a.ResetSmartCastPosition(h) // to state before class initialization
	}
	return r, ok
}

func (a *DataFlowAnalyzer) EnterEnumEntry(h Host, entry DeclKey) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterEnumEntry(h, entry), nil)
}

func (a *DataFlowAnalyzer) ExitEnumEntry(h Host, entry DeclKey) GraphId {
	n, g := a.GraphBuilder.ExitEnumEntry(entry)
	a.mergeIncomingFlow(h, n, nil)
	return g
}

func (a *DataFlowAnalyzer) ExitAnonymousObjectExpression(h Host, expr ExprRef, class DeclKey) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitAnonymousObjectExpression(expr, class), nil)
}

// ----------------------------------- Value parameters -----------------------------------

func (a *DataFlowAnalyzer) EnterValueParameter(h Host, parameter DeclKey) {
	if outer, inner, ok := a.GraphBuilder.EnterValueParameter(h, parameter); ok {
		a.mergeIncomingFlow(h, outer, nil)
		a.mergeIncomingFlow(h, inner, nil)
	}
}

func (a *DataFlowAnalyzer) ExitValueParameter(h Host, parameter DeclKey) (GraphId, bool) {
	inner, outer, g, ok := a.GraphBuilder.ExitValueParameter(h, parameter)
	if !ok {
		return 0, false
	}
	a.mergeIncomingFlow(h, inner, nil)
	a.mergeIncomingFlow(h, outer, nil)
	return g, true
}

// ----------------------------------- Property / field -----------------------------------

func (a *DataFlowAnalyzer) EnterProperty(h Host, property DeclKey) {
	if n, ok := a.GraphBuilder.EnterProperty(h, property); ok {
		a.mergeIncomingFlow(h, n, nil)
	}
}

func (a *DataFlowAnalyzer) ExitProperty(h Host, property DeclKey) (GraphId, bool) {
	n, g, ok := a.GraphBuilder.ExitProperty(h, property)
	if ok {
		a.mergeIncomingFlow(h, n, nil)
	}
	return g, ok
}

func (a *DataFlowAnalyzer) EnterField(h Host, field DeclKey) {
	if n, ok := a.GraphBuilder.EnterField(h, field); ok {
		a.mergeIncomingFlow(h, n, nil)
	}
}

func (a *DataFlowAnalyzer) ExitField(h Host, field DeclKey) (GraphId, bool) {
	n, g, ok := a.GraphBuilder.ExitField(h, field)
	if ok {
		a.mergeIncomingFlow(h, n, nil)
	}
	return g, ok
}

// ----------------------------------- Delegate -----------------------------------

func (a *DataFlowAnalyzer) EnterDelegateExpression() { a.GraphBuilder.EnterDelegateExpression() }

func (a *DataFlowAnalyzer) ExitDelegateExpression(h Host, expr ExprRef) {
	n, exits := a.GraphBuilder.ExitDelegateExpression(h, expr)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, n, nil)
}

// ----------------------------------- Block -----------------------------------

func (a *DataFlowAnalyzer) EnterBlock(h Host, block ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterBlock(block), nil)
}

func (a *DataFlowAnalyzer) ExitBlock(h Host, block ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitBlock(block), nil)
}

// ----------------------------------- Operator call -----------------------------------

// ExitTypeOperatorCall is exitTypeOperatorCall: conversionType is conversionTypeRef.coneType.
func (a *DataFlowAnalyzer) ExitTypeOperatorCall(h Host, call ExprRef, op hir.TypeOperator, argument ExprRef, conversionType sema.TypeId) {
	n := a.GraphBuilder.ExitTypeOperatorCall(call)
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		a.addTypeOperatorStatements(h, flow, call, op, argument, conversionType)
	})
}

func (a *DataFlowAnalyzer) addTypeOperatorStatements(h Host, flow *MutableFlow, call ExprRef, op hir.TypeOperator, argument ExprRef, t sema.TypeId) {
	operand, ok := a.rememberVariableIfUsedOrReal(h, flow, argument)
	if !ok {
		return
	}
	var siblings []DfaSymbol
	if c := h.Ctx().FullyExpandedType(t).ClassId(); c != 0 {
		siblings = h.SealedSiblings(c)
	}
	canBeNull := h.Ctx().CanBeNull(t, false)
	expression := SyntheticDFV(call)
	std := ts.Standard()
	switch op {
	case hir.OpIs, hir.OpNotIs:
		isType := op == hir.OpIs
		switch t {
		case std.NullableNothing:
			// x is Nothing? <=> x == null
			a.processEqNull(h, flow, call, argument, isType, nil)
		case std.Any:
			// x is Any <=> x != null
			a.processEqNull(h, flow, call, argument, !isType, nil)
		default:
			isStmt, notIsStmt := eqBool(expression, isType), eqBool(expression, !isType)
			if r := operand.Real; r != nil {
				AddImplication(flow, implies(isStmt, typeEffect(typeEq(operand, t))))
				AddImplication(flow, implies(notIsStmt, typeEffect(typeNotEq(operand, t))))
				if len(siblings) > 0 {
					AddImplication(flow, implies(isStmt, typeEffect(valueNotEqSymbols(r, siblings))))
				}
			}
			if !canBeNull {
				// x is (T & Any) => x != null
				AddImplication(flow, implies(isStmt, operationEffect(notEqNull(operand))))
			} else if ts.IsMarkedNullable(t) {
				// x !is T? => x != null
				AddImplication(flow, implies(notIsStmt, operationEffect(notEqNull(operand))))
			} // else probably a type parameter: which implication is correct depends on instantiation
		}
	case hir.OpAs:
		if r := operand.Real; r != nil {
			a.addTypeStatement(h, flow, typeEq(operand, t))
			if len(siblings) > 0 {
				a.addTypeStatement(h, flow, valueNotEqSymbols(r, siblings))
			}
		}
		if !canBeNull {
			a.commitOperationStatement(h, flow, notEqNull(operand))
		} else {
			AddImplication(flow, implies(notEqNull(expression), operationEffect(notEqNull(operand))))
			AddImplication(flow, implies(eqNull(expression), operationEffect(eqNull(operand))))
		}
	case hir.OpSafeAs:
		notNull := notEqNull(expression)
		AddImplication(flow, implies(notNull, operationEffect(notEqNull(operand))))
		if r := operand.Real; r != nil {
			AddImplication(flow, implies(notNull, typeEffect(typeEq(operand, t))))
			if len(siblings) > 0 {
				AddImplication(flow, implies(notNull, typeEffect(valueNotEqSymbols(r, siblings))))
			}
		}
	}
}

func (a *DataFlowAnalyzer) ExitComparisonExpressionCall(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitComparisonExpression(expr), nil)
}

func (a *DataFlowAnalyzer) EnterEqualityOperatorCall() { a.GraphBuilder.EnterCall(nil) }
func (a *DataFlowAnalyzer) ExitEqualityOperatorLhs()   { a.GraphBuilder.ExitEqualityOperatorLhs() }

func literalOf(h Host, e ExprRef) (LiteralConst, bool) {
	if s := h.Shape(e); s.Kind == ShapeLiteral {
		return s.Literal, true
	}
	return 0, false
}

func (a *DataFlowAnalyzer) ExitEqualityOperatorCall(h Host, call ExprRef, op hir.EqualityOperator, left, right ExprRef, callCompleted bool) {
	lhsExitNode, node, exits := a.GraphBuilder.ExitEqualityOperatorCall(h, call, callCompleted)
	a.mergeLambdaExits(h, exits)
	isEq := op == hir.OpEq || op == hir.OpIdentity
	// when (true) { s != null -> ... }: the subject can only be the lhs.
	leftUnwrapped := left
	if s := h.Shape(left); s.Kind == ShapeWhenSubject && s.HasSubject {
		leftUnwrapped = s.Subject
	}
	leftConst, hasLeftConst := literalOf(h, leftUnwrapped)
	rightConst, hasRightConst := literalOf(h, right)
	leftIsNullConst := hasLeftConst && leftConst == LiteralNull
	rightIsNullConst := hasRightConst && rightConst == LiteralNull
	leftIsNull := leftIsNullConst || (ts.IsNullableNothing(typeOf(h, left)) && !rightIsNullConst)
	rightIsNull := rightIsNullConst || (ts.IsNullableNothing(typeOf(h, right)) && !leftIsNullConst)
	lhsExitFlow := a.Cfg().Flow(lhsExitNode)
	a.mergeIncomingFlow(h, node, func(_ FlowPath, flow *MutableFlow) {
		if !(leftIsNull || hasLeftConst || rightIsNull || hasRightConst) {
			a.processEq(h, flow, lhsExitFlow, call, left, right, op)
			return
		}
		if leftIsNull {
			a.processEqNull(h, flow, call, right, isEq, lhsExitFlow)
		} else if hasLeftConst {
			a.processEqConst(h, flow, call, right, leftUnwrapped, leftConst, isEq, true)
		}
		if rightIsNull {
			a.processEqNull(h, flow, call, left, isEq, lhsExitFlow)
		} else if hasRightConst {
			a.processEqConst(h, flow, call, left, right, rightConst, isEq, false)
		}
	})
}

func (a *DataFlowAnalyzer) processEqConst(h Host, flow *MutableFlow, expression, operand, constExpr ExprRef, constant LiteralConst, isEq, constIsLeft bool) {
	if constant == LiteralNull {
		a.processEqNull(h, flow, expression, operand, isEq, nil)
		return
	}
	operandVariable, ok := a.rememberVariableIfUsedOrReal(h, flow, operand)
	if !ok {
		return
	}
	expressionVariable := SyntheticDFV(expression)
	operandType := typeOf(h, operand)
	if (constant == LiteralTrue || constant == LiteralFalse) && isBooleanOrNullableBoolean(operandType) {
		expected := constant == LiteralTrue
		AddImplication(flow, implies(eqBool(expressionVariable, isEq), operationEffect(eqBool(operandVariable, expected))))
		if isBoolean(operandType) {
			AddImplication(flow, implies(eqBool(expressionVariable, !isEq), operationEffect(eqBool(operandVariable, !expected))))
		}
		if r := operandVariable.Real; r != nil {
			AddImplication(flow, implies(eqBool(expressionVariable, !isEq), typeEffect(valueNotEqBool(r, expected))))
		}
	} else {
		// expression == non-null const -> expression != null
		AddImplication(flow, implies(eqBool(expressionVariable, isEq), operationEffect(notEqNull(operandVariable))))
	}
	// We can imply type information if the constant is the left operand and is a supported
	// primitive type.
	if operandVariable.Real != nil && constIsLeft && isSmartcastPrimitive(typeOf(h, constExpr)) {
		AddImplication(flow, implies(eqBool(expressionVariable, isEq), typeEffect(typeEq(operandVariable, typeOf(h, constExpr)))))
	}
}

func (a *DataFlowAnalyzer) processEqNull(h Host, flow *MutableFlow, expression, operand ExprRef, isEq bool, lhsExitFlow *PersistentFlow) {
	operandVariable, ok := a.rememberVariableIfUsedOrReal(h, flow, operand)
	if !ok {
		return
	}
	if r := operandVariable.Real; r != nil && lhsExitFlow != nil && !IsSameValueIn(&lhsExitFlow.Flow, &flow.Flow, r) {
		return
	}
	expressionVariable := SyntheticDFV(expression)
	AddImplication(flow, implies(eqBool(expressionVariable, isEq), operationEffect(eqNull(operandVariable))))
	AddImplication(flow, implies(eqBool(expressionVariable, !isEq), operationEffect(notEqNull(operandVariable))))
}

func (a *DataFlowAnalyzer) processEq(h Host, flow *MutableFlow, lhsExitFlow *PersistentFlow, expression, left, right ExprRef, op hir.EqualityOperator) {
	// Only consider the LHS variable if it has not been reassigned in the RHS.
	leftVariable, hasLeft := a.rememberVariableIfUsedOrReal(h, flow, left)
	hasLeft = hasLeft && a.isSameValueIn(h, &lhsExitFlow.Flow, left, &flow.Flow)
	rightVariable, hasRight := a.rememberVariableIfUsedOrReal(h, flow, right)
	if !hasLeft && !hasRight {
		return
	}
	expressionVariable := SyntheticDFV(expression)
	isEq := op == hir.OpEq || op == hir.OpIdentity
	features := h.Features()
	ctx := h.Ctx()
	leftType, rightType := typeOf(h, left), typeOf(h, right)

	// processEqNotNullContracts
	canBeNullConsideringLegacy := func(t sema.TypeId) bool {
		switch {
		case ts.IsMarkedNullable(t):
			return true
		case !ctx.CanBeNull(t, false):
			return false
		case t.IsFlexible() && !ctx.CanBeNull(t.LowerBoundIfFlexible(), false):
			return features.ProhibitNotNullSmartCastsBasedOnFlexibleComponentsInEquality
		}
		return features.ProhibitIllegalNotNullSmartCastsInEqualities
	}
	leftNullable, rightNullable := canBeNullConsideringLegacy(leftType), canBeNullConsideringLegacy(rightType)
	if leftNullable != rightNullable {
		v, has := rightVariable, hasRight
		if leftNullable {
			v, has = leftVariable, hasLeft
		}
		if has {
			AddImplication(flow, implies(eqBool(expressionVariable, isEq), operationEffect(notEqNull(v))))
		}
	}

	// processEqContractsBasedOnPrimitiveEquals
	if !(ts.IsMarkedNullable(leftType) && ts.IsMarkedNullable(rightType)) {
		safe := true
		if op == hir.OpEq || op == hir.OpNotEq {
			safe = h.EqualsIsSafeForSmartCast(leftType)
		}
		sides := [2]struct {
			operand ExprRef
			v       DataFlowVariable
			has     bool
			other   sema.TypeId
		}{{left, leftVariable, hasLeft, rightType}, {right, rightVariable, hasRight, leftType}}
		for _, s := range sides {
			if !s.has || s.v.Real == nil || !safe {
				continue
			}
			if !ts.Contains(s.other, func(t sema.TypeId) bool { return t.Kind() == sema.KTypeVariable }) {
				AddImplication(flow, implies(eqBool(expressionVariable, isEq), typeEffect(typeEq(s.v, s.other))))
			} else {
				h.ReportSmartcastToTypeVariable(unwrapSmartcastExpression(h, s.operand))
			}
		}
	}

	// processEqContractBasedOnEqualityBound
	if features.StrictEquals && hasRight && rightVariable.Real != nil {
		if bound, ok := h.EqualityBoundType(leftType); ok {
			AddImplication(flow, implies(eqBool(expressionVariable, isEq), typeEffect(typeEq(rightVariable, bound))))
		}
	}

	// processEqContractsForExhaustiveness
	pairs := [2]struct {
		v     DataFlowVariable
		has   bool
		other ExprRef
	}{{leftVariable, hasLeft, right}, {rightVariable, hasRight, left}}
	for _, p := range pairs {
		if !p.has || p.v.Real == nil {
			continue
		}
		r := p.v.Real
		shape := h.Shape(unwrapSmartcastExpression(h, p.other))
		var symbol DfaSymbol
		switch {
		case shape.Kind == ShapeResolvable && shape.HasCallee && shape.IsPropertyAccess && shape.Callee.IsSingleton:
			symbol = shape.Callee.Symbol
		case shape.Kind == ShapeResolvedQualifier && shape.HasSingleton:
			symbol = shape.SingletonObject
		default:
			continue
		}
		AddImplication(flow, implies(eqBool(expressionVariable, !isEq), typeEffect(valueNotEqSymbols(r, []DfaSymbol{symbol}))))
		var siblings []DfaSymbol
		switch symbol.Kind {
		case SymCallable:
			siblings = h.EnumSiblings(symbol.Callable)
		case SymClass:
			siblings = h.SealedSiblings(symbol.Class.ClassId())
		}
		if len(siblings) > 0 {
			AddImplication(flow, implies(eqBool(expressionVariable, isEq), typeEffect(valueNotEqSymbols(r, siblings))))
		}
	}
}

// ----------------------------------- Jump -----------------------------------

func (a *DataFlowAnalyzer) EnterJump(target JumpTarget) { a.GraphBuilder.EnterJump(target) }

func (a *DataFlowAnalyzer) ExitJump(h Host, expr ExprRef, target JumpTarget) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitJump(expr, target), nil)
}

// ----------------------------------- Check not null call -----------------------------------

func (a *DataFlowAnalyzer) EnterCheckNotNullCall() { a.GraphBuilder.EnterCall(nil) }

func (a *DataFlowAnalyzer) ExitCheckNotNullCall(h Host, call, argument ExprRef, callCompleted bool) {
	n, exits := a.GraphBuilder.ExitCheckNotNullCall(h, call, callCompleted)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		if t, ok := h.ResolvedType(argument); ok && ts.IsDynamic(t) {
			return
		}
		if v, ok := a.rememberVariableIfUsedOrReal(h, flow, argument); ok {
			a.commitOperationStatement(h, flow, notEqNull(v))
		}
	})
}

// ----------------------------------- When -----------------------------------

func (a *DataFlowAnalyzer) EnterWhenExpression(h Host, when ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterWhenExpression(when), nil)
}

func (a *DataFlowAnalyzer) EnterWhenBranchCondition(h Host, branch BranchRef, isElse bool) {
	a.mergeWhenBranchEntryFlow(h, a.GraphBuilder.EnterWhenBranchCondition(branch, isElse))
}

func (a *DataFlowAnalyzer) mergeWhenBranchEntryFlow(h Host, n NodeId) {
	var previous ExprRef
	hasPrevious := false
	if prev := a.Cfg().N(n).PreviousNodes; len(prev) == 1 {
		if k := a.Cfg().Kind(prev[0]); k.Kind == NWhenBranchConditionExit {
			previous, hasPrevious = a.branchConditions[k.Branch()]
		}
	}
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		if !hasPrevious || !isBoolean(typeOf(h, previous)) {
			return
		}
		if v, ok := a.knownVariableIfUsed(h, &flow.Flow, previous); ok {
			a.commitOperationStatement(h, flow, eqBool(v, false))
		}
	})
}

func (a *DataFlowAnalyzer) commitConditionTrue(h Host, flow *MutableFlow, condition ExprRef) {
	// If the condition is invalid, don't generate smart casts to Any or Boolean.
	if isBoolean(typeOf(h, condition)) {
		if v, ok := a.knownVariableIfUsed(h, &flow.Flow, condition); ok {
			a.commitOperationStatement(h, flow, eqBool(v, true))
		}
	}
}

func (a *DataFlowAnalyzer) ExitWhenBranchCondition(h Host, branch BranchRef, condition ExprRef) {
	a.branchConditions[branch] = condition
	conditionExit, resultEnter := a.GraphBuilder.ExitWhenBranchCondition(branch)
	a.mergeIncomingFlow(h, conditionExit, nil)
	a.mergeIncomingFlow(h, resultEnter, func(_ FlowPath, flow *MutableFlow) { a.commitConditionTrue(h, flow, condition) })
}

func (a *DataFlowAnalyzer) ExitWhenBranchResult(h Host, branch BranchRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitWhenBranchResult(branch), nil)
}

func (a *DataFlowAnalyzer) ExitWhenExpression(h Host, when ExprRef, isProperlyExhaustive, callCompleted bool) {
	exit, syntheticElse, exits := a.GraphBuilder.ExitWhenExpression(h, when, isProperlyExhaustive, callCompleted)
	a.mergeLambdaExits(h, exits)
	if syntheticElse != unsetNode {
		a.mergeWhenBranchEntryFlow(h, syntheticElse)
	}
	a.mergeIncomingFlow(h, exit, nil)
}

func (a *DataFlowAnalyzer) ExitWhenSubjectExpression(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitWhenSubjectExpression(expr), nil)
}

// ----------------------------------- While Loop -----------------------------------

func (a *DataFlowAnalyzer) EnterWhileLoop(h Host, loop LoopRef, key LoopKey, condition ExprRef) {
	assignedInside := a.VariableAssignmentAnalyzer.EnterLoop(h.HirFile(), key)
	enter, condEnter := a.GraphBuilder.EnterWhileLoop(loop, condition)
	a.mergeIncomingFlow(h, enter, nil)
	a.mergeIncomingFlow(h, condEnter, func(_ FlowPath, flow *MutableFlow) { a.enterRepeatableStatement(h, flow, assignedInside) })
}

// ExitWhileLoopCondition: value/known is the condition's booleanLiteralValue.
func (a *DataFlowAnalyzer) ExitWhileLoopCondition(h Host, loop LoopRef, condition ExprRef, value, known bool) {
	condExit, blockEnter := a.GraphBuilder.ExitWhileLoopCondition(loop, condition, value, known)
	a.mergeIncomingFlow(h, condExit, nil)
	a.mergeIncomingFlow(h, blockEnter, func(_ FlowPath, flow *MutableFlow) { a.commitConditionTrue(h, flow, condition) })
}

func (a *DataFlowAnalyzer) ExitWhileLoop(h Host, loop LoopRef) {
	assignedInside := a.VariableAssignmentAnalyzer.ExitLoop()
	condEnter, blockExit, exit := a.GraphBuilder.ExitWhileLoop(loop)
	a.mergeIncomingFlow(h, blockExit, nil)
	a.mergeIncomingFlow(h, exit, func(path FlowPath, flow *MutableFlow) {
		a.processWhileLoopExit(h, path, flow, exit, condEnter, assignedInside)
		a.processLoopExit(h, flow, exit, a.Cfg().N(exit).PreviousNodes[0])
	})
}

func (a *DataFlowAnalyzer) processWhileLoopExit(h Host, path FlowPath, flow *MutableFlow, node, condEnter NodeId, reassigned []DeclKey) {
	if len(reassigned) == 0 {
		return
	}
	// Back jumps to condEnter were added after its flow was computed (which erased all
	// information about reassigned variables); restore type information for the code after
	// the loop.
	condEnterFlow := a.flowOf(condEnter, path)
	var enterAndContinue, exitAndBreak []*PersistentFlow
	for _, n := range a.Cfg().PreviousLiveNodes(condEnter) {
		enterAndContinue = append(enterAndContinue, a.flowOf(n, path))
	}
	for _, n := range a.Cfg().PreviousLiveNodes(node) {
		exitAndBreak = append(exitAndBreak, a.flowOf(n, path))
	}
vars:
	for _, d := range reassigned {
		real, ok := a.local(h, flow, d, false)
		if !ok {
			continue
		}
		variable := RealDFV(real)
		var toAddParts []TypeStatement
		for _, f := range enterAndContinue {
			s, ok := f.TypeStatement(variable)
			if !ok {
				continue vars
			}
			toAddParts = pushUniqueStatement(toAddParts, s)
		}
		toAdd, ok := or(h, toAddParts)
		if !ok || toAdd.IsEmpty() {
			continue
		}
		var parts []TypeStatement
		for _, f := range exitAndBreak {
			atExit, hasAtExit := f.TypeStatement(variable)
			var s TypeStatement
			if IsSameValueIn(&condEnterFlow.Flow, &f.Flow, real) {
				s = and(atExit, hasAtExit, toAdd)
			} else if hasAtExit {
				s = atExit
			} else {
				continue vars
			}
			parts = pushUniqueStatement(parts, s)
		}
		if newStatement, ok := or(h, parts); ok {
			a.addTypeStatement(h, flow, newStatement)
		}
	}
}

func (a *DataFlowAnalyzer) processLoopExit(h Host, flow *MutableFlow, node, condExit NodeId) {
	cfg := a.Cfg()
	if cfg.IsDead(condExit) {
		return
	}
	live := 0
	for _, p := range cfg.N(node).PreviousNodes {
		if !cfg.IsDead(p) {
			live++
		}
	}
	if live > 1 {
		return
	}
	k := cfg.Kind(condExit)
	if k.Kind != NLoopConditionExit || !isBoolean(typeOf(h, k.Expr)) {
		return
	}
	if v, ok := a.knownVariableIfUsed(h, &flow.Flow, k.Expr); ok {
		a.commitOperationStatement(h, flow, eqBool(v, false))
	}
}

func (a *DataFlowAnalyzer) enterRepeatableStatement(h Host, flow *MutableFlow, reassigned []DeclKey) {
	for _, d := range reassigned {
		if v, ok := a.local(h, flow, d, false); ok {
			RecordNewAssignment(flow, v, a.newAssignmentIndex())
		}
	}
}

// ----------------------------------- Do while Loop -----------------------------------

func (a *DataFlowAnalyzer) EnterDoWhileLoop(h Host, loop LoopRef, key LoopKey, condition ExprRef) {
	assignedInside := a.VariableAssignmentAnalyzer.EnterLoop(h.HirFile(), key)
	enter, blockEnter := a.GraphBuilder.EnterDoWhileLoop(loop, condition)
	a.mergeIncomingFlow(h, enter, func(_ FlowPath, flow *MutableFlow) { a.enterRepeatableStatement(h, flow, assignedInside) })
	a.mergeIncomingFlow(h, blockEnter, nil)
}

func (a *DataFlowAnalyzer) EnterDoWhileLoopCondition(h Host, loop LoopRef) {
	blockExit, condEnter := a.GraphBuilder.EnterDoWhileLoopCondition(loop)
	a.mergeIncomingFlow(h, blockExit, nil)
	a.mergeIncomingFlow(h, condEnter, nil)
}

func (a *DataFlowAnalyzer) ExitDoWhileLoop(h Host, loop LoopRef, condition ExprRef, value, known bool) {
	a.VariableAssignmentAnalyzer.ExitLoop()
	condExit, exit := a.GraphBuilder.ExitDoWhileLoop(loop, condition, value, known)
	a.mergeIncomingFlow(h, condExit, nil)
	a.mergeIncomingFlow(h, exit, func(_ FlowPath, flow *MutableFlow) { a.processLoopExit(h, flow, exit, condExit) })
}

// ----------------------------------- Try-catch-finally -----------------------------------

func (a *DataFlowAnalyzer) EnterTryExpression(h Host, try ExprRef, catchCount uint32, hasFinally bool) {
	enter, mainEnter := a.GraphBuilder.EnterTryExpression(try, catchCount, hasFinally)
	a.mergeIncomingFlow(h, enter, nil)
	a.mergeIncomingFlow(h, mainEnter, nil)
}

func (a *DataFlowAnalyzer) ExitTryMainBlock(h Host) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitTryMainBlock(), nil)
}

func (a *DataFlowAnalyzer) EnterCatchClause(h Host, catch CatchRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterCatchClause(catch), nil)
}

func (a *DataFlowAnalyzer) ExitCatchClause(h Host, catch CatchRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitCatchClause(catch), nil)
}

func (a *DataFlowAnalyzer) EnterFinallyBlock(h Host) {
	n := a.GraphBuilder.EnterFinallyBlock()
	a.mergeIncomingFlow(h, n, nil)
	a.createAlternateFlows(h, n)
}

func (a *DataFlowAnalyzer) ExitFinallyBlock(h Host) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitFinallyBlock(), nil)
}

func (a *DataFlowAnalyzer) ExitTryExpression(h Host, callCompleted bool) {
	n, exits := a.GraphBuilder.ExitTryExpression(h, callCompleted)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, n, nil)
}

// ----------------------------------- Resolvable call -----------------------------------

func (a *DataFlowAnalyzer) ExitQualifiedAccessExpression(h Host, expr ExprRef) {
	n := a.GraphBuilder.ExitQualifiedAccessExpression(h, expr)
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		a.processConditionalContract(h, flow, expr, nil, DeclKey{}, false)
		// processBackingFieldAccess
		if t, ok := h.ExplicitBackingFieldType(expr); ok {
			if v, ok := a.rememberVariable(h, flow, expr); ok {
				a.addTypeStatement(h, flow, typeEq(v, t))
			}
		}
		// processEqualsParameterAccess
		if h.Features().StrictEquals {
			if t, ok := h.EqualityBoundTypeOfParameterAccess(expr); ok {
				if v, ok := a.rememberVariable(h, flow, expr); ok {
					a.addTypeStatement(h, flow, typeEq(v, t))
				}
			}
		}
	})
}

func (a *DataFlowAnalyzer) ExitSmartCastExpression(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitSmartCastExpression(expr), nil)
}

func safeCallOperationStatement(kind hir.SafeCallKind, v DataFlowVariable) OperationStatement {
	if kind == hir.ErrorSafe {
		return isNullableNonError(v)
	}
	return notEqNull(v)
}

func (a *DataFlowAnalyzer) EnterSafeCallAfterNullCheck(h Host, safeCall, receiver ExprRef, kind hir.SafeCallKind) {
	n := a.GraphBuilder.EnterSafeCall(safeCall)
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		if v, ok := a.rememberVariableIfUsedOrReal(h, flow, receiver); ok {
			a.commitOperationStatement(h, flow, safeCallOperationStatement(kind, v))
		}
	})
}

func (a *DataFlowAnalyzer) ExitSafeCall(h Host, safeCall ExprRef, kind hir.SafeCallKind) {
	node, exits := a.GraphBuilder.ExitSafeCall(h)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, node, func(path FlowPath, flow *MutableFlow) {
		// With one previous node, this is the LHS of a?.b ?: c and the flow already assumes b
		// executed.
		previous := a.Cfg().N(node).PreviousNodes
		if len(previous) < 2 {
			return
		}
		// If the result is non-null, then b executed, so a is not null and statements from b
		// hold.
		expressionVariable, ok := a.rememberVariable(h, flow, safeCall)
		if !ok {
			return
		}
		previousFlow := a.flowOf(previous[len(previous)-1], path)
		a.addAllConditionallyFrom(flow, safeCallOperationStatement(kind, expressionVariable), &previousFlow.Flow)
		// Implications about the selector expand to the whole safe call (except == null for ?.).
		if imps, ok := previousFlow.Implications(expressionVariable); ok {
			for _, i := range imps.Items() {
				if i.Condition.Operation != EqNull || kind != hir.NullSafe {
					AddImplication(flow, i)
				}
			}
		}
	})
}

func (a *DataFlowAnalyzer) ExitResolvedQualifierNode(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitResolvedQualifierNode(expr), nil)
}

// EnterCallArguments is enterCallArguments: lambdas are the anonymous functions among the
// arguments (unwrapAnonymousFunctionExpression).
func (a *DataFlowAnalyzer) EnterCallArguments(h Host, call ExprRef, isFunctionCall bool, lambdas []DeclKey) {
	a.GraphBuilder.EnterCall(lambdas)
	a.VariableAssignmentAnalyzer.EnterFunctionCall(h.HirFile(), h.SourceNode(call), lambdas)
	if n := a.GraphBuilder.EnterCallArguments(call, isFunctionCall, lambdas); n != unsetNode {
		a.mergeIncomingFlow(h, n, nil)
	}
}

func (a *DataFlowAnalyzer) ExitCallArguments(h Host) {
	split, exit := a.GraphBuilder.ExitCallArguments()
	if split != unsetNode {
		a.mergeIncomingFlow(h, split, nil)
	}
	if exit != unsetNode {
		a.mergeIncomingFlow(h, exit, nil)
		// Reset implicit receivers to their state before call arguments but after the explicit
		// receiver.
		receiverExit := a.Cfg().N(exit).ExplicitReceiverExitNode
		if receiverExit == unsetNode {
			panic("dfa: explicit receiver exit node")
		}
		a.resetSmartCastPositionTo(h, a.Cfg().Flow(receiverExit))
	}
}

func (a *DataFlowAnalyzer) ExitCallExplicitReceiver() { a.GraphBuilder.ExitCallExplicitReceiver() }

func (a *DataFlowAnalyzer) EnterFunctionCall(h Host, call ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterFunctionCall(call), nil)
}

func (a *DataFlowAnalyzer) ExitFunctionCall(h Host, call ExprRef, isFunctionCall, callCompleted bool) {
	a.VariableAssignmentAnalyzer.ExitFunctionCall(callCompleted)
	node, exits := a.GraphBuilder.ExitFunctionCall(h, call, isFunctionCall, callCompleted)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, node, func(_ FlowPath, flow *MutableFlow) {
		var enter []NodeId
		for _, p := range a.Cfg().N(node).PreviousNodes {
			if a.Cfg().Kind(p).Kind == NFunctionCallEnter {
				enter = append(enter, p)
			}
		}
		var callArgsExit *PersistentFlow
		if len(enter) == 1 {
			callArgsExit = a.Cfg().Flow(enter[0])
		}
		a.processConditionalContract(h, flow, call, callArgsExit, DeclKey{}, false)
	})
}

func (a *DataFlowAnalyzer) ExitDelegatedConstructorCall(h Host, call ExprRef, callCompleted bool) {
	a.VariableAssignmentAnalyzer.ExitFunctionCall(callCompleted)
	n, exits := a.GraphBuilder.ExitDelegatedConstructorCall(h, call, callCompleted)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, n, nil)
}

func (a *DataFlowAnalyzer) EnterStringConcatenationCall() { a.GraphBuilder.EnterCall(nil) }

func (a *DataFlowAnalyzer) ExitStringConcatenationCall(h Host, call ExprRef) {
	n, exits := a.GraphBuilder.ExitStringConcatenationCall(h, call)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, n, nil)
}

// processConditionalContract is processConditionalContract; targetLambda (hasTarget) is the
// lambda being entered (only holdsIn contracts are processed then).
func (a *DataFlowAnalyzer) processConditionalContract(h Host, flow *MutableFlow, call ExprRef, callArgsExit *PersistentFlow, targetLambda DeclKey, hasTarget bool) {
	info, ok := h.CallContractInfo(call)
	if !ok {
		return
	}
	if info.HasBooleanNotReceiver {
		// Special hardcoded contract for Boolean.not(): returns(true) implies (this == false)
		// ...
		a.exitBooleanNot(h, flow, call, info.BooleanNotReceiver)
		return
	}
	if info.HasDirectEquals && h.Features().StrictEquals {
		if v, ok := a.rememberVariableIfUsedOrReal(h, flow, info.DirectEqualsArgument); ok && v.Real != nil {
			AddImplication(flow, implies(eqBool(SyntheticDFV(call), true), typeEffect(typeEq(v, info.DirectEqualsType))))
		}
	}
	if info.Contract == nil || !info.HasOrderedArguments {
		return
	}
	arguments, present := info.OrderedArguments, info.OrderedArgumentSet

	// -1 because orderedArguments adds the receiver to the list.
	indexOfLambdaArgument := int32(-1)
	if hasTarget {
		indexOfLambdaArgument = -2
		for i, arg := range arguments {
			if !present[i] {
				continue
			}
			if s := h.Shape(arg); s.Kind == ShapeAnonymousFunction && s.Function == targetLambda {
				indexOfLambdaArgument = int32(i) - 1
				break
			}
		}
	}
	var conditionalEffects, conditionalReturns, holdsIn []*contract.EffectDeclaration
	for i := range info.Contract.Effects {
		e := &info.Contract.Effects[i]
		switch {
		case e.Kind == contract.EffectConditional && !hasTarget:
			conditionalEffects = append(conditionalEffects, e)
		case e.Kind == contract.EffectConditionalReturns && !hasTarget:
			conditionalReturns = append(conditionalReturns, e)
		case e.Kind == contract.EffectHoldsIn && hasTarget && e.Parameter == indexOfLambdaArgument:
			holdsIn = append(holdsIn, e)
		}
	}
	if len(conditionalEffects) == 0 && len(conditionalReturns) == 0 && len(holdsIn) == 0 {
		return
	}
	varsForConditional := make([]contractArgument, len(arguments))
	allVars := make([]contractArgument, len(arguments))
	anyConditional := false
	for i, arg := range arguments {
		if !present[i] {
			continue
		}
		if v, ok := a.rememberVariableIfUsedOrReal(h, flow, arg); ok {
			varsForConditional[i] = contractArgument{v, true}
			anyConditional = true
		}
	}
	for i, arg := range arguments {
		if !present[i] {
			continue
		}
		if v, ok := a.rememberVariable(h, flow, arg); ok {
			allVars[i] = contractArgument{v, true}
		}
	}
	substitution := make([]ts.ParamSubstitution, len(info.Substitution))
	for i, s := range info.Substitution {
		substitution[i] = ts.ParamSubstitution{Param: s.Param, Type: s.Type}
	}
	substitutor := ts.SubstitutorByMap(substitution, false)

	processEffect := func(condition *contract.BooleanExpression, operation Operation, hasOperation bool) {
		approve := func(s OperationStatement) TypeStatements {
			r := ApproveOperationStatement(flow, s, !hasOperation)
			// Only approve contract information for variables that were not reassigned in a
			// lambda.
			if !hasTarget && callArgsExit != nil {
				r.retain(func(v DataFlowVariable) bool {
					return v.Real == nil || IsSameValueIn(&callArgsExit.Flow, &flow.Flow, v.Real)
				})
			}
			return r
		}
		statements, ok := approveContractStatement(h, condition, varsForConditional, substitutor, true, approve)
		if !ok {
			return // TODO upstream: the result is known to be false
		}
		if !hasOperation {
			a.addAllStatements(h, flow, &statements)
			return
		}
		if v, ok := a.rememberVariable(h, flow, call); ok {
			addAllConditionally(flow, OperationStatement{v, operation}, &statements)
		}
	}

	if anyConditional {
		if !hasTarget {
			for _, e := range conditionalEffects {
				if e.Effect.Kind != contract.EffectReturns {
					continue
				}
				op, ok := constantOperation(e.Effect.Value)
				processEffect(e.Condition, op, ok)
			}
		} else {
			for _, e := range holdsIn {
				processEffect(e.Condition, 0, false)
			}
		}
	}

	if !hasTarget {
		for _, e := range conditionalReturns {
			if e.Effect.Kind != contract.EffectReturns || e.Effect.Value != contract.NotNull {
				continue
			}
			approve := func(s OperationStatement) TypeStatements { return ApproveOperationStatement(flow, s, true) }
			statements, ok := approveContractStatement(h, e.Condition, allVars, substitutor, false, approve)
			if !ok {
				continue
			}
			for _, statement := range statements.Values() {
				if ApproveTypeStatement(h, &flow.Flow, statement) {
					condition := OperationStatement{SyntheticDFV(call), NotEqNull}
					r := ApproveOperationStatement(flow, condition, true)
					a.addAllStatements(h, flow, &r)
				}
			}
		}
	}
}

// ExitLiteralExpression is exitLiteralExpression (body resolution skips literals that already
// have a resolved type).
func (a *DataFlowAnalyzer) ExitLiteralExpression(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitLiteralExpression(expr), nil)
}

func (a *DataFlowAnalyzer) EnterLocalVariableDeclaration(h Host, property DeclKey) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterVariableDeclaration(property), nil)
}

// ExitLocalVariableDeclaration is exitLocalVariableDeclaration: symbol is the property's
// symbol, initializer its (resolved) initializer (hasInitializer false for none).
func (a *DataFlowAnalyzer) ExitLocalVariableDeclaration(h Host, property DeclKey, symbol sema.CallableSymbol, initializer ExprRef, hasInitializer, hadExplicitType bool) {
	n := a.GraphBuilder.ExitVariableDeclaration(property)
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		// Create and remember local variable even if it isn't initialized yet.
		variable := flow.RememberVariable(NewRealVariable(CallableSym(symbol), false, nil, nil, h.SymbolType(symbol)))
		if hasInitializer {
			a.exitVariableInitialization(h, flow, initializer, CallableSym(symbol), variable, hadExplicitType, false)
		}
	})
}

// ExitVariableAssignment is exitVariableAssignment: property is
// calleeReference.toResolvedPropertySymbol() (hasProperty false for none).
func (a *DataFlowAnalyzer) ExitVariableAssignment(h Host, assignment, lvalue, rvalue ExprRef, property DfaSymbol, hasProperty bool) {
	isEffectivelyLocal, isVal := false, false
	if hasProperty {
		switch info := h.VariableDeclInfo(property); info.Kind {
		case DeclProperty:
			isEffectivelyLocal, isVal = info.Property.IsEffectivelyLocal, !info.Property.IsVar
		case DeclBackingField, DeclField:
			isVal = info.IsVal
		default:
			isVal = true
		}
	}
	if isEffectivelyLocal && property.Kind == SymCallable {
		if d, ok := h.LocalPropertyDecl(property.Callable); ok {
			t := typeOf(h, rvalue).RefinedTypeForDataFlowOrSelf()
			a.VariableAssignmentAnalyzer.VisitAssignment(h.HirFile(), h.SourceNode(assignment), d, t)
		}
	}
	n := a.GraphBuilder.ExitVariableAssignment(assignment)
	a.mergeIncomingFlow(h, n, func(_ FlowPath, flow *MutableFlow) {
		if !hasProperty {
			return
		}
		if isEffectivelyLocal || isVal {
			if v, ok := a.rememberVariableWithoutUnwrappingAlias(h, flow, lvalue); ok && v.Real != nil {
				RecordNewAssignment(flow, v.Real, a.newAssignmentIndex())
				a.exitVariableInitialization(h, flow, rvalue, property, v.Real, false, true)
			}
		} else if v, ok := a.KnownVariableWithoutUnwrappingAlias(h, &flow.Flow, lvalue); ok && v.Real != nil {
			RecordNewAssignment(flow, v.Real, a.newAssignmentIndex())
		}
		a.processConditionalContract(h, flow, assignment, nil, DeclKey{}, false)
	})
}

func (a *DataFlowAnalyzer) exitVariableInitialization(h Host, flow *MutableFlow, initializer ExprRef, property DfaSymbol, propertyVariable *RealVariable, hasExplicitType, isAssignment bool) {
	needInitializerStatement := isAssignment
	var info PropertyInfo
	if d := h.VariableDeclInfo(property); d.Kind == DeclProperty {
		info = d.Property
	}
	stability := propertyVariable.Stability(&flow.Flow, h)
	if stability == hir.StableValue || stability == hir.CapturedVariable {
		iv, ok := a.rememberVariableIfUsedOrReal(h, flow, initializer)
		switch {
		case ok && iv.Real != nil && !hasExplicitType && a.ComputeEffectiveStability(h, iv.Real, &flow.Flow, nil, false) == hir.StableValue:
			// val b = a; if (b != null) { /* a != null */ }
			AddLocalVariableAlias(flow, propertyVariable, iv.Real)
		case ok && iv.Real != nil && info.IsImplicitWhenSubject:
			// when (unstableProperty) { is A -> ... }: report SMARTCAST_IMPOSSIBLE rather than
			// UNRESOLVED_REFERENCE.
			AddOneWayAlias(flow, propertyVariable, iv.Real)
			CopyImplicationsForOneWayAlias(flow, propertyVariable, iv.Real)
		case ok && (!info.IsEffectivelyLocal || !info.IsVar):
			// val b = x is String; val b = x?.foo(); val b = x?.foo (unstable real)
			translateAll := h.Features().DfaBooleanVariables
			TranslateVariableFromConditionInStatements(flow, iv, RealDFV(propertyVariable), func(i Implication) (Implication, bool) {
				return i, translateAll || i.Condition.Operation == EqNull || i.Condition.Operation == NotEqNull
			})
		default:
			// Required for "reverse" implies - returns contracts (KT-79220).
			needInitializerStatement = needInitializerStatement ||
				(h.Shape(initializer).Kind == ShapeSmartCast && flow.UnwrapRealVariable(propertyVariable).OriginalType() != typeOf(h, initializer))
		}
	}
	if needInitializerStatement {
		unwrapped := RealDFV(flow.UnwrapRealVariable(propertyVariable))
		a.addTypeStatement(h, flow, typeEq(unwrapped, typeOf(h, initializer)))
	}
}

func (a *DataFlowAnalyzer) ExitThrowExceptionNode(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitThrowExceptionNode(expr), nil)
}

// ----------------------------------- Boolean operators -----------------------------------

func (a *DataFlowAnalyzer) EnterBooleanOperatorExpression(h Host, expr ExprRef, isAnd bool) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterBooleanOperatorExpression(expr, isAnd), nil)
}

// ExitLeftBooleanOperatorExpressionArgument: leftValue/known is leftOperand.booleanLiteralValue.
func (a *DataFlowAnalyzer) ExitLeftBooleanOperatorExpressionArgument(h Host, expr ExprRef, isAnd bool, left ExprRef, leftValue, known bool) {
	leftExit, rightEnter := a.GraphBuilder.ExitLeftBooleanOperatorExpressionArgument(expr, isAnd, leftValue, known)
	a.mergeIncomingFlow(h, leftExit, nil)
	a.mergeIncomingFlow(h, rightEnter, func(_ FlowPath, flow *MutableFlow) {
		if v, ok := a.knownVariableIfUsed(h, &flow.Flow, left); ok {
			saturating := !isAnd
			a.commitOperationStatement(h, flow, eqBool(v, !saturating))
		}
	})
}

func (a *DataFlowAnalyzer) ExitBooleanOperatorExpression(h Host, expr ExprRef, isAnd bool, left, right ExprRef, leftValue, leftKnown, rightValue, rightKnown bool) {
	n := a.GraphBuilder.ExitBooleanOperatorExpression(expr, isAnd, leftValue, leftKnown)
	k := a.Cfg().Kind(n)
	leftOperandNode, rightOperandNode := k.Left, k.Right
	a.mergeIncomingFlow(h, n, func(path FlowPath, flow *MutableFlow) {
		inferMore := h.Features().InferMoreImplicationsFromBooleanExpressions
		// The saturating value is true for || and false for &&.
		saturating := !isAnd
		flowFromLeft, flowFromRight := a.flowOf(leftOperandNode, path), a.flowOf(rightOperandNode, path)
		var leftVariable, rightVariable DataFlowVariable
		hasLeft, hasRight := false, false
		if isBoolean(typeOf(h, left)) {
			leftVariable, hasLeft = a.knownVariableIfUsed(h, &flowFromLeft.Flow, left)
		}
		if isBoolean(typeOf(h, right)) {
			rightVariable, hasRight = a.knownVariableIfUsed(h, &flowFromRight.Flow, right)
		}
		operatorVariable := SyntheticDFV(expr)
		identity := func(i Implication) (Implication, bool) { return i, true }
		switch {
		case !a.Cfg().IsDead(n) && a.Cfg().IsDead(rightOperandNode):
			// If RHS cannot terminate, LHS has to be saturating.
			if hasLeft {
				a.commitOperationStatement(h, flow, eqBool(leftVariable, saturating))
			}
		case inferMore && boolIs(leftValue, leftKnown, !saturating):
			// Value of the expression = value of the right hand side.
			if hasRight {
				TranslateVariableFromConditionInStatements(flow, rightVariable, operatorVariable, identity)
			}
		case inferMore && boolIs(rightValue, rightKnown, !saturating):
			// Value of the expression = value of the left hand side.
			if hasLeft {
				TranslateVariableFromConditionInStatements(flow, leftVariable, operatorVariable, identity)
			}
		default:
			statementsFromRight := typeStatementsNotInheritedFrom(&flow.Flow, &flowFromRight.Flow)
			whenRightIs := func(value bool) TypeStatements {
				if !hasRight {
					return statementsFromRight.clone()
				}
				approved := ApproveOperationStatementPersistent(&flowFromRight.Flow, eqBool(rightVariable, value))
				return AndForTypeStatements(&statementsFromRight, &approved)
			}
			// If the result is not saturating, both sides executed and are not saturating.
			whenNotSaturating := whenRightIs(!saturating)
			// If the result is saturating, either the left side is saturating, or both executed
			// and the right is.
			var whenSaturating TypeStatements
			if hasLeft && (hasRight || inferMore) {
				fromLeft := ApproveOperationStatementPersistent(&flowFromLeft.Flow, eqBool(leftVariable, saturating))
				var fromRight TypeStatements
				if inferMore {
					fromRight = whenRightIs(saturating)
				} else {
					fromRight = ApproveOperationStatementPersistent(&flowFromRight.Flow, eqBool(rightVariable, saturating))
				}
				whenSaturating = OrForTypeStatements(h, &fromLeft, &fromRight)
			}
			if inferMore {
				// The entire boolean expression has to be true or false, so the or of the two is
				// always correct.
				both := OrForTypeStatements(h, &whenSaturating, &whenNotSaturating)
				a.addAllStatements(h, flow, &both)
			}
			addAllConditionally(flow, eqBool(operatorVariable, saturating), &whenSaturating)
			addAllConditionally(flow, eqBool(operatorVariable, !saturating), &whenNotSaturating)
		}
	})
}

func (a *DataFlowAnalyzer) exitBooleanNot(h Host, flow *MutableFlow, call, argument ExprRef) {
	argumentVariable, ok := a.knownVariableIfUsed(h, &flow.Flow, argument)
	if !ok {
		return
	}
	expressionVariable := SyntheticDFV(call)
	TranslateVariableFromConditionInStatements(flow, argumentVariable, expressionVariable, func(i Implication) (Implication, bool) {
		switch i.Condition.Operation {
		case EqTrue:
			return implies(eqBool(expressionVariable, false), i.Effect), true
		case EqFalse:
			return implies(eqBool(expressionVariable, true), i.Effect), true
		}
		return Implication{}, false
	})
}

// ----------------------------------- Annotations -----------------------------------

func (a *DataFlowAnalyzer) EnterAnnotation(h Host) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterFakeExpression(), nil)
}

func (a *DataFlowAnalyzer) ExitAnnotation(h Host) {
	a.GraphBuilder.ExitFakeExpression()
	a.ResetSmartCastPosition(h)
}

func (a *DataFlowAnalyzer) EnterAnnotationCall(h Host) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterFakeExpression(), nil)
}

func (a *DataFlowAnalyzer) ExitAnnotationCall(h Host) {
	a.VariableAssignmentAnalyzer.ExitFunctionCall(true)
	n, exits := a.GraphBuilder.ExitAnnotationCall(h)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, n, nil)
	a.GraphBuilder.ExitFakeExpression()
	a.ResetSmartCastPosition(h)
}

// ----------------------------------- Init block -----------------------------------

func (a *DataFlowAnalyzer) EnterInitBlock(h Host, init DeclKey) {
	a.VariableAssignmentAnalyzer.EnterAnonymousInitializer(init)
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterInitBlock(init), nil)
}

func (a *DataFlowAnalyzer) ExitInitBlock(h Host, init DeclKey) GraphId {
	a.VariableAssignmentAnalyzer.ExitAnonymousInitializer(init)
	n, g := a.GraphBuilder.ExitInitBlock(init)
	a.mergeIncomingFlow(h, n, nil)
	return g
}

// ----------------------------------- Contract description -----------------------------------

func (a *DataFlowAnalyzer) EnterContractDescription(h Host) {
	a.mergeIncomingFlow(h, a.GraphBuilder.EnterFakeExpression(), nil)
}

func (a *DataFlowAnalyzer) ExitContractDescription() { a.GraphBuilder.ExitFakeExpression() }

// ----------------------------------- Elvis -----------------------------------

func (a *DataFlowAnalyzer) EnterElvis(elvis, lhs ExprRef) { a.GraphBuilder.EnterElvis(elvis, lhs) }

func (a *DataFlowAnalyzer) ExitElvisLhs(h Host, elvis, lhs ExprRef) {
	lhsExit, lhsNotNull, rhsEnter := a.GraphBuilder.ExitElvisLhs(h, elvis, lhs)
	a.mergeIncomingFlow(h, lhsExit, nil)
	a.mergeIncomingFlow(h, lhsNotNull, func(_ FlowPath, flow *MutableFlow) {
		if v, ok := a.rememberVariableIfUsedOrReal(h, flow, lhs); ok {
			a.commitOperationStatement(h, flow, notEqNull(v))
		}
	})
	a.mergeIncomingFlow(h, rhsEnter, func(_ FlowPath, flow *MutableFlow) {
		if v, ok := a.rememberVariableIfUsedOrReal(h, flow, lhs); ok {
			a.commitOperationStatement(h, flow, eqNull(v))
		}
	})
}

func (a *DataFlowAnalyzer) ExitElvis(h Host, elvis, lhs, rhs ExprRef, isLhsNotNull, callCompleted bool) {
	node, exits := a.GraphBuilder.ExitElvis(h, isLhsNotNull, callCompleted)
	a.mergeLambdaExits(h, exits)
	a.mergeIncomingFlow(h, node, func(path FlowPath, flow *MutableFlow) {
		// If LHS is never null, the flow already contains all statements from LHS.
		if isLhsNotNull {
			return
		}
		elvisVariable := SyntheticDFV(elvis)
		// If (x ?: null) != null then x != null
		if t, ok := h.ResolvedType(rhs); ok && ts.IsNullableNothing(t) {
			if l, ok := a.rememberVariableIfUsedOrReal(h, flow, lhs); ok {
				AddImplication(flow, implies(notEqNull(elvisVariable), operationEffect(notEqNull(l))))
			}
		}
		// If (null ?: x) != null then x != null
		if t, ok := h.ResolvedType(lhs); ok && ts.IsNullableNothing(t) {
			if r, ok := a.rememberVariableIfUsedOrReal(h, flow, rhs); ok {
				AddImplication(flow, implies(notEqNull(elvisVariable), operationEffect(notEqNull(r))))
			}
		}
		// For any predicate P(x), if P(v) != P(u ?: v) then u != null.
		if c, ok := literalOf(h, rhs); ok && (c == LiteralTrue || c == LiteralFalse) {
			from := a.flowOf(a.Cfg().N(node).PreviousNodes[0], path)
			a.addAllConditionallyFrom(flow, eqBool(elvisVariable, c != LiteralTrue), &from.Flow)
		}
	})
}

// ----------------------------------- Callable reference -----------------------------------

func (a *DataFlowAnalyzer) ExitCallableReference(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitCallableReference(expr), nil)
}

func (a *DataFlowAnalyzer) ExitGetClassCall(h Host, expr ExprRef) {
	a.mergeIncomingFlow(h, a.GraphBuilder.ExitGetClassCall(expr), nil)
}
