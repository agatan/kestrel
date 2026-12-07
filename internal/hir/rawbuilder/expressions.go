package rawbuilder

// Port of crates/kestrel_hir_builder/src/expressions.rs: the expression visitors of
// PsiRawFirBuilder.kt and the expression helpers of AbstractRawFirBuilder.kt,
// ConversionUtils.kt and PsiConversionUtils.kt.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

// destructuringKind is DestructuringKind.
type destructuringKind uint8

const (
	destructNameBased destructuringKind = iota
	destructPositionalWithSquareBrackets
	destructPositionalWithParentheses
)

// valueParameterDeclaration is ValueParameterDeclaration.
type valueParameterDeclaration uint8

const (
	vpFunction valueParameterDeclaration = iota
	vpCatch
	vpPrimaryConstructor
	vpSetter
	vpLambda
	vpContextParameter
)

func (v valueParameterDeclaration) shouldExplicitParameterTypeBePresent() bool {
	return v == vpFunction || v == vpCatch || v == vpPrimaryConstructor || v == vpContextParameter
}

func (v valueParameterDeclaration) isAnnotationOwner() bool {
	return v == vpFunction || v == vpContextParameter
}

// assignOp is the FirOperation of assignments: plain (isAugmented false) or augmented.
type assignOp struct {
	isAugmented bool
	op          hir.AugmentedOperator
}

// isFirExpressionKind: the FIR element is a FirExpression (loops, assignments and
// declarations are only statements).
func isFirExpressionKind(kind hir.ExprKind) bool {
	switch kind.(type) {
	case *hir.Assignment, *hir.AugmentedAssignment, *hir.IndexedAccessAugmentedAssignment, *hir.While, *hir.DoWhile:
		return false
	}
	return true
}

// ============================================================================ dispatch

// convertElement is convertElement(element): the visitor dispatch (ok false: no FIR element).
func (b *builder) convertElement(n syntax.NodeID) (fir, bool) {
	t := b.t
	switch t.Kind(n) {
	case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.ENUM_ENTRY:
		return firDecl(b.visitClassOrObject(ast.KtClassOrObject(n))), true
	case syntax.FUN:
		return b.visitNamedFunction(ast.KtNamedFunction(n)), true
	case syntax.PROPERTY:
		return firDecl(b.visitProperty(ast.KtProperty(n))), true
	case syntax.TYPEALIAS:
		return firDecl(b.visitTypeAlias(ast.KtTypeAlias(n))), true
	case syntax.DESTRUCTURING_DECLARATION:
		return firExpr(b.visitDestructuringDeclaration(ast.KtDestructuringDeclaration(n))), true
	case syntax.LAMBDA_EXPRESSION:
		return firExpr(b.visitLambdaExpression(ast.KtLambdaExpression(n))), true
	case syntax.OBJECT_LITERAL:
		return firExpr(b.visitObjectLiteralExpression(ast.KtObjectLiteralExpression(n))), true
	case syntax.BLOCK:
		return firExpr(b.visitBlockExpression(ast.KtBlockExpression(n))), true
	case syntax.REFERENCE_EXPRESSION, syntax.OPERATION_REFERENCE, syntax.LABEL, syntax.ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION:
		return firExpr(b.visitSimpleNameExpression(ast.KtSimpleNameExpression(n))), true
	case syntax.NULL, syntax.BOOLEAN_CONSTANT, syntax.FLOAT_CONSTANT, syntax.CHARACTER_CONSTANT, syntax.INTEGER_CONSTANT:
		return firExpr(b.generateConstantExpressionByLiteral(n)), true
	case syntax.STRING_TEMPLATE:
		return firExpr(b.visitStringTemplateExpression(ast.KtStringTemplateExpression(n))), true
	case syntax.RETURN:
		return firExpr(b.visitReturnExpression(ast.KtReturnExpression(n))), true
	case syntax.TRY:
		return firExpr(b.visitTryExpression(ast.KtTryExpression(n))), true
	case syntax.IF:
		return firExpr(b.visitIfExpression(ast.KtIfExpression(n))), true
	case syntax.WHEN:
		return firExpr(b.visitWhenExpression(ast.KtWhenExpression(n))), true
	case syntax.DO_WHILE:
		return firExpr(b.visitDoWhileExpression(ast.KtLoopExpression(n))), true
	case syntax.WHILE:
		return firExpr(b.visitWhileExpression(ast.KtLoopExpression(n))), true
	case syntax.FOR:
		return firExpr(b.visitForExpression(ast.KtLoopExpression(n))), true
	case syntax.BREAK, syntax.CONTINUE:
		return firExpr(b.visitBreakOrContinue(n)), true
	case syntax.BINARY_EXPRESSION:
		return firExpr(b.visitBinaryExpression(ast.KtBinaryExpression(n))), true
	case syntax.BINARY_WITH_TYPE:
		return firExpr(b.visitBinaryWithTypeRhsExpression(ast.KtBinaryExpressionWithTypeRHS(n))), true
	case syntax.IS_EXPRESSION:
		return firExpr(b.visitIsExpression(ast.KtIsExpression(n))), true
	case syntax.PREFIX_EXPRESSION, syntax.POSTFIX_EXPRESSION:
		return firExpr(b.visitUnaryExpression(ast.KtUnaryExpression(n))), true
	case syntax.CALL_EXPRESSION:
		return firExpr(b.visitCallExpression(ast.KtCallExpression(n))), true
	case syntax.ARRAY_ACCESS_EXPRESSION:
		return firExpr(b.visitArrayAccessExpression(ast.KtArrayAccessExpression(n))), true
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION, syntax.ERROR_SAFE_ACCESS_EXPRESSION:
		return firExpr(b.visitQualifiedExpression(ast.KtQualifiedExpression(n))), true
	case syntax.THIS_EXPRESSION:
		return firExpr(b.visitThisExpression(ast.KtThisExpression(n))), true
	case syntax.SUPER_EXPRESSION:
		return firExpr(b.visitSuperExpression(ast.KtSuperExpression(n))), true
	case syntax.PARENTHESIZED:
		return firExpr(b.visitParenthesizedExpression(ast.KtParenthesizedExpression(n))), true
	case syntax.LABELED_EXPRESSION:
		return b.visitLabeledExpression(ast.KtLabeledExpression(n))
	case syntax.ANNOTATED_EXPRESSION:
		return b.visitAnnotatedExpression(ast.KtAnnotatedExpression(n))
	case syntax.THROW:
		return firExpr(b.visitThrowExpression(ast.KtThrowExpression(n))), true
	case syntax.CLASS_LITERAL_EXPRESSION:
		return firExpr(b.visitClassLiteralExpression(ast.KtDoubleColonExpression(n))), true
	case syntax.CALLABLE_REFERENCE_EXPRESSION:
		return firExpr(b.visitCallableReferenceExpression(ast.KtDoubleColonExpression(n))), true
	case syntax.COLLECTION_LITERAL_EXPRESSION:
		return firExpr(b.visitCollectionLiteralExpression(ast.KtCollectionLiteralExpression(n))), true
	case syntax.TYPE_PARAMETER:
		// visitTypeParameter throws in FIR; type parameters never appear as statements.
		return fir{}, false
	}
	if ast.IsExpressionKind(t.Kind(n)) {
		// Other KtExpressions (visitExpression): an expression stub.
		return firExpr(b.expr(b.src(n), &hir.Stub{})), true
	}
	// Non-expression elements (visitKtElement).
	return fir{}, false
}

// ============================================================================ expression helpers

func (b *builder) isFirExpression(f fir) bool {
	return !f.isDecl && isFirExpressionKind(b.e(f.expr).Kind)
}

// namedCallee is the name of a Named callee reference (ok false otherwise).
func namedCallee(r *hir.Reference) (sema.Name, bool) {
	if r.Kind == hir.RefNamed {
		return r.Name, true
	}
	return 0, false
}

// isStatementLikeExpression is FirExpression.isStatementLikeExpression.
func (b *builder) isStatementLikeExpression(e sema.ExprId) bool {
	switch k := b.e(e).Kind.(type) {
	case *hir.Call:
		if n, ok := namedCallee(&k.Callee); ok && k.Origin == hir.OriginOperator {
			switch n.String() {
			case "set", "plusAssign", "minusAssign", "timesAssign", "divAssign", "modAssign", "remAssign":
				return true
			}
		}
	case *hir.Block:
		if l := len(k.Statements); l > 0 && !k.Statements[l-1].IsDecl {
			return b.e(k.Statements[l-1].Expr).Source.IsDesugared(sema.DImplicitUnitIndexedAssignmentCoercion)
		}
	}
	return false
}

// isArraySet is FirExpression.isArraySet.
func (b *builder) isArraySet(e sema.ExprId) bool {
	if k, ok := b.e(e).Kind.(*hir.Call); ok && k.Origin == hir.OriginOperator {
		n, ok := namedCallee(&k.Callee)
		return ok && n == nSet
	}
	return false
}

// toFirExpression is KtElement?.toFirExpression(errorReason, sourceWhenInvalidExpression).
func (b *builder) toFirExpression(element syntax.NodeID, hasElement bool, errorReason string, sourceWhenInvalid syntax.NodeID) sema.ExprId {
	return b.toFirExpressionWith(element, hasElement, sourceWhenInvalid, func(e sema.ExprId) bool { return !b.isStatementLikeExpression(e) },
		func(missing bool) hir.Diagnostic {
			if missing {
				return hir.SyntaxDiagnostic(errorReason)
			}
			return hir.NewDiagnostic(hir.DiagExpressionExpected, errorReason)
		})
}

// toFirExpressionSelf is KtElement.toFirExpression(errorReason) (the element is the source
// when invalid).
func (b *builder) toFirExpressionSelf(element syntax.NodeID, errorReason string) sema.ExprId {
	return b.toFirExpression(element, true, errorReason, element)
}

// toFirExpressionWith is KtElement?.toFirExpression(sourceWhenInvalidExpression,
// isValidExpression, diagnosticFn).
func (b *builder) toFirExpressionWith(element syntax.NodeID, hasElement bool, sourceWhenInvalid syntax.NodeID, isValidExpression func(sema.ExprId) bool, diagnosticFn func(bool) hir.Diagnostic) sema.ExprId {
	if !hasElement {
		return b.errorExpr(b.fake(sourceWhenInvalid, sema.DErrorExpression), diagnosticFn(true))
	}
	f, ok := b.convertElement(element)
	if ok && !f.isDecl && b.isFirExpression(f) {
		e := f.expr
		if isValidExpression(e) {
			return b.checkSelectorInvariant(element, e)
		}
		source := b.e(e).Source.RealElement()
		if source.Src.IsNone() {
			source = b.fake(sourceWhenInvalid, sema.DErrorExpression)
		}
		return b.expr(source, &hir.ErrorExpr{Diagnostic: diagnosticFn(false), HasNonExpression: true, NonExpression: hir.ExprStmt(e)})
	}
	source := sema.SourceNone
	errExpr := &hir.ErrorExpr{Diagnostic: diagnosticFn(!ok)}
	if ok {
		if f.isDecl {
			source = b.d(f.decl).Source.RealElement()
		} else {
			source = b.e(f.expr).Source.RealElement()
		}
		errExpr.HasNonExpression, errExpr.NonExpression = true, f.stmt()
	}
	if source.Src.IsNone() {
		source = b.src(element)
	}
	return b.expr(source, errExpr)
}

// checkSelectorInvariant is checkSelectorInvariant.
func (b *builder) checkSelectorInvariant(element syntax.NodeID, result sema.ExprId) sema.ExprId {
	t := b.t
	var callCallee ast.KtExpression
	hasCallee := false
	if t.Kind(element) == syntax.CALL_EXPRESSION {
		if c, ok := ast.KtCallExpression(element).CalleeExpression(t); ok {
			callCallee, hasCallee = c.UnwrapParenthesesLabelsAndAnnotations(t), true
		}
	}
	isNameReference := t.Kind(element) == syntax.REFERENCE_EXPRESSION
	isCallWithNonLambdaCallee := t.Kind(element) == syntax.CALL_EXPRESSION && (!hasCallee || t.Kind(callCallee.Node()) != syntax.LAMBDA_EXPRESSION)
	isSelector := false
	if e, ok := ast.AsKtExpression(t, element); ok {
		_, isSelector = e.QualifiedExpressionForSelector(t)
	}
	if isNameReference || isCallWithNonLambdaCallee || !isSelector {
		return result
	}
	source := b.src(element)
	kind := hir.DiagIllegalSelector
	if hasCallee {
		source, kind = b.src(callCallee.Node()), hir.DiagNoReceiverAllowed
	}
	return b.expr(source, &hir.ErrorExpr{Diagnostic: hir.NewDiagnostic(kind, "The expression cannot be a selector (occur after a dot)"), Expression: result})
}

// toFirStatement is KtExpression.toFirStatement(errorReasonLazy).
func (b *builder) toFirStatement(n syntax.NodeID, errorReason func() string) fir {
	if f, ok := b.convertElement(n); ok {
		return f
	}
	return firExpr(b.errorExpr(b.src(n), hir.SyntaxDiagnostic(errorReason())))
}

// codeHere is a Code for an expression of the current body arena.
func (b *builder) codeHere(root sema.ExprId) hir.Code {
	if b.key != fileArena {
		return hir.Code{Body: b.key, Root: root}
	}
	// Expressions are only built inside bodies; keep the invariant without panicking.
	return b.withBody(func() sema.ExprId {
		return b.errorExpr(sema.SourceNone, hir.SyntaxDiagnostic("Expression outside of a body"))
	})
}

func (b *builder) setExplicitReceiver(e, receiver sema.ExprId) {
	switch k := b.e(e).Kind.(type) {
	case *hir.QualifiedAccess:
		k.ExplicitReceiver = receiver
	case *hir.Call:
		k.ExplicitReceiver = receiver
	case *hir.CallableReference:
		k.ExplicitReceiver = receiver
	}
}

func (b *builder) explicitReceiverOf(e sema.ExprId) sema.ExprId {
	switch k := b.e(e).Kind.(type) {
	case *hir.QualifiedAccess:
		return k.ExplicitReceiver
	case *hir.Call:
		return k.ExplicitReceiver
	case *hir.CallableReference:
		return k.ExplicitReceiver
	}
	return 0
}

func (b *builder) isQualifiedAccess(e sema.ExprId) bool {
	switch b.e(e).Kind.(type) {
	case *hir.QualifiedAccess, *hir.Call, *hir.CallableReference:
		return true
	}
	return false
}

func (b *builder) isImplicitInvoke(e sema.ExprId) bool {
	k, ok := b.e(e).Kind.(*hir.Call)
	return ok && k.IsImplicitInvoke
}

// isChildInParentheses is KtSourceElement.isChildInParentheses().
func (b *builder) isChildInParentheses(source hir.Source) bool {
	if source.Src.IsNone() {
		return false
	}
	p, ok := b.t.ParentOK(syntax.NodeID(source.Src))
	return ok && b.t.Kind(p) == syntax.PARENTHESIZED
}

// pullUpSafeCallIfNecessary turns `a?.b.f(...)` into `a?.{ b.f(...) }`.
func (b *builder) pullUpSafeCallIfNecessary(e sema.ExprId) sema.ExprId {
	var receiver sema.ExprId
	if k, ok := b.e(e).Kind.(*hir.IncrementDecrement); ok {
		receiver = k.Expression
	} else {
		receiver = b.explicitReceiverOf(e)
	}
	if receiver == 0 {
		return e
	}
	sc, ok := b.e(receiver).Kind.(*hir.SafeCall)
	if !ok || b.isChildInParentheses(b.e(receiver).Source) {
		return e
	}
	if k, ok := b.e(e).Kind.(*hir.IncrementDecrement); ok {
		k.Expression = sc.Selector
	} else {
		b.setExplicitReceiver(e, sc.Selector)
	}
	sc.Selector = e
	return receiver
}

// buildPossiblyUnderSafeCall is buildPossiblyUnderSafeCall.
func (b *builder) buildPossiblyUnderSafeCall(receiver sema.ExprId, isReceiverWrappedWithParentheses bool, buildSelector func(sema.ExprId) sema.ExprId) sema.ExprId {
	if sc, ok := b.e(receiver).Kind.(*hir.SafeCall); ok && !isReceiverWrappedWithParentheses {
		newSelector := buildSelector(sc.Selector)
		sc.Selector = newSelector
		return receiver
	}
	return buildSelector(receiver)
}

// generateResolvedAccessExpression is generateResolvedAccessExpression(source, variable).
func (b *builder) generateResolvedAccessExpression(source hir.Source, variable declLoc) sema.ExprId {
	name := b.declName(variable)
	return b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: hir.ResolvedRef(name, b.declRef(variable), source)}))
}

func (b *builder) declName(l declLoc) sema.Name {
	if l.key == b.key {
		return b.d(l.id).Name
	}
	return b.arenaDecl(l).Name
}

// arenaDecl is the declaration at l in whichever arena holds it.
func (b *builder) arenaDecl(l declLoc) *hir.Decl { return b.arenaOf(l.key).Decl(l.id) }

// localProperty is a FirProperty local variable payload.
func localProperty(returnType sema.TypeRefId, initializer *hir.Code, isVar bool) *hir.PropertyDecl {
	return &hir.PropertyDecl{IsVar: isVar, ReturnType: returnType, Initializer: initializer, IsLocal: true}
}

// generateTemporaryVariable is generateTemporaryVariable (typeRef 0: implicit).
func (b *builder) generateTemporaryVariable(source hir.Source, name sema.Name, initializer sema.ExprId, typeRef sema.TypeRefId, annotations []sema.ExprId) sema.DeclId {
	if typeRef == 0 {
		typeRef = b.implicitType()
	}
	init := b.codeHere(initializer)
	return b.decl(hir.Decl{Source: source, Name: name, Modifiers: hir.ModLocal | hir.ModFinal, Annotations: annotations,
		Kind: localProperty(typeRef, &init, false)})
}

func positional(source hir.Source, e sema.ExprId) hir.Argument {
	return hir.Argument{Source: source, Kind: hir.ArgPositional, Expr: e}
}

// createConventionCall is createConventionCall.
func (b *builder) createConventionCall(receiver sema.ExprId, operationReferenceSource, baseSource hir.Source, argument sema.ExprId, name sema.Name) sema.ExprId {
	return b.call(baseSource, hir.NamedRef(name, operationReferenceSource), receiver, []hir.Argument{positional(b.e(argument).Source, argument)}, hir.OriginOperator)
}

func (b *builder) call(source hir.Source, callee hir.Reference, receiver sema.ExprId, arguments []hir.Argument, origin hir.CallOrigin) sema.ExprId {
	return b.expr(source, alloc(&b.slabs.Call, hir.Call{Callee: callee, ExplicitReceiver: receiver, Arguments: arguments, Origin: origin}))
}

// generateContainsOperation is generateContainsOperation.
func (b *builder) generateContainsOperation(receiver, argument sema.ExprId, inverted bool, baseSource, operationReferenceSource hir.Source) sema.ExprId {
	resultReferenceSource := operationReferenceSource
	if inverted {
		resultReferenceSource = operationReferenceSource.WithKind(sema.DDesugaredInvertedContains)
	}
	containsCall := b.createConventionCall(receiver, resultReferenceSource, baseSource, argument, nContains)
	if !inverted {
		return containsCall
	}
	return b.call(baseSource.WithKind(sema.DDesugaredInvertedContains), hir.NamedRef(nNot, resultReferenceSource), containsCall, nil, hir.OriginOperator)
}

// generateLazyLogicalOperation is generateLazyLogicalOperation.
func (b *builder) generateLazyLogicalOperation(left, right sema.ExprId, isAnd bool, source hir.Source) sema.ExprId {
	return b.expr(source, &hir.BooleanOperator{IsAnd: isAnd, Left: left, Right: right})
}

// buildBalancedOrExpressionTree is buildBalancedOrExpressionTree.
func (b *builder) buildBalancedOrExpressionTree(conditions []sema.ExprId) sema.ExprId {
	if len(conditions) == 1 {
		return conditions[0]
	}
	middle := len(conditions) / 2
	left := b.buildBalancedOrExpressionTree(conditions[:middle])
	right := b.buildBalancedOrExpressionTree(conditions[middle:])
	base := b.e(left).Source
	if base.Src.IsNone() {
		base = b.e(right).Source
	}
	return b.generateLazyLogicalOperation(left, right, false, base.WithKind(sema.DWhenCondition))
}

// guardedBy is guardedBy (guard 0: none).
func (b *builder) guardedBy(condition, guard sema.ExprId) sema.ExprId {
	if guard == 0 {
		return condition
	}
	base := b.e(condition).Source
	if base.Src.IsNone() {
		base = b.e(guard).Source
	}
	return b.generateLazyLogicalOperation(condition, guard, true, base.WithKind(sema.DWhenCondition))
}

func (b *builder) unitExpression(source hir.Source) sema.ExprId { return b.expr(source, &hir.Unit{}) }

func (b *builder) block(source hir.Source, statements []hir.Stmt) sema.ExprId {
	return b.expr(source, alloc(&b.slabs.Block, hir.Block{Statements: statements}))
}

// singleExpressionBlock is FirSingleExpressionBlock(statement).
func (b *builder) singleExpressionBlock(statement fir) sema.ExprId {
	var src hir.Source
	if statement.isDecl {
		src = b.d(statement.decl).Source
	} else {
		src = b.e(statement.expr).Source
	}
	return b.block(src.WithKind(sema.DSingleExpressionBlock), []hir.Stmt{statement.stmt()})
}

// ============================================================================ returns

// toReturn is FirExpression.toReturn(baseSource, labelName, fromKtReturnExpression) (labelName
// 0: none).
func (b *builder) toReturn(result sema.ExprId, baseSource hir.Source, labelName sema.Name, fromKtReturnExpression bool) sema.ExprId {
	source := baseSource.WithKind(sema.DImplicitReturnFromExpressionBody)
	if fromKtReturnExpression {
		source = baseSource.RealElement()
	}
	targets := b.ctx.firFunctionTargets
	target := hir.ReturnTarget{Kind: hir.ReturnError, Diagnostic: hir.DiagReturnNotAllowed}
	if labelName == 0 {
		for i := len(targets) - 1; i >= 0; i-- {
			if !targets[i].isLambda {
				target = b.functionTargetRef(targets[i])
				break
			}
		}
	} else {
		found := false
		for i := len(targets) - 1; i >= 0; i-- {
			if targets[i].labelName == labelName {
				target, found = b.functionTargetRef(targets[i]), true
				break
			}
		}
		if !found {
			target.Diagnostic = hir.DiagUnresolvedLabel
			for _, l := range b.ctx.firLabels {
				if l.Name == labelName {
					target.Diagnostic = hir.DiagNotAFunctionLabel
				}
			}
		}
	}
	return b.expr(source, alloc(&b.slabs.Return, hir.Return{Target: target, Result: result}))
}

func (b *builder) functionTargetRef(t functionTarget) hir.ReturnTarget {
	r := b.declRef(t.decl)
	// The declaration's kind is only set once its body is built.
	if t.isAnonymous {
		return hir.ReturnTarget{Kind: hir.ReturnAnonymousFunction, Function: r}
	}
	return hir.ReturnTarget{Kind: hir.ReturnFunction, Function: r}
}

// ============================================================================ blocks

// toFirBlock is KtExpression?.toFirBlock().
func (b *builder) toFirBlock(e syntax.NodeID, ok bool) sema.ExprId {
	t := b.t
	if !ok {
		// buildEmptyExpressionBlock()
		return b.block(sema.SourceNone, nil)
	}
	if t.Kind(e) == syntax.BLOCK {
		return b.visitBlockExpression(ast.KtBlockExpression(e))
	}
	if t.Kind(e) == syntax.ANNOTATED_EXPRESSION {
		var last syntax.NodeID
		hasLast := false
		for c := e + 1; c < t.SubtreeEnd(e); c = t.SubtreeEnd(c) {
			if !t.Kind(c).IsToken() {
				last, hasLast = c, true
			}
		}
		if hasLast && t.Kind(last) == syntax.BLOCK {
			block := b.toFirBlock(last, true)
			annotations := b.convertAnnotationEntries(collect(ast.KtAnnotatedExpression(e).AnnotationEntries(t)))
			b.addEAnnotations(block, annotations)
			return block
		}
	}
	statement, okc := b.convertElement(e)
	if !okc {
		statement = firExpr(b.errorExpr(b.src(e), hir.SyntaxDiagnostic("Statement expected")))
	}
	return b.singleExpressionBlock(statement)
}

// visitBlockExpression is visitBlockExpression.
func (b *builder) visitBlockExpression(expression ast.KtBlockExpression) sema.ExprId {
	source, statements := b.configureBlockWithoutBuilding(expression, 0, false)
	return b.block(source, statements)
}

// configureBlockWithoutBuilding is configureBlockWithoutBuilding (hasKind false: a real
// source).
func (b *builder) configureBlockWithoutBuilding(expression ast.KtBlockExpression, kind sema.Desugaring, hasKind bool) (hir.Source, []hir.Stmt) {
	t := b.t
	source := b.src(expression.Node())
	if hasKind {
		source = b.fake(expression.Node(), kind)
	}
	seq := expression.Statements(t)
	count := 0
	for c := seq; ; count++ {
		if _, ok := c.Next(); !ok {
			break
		}
	}
	statements := make([]hir.Stmt, 0, count)
	for statement, ok := seq.Next(); ok; statement, ok = seq.Next() {
		f := b.toFirStatement(statement.Node(), func() string { return "Statement expected: " + t.Str(statement.Node()) })
		if f.isDecl {
			statements = append(statements, hir.DeclStmt(f.decl))
			continue
		}
		e := b.e(f.expr)
		if blk, ok := e.Kind.(*hir.Block); ok {
			isForLoopBlock := e.Source.IsDesugared(sema.DDesugaredForLoop)
			isIncDec := e.Source.Kind == sema.SrcDesugared && e.Source.D.Base() == sema.DDesugaredIncrementOrDecrement
			if !isForLoopBlock && len(b.eAnnotations(f.expr)) == 0 && !isIncDec {
				statements = append(statements, blk.Statements...)
				continue
			}
		}
		statements = append(statements, hir.ExprStmt(f.expr))
	}
	return source, statements
}

// childOfKind is the first child of n with the given kind.
func (b *builder) childOfKind(n syntax.NodeID, kind syntax.Kind) (syntax.NodeID, bool) {
	t := b.t
	for c := n + 1; c < t.SubtreeEnd(n); c = t.SubtreeEnd(c) {
		if t.Kind(c) == kind {
			return c, true
		}
	}
	return 0, false
}

// ============================================================================ names, literals

// visitSimpleNameExpression is visitSimpleNameExpression.
func (b *builder) visitSimpleNameExpression(expression ast.KtSimpleNameExpression) sema.ExprId {
	t := b.t
	qualifiedNode := expression.Node()
	if q, ok := ast.KtExpression(expression.Node()).QualifiedExpressionForSelector(t); ok {
		qualifiedNode = q.Node()
	}
	name := sema.Identifier(expression.ReferencedName(t))
	return b.generateAccessExpression(b.src(qualifiedNode), b.src(expression.Node()), name)
}

// generateAccessExpression is generateAccessExpression.
func (b *builder) generateAccessExpression(qualifiedSource, calleeReferenceSource hir.Source, name sema.Name) sema.ExprId {
	referenceSource := calleeReferenceSource
	if calleeReferenceSource == qualifiedSource {
		referenceSource = calleeReferenceSource.WithKind(sema.DReferenceInAtomicQualifiedAccess)
	}
	return b.expr(qualifiedSource, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: hir.NamedRef(name, referenceSource)}))
}

func stringValue(s string) hir.LiteralValue { return hir.LiteralValue{Kind: hir.ValString, S: s} }

// visitStringTemplateExpression is visitStringTemplateExpression / toInterpolatingCall.
func (b *builder) visitStringTemplateExpression(expression ast.KtStringTemplateExpression) sema.ExprId {
	t := b.t
	var sb []uint16
	hasExpressions, hasError := false, false
	var arguments []sema.ExprId
	for _, entry := range collect(expression.Entries(t)) {
		entrySource := b.src(entry.Node())
		entryText := t.Str(entry.Node())
		switch t.Kind(entry.Node()) {
		case syntax.LITERAL_STRING_TEMPLATE_ENTRY:
			sb = appendUTF16(sb, entryText)
			arguments = append(arguments, b.literal(entrySource, hir.LitString, stringValue(entryText)))
		case syntax.ESCAPE_STRING_TEMPLATE_ENTRY:
			c, d, ok := escapedStringToCharacter(entryText)
			if ok {
				sb = append(sb, uint16(c))
				arguments = append(arguments, b.literal(entrySource, hir.LitString, stringValue(utf16Lossy([]uint16{uint16(c)}))))
			} else {
				hasError = true
				arguments = append(arguments, b.errorExpr(entrySource, hir.NewDiagnostic(d, "Incorrect character: "+entryText)))
			}
		case syntax.SHORT_STRING_TEMPLATE_ENTRY, syntax.LONG_STRING_TEMPLATE_ENTRY:
			hasExpressions = true
			if e, ok := entry.Expression(t); ok {
				arguments = append(arguments, b.toFirExpressionSelf(e.Node(), "Incorrect template argument"))
			} else {
				arguments = append(arguments, b.errorExpr(entrySource, hir.SyntaxDiagnostic("Incorrect template argument")))
			}
		default:
			hasExpressions = true
			arguments = append(arguments, b.errorExpr(entrySource, hir.SyntaxDiagnostic("Incorrect template entry: "+entryText)))
		}
	}
	source := b.src(expression.Node())
	prefix := ""
	if p, ok := b.childOfKind(expression.Node(), syntax.STRING_INTERPOLATION_PREFIX); ok {
		prefix = t.Str(p)
	}
	anyError := hasError
	for _, a := range arguments {
		if _, ok := b.e(a).Kind.(*hir.ErrorExpr); ok {
			anyError = true
		}
	}
	if !hasExpressions && !anyError {
		return b.expr(source, alloc(&b.slabs.Literal, hir.Literal{Kind: hir.LitString, Value: stringValue(utf16Lossy(sb)), HasPrefix: prefix != "", Prefix: prefix}))
	}
	return b.expr(source, alloc(&b.slabs.StringConcatenation, hir.StringConcatenation{Arguments: arguments, InterpolationPrefix: prefix}))
}

// ============================================================================ jumps

func (b *builder) visitReturnExpression(expression ast.KtReturnExpression) sema.ExprId {
	t := b.t
	source := b.fake(expression.Node(), sema.DImplicitUnitReturn)
	var result sema.ExprId
	if e, ok := expression.ReturnedExpression(t); ok {
		result = b.toFirExpressionSelf(e.Node(), "Incorrect return expression")
	} else {
		result = b.unitExpression(source)
	}
	var label sema.Name
	if l, ok := expression.LabelName(t); ok {
		label = sema.NewName(l)
	}
	return b.toReturn(result, source, label, true)
}

func (b *builder) visitThrowExpression(expression ast.KtThrowExpression) sema.ExprId {
	e, ok := expression.ThrownExpression(b.t)
	exception := b.toFirExpression(e.Node(), ok, "Nothing to throw", expression.Node())
	return b.expr(b.src(expression.Node()), &hir.Throw{Exception: exception})
}

// visitBreakOrContinue is visitBreakExpression / visitContinueExpression with bindLabel.
func (b *builder) visitBreakOrContinue(expression syntax.NodeID) sema.ExprId {
	t := b.t
	var labelName sema.Name
	if l, ok := ast.LabelName(t, expression); ok {
		labelName = sema.NewName(l)
	}
	targets := b.ctx.firLoopTargets
	target := hir.LoopTarget{Kind: hir.LoopTargetError, Diagnostic: hir.DiagJumpOutsideLoop}
	if labelName == 0 {
		if len(targets) > 0 {
			target = b.loopTarget(targets[len(targets)-1])
		}
	} else {
		found := false
		for i := len(targets) - 1; i >= 0; i-- {
			if targets[i].labelName == labelName {
				target, found = b.loopTarget(targets[i]), true
				break
			}
		}
		if !found && len(targets) > 0 {
			target.Diagnostic = hir.DiagNotLoopLabel
		}
	}
	source := b.src(expression)
	if t.Kind(expression) == syntax.BREAK {
		return b.expr(source, &hir.Break{Target: target})
	}
	return b.expr(source, &hir.Continue{Target: target})
}

func (b *builder) loopTarget(l loopTargetEntry) hir.LoopTarget {
	if l.key == b.key {
		return hir.LoopTarget{Kind: hir.LoopTargetLoop, Loop: l.loopExpr}
	}
	return hir.LoopTarget{Kind: hir.LoopTargetError, Diagnostic: hir.DiagJumpOutsideLoop}
}

// ============================================================================ control flow

func (b *builder) visitTryExpression(expression ast.KtTryExpression) sema.ExprId {
	t := b.t
	tb, ok := expression.TryBlock(t)
	tryBlock := b.toFirBlock(tb.Node(), ok)
	var finally sema.ExprId
	if f, ok := expression.FinallyBlock(t); ok {
		if fe, ok := f.FinalExpression(t); ok {
			finally = b.toFirBlock(fe.Node(), true)
		}
	}
	var catches []hir.Catch
	for _, clause := range collect(expression.CatchClauses(t)) {
		parameter, ok := clause.CatchParameter(t)
		if !ok {
			continue
		}
		name := b.convertValueParameterName(parameter, vpCatch)
		parameterSource := b.src(parameter.Node())
		var returnType sema.TypeRefId
		if r, ok := parameter.TypeReference(t); ok {
			returnType = b.toFirType(r)
		} else {
			returnType = b.createNoTypeForParameterTypeRef(parameterSource)
		}
		annotations := b.extractAnnotations(parameter.AnnotationEntries(t))
		property := localProperty(returnType, nil, false)
		property.IsCatchParameter = true
		d := b.decl(hir.Decl{Source: parameterSource, Name: name, Modifiers: hir.ModLocal | hir.ModFinal, Annotations: annotations, Kind: property})
		cb, ok := clause.CatchBody(t)
		block := b.toFirBlock(cb.Node(), ok)
		catches = append(catches, hir.Catch{Source: b.src(clause.Node()), Parameter: d, Block: block})
	}
	return b.expr(b.src(expression.Node()), &hir.Try{Block: tryBlock, Catches: catches, Finally: finally})
}

func (b *builder) visitIfExpression(expression ast.KtIfExpression) sema.ExprId {
	t := b.t
	ktCondition, hasCondition := expression.Condition(t)
	branchSource := sema.SourceNone
	if hasCondition {
		branchSource = b.fake(ktCondition.Node(), sema.DWhenCondition)
	}
	condition := b.toFirExpression(ktCondition.Node(), hasCondition, "If statement should have condition", expression.Node())
	th, ok := expression.Then(t)
	result := b.toFirBlock(th.Node(), ok)
	branches := []hir.WhenBranch{{Source: branchSource, Condition: condition, Result: result}}
	if els, ok := expression.Else(t); ok {
		source := sema.SourceNone
		if k, ok := b.childOfKind(expression.Node(), syntax.ELSE_KEYWORD); ok {
			source = b.src(k)
		}
		cond := b.expr(sema.SourceNone, &hir.ElseIfTrue{})
		res := b.toFirBlock(els.Node(), true)
		branches = append(branches, hir.WhenBranch{Source: source, Condition: cond, Result: res})
	}
	usedAsExpression := b.usedAsExpression(expression.Node())
	return b.expr(b.src(expression.Node()), &hir.When{Branches: branches, UsedAsExpression: usedAsExpression})
}

func (b *builder) visitWhenExpression(expression ast.KtWhenExpression) sema.ExprId {
	t := b.t
	ktSubject, hasSubjectExpr := expression.SubjectExpression(t)
	subjectVariablePsi, hasVariablePsi := ast.KtProperty(0), false
	if hasSubjectExpr {
		subjectVariablePsi, hasVariablePsi = ast.AsKtProperty(t, ktSubject.Node())
	}
	subjectSourceNode, hasSourceNode := ktSubject.Node(), hasSubjectExpr
	if hasVariablePsi {
		i, ok := subjectVariablePsi.Initializer(t)
		subjectSourceNode, hasSourceNode = i.Node(), ok
	}
	var subjectExpression sema.ExprId
	if hasSourceNode {
		reason := "Incorrect when subject expression: "
		if hasSubjectExpr {
			reason += t.Str(ktSubject.Node())
		}
		subjectExpression = b.toFirExpressionSelf(subjectSourceNode, reason)
	}
	var subjectVariable sema.DeclId
	if hasVariablePsi {
		v := subjectVariablePsi
		name := nUnderscoreForUnusedVar
		if !v.IsSingleUnderscore(t) {
			name = safeName(v.Name(t))
		}
		returnType := b.toFirOrImplicitType(v.TypeReference(t))
		var receiver *hir.ReceiverParameter
		if r, ok := v.ReceiverTypeReference(t); ok {
			receiver = b.createReceiverParameter(r)
		}
		annotations := b.extractAnnotations(v.AnnotationEntries(t))
		var init *hir.Code
		if subjectExpression != 0 {
			c := b.codeHere(subjectExpression)
			init = &c
		}
		property := localProperty(returnType, init, false)
		property.Receiver = receiver
		subjectVariable = b.decl(hir.Decl{Source: b.src(v.Node()), Name: name, Modifiers: hir.ModLocal | hir.ModFinal, Annotations: annotations, Kind: property})
	}
	hasSubject := subjectExpression != 0
	if hasSubject && subjectVariable == 0 {
		source := b.e(subjectExpression).Source.WithKind(sema.DWhenGeneratedSubject)
		returnType := b.implicitType()
		init := b.codeHere(subjectExpression)
		subjectVariable = b.decl(hir.Decl{Source: source, Name: nWhenSubject, Origin: hir.OriginImplicitWhenSubject,
			Modifiers: hir.ModLocal | hir.ModFinal, Kind: localProperty(returnType, &init, false)})
	}
	usedAsExpression := b.usedAsExpression(expression.Node())
	var branches []hir.WhenBranch
	for _, entry := range collect(expression.Entries(t)) {
		entrySource := b.src(entry.Node())
		var entryGuard sema.ExprId
		if g, ok := entry.Guard(t); ok {
			ge, ok := g.Expression(t)
			entryGuard = b.toFirExpression(ge.Node(), ok, "No expression in guard", g.Node())
		}
		be, ok := entry.Expression(t)
		branchBody := b.toFirBlock(be.Node(), ok)
		hasGuard := entryGuard != 0
		conditions := collect(entry.Conditions(t))
		var condition sema.ExprId
		if _, isElse := b.childOfKind(entry.Node(), syntax.ELSE_KEYWORD); !isElse {
			// A subject variable without initializer (`when (val y: Any)`, an error of its
			// own) is still the subject of the conditions, as in the light tree builder
			// (createWhenConditionConvertedResults(subjectVariable != null, ...)).
			if hasSubject || subjectVariable != 0 {
				c := b.toFirWhenConditions(conditions, subjectVariable)
				condition = b.guardedBy(c, entryGuard)
			} else {
				var c sema.ExprId
				switch {
				case len(conditions) == 1 && t.Kind(conditions[0].Node()) == syntax.WHEN_CONDITION_EXPRESSION:
					ktCondition := conditions[0]
					target := ktCondition.Node()
					if e, ok := ktCondition.Expression(t); ok {
						target = e.Node()
					}
					c = b.toFirExpressionSelf(target, "No expression in condition with expression")
				case len(conditions) == 0:
					c = b.errorExpr(entrySource, hir.SyntaxDiagnostic("No expression in condition with expression"))
				default:
					var converted []sema.ExprId
					for _, cond := range conditions {
						if t.Kind(cond.Node()) == syntax.WHEN_CONDITION_EXPRESSION {
							e, ok := cond.Expression(t)
							converted = append(converted, b.toFirExpression(e.Node(), ok, "No expression in condition with expression", cond.Node()))
							continue
						}
						convertedCondition := b.toFirWhenCondition(cond, 0)
						converted = append(converted, b.expr(b.src(cond.Node()), &hir.ErrorExpr{
							Diagnostic:       hir.NewDiagnostic(hir.DiagExpressionExpected, "No expression in condition with expression"),
							HasNonExpression: true, NonExpression: hir.ExprStmt(convertedCondition)}))
					}
					c = b.buildBalancedOrExpressionTree(converted)
				}
				condition = b.guardedBy(c, entryGuard)
			}
		} else if entryGuard != 0 {
			condition = entryGuard
		} else {
			condition = b.expr(sema.SourceNone, &hir.ElseIfTrue{})
		}
		branches = append(branches, hir.WhenBranch{Source: entrySource, Condition: condition, Result: branchBody, HasGuard: hasGuard})
	}
	return b.expr(b.src(expression.Node()), &hir.When{SubjectVariable: subjectVariable, Branches: branches, UsedAsExpression: usedAsExpression})
}

// toFirWhenConditions is Array<KtWhenCondition>.toFirWhenCondition.
func (b *builder) toFirWhenConditions(conditions []ast.KtWhenCondition, subjectVariable sema.DeclId) sema.ExprId {
	if len(conditions) == 0 {
		return b.errorExpr(sema.SourceNone, hir.SyntaxDiagnostic("No condition in when entry"))
	}
	converted := make([]sema.ExprId, len(conditions))
	for i, c := range conditions {
		converted[i] = b.toFirWhenCondition(c, subjectVariable)
	}
	return b.buildBalancedOrExpressionTree(converted)
}

// toFirWhenCondition is KtWhenCondition.toFirWhenCondition.
func (b *builder) toFirWhenCondition(condition ast.KtWhenCondition, subjectVariable sema.DeclId) sema.ExprId {
	t := b.t
	n := condition.Node()
	subject := b.expr(b.fake(n, sema.DWhenGeneratedSubject), &hir.WhenSubject{Variable: subjectVariable})
	switch t.Kind(n) {
	case syntax.WHEN_CONDITION_EXPRESSION:
		expression, ok := condition.Expression(t)
		source := sema.SourceNone
		if ok {
			source = b.fake(expression.Node(), sema.DWhenCondition)
		} else if c, okc := firstChild(t, n); okc {
			source = b.fake(c, sema.DWhenCondition)
		}
		right := b.toFirExpression(expression.Node(), ok, "No expression in condition with expression", n)
		return b.expr(source, &hir.Equality{Op: hir.OpEq, Left: subject, Right: right})
	case syntax.WHEN_CONDITION_IN_RANGE:
		e, ok := condition.Expression(t)
		rng := b.toFirExpression(e.Node(), ok, "No range in condition with range", n)
		opSource := sema.SourceNone
		if o, ok := condition.OperationReference(t); ok {
			opSource = b.src(o.Node())
		}
		return b.generateContainsOperation(rng, subject, condition.IsNegated(t), b.src(n), opSource)
	}
	op := hir.OpIs
	if condition.IsNegated(t) {
		op = hir.OpNotIs
	}
	typeRef := b.toFirOrErrorType(condition.TypeReference(t))
	return b.expr(b.src(n), &hir.TypeOperatorCall{Op: op, Argument: subject, TypeRef: typeRef})
}

func firstChild(t *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	if n+1 < t.SubtreeEnd(n) {
		return n + 1, true
	}
	return 0, false
}

// usedAsExpression is KtExpression.usedAsExpression.
func (b *builder) usedAsExpression(expression syntax.NodeID) bool {
	t := b.t
	parent, ok := t.ParentOK(expression)
	if !ok {
		return true
	}
	for t.Kind(parent) == syntax.ANNOTATED_EXPRESSION || t.Kind(parent) == syntax.LABELED_EXPRESSION {
		if parent, ok = t.ParentOK(parent); !ok {
			return true
		}
	}
	switch t.Kind(parent) {
	case syntax.THEN, syntax.ELSE, syntax.WHEN_ENTRY:
		gp, ok := t.ParentOK(parent)
		if ok && ast.IsExpressionKind(t.Kind(gp)) {
			return b.usedAsExpression(gp)
		}
		return true
	}
	lastChildExpression := func(p syntax.NodeID) (syntax.NodeID, bool) {
		var last syntax.NodeID
		found := false
		for c := p + 1; c < t.SubtreeEnd(p); c = t.SubtreeEnd(c) {
			if !t.Kind(c).IsToken() && ast.IsExpressionKind(t.Kind(c)) {
				last, found = c, true
			}
		}
		return last, found
	}
	switch t.Kind(parent) {
	case syntax.BLOCK, syntax.TRY:
		l, ok := lastChildExpression(parent)
		return ok && l == expression && b.usedAsExpression(parent)
	case syntax.CATCH:
		g, ok := t.ParentOK(parent)
		return ok && t.Kind(g) == syntax.TRY && b.usedAsExpression(g)
	case syntax.CLASS_INITIALIZER, syntax.SCRIPT_INITIALIZER, syntax.SECONDARY_CONSTRUCTOR, syntax.FUNCTION_LITERAL, syntax.FINALLY:
		return false
	case syntax.DOT_QUALIFIED_EXPRESSION:
		c, ok := firstChild(t, parent)
		return ok && c == expression
	case syntax.FUN:
		f := ast.KtNamedFunction(parent)
		return f.HasBody(t) && !f.HasBlockBody(t)
	case syntax.PROPERTY_ACCESSOR:
		a := ast.KtPropertyAccessor(parent)
		return a.HasBody(t) && !a.HasBlockBody(t)
	case syntax.BODY:
		g, ok := t.ParentOK(parent)
		return !(ok && (t.Kind(g) == syntax.FOR || t.Kind(g) == syntax.WHILE || t.Kind(g) == syntax.DO_WHILE))
	}
	return true
}

// ============================================================================ loops

// prepareTarget reserves the loop expression and pushes its target.
func (b *builder) prepareTarget(labelUser syntax.NodeID) (sema.ExprId, *hir.Label) {
	var label *hir.Label
	var labelName sema.Name
	if l, ok := b.ctx.getLastLabel(labelUser); ok {
		label, labelName = &l, l.Name
	}
	loopExpr := b.reserveExpr()
	b.ctx.firLoopTargets = append(b.ctx.firLoopTargets, loopTargetEntry{labelName: labelName, key: b.key, loopExpr: loopExpr})
	return loopExpr, label
}

func (b *builder) popLoopTarget() {
	b.ctx.firLoopTargets = b.ctx.firLoopTargets[:len(b.ctx.firLoopTargets)-1]
}

func (b *builder) visitDoWhileExpression(expression ast.KtLoopExpression) sema.ExprId {
	t := b.t
	source := b.src(expression.Node())
	loopExpr, label := b.prepareTarget(expression.Node())
	conditionNode, ok := b.childOfKind(expression.Node(), syntax.CONDITION)
	if !ok {
		conditionNode = expression.Node()
	}
	c, ok := expression.Condition(t)
	condition := b.toFirExpression(c.Node(), ok, "No condition in do-while loop", conditionNode)
	bd, ok := expression.Body(t)
	block := b.toFirBlock(bd.Node(), ok)
	b.popLoopTarget()
	*b.e(loopExpr) = hir.Expr{Source: source, Kind: &hir.DoWhile{Label: label, Condition: condition, Block: block}}
	return loopExpr
}

func (b *builder) visitWhileExpression(expression ast.KtLoopExpression) sema.ExprId {
	t := b.t
	source := b.src(expression.Node())
	conditionNode, ok := b.childOfKind(expression.Node(), syntax.CONDITION)
	if !ok {
		conditionNode = expression.Node()
	}
	c, ok := expression.Condition(t)
	condition := b.toFirExpression(c.Node(), ok, "No condition in while loop", conditionNode)
	loopExpr, label := b.prepareTarget(expression.Node())
	bd, ok := expression.Body(t)
	block := b.toFirBlock(bd.Node(), ok)
	b.popLoopTarget()
	*b.e(loopExpr) = hir.Expr{Source: source, Kind: &hir.While{Label: label, Condition: condition, Block: block}}
	return loopExpr
}

func (b *builder) visitForExpression(expression ast.KtLoopExpression) sema.ExprId {
	t := b.t
	loopRangeNode, ok := b.childOfKind(expression.Node(), syntax.LOOP_RANGE)
	if !ok {
		loopRangeNode = expression.Node()
	}
	lr, hasRange := expression.LoopRange(t)
	rangeExpression := b.toFirExpression(lr.Node(), hasRange, "No range in for loop", loopRangeNode)
	ktParameter, hasParameter := expression.LoopParameter(t)
	fakeSource := b.fake(expression.Node(), sema.DDesugaredForLoop)
	rangeSource := fakeSource
	if hasRange {
		rangeSource = b.fake(lr.Node(), sema.DDesugaredForLoop)
	}
	var statements []hir.Stmt
	iteratorCall := b.call(rangeSource, hir.NamedRef(nIterator, rangeSource), rangeExpression, nil, hir.OriginOperator)
	iteratorVal := b.generateTemporaryVariable(rangeSource, nIteratorVar, iteratorCall, 0, nil)
	iteratorLoc := b.loc(iteratorVal)
	statements = append(statements, hir.DeclStmt(iteratorVal))

	whileSource := b.src(expression.Node())
	hasNextReceiver := b.generateResolvedAccessExpression(rangeSource, iteratorLoc)
	condition := b.call(rangeSource, hir.NamedRef(nHasNext, rangeSource), hasNextReceiver, nil, hir.OriginOperator)
	loopExpr, label := b.prepareTarget(expression.Node())
	var blockStatements []hir.Stmt
	if hasParameter {
		multi, isMulti := ktParameter.DestructuringDeclaration(t)
		var name sema.Name
		switch {
		case isMulti:
			name = nDestruct
		case ktParameter.IsSingleUnderscore(t):
			name = nUnderscoreForUnusedVar
		default:
			name = safeName(ktParameter.Name(t))
		}
		nextReceiver := b.generateResolvedAccessExpression(rangeSource, iteratorLoc)
		nextCall := b.call(rangeSource, hir.NamedRef(nNext, rangeSource), nextReceiver, nil, hir.OriginOperator)
		typeRef := b.toFirOrImplicitType(ktParameter.TypeReference(t))
		var annotations []sema.ExprId
		if m, ok := ktParameter.ModifierList(t); ok {
			annotations = b.convertAnnotationEntries(collect(m.AnnotationEntries(t)))
		}
		loopParameter := b.generateTemporaryVariable(b.src(ktParameter.Node()), name, nextCall, typeRef, annotations)
		b.d(loopParameter).Kind.(*hir.PropertyDecl).IsForLoopParameter = true
		if isMulti {
			container := b.loc(loopParameter)
			blockStatements = b.addDestructuringVariables(blockStatements, multi, container, true, true, false, false)
		} else {
			blockStatements = append(blockStatements, hir.DeclStmt(loopParameter))
		}
	}
	bd, ok := expression.Body(t)
	body := b.toFirBlock(bd.Node(), ok)
	blockStatements = append(blockStatements, hir.ExprStmt(body))
	block := b.block(whileSource, blockStatements)
	b.popLoopTarget()
	*b.e(loopExpr) = hir.Expr{Source: whileSource, Kind: &hir.While{Label: label, Condition: condition, Block: block}}
	statements = append(statements, hir.ExprStmt(loopExpr))
	return b.block(fakeSource, statements)
}

// ============================================================================ operators

func (b *builder) visitBinaryExpression(expression ast.KtBinaryExpression) sema.ExprId {
	t := b.t
	if _, known := b.notConcat[syntax.NodeID(expression)]; known {
		return b.visitBinaryExpressionFallback(expression)
	}
	if arguments, ok := expression.TryFlattenStringConcatenationArguments(t); ok {
		source := b.src(expression.Node())
		args := make([]sema.ExprId, len(arguments))
		for i, a := range arguments {
			args[i] = b.visitStringTemplateExpression(a)
		}
		return b.expr(source, alloc(&b.slabs.StringConcatenation, hir.StringConcatenation{Arguments: args, IsFoldedStrings: true}))
	}
	b.markNotConcat(syntax.NodeID(expression))
	return b.visitBinaryExpressionFallback(expression)
}

// markNotConcat records every `+` expression under root (root included) that does not flatten
// into string templates. Without it each operand of `x + "a" + "b" + ...` would walk the whole
// chain below it again: one post-order pass keeps a chain of n operands linear.
func (b *builder) markNotConcat(root syntax.NodeID) {
	t := b.t
	if b.notConcat == nil {
		b.notConcat = map[syntax.NodeID]struct{}{}
	}
	isPlus := func(n syntax.NodeID) bool {
		if t.Kind(n) != syntax.BINARY_EXPRESSION {
			return false
		}
		op, ok := ast.KtBinaryExpression(n).OperationToken(t)
		return ok && op == syntax.PLUS
	}
	// flattens holds the answers of the finished subtrees of the frames on the stack.
	type frame struct {
		node     syntax.NodeID
		expanded bool
	}
	stack := []frame{{node: root}}
	var flattens []bool
	for len(stack) > 0 {
		f := &stack[len(stack)-1]
		n := f.node
		if !isPlus(n) {
			stack = stack[:len(stack)-1]
			flattens = append(flattens, t.Kind(n) == syntax.STRING_TEMPLATE)
			continue
		}
		e := ast.KtBinaryExpression(n)
		l, okL := e.Left(t)
		r, okR := e.Right(t)
		if !okL || !okR {
			stack = stack[:len(stack)-1]
			b.notConcat[n] = struct{}{}
			flattens = append(flattens, false)
			continue
		}
		if !f.expanded {
			f.expanded = true
			stack = append(stack, frame{node: l.Node()}, frame{node: r.Node()})
			continue
		}
		stack = stack[:len(stack)-1]
		ok := flattens[len(flattens)-1] && flattens[len(flattens)-2]
		flattens = flattens[:len(flattens)-2]
		if !ok {
			b.notConcat[n] = struct{}{}
		}
		flattens = append(flattens, ok)
	}
}

var augmentedOps = map[syntax.Kind]hir.AugmentedOperator{
	syntax.PLUSEQ: hir.OpPlusAssign, syntax.MINUSEQ: hir.OpMinusAssign, syntax.MULTEQ: hir.OpTimesAssign,
	syntax.DIVEQ: hir.OpDivAssign, syntax.PERCEQ: hir.OpRemAssign,
}

func (b *builder) visitBinaryExpressionFallback(expression ast.KtBinaryExpression) sema.ExprId {
	t := b.t
	operationToken, hasToken := expression.OperationToken(t)
	operationReference, hasRef := expression.OperationReference(t)
	source := b.src(expression.Node())
	opSource := sema.SourceNone
	if hasRef {
		opSource = b.src(operationReference.Node())
	}
	left, hasLeft := expression.Left(t)
	right, hasRight := expression.Right(t)
	leftNode, rightNode := left.Node(), right.Node()

	var op assignOp
	isAssign := false
	if hasToken {
		if operationToken == syntax.EQ {
			isAssign = true
		} else if a, ok := augmentedOps[operationToken]; ok {
			op, isAssign = assignOp{true, a}, true
		}
	}
	if isAssign {
		// The left operand is converted (again) by generateAssignment; FIR's first conversion
		// is only used for its annotations, which are collected directly.
		annotations := b.lhsAnnotations(leftNode, hasLeft)
		lhsIsIndexedAugmented := op.isAugmented && hasLeft && t.Kind(b.unwrap(leftNode)) == syntax.ARRAY_ACCESS_EXPRESSION
		b.ctx.calleeNamesForLambda = append(b.ctx.calleeNamesForLambda, 0)
		var rightArgument sema.ExprId
		if !lhsIsIndexedAugmented {
			rightArgument = b.toFirExpression(rightNode, hasRight, "No right operand", expression.Node())
		}
		b.ctx.calleeNamesForLambda = b.ctx.calleeNamesForLambda[:len(b.ctx.calleeNamesForLambda)-1]
		isLhsParenthesized := hasLeft && (t.Kind(leftNode) == syntax.PARENTHESIZED || t.Kind(leftNode) == syntax.LABELED_EXPRESSION || t.Kind(leftNode) == syntax.ANNOTATED_EXPRESSION)
		arrayAccessSource := sema.SourceNone
		if hasLeft {
			arrayAccessSource = b.src(leftNode)
		}
		return b.generateAssignment(leftNode, hasLeft, expression.Node(), source, arrayAccessSource, rightArgument, op, annotations, rightNode, hasRight, isLhsParenthesized)
	}

	var calleeName sema.Name
	if hasToken && operationToken == syntax.IDENTIFIER && hasRef {
		calleeName = sema.Identifier(operationReference.ReferencedName(t))
	}
	b.ctx.calleeNamesForLambda = append(b.ctx.calleeNamesForLambda, calleeName)
	leftArgument := b.toFirExpression(leftNode, hasLeft, "No left operand", expression.Node())
	rightArgument := b.toFirExpression(rightNode, hasRight, "No right operand", expression.Node())
	b.ctx.calleeNamesForLambda = b.ctx.calleeNamesForLambda[:len(b.ctx.calleeNamesForLambda)-1]

	if hasToken {
		switch operationToken {
		case syntax.ELVIS:
			return b.expr(source, &hir.Elvis{Lhs: leftArgument, Rhs: rightArgument})
		case syntax.ANDAND, syntax.OROR:
			return b.generateLazyLogicalOperation(leftArgument, rightArgument, operationToken == syntax.ANDAND, source)
		case syntax.IN_KEYWORD, syntax.NOT_IN:
			return b.generateContainsOperation(rightArgument, leftArgument, operationToken == syntax.NOT_IN, source, opSource)
		case syntax.LT, syntax.GT, syntax.LTEQ, syntax.GTEQ:
			cop := map[syntax.Kind]hir.ComparisonOperator{syntax.LT: hir.OpLt, syntax.GT: hir.OpGt, syntax.LTEQ: hir.OpLtEq, syntax.GTEQ: hir.OpGtEq}[operationToken]
			compareToCall := b.createConventionCall(leftArgument, opSource, source.WithKind(sema.DGeneratedComparisonExpression), rightArgument, nCompareTo)
			return b.expr(source, &hir.Comparison{Op: cop, CompareToCall: compareToCall})
		}
	}
	conventionCallName, hasConvention := sema.Name(0), false
	if hasToken {
		conventionCallName, hasConvention = binaryName(operationToken)
	}
	if hasConvention || (hasToken && operationToken == syntax.IDENTIFIER) {
		name := conventionCallName
		if !hasConvention {
			name = calleeName
		}
		if name == 0 {
			name = nNoNameProvided
		}
		origin := hir.OriginInfix
		if hasConvention {
			origin = hir.OriginOperator
		}
		argument := positional(b.e(rightArgument).Source, rightArgument)
		return b.call(source, hir.NamedRef(name, opSource), leftArgument, []hir.Argument{argument}, origin)
	}
	var eop hir.EqualityOperator
	switch {
	case hasToken && operationToken == syntax.EQEQ:
		eop = hir.OpEq
	case hasToken && operationToken == syntax.EXCLEQ:
		eop = hir.OpNotEq
	case hasToken && operationToken == syntax.EQEQEQ:
		eop = hir.OpIdentity
	case hasToken && operationToken == syntax.EXCLEQEQEQ:
		eop = hir.OpNotIdentity
	default:
		// toFirOperation() throws in FIR.
		other := "None"
		if hasToken {
			other = `Some("` + operationToken.DebugName() + `")`
		}
		return b.expr(source, &hir.ErrorExpr{Diagnostic: hir.SyntaxDiagnostic("Cannot convert element type to FIR operation: " + other),
			Expression: leftArgument, HasNonExpression: true, NonExpression: hir.ExprStmt(rightArgument)})
	}
	return b.expr(source, &hir.Equality{Op: eop, Left: leftArgument, Right: rightArgument})
}

// lhsAnnotations are the annotations FIR's conversion of an assignment's left operand would
// carry: those of the annotated expressions around it (innermost first).
func (b *builder) lhsAnnotations(lhs syntax.NodeID, ok bool) []sema.ExprId {
	t := b.t
	var chain []ast.KtAnnotatedExpression
	cur, has := lhs, ok
	for has {
		switch t.Kind(cur) {
		case syntax.ANNOTATED_EXPRESSION:
			chain = append(chain, ast.KtAnnotatedExpression(cur))
			var e ast.KtExpression
			e, has = ast.KtAnnotatedExpression(cur).BaseExpression(t)
			cur = e.Node()
		case syntax.PARENTHESIZED:
			var e ast.KtExpression
			e, has = ast.KtParenthesizedExpression(cur).Expression(t)
			cur = e.Node()
		case syntax.LABELED_EXPRESSION:
			var e ast.KtExpression
			e, has = ast.KtLabeledExpression(cur).BaseExpression(t)
			cur = e.Node()
		default:
			has = false
		}
	}
	var out []sema.ExprId
	for i := len(chain) - 1; i >= 0; i-- {
		out = append(out, b.convertAnnotationEntries(collect(chain[i].AnnotationEntries(t)))...)
	}
	return out
}

// unwrap is unwrap(): strips parentheses, labels and annotations.
func (b *builder) unwrap(n syntax.NodeID) syntax.NodeID {
	t := b.t
	cur := n
	for {
		var next ast.KtExpression
		var ok bool
		switch t.Kind(cur) {
		case syntax.PARENTHESIZED:
			next, ok = ast.KtParenthesizedExpression(cur).Expression(t)
		case syntax.LABELED_EXPRESSION:
			next, ok = ast.KtLabeledExpression(cur).BaseExpression(t)
		case syntax.ANNOTATED_EXPRESSION:
			next, ok = ast.KtAnnotatedExpression(cur).BaseExpression(t)
		default:
			return cur
		}
		if !ok {
			return cur
		}
		cur = next.Node()
	}
}

// convertAssignmentOperand is the convert lambda of assignments.
func (b *builder) convertAssignmentOperand(n, whole syntax.NodeID) sema.ExprId {
	return b.toFirExpressionWith(n, true, whole, func(e sema.ExprId) bool { return !b.isStatementLikeExpression(e) || b.isArraySet(e) },
		func(missing bool) hir.Diagnostic {
			if missing {
				return hir.SyntaxDiagnostic("Incorrect expression in assignment")
			}
			return hir.NewDiagnostic(hir.DiagExpressionExpected, "Incorrect expression in assignment")
		})
}

func augmentedAssignSourceKind(op hir.AugmentedOperator) sema.Desugaring {
	return [...]sema.Desugaring{sema.DDesugaredPlusAssign, sema.DDesugaredMinusAssign, sema.DDesugaredTimesAssign, sema.DDesugaredDivAssign, sema.DDesugaredRemAssign}[op]
}

// generateAssignment is generateAssignment (rhsExpression 0: convert rhsAst).
func (b *builder) generateAssignment(lhs syntax.NodeID, hasLhs bool, whole syntax.NodeID, baseSource, arrayAccessSource hir.Source, rhsExpression sema.ExprId,
	operation assignOp, annotations []sema.ExprId, rhsAst syntax.NodeID, hasRhsAst bool, isLhsParenthesized bool) sema.ExprId {
	t := b.t
	if !hasLhs {
		return b.errorExpr(baseSource, hir.SyntaxDiagnostic("Inc/dec without operand"))
	}
	unwrappedLhs := b.unwrap(lhs)
	if t.Kind(unwrappedLhs) == syntax.ARRAY_ACCESS_EXPRESSION {
		var statements []hir.Stmt
		var blockSource hir.Source
		if !operation.isAugmented {
			if rhsExpression != 0 {
				b.ctx.arraySetArgument[unwrappedLhs] = rhsExpression
			}
			result := b.convertAssignmentOperand(unwrappedLhs, whole)
			b.addEAnnotations(result, annotations)
			blockSource = b.e(result).Source.WithKind(sema.DIndexedAssignmentCoercionBlock)
			if b.isQualifiedAccess(result) {
				result = b.pullUpSafeCallIfNecessary(result)
			}
			statements = append(statements, hir.ExprStmt(result))
		} else {
			receiver := b.convertAssignmentOperand(unwrappedLhs, whole)
			wrapped := b.isChildInParentheses(b.src(unwrappedLhs))
			result := b.buildPossiblyUnderSafeCall(receiver, wrapped, func(actualReceiver sema.ExprId) sema.ExprId {
				return b.generateIndexedAccessAugmentedAssignment(actualReceiver, baseSource, arrayAccessSource, operation.op, annotations, rhsAst, hasRhsAst, whole, isLhsParenthesized)
			})
			blockSource = b.e(result).Source.WithKind(sema.DIndexedAssignmentCoercionBlock)
			statements = append(statements, hir.ExprStmt(result))
		}
		unit := b.unitExpression(baseSource.WithKind(sema.DImplicitUnitIndexedAssignmentCoercion))
		statements = append(statements, hir.ExprStmt(unit))
		return b.block(blockSource, statements)
	}

	if rhsExpression == 0 {
		rhsExpression = b.toFirExpression(rhsAst, hasRhsAst, "No right operand", whole)
	}

	if operation.isAugmented {
		lhsReceiver := b.convertAssignmentOperand(lhs, whole)
		if b.isQualifiedAccess(lhsReceiver) {
			b.e(lhsReceiver).Source = b.e(lhsReceiver).Source.WithKind(augmentedAssignSourceKind(operation.op))
		}
		prohibit := b.settings.ForbidParenthesizedLhsInAssignments
		return b.buildPossiblyUnderSafeCall(lhsReceiver, isLhsParenthesized, func(actualReceiver sema.ExprId) sema.ExprId {
			if isLhsParenthesized && prohibit {
				return b.generateAssignmentOperatorCall(operation.op, baseSource, lhsReceiver, rhsExpression, annotations)
			}
			e := b.expr(baseSource, &hir.AugmentedAssignment{Op: operation.op, Lhs: actualReceiver, Rhs: rhsExpression})
			b.setEAnnotations(e, annotations)
			return e
		})
	}

	if t.Kind(lhs) == syntax.SAFE_ACCESS_EXPRESSION {
		converted := b.convertAssignmentOperand(lhs, whole)
		if sc, ok := b.e(converted).Kind.(*hir.SafeCall); ok {
			// putAssignmentToSafeCall
			assignment := b.expr(baseSource, &hir.Assignment{LValue: sc.Selector, RValue: rhsExpression})
			b.setEAnnotations(assignment, annotations)
			sc.Selector = assignment
			return converted
		}
	}

	assignmentLvalue := b.convertAssignmentOperand(unwrappedLhs, whole)
	lvalue := assignmentLvalue
	if baseSource.Kind == sema.SrcDesugared && baseSource.D.Base() == sema.DDesugaredIncrementOrDecrement {
		s := b.e(assignmentLvalue).Source
		source := s.WithKind(baseSource.D)
		if s.Src.IsNone() {
			source = baseSource.WithKind(sema.DDesugaredAssignmentLValueSourceIsNull)
		}
		lvalue = b.expr(source, &hir.DesugaredAssignmentValueReference{Expression: assignmentLvalue})
	}
	e := b.expr(baseSource, &hir.Assignment{LValue: lvalue, RValue: rhsExpression})
	b.setEAnnotations(e, annotations)
	return e
}

// generateIndexedAccessAugmentedAssignment is generateIndexedAccessAugmentedAssignment.
func (b *builder) generateIndexedAccessAugmentedAssignment(receiver sema.ExprId, baseSource, arrayAccessSource hir.Source, op hir.AugmentedOperator,
	annotations []sema.ExprId, rhs syntax.NodeID, hasRhs bool, whole syntax.NodeID, isLhsParenthesized bool) sema.ExprId {
	prohibit := b.settings.ForbidParenthesizedLhsInAssignments
	_, isSafeCall := b.e(receiver).Kind.(*hir.SafeCall)
	var r sema.ExprId
	if hasRhs {
		r = b.convertAssignmentOperand(rhs, whole)
	} else {
		r = b.errorExpr(baseSource, hir.SyntaxDiagnostic("No value for array set"))
	}
	if isSafeCall || (isLhsParenthesized && prohibit) {
		return b.generateAssignmentOperatorCall(op, baseSource, receiver, r, annotations)
	}
	e := b.expr(baseSource, &hir.IndexedAccessAugmentedAssignment{Op: op, LhsGetCall: receiver, Rhs: r, ArrayAccessSource: arrayAccessSource})
	b.setEAnnotations(e, annotations)
	return e
}

// generateAssignmentOperatorCall is generateAssignmentOperatorCall.
func (b *builder) generateAssignmentOperatorCall(op hir.AugmentedOperator, source hir.Source, receiver, rhs sema.ExprId, annotations []sema.ExprId) sema.ExprId {
	name := [...]sema.Name{nPlusAssign, nMinusAssign, nTimesAssign, nDivAssign, nRemAssign}[op]
	argument := positional(b.e(rhs).Source, rhs)
	e := b.call(source, hir.NamedRef(name, source), receiver, []hir.Argument{argument}, hir.OriginOperator)
	b.setEAnnotations(e, annotations)
	return e
}

func (b *builder) visitBinaryWithTypeRhsExpression(expression ast.KtBinaryExpressionWithTypeRHS) sema.ExprId {
	t := b.t
	op := hir.OpAs
	if o, ok := expression.OperationReference(t); ok {
		if k, ok := o.ReferencedNameElementType(t); ok && k == syntax.AS_SAFE {
			op = hir.OpSafeAs
		}
	}
	typeRef := b.toFirOrErrorType(expression.Right(t))
	l, ok := expression.Left(t)
	argument := b.toFirExpression(l.Node(), ok, "No left operand", expression.Node())
	return b.expr(b.src(expression.Node()), &hir.TypeOperatorCall{Op: op, Argument: argument, TypeRef: typeRef})
}

func (b *builder) visitIsExpression(expression ast.KtIsExpression) sema.ExprId {
	t := b.t
	op := hir.OpIs
	if expression.IsNegated(t) {
		op = hir.OpNotIs
	}
	typeRef := b.toFirOrErrorType(expression.TypeReference(t))
	l, ok := expression.LeftHandSide(t)
	argument := b.toFirExpression(l.Node(), ok, "No left operand", expression.Node())
	return b.expr(b.src(expression.Node()), &hir.TypeOperatorCall{Op: op, Argument: argument, TypeRef: typeRef})
}

func (b *builder) visitUnaryExpression(expression ast.KtUnaryExpression) sema.ExprId {
	t := b.t
	operationToken, hasToken := expression.OperationToken(t)
	argument, hasArgument := expression.BaseExpression(t)
	source := b.src(expression.Node())
	if hasToken && operationToken == syntax.EXCLEXCL {
		arg := b.toFirExpression(argument.Node(), hasArgument, "No operand", expression.Node())
		return b.expr(source, &hir.CheckNotNull{Argument: arg})
	}
	var name sema.Name
	if hasToken {
		switch operationToken {
		case syntax.PLUSPLUS:
			name = nInc
		case syntax.MINUSMINUS:
			name = nDec
		case syntax.PLUS:
			name = nUnaryPlus
		case syntax.MINUS:
			name = nUnaryMinus
		case syntax.EXCL:
			name = nNot
		}
	}
	if name == 0 {
		return b.errorExpr(source, hir.SyntaxDiagnostic("Unexpected expression: "+t.Str(expression.Node())))
	}
	opRef, hasOpRef := expression.OperationReference(t)
	if operationToken == syntax.PLUSPLUS || operationToken == syntax.MINUSMINUS {
		return b.generateIncrementOrDecrementBlock(expression.Node(), opRef.Node(), hasOpRef, argument.Node(), hasArgument, name, expression.IsPrefix(t))
	}
	receiver := b.toFirExpression(argument.Node(), hasArgument, "No operand", expression.Node())
	// convertUnaryPlusMinusCallOnIntegerLiteralIfNecessary
	if operationToken == syntax.PLUS || operationToken == syntax.MINUS {
		if l, ok := b.e(receiver).Kind.(*hir.Literal); ok && l.Kind == hir.LitIntegerLiteral && l.Value.Kind == hir.ValInteger {
			v := l.Value.I
			if operationToken == syntax.MINUS {
				v = -v
			}
			return b.literal(source, hir.LitIntegerLiteral, hir.LiteralValue{Kind: hir.ValInteger, I: v})
		}
	}
	opSource := sema.SourceNone
	if hasOpRef {
		opSource = b.src(opRef.Node())
	}
	return b.call(source, hir.NamedRef(name, opSource), receiver, nil, hir.OriginOperator)
}

// generateIncrementOrDecrementBlock is generateIncrementOrDecrementBlock.
func (b *builder) generateIncrementOrDecrementBlock(wholeExpression, operationReference syntax.NodeID, hasOpRef bool, receiver syntax.NodeID, hasReceiver bool, callName sema.Name, prefix bool) sema.ExprId {
	t := b.t
	if !hasReceiver {
		return b.errorExpr(b.src(wholeExpression), hir.SyntaxDiagnostic("Inc/dec without operand"))
	}
	unwrappedReceiver := b.unwrap(receiver)
	if t.Kind(unwrappedReceiver) == syntax.ARRAY_ACCESS_EXPRESSION {
		return b.generateIncrementOrDecrementBlockForArrayAccess(wholeExpression, operationReference, hasOpRef, ast.KtArrayAccessExpression(unwrappedReceiver), callName, prefix)
	}
	source := b.src(wholeExpression)
	operationSource := sema.SourceNone
	if hasOpRef {
		operationSource = b.src(operationReference)
	}
	expression := b.toFirExpressionSelf(unwrappedReceiver, "Incorrect expression inside inc/dec")
	e := b.expr(source, &hir.IncrementDecrement{IsPrefix: prefix, OperationName: callName, Expression: expression, OperationSource: operationSource})
	return b.pullUpSafeCallIfNecessary(e)
}

// generateIncrementOrDecrementBlockForArrayAccess is
// generateIncrementOrDecrementBlockForArrayAccess.
func (b *builder) generateIncrementOrDecrementBlockForArrayAccess(wholeExpression, operationReference syntax.NodeID, hasOpRef bool, receiver ast.KtArrayAccessExpression, callName sema.Name, prefix bool) sema.ExprId {
	t := b.t
	array, hasArray := receiver.ArrayExpression(t)
	isInc := callName == nInc
	sourceKind := func(element sema.IncDecElement) sema.Desugaring { return sema.IncDec(prefix, isInc, element) }
	receiverSource := b.src(receiver.Node())
	isChildInParentheses := b.isChildInParentheses(receiverSource) || (hasArray && b.isChildInParentheses(b.src(array.Node())))
	// buildBlockPossiblyUnderSafeCall
	var receiverFir sema.ExprId
	if hasArray {
		receiverFir = b.toFirExpressionSelf(array.Node(), "Incorrect expression inside inc/dec")
	} else {
		receiverFir = b.errorExpr(receiverSource, hir.SyntaxDiagnostic("No receiver expression"))
	}
	return b.buildPossiblyUnderSafeCall(receiverFir, isChildInParentheses, func(arrayReceiver sema.ExprId) sema.ExprId {
		baseSource := b.src(wholeExpression)
		desugaredSource := baseSource.WithKind(sourceKind(sema.IncDecDesugaredExpression))
		var statements []hir.Stmt
		indices := collect(receiver.IndexExpressions(t))
		arraySource := sema.SourceNone
		if hasArray {
			arraySource = b.fake(array.Node(), sema.DArrayAccessNameReference)
		}
		av := b.generateTemporaryVariable(arraySource, nArray, arrayReceiver, 0, nil)
		statements = append(statements, hir.DeclStmt(av))
		arrayVariable := b.loc(av)
		var indexVariables []declLoc
		for i, index := range indices {
			indexSource := b.fake(index.Node(), sema.DArrayIndexExpressionReference)
			value := b.toFirExpressionSelf(index.Node(), "Incorrect expression inside inc/dec")
			v := b.generateTemporaryVariable(indexSource, sema.NewName("<index_"+itoa(i)+">"), value, 0, nil)
			statements = append(statements, hir.DeclStmt(v))
			indexVariables = append(indexVariables, b.loc(v))
		}
		indexedArguments := func() []hir.Argument {
			var out []hir.Argument
			for _, v := range indexVariables {
				s := b.arenaDecl(v).Source
				e := b.generateResolvedAccessExpression(s, v)
				out = append(out, positional(s, e))
			}
			return out
		}
		buildGetCall := func(kind sema.Desugaring) sema.ExprId {
			fakeSource := b.fake(receiver.Node(), kind)
			arrayAccess := b.generateResolvedAccessExpression(b.arenaDecl(arrayVariable).Source, arrayVariable)
			args := indexedArguments()
			return b.call(fakeSource, hir.NamedRef(nGet, fakeSource), arrayAccess, args, hir.OriginOperator)
		}
		buildSetCall := func(argument sema.ExprId, kind sema.Desugaring) sema.ExprId {
			calleeSource := b.fake(receiver.Node(), kind)
			arrayAccess := b.generateResolvedAccessExpression(b.arenaDecl(arrayVariable).Source, arrayVariable)
			args := indexedArguments()
			args = append(args, positional(b.e(argument).Source, argument))
			return b.call(desugaredSource, hir.NamedRef(nSet, calleeSource), arrayAccess, args, hir.OriginOperator)
		}
		buildIncDecCall := func(kind sema.Desugaring, receiver sema.ExprId) sema.ExprId {
			calleeSource := sema.SourceNone
			if hasOpRef {
				calleeSource = b.fake(operationReference, kind)
			}
			return b.call(desugaredSource, hir.NamedRef(callName, calleeSource), receiver, nil, hir.OriginOperator)
		}
		kind := sourceKind(sema.IncDecDesugaredExpression)
		if prefix {
			get := buildGetCall(kind)
			inc := buildIncDecCall(kind, get)
			set := buildSetCall(inc, kind)
			statements = append(statements, hir.ExprStmt(set))
			secondGet := buildGetCall(sourceKind(sema.IncDecSecondGetReference))
			statements = append(statements, hir.ExprStmt(secondGet))
		} else {
			unaryVariableSource := baseSource.WithKind(sourceKind(sema.IncDecUnaryVariable))
			get := buildGetCall(kind)
			iv := b.generateTemporaryVariable(unaryVariableSource, nUnary, get, 0, nil)
			statements = append(statements, hir.DeclStmt(iv))
			initial := b.loc(iv)
			access := b.generateResolvedAccessExpression(sema.SourceNone, initial)
			inc := buildIncDecCall(kind, access)
			set := buildSetCall(inc, kind)
			statements = append(statements, hir.ExprStmt(set))
			result := b.generateResolvedAccessExpression(sema.SourceNone, initial)
			statements = append(statements, hir.ExprStmt(result))
		}
		return b.block(desugaredSource, statements)
	})
}

func itoa(i int) string {
	if i == 0 {
		return "0"
	}
	var buf [20]byte
	n := len(buf)
	for i > 0 {
		n--
		buf[n] = byte('0' + i%10)
		i /= 10
	}
	return string(buf[n:])
}

// ============================================================================ calls

func isConstantOrTemplateKind(k syntax.Kind) bool {
	switch k {
	case syntax.NULL, syntax.BOOLEAN_CONSTANT, syntax.FLOAT_CONSTANT, syntax.CHARACTER_CONSTANT, syntax.INTEGER_CONSTANT, syntax.STRING_TEMPLATE:
		return true
	}
	return false
}

// valueArgumentToFir is ValueArgument.toFirExpression() with the argument wrapper.
func (b *builder) valueArgumentToFir(argument ast.KtValueArgument) hir.Argument {
	t := b.t
	var name sema.Name
	if n, ok := argument.ArgumentName(t); ok {
		if s, ok := n.AsName(t); ok {
			name = sema.Identifier(s)
		}
	}
	expression, hasExpression := argument.ArgumentExpression(t)
	var firExpression sema.ExprId
	if hasExpression && isConstantOrTemplateKind(t.Kind(expression.Node())) {
		if f, ok := b.convertElement(expression.Node()); ok && !f.isDecl {
			firExpression = f.expr
		} else {
			firExpression = b.errorExpr(b.src(expression.Node()), hir.SyntaxDiagnostic("Argument is absent"))
		}
	} else {
		firExpression = b.toFirExpression(expression.Node(), hasExpression, "Argument is absent", argument.Node())
	}
	isSpread := argument.IsSpread(t)
	a := hir.Argument{Expr: firExpression, Name: name}
	switch {
	case name != 0:
		a.Kind, a.Source = hir.ArgNamed, b.src(argument.Node())
		if isSpread {
			a.Kind = hir.ArgNamedSpread
		}
	case isSpread:
		a.Kind, a.Source = hir.ArgSpread, b.src(argument.Node())
	default:
		_, isFn := b.e(firExpression).Kind.(*hir.AnonymousFunctionExpr)
		a.Kind, a.Source = hir.ArgPositional, b.e(firExpression).Source
		if argument.IsLambdaArgument(t) && isFn {
			a.Kind = hir.ArgTrailingLambda
		}
	}
	return a
}

// extractArguments is KtCallElement.extractArgumentsTo(container).
func (b *builder) extractArguments(arguments ast.Seq[ast.KtValueArgument]) []hir.Argument {
	count := 0
	for c := arguments; ; count++ {
		if _, ok := c.Next(); !ok {
			break
		}
	}
	if count == 0 {
		return nil
	}
	out := make([]hir.Argument, 0, count)
	for a, ok := arguments.Next(); ok; a, ok = arguments.Next() {
		out = append(out, b.valueArgumentToFir(a))
	}
	return out
}

func isSimpleNameKind(k syntax.Kind) bool {
	switch k {
	case syntax.REFERENCE_EXPRESSION, syntax.OPERATION_REFERENCE, syntax.LABEL, syntax.ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION:
		return true
	}
	return false
}

// splitToCalleeAndReceiver is splitToCalleeAndReceiver: (callee reference, receiver for
// invoke, 0 if none).
func (b *builder) splitToCalleeAndReceiver(callee ast.KtExpression, hasCallee bool, defaultSource hir.Source) (hir.Reference, sema.ExprId) {
	t := b.t
	var parenthesizedArgument sema.ExprId
	if hasCallee && t.Kind(callee.Node()) == syntax.PARENTHESIZED {
		if e, ok := ast.KtParenthesizedExpression(callee.Node()).Expression(t); ok {
			parenthesizedArgument = b.toFirExpressionSelf(e.Node(), "Incorrect invoke receiver")
		}
	}
	var parenthesizedSuper sema.ExprId
	if parenthesizedArgument != 0 {
		if qa, ok := b.e(parenthesizedArgument).Kind.(*hir.QualifiedAccess); ok && qa.Callee.Kind == hir.RefSuper {
			parenthesizedSuper = parenthesizedArgument
		}
	}
	switch {
	case hasCallee && isSimpleNameKind(t.Kind(callee.Node())):
		name := sema.Identifier(ast.KtSimpleNameExpression(callee.Node()).ReferencedName(t))
		return hir.NamedRef(name, b.src(callee.Node())), 0
	case (hasCallee && t.Kind(callee.Node()) == syntax.SUPER_EXPRESSION) || parenthesizedSuper != 0:
		var source hir.Source
		if hasCallee && t.Kind(callee.Node()) == syntax.SUPER_EXPRESSION {
			source = b.src(callee.Node())
		} else {
			source = b.e(parenthesizedSuper).Kind.(*hir.QualifiedAccess).Callee.Source
		}
		return hir.ErrorRef(0, false, hir.NewDiagnostic(hir.DiagSuperNotAllowed, "Super cannot be a callee"), source), 0
	case parenthesizedArgument != 0:
		return hir.NamedRef(nInvoke, defaultSource.WithKind(sema.DImplicitInvokeCall)), parenthesizedArgument
	case !hasCallee:
		return hir.ErrorRef(0, false, hir.SyntaxDiagnostic("Call has no callee"), defaultSource), 0
	}
	receiver := b.toFirExpressionSelf(callee.Node(), "Incorrect invoke receiver")
	return hir.NamedRef(nInvoke, defaultSource.WithKind(sema.DImplicitInvokeCall)), receiver
}

func (b *builder) visitCallExpression(expression ast.KtCallExpression) sema.ExprId {
	t := b.t
	// TODO(KT-22765) in upstream: `suspend { }` is a lambda with the suspend modifier.
	if b.settings.ParseLambdaWithSuspendModifier {
		if callee, ok := expression.CalleeExpression(t); ok && t.Kind(callee.Node()) == syntax.REFERENCE_EXPRESSION {
			calleeName := ast.KtSimpleNameExpression(callee.Node())
			isSelectorWithReceiver := false
			if p, ok := t.ParentOK(expression.Node()); ok {
				if q, ok := ast.AsKtQualifiedExpression(t, p); ok {
					s, sok := q.SelectorExpression(t)
					_, rok := q.ReceiverExpression(t)
					isSelectorWithReceiver = sok && s.Node() == expression.Node() && rok
				}
			}
			lambdaArguments := collect(expression.LambdaArguments(t))
			nameElementIsQuoted := false
			if e, ok := calleeName.ReferencedNameElement(t); ok && len(t.Str(e)) > 0 && t.Str(e)[0] == '`' {
				nameElementIsQuoted = true
			}
			_, hasValueArgs := expression.ValueArgumentList(t)
			_, hasTypeArgs := expression.TypeArgumentList(t)
			if calleeName.ReferencedName(t) == "suspend" && !isSelectorWithReceiver && !hasValueArgs && len(lambdaArguments) == 1 && !hasTypeArgs && !nameElementIsQuoted {
				argument := b.valueArgumentToFir(lambdaArguments[0])
				if f, ok := b.e(argument.Expr).Kind.(*hir.AnonymousFunctionExpr); ok {
					b.d(f.Decl).Modifiers.Set(hir.ModSuspend)
				}
				return argument.Expr
			}
		}
	}

	source := b.src(expression.Node())
	callee, hasCallee := expression.CalleeExpression(t)
	calleeReference, receiverForInvoke := b.splitToCalleeAndReceiver(callee, hasCallee, source)
	_, hasValueArgs := expression.ValueArgumentList(t)
	_, hasLambda := first(expression.LambdaArguments(t))
	var result sema.ExprId
	typeArguments := func() []hir.TypeProjectionRef { return b.appendTypeArguments(collect(expression.TypeArguments(t))) }
	if !hasValueArgs && !hasLambda {
		result = b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: calleeReference}))
		ta := typeArguments()
		qa := b.e(result).Kind.(*hir.QualifiedAccess)
		qa.ExplicitReceiver, qa.TypeArguments = receiverForInvoke, ta
	} else {
		calleeName := nNoNameProvided
		if n, ok := namedCallee(&calleeReference); ok {
			calleeName = n
		}
		b.ctx.calleeNamesForLambda = append(b.ctx.calleeNamesForLambda, calleeName)
		arguments := b.extractArguments((expression.ValueArguments(t)))
		b.ctx.calleeNamesForLambda = b.ctx.calleeNamesForLambda[:len(b.ctx.calleeNamesForLambda)-1]
		result = b.expr(source, alloc(&b.slabs.Call, hir.Call{Callee: calleeReference, Arguments: arguments, Origin: hir.OriginRegular, IsImplicitInvoke: receiverForInvoke != 0}))
		ta := typeArguments()
		c := b.e(result).Kind.(*hir.Call)
		c.ExplicitReceiver, c.TypeArguments = receiverForInvoke, ta
	}
	return b.pullUpSafeCallIfNecessary(result)
}

func (b *builder) visitArrayAccessExpression(expression ast.KtArrayAccessExpression) sema.ExprId {
	t := b.t
	setArgument, isSet := b.ctx.arraySetArgument[expression.Node()]
	delete(b.ctx.arraySetArgument, expression.Node())
	source := b.src(expression.Node())
	name := nGet
	if isSet {
		name = nSet
		if p, ok := t.ParentOK(expression.Node()); ok {
			source = b.src(p)
		} else {
			source = sema.SourceNone
		}
	}
	calleeSource := b.fake(expression.Node(), sema.DArrayAccessNameReference)
	a, ok := expression.ArrayExpression(t)
	receiver := b.toFirExpression(a.Node(), ok, "No array expression", expression.Node())
	var arguments []hir.Argument
	for _, index := range collect(expression.IndexExpressions(t)) {
		e := b.toFirExpressionSelf(index.Node(), "Incorrect index expression")
		arguments = append(arguments, positional(b.e(e).Source, e))
	}
	if isSet {
		arguments = append(arguments, positional(b.e(setArgument).Source, setArgument))
	}
	c := b.call(source, hir.NamedRef(name, calleeSource), receiver, arguments, hir.OriginOperator)
	return b.pullUpSafeCallIfNecessary(c)
}

func (b *builder) visitQualifiedExpression(expression ast.KtQualifiedExpression) sema.ExprId {
	t := b.t
	source := b.src(expression.Node())
	var receiver sema.ExprId
	if r, ok := expression.ReceiverExpression(t); ok {
		receiver = b.toFirExpressionSelf(r.Node(), "Incorrect receiver expression")
	} else {
		receiver = b.errorExpr(source, hir.SyntaxDiagnostic("No receiver found in qualified expression"))
	}
	selector, ok := expression.SelectorExpression(t)
	if !ok {
		return b.expr(source, &hir.ErrorExpr{Diagnostic: hir.SyntaxDiagnostic("Qualified expression without selector"), Expression: receiver})
	}
	firSelector := b.toFirExpressionSelf(selector.Node(), "Incorrect selector expression")
	if b.isQualifiedAccess(firSelector) {
		switch t.Kind(expression.Node()) {
		case syntax.SAFE_ACCESS_EXPRESSION, syntax.ERROR_SAFE_ACCESS_EXPRESSION:
			kind := hir.NullSafe
			if t.Kind(expression.Node()) == syntax.ERROR_SAFE_ACCESS_EXPRESSION {
				kind = hir.ErrorSafe
			}
			b.e(firSelector).Source = b.fake(expression.Node(), sema.DDesugaredSafeCallExpression)
			return b.createSafeCall(firSelector, receiver, source, kind)
		}
		return b.convertFirSelector(firSelector, source, receiver)
	}
	if _, ok := b.e(firSelector).Kind.(*hir.ErrorExpr); ok {
		return b.expr(source, &hir.QualifiedErrorAccess{Receiver: receiver, Selector: firSelector, Diagnostic: hir.SyntaxDiagnostic("Qualified expression with unexpected selector")})
	}
	return firSelector
}

// convertFirSelector is convertFirSelector.
func (b *builder) convertFirSelector(firSelector sema.ExprId, source hir.Source, receiver sema.ExprId) sema.ExprId {
	if b.isImplicitInvoke(firSelector) {
		old := b.e(firSelector).Kind.(*hir.Call)
		args := append([]hir.Argument{positional(b.e(receiver).Source, receiver)}, old.Arguments...)
		e := b.expr(source, alloc(&b.slabs.Call, hir.Call{Callee: old.Callee, ExplicitReceiver: old.ExplicitReceiver, TypeArguments: old.TypeArguments,
			Arguments: args, Origin: old.Origin, IsImplicitInvoke: true, IsCallWithExplicitReceiver: true}))
		b.setEAnnotations(e, append([]sema.ExprId(nil), b.eAnnotations(firSelector)...))
		return e
	}
	b.setExplicitReceiver(firSelector, receiver)
	b.e(firSelector).Source = source
	return firSelector
}

// createSafeCall is createSafeCall.
func (b *builder) createSafeCall(selector, receiver sema.ExprId, source hir.Source, kind hir.SafeCallKind) sema.ExprId {
	subjectSource := b.e(receiver).Source.WithKind(sema.DCheckedSafeCallSubject)
	subject := b.expr(subjectSource, &hir.CheckedSafeCallSubject{OriginalReceiver: receiver})
	if b.isImplicitInvoke(selector) {
		c := b.e(selector).Kind.(*hir.Call)
		c.Arguments = append([]hir.Argument{positional(subjectSource, subject)}, c.Arguments...)
	} else {
		b.setExplicitReceiver(selector, subject)
	}
	return b.expr(source, &hir.SafeCall{Receiver: receiver, Subject: subject, Selector: selector, Kind: kind})
}

func (b *builder) visitThisExpression(expression ast.KtThisExpression) sema.ExprId {
	source := b.src(expression.Node())
	r := hir.Reference{Kind: hir.RefThis, Source: source.WithKind(sema.DReferenceInAtomicQualifiedAccess)}
	if l, ok := expression.LabelName(b.t); ok {
		r.Label = sema.NewName(l)
	}
	return b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: r}))
}

func (b *builder) visitSuperExpression(expression ast.KtSuperExpression) sema.ExprId {
	t := b.t
	source := b.src(expression.Node())
	r := hir.Reference{Kind: hir.RefSuper, Source: source.WithKind(sema.DReferenceInAtomicQualifiedAccess)}
	if l, ok := expression.LabelName(t); ok {
		r.Label = sema.NewName(l)
	}
	r.SuperType = b.toFirOrImplicitType(expression.SuperTypeQualifier(t))
	return b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: r}))
}

func (b *builder) visitParenthesizedExpression(expression ast.KtParenthesizedExpression) sema.ExprId {
	inner, ok := expression.Expression(b.t)
	b.ctx.forwardLabelUsagePermission(expression.Node(), inner.Node(), ok)
	return b.toFirExpression(inner.Node(), ok, "Empty parentheses", expression.Node())
}

func (b *builder) visitLabeledExpression(expression ast.KtLabeledExpression) (fir, bool) {
	t := b.t
	base, hasBase := expression.BaseExpression(t)
	isRepetitiveLabel := hasBase && t.Kind(base.Node()) == syntax.LABELED_EXPRESSION
	forbidden := hir.DiagnosticKind(0)
	isForbidden := false
	labelSource := sema.SourceNone
	var result fir
	var ok bool
	if label, hasLabel := expression.TargetLabel(t); hasLabel {
		rawName := ""
		if e, ok := label.ReferencedNameElement(t); ok {
			rawName = t.Str(e)
		}
		// getForbiddenLabelKind: isUnderscore is vacuously true for an empty name.
		switch {
		case strings_all(rawName, '_'):
			forbidden, isForbidden = hir.DiagUnderscoreIsReserved, true
		case isRepetitiveLabel:
			forbidden, isForbidden = hir.DiagMultipleLabelsAreForbidden, true
		}
		labelSource = b.src(label.Node())
		firLabel := hir.Label{Name: sema.NewName(ast.UnquoteIdentifier(rawName)), Source: labelSource}
		b.withNewLabel(firLabel, base.Node(), hasBase, func() {
			if hasBase {
				result, ok = b.convertElement(base.Node())
			}
		})
	} else if hasBase {
		result, ok = b.convertElement(base.Node())
	}
	// buildExpressionHandlingLabelErrors
	if !ok {
		return firExpr(b.errorExpr(b.src(expression.Node()), hir.SyntaxDiagnostic("Empty label"))), true
	}
	if !isForbidden {
		return result, true
	}
	message := "Multiple labels per statement are forbidden"
	if forbidden == hir.DiagUnderscoreIsReserved {
		message = "Names _, __, ___, ..., are reserved in Kotlin"
	}
	errExpr := &hir.ErrorExpr{}
	var source hir.Source
	switch {
	case !result.isDecl && b.isFirExpression(result):
		source, errExpr.Expression = b.e(result.expr).Source, result.expr
	case !result.isDecl:
		source, errExpr.HasNonExpression, errExpr.NonExpression = b.e(result.expr).Source, true, hir.ExprStmt(result.expr)
	default:
		source, errExpr.HasNonExpression, errExpr.NonExpression = b.d(result.decl).Source, true, hir.DeclStmt(result.decl)
	}
	d := hir.NewDiagnostic(forbidden, message)
	d.Source = labelSource
	errExpr.Diagnostic = d
	return firExpr(b.expr(source, errExpr)), true
}

func strings_all(s string, c rune) bool {
	for _, r := range s {
		if r != c {
			return false
		}
	}
	return true
}

func (b *builder) visitAnnotatedExpression(expression ast.KtAnnotatedExpression) (fir, bool) {
	t := b.t
	base, hasBase := expression.BaseExpression(t)
	b.ctx.forwardLabelUsagePermission(expression.Node(), base.Node(), hasBase)
	var result fir
	ok := false
	if hasBase {
		result, ok = b.convertElement(base.Node())
	}
	if !ok {
		result = firExpr(b.errorExpr(b.src(expression.Node()), hir.NewDiagnostic(hir.DiagNotAnnotationContainer, "???")))
	}
	annotations := b.convertAnnotationEntries(collect(expression.AnnotationEntries(t)))
	switch {
	case result.isDecl:
		b.d(result.decl).Annotations = append(b.d(result.decl).Annotations, annotations...)
	default:
		// FirAnonymousFunctionExpression.annotations are those of its anonymous function.
		if f, ok := b.e(result.expr).Kind.(*hir.AnonymousFunctionExpr); ok {
			b.d(f.Decl).Annotations = append(b.d(f.Decl).Annotations, annotations...)
		} else {
			b.addEAnnotations(result.expr, annotations)
		}
	}
	return result, true
}

func (b *builder) visitClassLiteralExpression(expression ast.KtDoubleColonExpression) sema.ExprId {
	r, ok := expression.ReceiverExpression(b.t)
	argument := b.toFirExpressionWith(r.Node(), ok, expression.Node(), func(e sema.ExprId) bool { return !b.isStatementLikeExpression(e) },
		func(bool) hir.Diagnostic {
			return hir.NewDiagnostic(hir.DiagUnsupportedClassLiteralsWithEmptyLhs, "No receiver in class literal")
		})
	return b.expr(b.src(expression.Node()), &hir.GetClass{Argument: argument})
}

func (b *builder) visitCallableReferenceExpression(expression ast.KtDoubleColonExpression) sema.ExprId {
	t := b.t
	var callee hir.Reference
	if r, ok := expression.CallableReference(t); ok {
		callee = hir.NamedRef(sema.Identifier(r.ReferencedName(t)), b.src(r.Node()))
	} else {
		callee = hir.ErrorRef(0, false, hir.SyntaxDiagnostic("No callable reference"), b.src(expression.Node()))
	}
	var explicitReceiver sema.ExprId
	if r, ok := expression.ReceiverExpression(t); ok {
		explicitReceiver = b.toFirExpressionSelf(r.Node(), "Incorrect receiver expression")
	}
	cr := &hir.CallableReference{Callee: callee, ExplicitReceiver: explicitReceiver, HasQuestionMarkAtLhs: expression.HasQuestionMarks(t)}
	// errorValueArgumentList: `::foo(args)`.
	n := expression.Node()
	for c := n + 1; c < t.SubtreeEnd(n) && !cr.HasErrorArguments; c = t.SubtreeEnd(c) {
		if t.Kind(c) != syntax.ERROR_ELEMENT {
			continue
		}
		if l, ok := b.childOfKind(c, syntax.VALUE_ARGUMENT_LIST); ok {
			cr.HasErrorArguments = true
			for _, a := range collect(ast.KtValueArgumentList(l).Arguments(t)) {
				cr.ErrorArguments = append(cr.ErrorArguments, b.valueArgumentToFir(a).Expr)
			}
		}
	}
	return b.expr(b.src(expression.Node()), cr)
}

func (b *builder) visitCollectionLiteralExpression(expression ast.KtCollectionLiteralExpression) sema.ExprId {
	var elements []sema.ExprId
	for _, e := range collect(expression.InnerExpressions(b.t)) {
		elements = append(elements, b.toFirExpressionSelf(e.Node(), "Incorrect collection literal argument"))
	}
	return b.expr(b.src(expression.Node()), &hir.CollectionLiteral{Elements: elements})
}

// ============================================================================ destructuring

// visitDestructuringDeclaration is visitDestructuringDeclaration (local).
func (b *builder) visitDestructuringDeclaration(multi ast.KtDestructuringDeclaration) sema.ExprId {
	t := b.t
	i, ok := multi.Initializer(t)
	initializer := b.toFirExpression(i.Node(), ok, "Initializer required for destructuring declaration", multi.Node())
	annotations := b.extractAnnotations(multi.AnnotationEntries(t))
	baseVariable := b.generateTemporaryVariable(b.src(multi.Node()), nDestruct, initializer, 0, annotations)
	// generateDestructuringBlock
	statements := b.addDestructuringVariables(nil, multi, b.loc(baseVariable), true, false, false, false)
	return b.block(b.fake(multi.Node(), sema.DDestructuringBlock), statements)
}

// destructuringKindOf is destructuringKindOf.
func (b *builder) destructuringKindOf(hasSquareBrackets, isFullForm bool) destructuringKind {
	switch {
	case hasSquareBrackets:
		return destructPositionalWithSquareBrackets
	case isFullForm || b.settings.EnableNameBasedDestructuringShortForm:
		return destructNameBased
	}
	return destructPositionalWithParentheses
}

// addDestructuringVariables is addDestructuringVariables: the destination with the variables
// appended (the variables are its last entries).
func (b *builder) addDestructuringVariables(destination []hir.Stmt, multi ast.KtDestructuringDeclaration, container declLoc, isTmpVariable, forceLocal, isMember, isCompanionBlockMember bool) []hir.Stmt {
	t := b.t
	kind := b.destructuringKindOf(multi.HasSquareBrackets(t), multi.IsFullForm(t))
	if isTmpVariable && container.key == b.key {
		destination = append(destination, hir.DeclStmt(container.id))
	}
	for index, entry := range collect(multi.Entries(t)) {
		v := b.buildDestructuringVariable(container, entry, kind, forceLocal, index, isMember, isCompanionBlockMember)
		destination = append(destination, hir.DeclStmt(v))
	}
	return destination
}

// buildDestructuringVariable is buildDestructuringVariable.
func (b *builder) buildDestructuringVariable(container declLoc, entry ast.KtDestructuringDeclarationEntry, kind destructuringKind, forceLocal bool, index int, isMember, isCompanionBlockMember bool) sema.DeclId {
	t := b.t
	inLocalContext := forceLocal || b.ctx.inLocalContext
	localEntries := inLocalContext && !isMember
	name := nUnderscoreForUnusedVar
	if !entry.IsSingleUnderscore(t) {
		name = safeName(entry.Name(t))
	}
	var initializerName sema.Name
	init, hasInit := entry.Initializer(t)
	if hasInit {
		initializerName = sema.Identifier(init.ReferencedName(t))
	}
	entrySource := b.src(entry.Node())
	declId := b.reserveDecl()
	var returnType sema.TypeRefId
	var initializer hir.Code
	var annotations []sema.ExprId
	b.withContainer(localEntries, func() {
		returnType = b.toFirOrImplicitType(entry.TypeReference(t))
		buildInitializer := func() sema.ExprId {
			if kind == destructNameBased {
				entryFakeSource := b.fake(entry.Node(), sema.DDesugaredNameBasedDestructuring)
				initializerFakeSource := entryFakeSource
				if hasInit {
					initializerFakeSource = b.fake(init.Node(), sema.DDesugaredNameBasedDestructuring)
				}
				if name == nUnderscoreForUnusedVar && initializerName == 0 {
					return b.errorExpr(initializerFakeSource, hir.NewDiagnostic(hir.DiagUnderscoreWithoutRenamingInDestructuring, "Underscore without renaming in destructuring"))
				}
				receiver := b.generateResolvedAccessExpression(entryFakeSource, container)
				n := initializerName
				if n == 0 {
					n = name
				}
				return b.expr(initializerFakeSource, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: hir.NamedRef(n, initializerFakeSource), ExplicitReceiver: receiver}))
			}
			// toComponentCall
			componentCallSource := entrySource.WithKind(sema.DDesugaredComponentFunctionCall)
			receiver := b.generateResolvedAccessExpression(componentCallSource, container)
			n := initializerName
			if n == 0 {
				n = name
			}
			return b.expr(componentCallSource, &hir.ComponentCall{
				Callee:   hir.NamedRef(sema.Identifier("component"+itoa(index+1)), componentCallSource),
				Receiver: receiver, Index: uint32(index + 1), InitializerName: n,
				IsShortFormWithParentheses: kind == destructPositionalWithParentheses,
			})
		}
		if localEntries {
			initializer = b.codeHere(buildInitializer())
		} else {
			initializer = b.withBody(buildInitializer)
		}
		annotations = b.extractAnnotations(entry.AnnotationEntries(t))
	})
	isVar := entry.IsVar(t)
	modifiers := hir.ModFinal
	if localEntries {
		modifiers.Set(hir.ModLocal)
	} else {
		modifiers.Set(hir.ModPublic)
	}
	if isCompanionBlockMember {
		modifiers.Set(hir.ModStatic)
	}
	property := localProperty(returnType, &initializer, isVar)
	property.IsLocal = inLocalContext
	if !localEntries {
		getterSource := entrySource.WithKind(sema.DDefaultAccessorGetter)
		getterType := b.copyTypeRef(b.typeLoc(returnType), 0, false)
		property.Getter = b.defaultGetter(getterSource, getterType, modifiers.With(hir.ModPublic), nil)
		if isVar {
			setterSource := entrySource.WithKind(sema.DDefaultAccessorSetter)
			setterType := b.copyTypeRef(b.typeLoc(returnType), 0, false)
			property.Setter = b.defaultSetter(setterSource, setterType, 0, modifiers.With(hir.ModPublic), nil, nil)
		}
	}
	b.setDecl(declId, hir.Decl{Source: entrySource, Name: name, Modifiers: modifiers, Annotations: annotations, Kind: property})
	return declId
}

// binaryName is toBinaryName() (OperatorConventions.BINARY_OPERATION_NAMES).
func binaryName(kind syntax.Kind) (sema.Name, bool) {
	switch kind {
	case syntax.MUL:
		return nTimes, true
	case syntax.PLUS:
		return nPlus, true
	case syntax.MINUS:
		return nMinus, true
	case syntax.DIV:
		return nDiv, true
	case syntax.PERC:
		return nRem, true
	case syntax.RANGE:
		return nRangeTo, true
	case syntax.RANGE_UNTIL:
		return nRangeUntil, true
	}
	return 0, false
}
