package body

// FirExpressionsResolveTransformer.kt, continued: delegated constructor calls, collection
// literals, anonymous objects, safe calls and the desugared operators.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// transformDelegatedConstructorCall is transformDelegatedConstructorCall.
func (b *Transformer) transformDelegatedConstructorCall(id sema.ExprId, _ calls.Mode) sema.ExprId {
	if b.ImplicitTypeOnly {
		return id
	}
	if c := b.CalleeOf(id); c != nil && (c.Kind == hir.RefResolvedNamed || c.Kind == hir.RefConeError || c.Kind == hir.RefResolvedError) {
		return id
	}
	return b.ResolveDelegatedConstructorCall(id)
}

// transformMultiDelegatedConstructorCall is transformMultiDelegatedConstructorCall.
func (b *Transformer) transformMultiDelegatedConstructorCall(id sema.ExprId, mode calls.Mode) sema.ExprId {
	cs := b.Kind(id).(*hir.MultiDelegatedConstructorCall).Calls
	out := make([]sema.ExprId, len(cs))
	for i, c := range cs {
		out[i] = b.TransformExpr(c, mode)
	}
	b.Kind(id).(*hir.MultiDelegatedConstructorCall).Calls = out
	return id
}

// useArrayLiteralResolution is useArrayLiteralResolution().
func (b *Transformer) useArrayLiteralResolution() bool {
	return !b.Supports(ts.CollectionLiterals) && !b.R.Language(b.Session).ExplicitFeatures["CollectionLiteralsBasedAnnotationResolution"]
}

// transformCollectionLiteralInAnnotation is transformCollectionLiteralInAnnotation,
// forCollectionLiteralInAnnotationResolution branch (the default value of an annotation
// constructor parameter or an argument of an annotation call): the elements are resolved with
// the element type of the expected array type, then the literal as a call of the arrayOf
// function of the expected type whose arguments they are.
func (b *Transformer) transformCollectionLiteralInAnnotation(id sema.ExprId, elements []sema.ExprId, expected sema.TypeId, mode calls.Mode) sema.ExprId {
	elementMode := calls.ContextDependent
	if e, ok := b.arrayElementType(expected); ok {
		elementMode = calls.WithExpectedType(e)
	}
	out := make([]sema.ExprId, len(elements))
	for i, e := range elements {
		out[i] = b.TransformExpr(e, elementMode)
	}
	b.Kind(id).(*hir.CollectionLiteral).Elements = out
	b.GenerateSyntheticArrayOfCall(id, out, expected, mode)
	return b.CompleteCall(id, mode, false)
}

// transformCollectionLiteral is transformCollectionLiteral (collection literals are only allowed
// in annotations: the array literal is resolved as arrayOf(...) of the expected array type).
func (b *Transformer) transformCollectionLiteral(id sema.ExprId, mode calls.Mode) sema.ExprId {
	elements := append([]sema.ExprId(nil), b.Kind(id).(*hir.CollectionLiteral).Elements...)
	expected := mode.ExpectedType()
	// useArrayLiteralResolution(); the collection literal resolution of the two features is not
	// ported (approximated below).
	if mode.Kind == calls.ModeWithExpected && expected != 0 && mode.ArrayLiteralPosition != calls.NoArrayLiteralPosition && b.useArrayLiteralResolution() {
		return b.transformCollectionLiteralInAnnotation(id, elements, expected, mode)
	}
	elementMode := calls.ContextDependent
	if expected != 0 {
		if e, ok := b.arrayElementType(expected); ok {
			elementMode = calls.WithExpectedType(e)
		}
	}
	// With an expected element type the elements are resolved on their own, lambdas included:
	// no call-arguments bracket, nothing is postponed. In dependent mode they are resolved like
	// the arguments of a call (enterCallArguments(collectionLiteral)) and completed with the
	// collection literal (it is not resolved as an arrayOf call).
	dependent := elementMode.Kind == calls.ModeContextDependent
	cr := b.Xref(id)
	if dependent {
		var lambdas []dfa.DeclKey
		for _, e := range elements {
			if f, ok := b.Kind(e).(*hir.AnonymousFunctionExpr); ok {
				lambdas = append(lambdas, b.Dkey(f.Decl))
			}
		}
		b.DFA.EnterCallArguments(b.DfaHost(), cr, true, lambdas)
	}
	out := make([]sema.ExprId, len(elements))
	for i, e := range elements {
		out[i] = b.TransformExpr(e, elementMode)
	}
	if dependent {
		b.DFA.ExitCallArguments(b.DfaHost())
		b.DFA.EnterFunctionCall(b.DfaHost(), cr)
	}
	for _, e := range out {
		e = b.CompleteCall(e, calls.ContextIndependent, false)
		b.analyzeRemainingLambdaArguments(e)
	}
	if dependent {
		b.DFA.ExitFunctionCall(b.DfaHost(), cr, true, true)
	}
	b.Kind(id).(*hir.CollectionLiteral).Elements = out
	var t sema.TypeId
	if expected != 0 {
		if _, ok := b.arrayElementType(expected); ok {
			t = expected
		}
	}
	if t == 0 {
		for _, e := range out {
			b.approximateIntegerLiteralAndOperator(e, 0)
		}
		element := b.Builtin().Any
		if len(out) > 0 {
			types := make([]sema.TypeId, len(out))
			improper := false
			for i, e := range out {
				types[i] = b.ResolvedTypeOf(e)
				if ts.Contains(types[i], func(x sema.TypeId) bool {
					k := x.Kind()
					return x.IsError() || k == sema.KTypeVariable || k == sema.KStub || k == sema.KIntegerLiteral
				}) {
					improper = true
				}
			}
			if improper {
				element = errorTypeOf("collection literal element")
			} else {
				element = ts.CommonSuperType(b.TC, types)
			}
		}
		t = sema.ClassType(sema.StandardClassIDs().Array, []sema.Projection{sema.InvariantOf(element)}, false)
	}
	b.SetTy(id, t)
	return id
}

// transformWrappedDelegateExpression is transformWrappedDelegateExpression outside a property
// (resolves the expression).
func (b *Transformer) transformWrappedDelegateExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	e := b.TransformExpr(b.Kind(id).(*hir.WrappedDelegate).Expression, mode)
	b.Kind(id).(*hir.WrappedDelegate).Expression = e
	b.SetTy(id, b.ResolvedTypeOf(e))
	return id
}

// transformAnonymousObjectExpression is transformAnonymousObjectExpression.
func (b *Transformer) transformAnonymousObjectExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	decl := b.Kind(id).(*hir.AnonymousObjectExpr).Decl
	// anonymousObject.transformAnnotations.
	b.TransformAnnotationsOf(id)
	class := b.transformAnonymousObject(decl, mode)
	if !b.hasResolvedType(id) {
		b.SetTy(id, memberscope.DefaultType(class))
	}
	b.DFA.ExitAnonymousObjectExpression(b.DfaHost(), b.Xref(id), b.Dkey(decl))
	return id
}

// transformSafeCallExpression is transformSafeCallExpression.
func (b *Transformer) transformSafeCallExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	old := b.ContainingSafeCallExpression
	b.ContainingSafeCallExpression = id
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.SafeCall)
	receiver, subject, selector, kind := k.Receiver, k.Subject, k.Selector, k.Kind
	r := b.TransformExpr(receiver, calls.ReceiverResolution)
	b.approximateIntegerLiteralAndOperator(r, 0)
	b.Kind(id).(*hir.SafeCall).Receiver = r
	// checkedSubjectRef.value.propagateTypeFromOriginalReceiver(receiver)
	if s, ok := b.Kind(subject).(*hir.CheckedSafeCallSubject); ok {
		s.OriginalReceiver = r
	}
	sr := b.Xref(id)
	b.DFA.EnterSafeCallAfterNullCheck(b.DfaHost(), sr, b.Xref(r), kind)
	// K2's propagateTypeFromOriginalReceiver keeps member resolution on the type before a stable
	// smart cast intersected it with Nothing?. Otherwise bottom is compatible with unrelated
	// extension receivers as well.
	var receiverType sema.TypeId
	if sc, ok := b.Kind(r).(*hir.SmartCast); ok && sc.SmartcastTypeWithoutNullableNothing != 0 && sc.Stability == hir.StableValue {
		receiverType = sc.SmartcastTypeWithoutNullableNothing
	} else {
		receiverType = b.ResolvedTypeOf(r)
	}
	receiverType = b.TC.FullyExpandedType(receiverType)
	b.SetTy(subject, b.TC.MakeDefinitelyNotNullOrNotNull(receiverType, false))
	s := b.TransformExpr(selector, mode)
	b.Kind(id).(*hir.SafeCall).Selector = s
	b.propagateTypeFromQualifiedAccessAfterNullCheck(id)
	b.DFA.ExitSafeCall(b.DfaHost(), sr, kind)
	b.ContainingSafeCallExpression = old
	return id
}

// propagateTypeFromQualifiedAccessAfterNullCheck is propagateTypeFromQualifiedAccessAfterNullCheck:
// the type of a safe call from its selector.
func (b *Transformer) propagateTypeFromQualifiedAccessAfterNullCheck(id sema.ExprId) {
	s := b.Kind(id).(*hir.SafeCall).Selector
	t := b.Ty(s)
	_, statementLike := b.Kind(s).(*hir.Assignment)
	if t == 0 || statementLike {
		// A statement selector (a?.b = c): the safe call has type Unit.
		t = b.Builtin().Unit
	} else {
		t = b.TC.WithNullability(t, true)
	}
	b.SetTy(id, t)
}

func (b *Transformer) singleLambdaKey(e sema.ExprId) []dfa.DeclKey {
	if f, ok := b.Kind(e).(*hir.AnonymousFunctionExpr); ok {
		return []dfa.DeclKey{b.Dkey(f.Decl)}
	}
	return nil
}

// chooseCompleted completes a chosen option of an augmented assignment in independent mode.
func (b *Transformer) chooseCompleted(call sema.ExprId, mode calls.Mode) sema.ExprId {
	r := b.Xref(call)
	b.DFA.EnterFunctionCall(b.DfaHost(), r)
	completed := b.CompleteCall(call, mode, false)
	b.analyzeRemainingLambdaArguments(completed)
	b.DFA.ExitFunctionCall(b.DfaHost(), r, true, true)
	return completed
}

// transformAugmentedAssignment is transformAugmentedAssignment.
func (b *Transformer) transformAugmentedAssignment(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.AugmentedAssignment)
	op, lhs, rhs := k.Op, k.Lhs, k.Rhs
	source := b.E(id).Source
	fake := source.WithKind(augmentedSourceKind(op))
	// enterCallArguments(augmentedAssignment, listOf(rightArgument))
	b.DFA.EnterCallArguments(b.DfaHost(), b.Xref(id), false, b.singleLambdaKey(rhs))
	left := b.transformAsExplicitReceiver(lhs, calls.ReceiverResolution, false)
	right := b.TransformExpr(rhs, calls.ContextDependent)
	b.DFA.ExitCallArguments(b.DfaHost())
	// The source of the operation reference (toReference(session)?.source) is none.
	referenceSource := sema.SourceNone
	// x.plusAssign(y)
	assignCall := b.buildOperatorCall(assignOperatorName(op), fake, referenceSource, left, []sema.ExprId{right})
	b.copyExprAnnotations(id, assignCall)
	resolvedAssign := b.transformFunctionCallInternal(assignCall, calls.ContextDependent, CallOptionForAugmentedAssignment)
	assignOk, _ := b.CandidateIsSuccessful(resolvedAssign)
	// x = x + y
	simpleCall := b.buildOperatorCall(simpleOperatorName(op), fake, referenceSource, left, []sema.ExprId{right})
	b.copyExprAnnotations(id, simpleCall)
	resolvedOperator := b.transformFunctionCallInternal(simpleCall, calls.ContextDependent, CallOptionForAugmentedAssignment)
	operatorOk, _ := b.CandidateIsSuccessful(resolvedOperator)
	operatorReturnTypeMatches := operatorOk && b.CandidateReturnTypeIsSubtypeOf(resolvedOperator, b.ResolvedTypeOf(left))
	lhsVariable := b.VariableSymbolOf(left)
	lhsIsVar := lhsVariable != 0 && b.IsVar(lhsVariable)
	chooseAssign := func() sema.ExprId { return b.chooseCompleted(resolvedAssign, calls.ContextIndependent) }
	switch {
	case assignOk && !lhsIsVar:
		return chooseAssign()
	case !assignOk && !operatorOk:
		switch {
		case !b.CandidateIsUnresolvedName(resolvedAssign):
			return chooseAssign()
		case !b.CandidateIsUnresolvedName(resolvedOperator):
			return b.chooseOperator(id, resolvedOperator, left, lhsVariable, source, op)
		}
		return chooseAssign()
	case !assignOk && operatorOk:
		return b.chooseOperator(id, resolvedOperator, left, lhsVariable, source, op)
	case assignOk && !operatorOk:
		return chooseAssign()
	}
	if b.ResolvedTypeOf(left).Kind() == sema.KDynamic || !operatorReturnTypeMatches {
		return chooseAssign()
	}
	// reportAmbiguity
	r := chooseAssign()
	b.ReportOperatorAmbiguity(r, source, resolvedOperator)
	return r
}

// chooseOperator is chooseOperator of transformAugmentedAssignment.
func (b *Transformer) chooseOperator(id, resolvedOperator, left sema.ExprId, lhsVariable sema.CallableSymbol, source sema.Source, op hir.AugmentedOperator) sema.ExprId {
	mode := calls.ContextIndependent
	if lhsVariable != 0 {
		mode = calls.WithExpectedType(b.ReturnTypeOf(lhsVariable))
	}
	completed := b.chooseCompleted(resolvedOperator, mode)
	kind := augmentedSourceKind(op)
	unwrappedLeft := b.UnwrapSmartcastExpression(left)
	leftSource := b.E(left).Source
	lvSource := leftSource.WithKind(kind)
	if leftSource.Src.IsNone() {
		lvSource = source.WithKind(sema.DDesugaredAssignmentLValueSourceIsNull)
	}
	lvalue := b.Alloc(lvSource, &hir.DesugaredAssignmentValueReference{Expression: unwrappedLeft}, 0)
	assignment := b.Alloc(source.WithKind(kind), &hir.Assignment{LValue: lvalue, RValue: completed}, 0)
	b.copyExprAnnotations(id, assignment)
	stmt := assignment
	if tmp := b.GenerateExplicitReceiverTemporaryVariable(unwrappedLeft, leftSource.WithKind(kind)); tmp != 0 {
		stmt = b.Alloc(source.WithKind(kind), &hir.Block{Statements: []hir.Stmt{hir.DeclStmt(tmp), hir.ExprStmt(assignment)}}, 0)
		b.copyExprAnnotations(id, stmt)
	}
	return b.TransformExpr(stmt, calls.ContextIndependent)
}

// copyExprAnnotations is annotations += from.annotations on a node built from from.
func (b *Transformer) copyExprAnnotations(from, to sema.ExprId) {
	if a, ok := b.Arena.ExprAnnotations[from]; ok {
		b.Arena.ExprAnnotations[to] = a
	}
}

// buildOperatorCall is GeneratorOfPlusAssignCalls.createFunctionCall (the caller copies the
// annotations).
func (b *Transformer) buildOperatorCall(name sema.Name, source, referenceSource sema.Source, receiver sema.ExprId, arguments []sema.ExprId) sema.ExprId {
	calleeSource := referenceSource
	if referenceSource.Src.IsNone() {
		calleeSource = source
	}
	args := make([]hir.Argument, len(arguments))
	for i, e := range arguments {
		args[i] = hir.Argument{Source: b.E(e).Source, Kind: hir.ArgPositional, Expr: e}
	}
	return b.Alloc(source, &hir.Call{Callee: hir.Reference{Kind: hir.RefNamed, Name: name, HasName: true, Source: calleeSource},
		ExplicitReceiver: receiver, Arguments: args, Origin: hir.OriginOperator}, 0)
}

// transformIncrementDecrementExpression is transformIncrementDecrementExpression.
func (b *Transformer) transformIncrementDecrementExpression(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.IncrementDecrement)
	isPrefix, operationName, expression, operationSource := k.IsPrefix, k.OperationName, k.Expression, k.OperationSource
	isInc := operationName.String() == "inc"
	kind := func(element sema.IncDecElement) sema.Desugaring { return sema.IncDec(isPrefix, isInc, element) }
	b.TransformAnnotationsOf(id)
	expression = b.TransformExpr(expression, calls.ContextIndependent)
	switch b.Kind(expression).(type) {
	case *hir.QualifiedAccess, *hir.Call:
		e := b.E(expression)
		e.Source = e.Source.WithKind(kind(sema.IncDecPrimaryReceiver))
	}
	source := b.E(id).Source
	desugaredSource := source.WithKind(kind(sema.IncDecDesugaredExpression))
	receiverVariableSource := source.WithKind(kind(sema.IncDecReceiverVariable))
	unaryVariableSource := source.WithKind(kind(sema.IncDecUnaryVariable))
	inner := expression
	if e, ok := b.Kind(expression).(*hir.ErrorExpr); ok && e.Expression != 0 {
		inner = e.Expression
	}
	lvalueSource := b.E(inner).Source.WithKind(kind(sema.IncDecDesugaredExpression))
	if b.E(inner).Source.Src.IsNone() {
		lvalueSource = desugaredSource.WithKind(sema.DDesugaredAssignmentLValueSourceIsNull)
	}
	var statements []hir.Stmt
	if tmp := b.GenerateExplicitReceiverTemporaryVariable(expression, receiverVariableSource); tmp != 0 {
		statements = append(statements, hir.DeclStmt(tmp))
	}
	unwrapped := b.UnwrapSmartcastExpression(expression)
	buildCall := func(receiver sema.ExprId) sema.ExprId {
		callee := hir.Reference{Kind: hir.RefNamed, Name: operationName, HasName: true, Source: operationSource.WithKind(kind(sema.IncDecDesugaredExpression))}
		call := b.Alloc(operationSource, &hir.Call{Callee: callee, ExplicitReceiver: receiver, Origin: hir.OriginOperator}, 0)
		return b.TransformExpr(call, calls.ContextIndependent)
	}
	buildAssignment := func(rvalue sema.ExprId) sema.ExprId {
		lvalue := b.Alloc(lvalueSource, &hir.DesugaredAssignmentValueReference{Expression: unwrapped}, 0)
		a := b.Alloc(desugaredSource, &hir.Assignment{LValue: lvalue, RValue: rvalue}, 0)
		return b.TransformExpr(a, calls.ContextIndependent)
	}
	if isPrefix {
		statements = append(statements, hir.ExprStmt(buildAssignment(buildCall(expression))))
		value := b.Alloc(lvalueSource, &hir.DesugaredAssignmentValueReference{Expression: unwrapped}, 0)
		value = b.transformDesugaredAssignmentValueReference(value, calls.ContextIndependent)
		statements = append(statements, hir.ExprStmt(b.TransformExpressionUsingSmartcastInfo(value)))
	} else {
		unary := b.GenerateTemporaryVariable(sema.NewName("<unary>"), expression, b.ResolvedTypeOf(expression), unaryVariableSource)
		statements = append(statements, hir.DeclStmt(unary))
		access := b.TransformExpressionUsingSmartcastInfo(b.TemporaryVariableAccess(unary, unaryVariableSource))
		statements = append(statements, hir.ExprStmt(buildAssignment(buildCall(access))))
		access = b.TransformExpressionUsingSmartcastInfo(b.TemporaryVariableAccess(unary, unaryVariableSource))
		statements = append(statements, hir.ExprStmt(access))
	}
	lastType := b.Builtin().Unit
	if last := statements[len(statements)-1]; !last.IsDecl {
		lastType = b.ResolvedTypeOf(last.Expr)
	}
	annotations, hasAnnotations := b.Arena.ExprAnnotations[id]
	block := b.Alloc(desugaredSource, &hir.Block{Statements: statements}, lastType)
	if hasAnnotations {
		b.Arena.ExprAnnotations[block] = annotations
	}
	return block
}

// transformIndexedAccessAugmentedAssignment is transformIndexedAccessAugmentedAssignment
// (a[i] += b): resolved as a.get(i).plusAssign(b) or a.set(i, a.get(i).plus(b)).
func (b *Transformer) transformIndexedAccessAugmentedAssignment(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.IndexedAccessAugmentedAssignment)
	op, lhsGetCall, rhs, arrayAccessSource := k.Op, k.LhsGetCall, k.Rhs, k.ArrayAccessSource
	source := b.E(id).Source
	fake := source.WithKind(augmentedSourceKind(op))
	// enterCallArguments(indexedAccessAugmentedAssignment, listOf(rhs))
	b.DFA.EnterCallArguments(b.DfaHost(), b.Xref(id), false, b.singleLambdaKey(rhs))
	// The get call: receiver and index arguments are resolved once.
	receiver := b.ExplicitReceiverOf(lhsGetCall)
	if receiver == 0 {
		panic("body: indexed access without receiver")
	}
	receiver = b.transformAsExplicitReceiver(receiver, calls.ReceiverResolution, false)
	b.SetExplicitReceiver(lhsGetCall, receiver)
	b.transformCallArguments(lhsGetCall, calls.ContextDependent)
	getCall := b.transformFunctionCallInternal(lhsGetCall, calls.ContextDependent, CallOptionForAugmentedAssignment)
	// lhsGetCall.transformSingle(transformer, ContextIndependent): not the mode of a receiver, so
	// inside a PCLA lambda a type variable it returns is not semi-fixed and the operator calls
	// on it are BUILDER_INFERENCE_STUB_RECEIVER (this[0] += "K" in buildList).
	getCall = b.CompleteCall(getCall, calls.ContextIndependent, false)
	right := b.TransformExpr(rhs, calls.ContextDependent)
	b.DFA.ExitCallArguments(b.DfaHost())
	// a.get(b).plusAssign(c)
	assignCall := b.buildOperatorCall(assignOperatorName(op), fake, sema.SourceNone, getCall, []sema.ExprId{right})
	b.copyExprAnnotations(id, assignCall)
	resolvedAssign := b.transformFunctionCallInternal(assignCall, calls.ContextDependent, CallOptionForAugmentedAssignment)
	assignOk, _ := b.CandidateIsSuccessful(resolvedAssign)
	chooseAssign := func() sema.ExprId { return b.chooseCompleted(resolvedAssign, calls.ContextIndependent) }
	// a.set(b, a.get(b).plus(c))
	operatorCall := b.buildOperatorCall(simpleOperatorName(op), fake, sema.SourceNone, getCall, []sema.ExprId{right})
	b.copyExprAnnotations(id, operatorCall)
	operatorCall = b.transformFunctionCallInternal(operatorCall, calls.ContextDependent, CallOptionForAugmentedAssignment)
	operatorOk, _ := b.CandidateIsSuccessful(operatorCall)
	// If plus is already inapplicable, set is not tried.
	if assignOk && !operatorOk {
		return chooseAssign()
	}
	indexArgs, _ := b.RawArgumentsOf(getCall)
	setArgs := make([]sema.ExprId, 0, len(indexArgs)+1)
	for _, a := range indexArgs {
		setArgs = append(setArgs, a.Expr)
	}
	setArgs = append(setArgs, operatorCall)
	setCall := b.buildOperatorCall(sema.Identifier("set"), arrayAccessSource, sema.SourceNone, receiver, setArgs)
	b.copyExprAnnotations(id, setCall)
	// resolveCandidateForAssignmentOperatorCall: context-dependent like the other options, so an
	// unchosen set is not completed (and reports nothing).
	setCall = b.transformFunctionCallInternal(setCall, calls.ContextDependent, CallOptionForAugmentedAssignment)
	setOk, _ := b.CandidateIsSuccessful(setCall)
	switch {
	case assignOk && setOk:
		r := chooseAssign()
		b.ReportOperatorAmbiguity(r, source, setCall)
		return r
	case assignOk:
		return chooseAssign()
	case setOk:
		completed := b.chooseCompleted(setCall, calls.ContextIndependent)
		return b.Alloc(source.WithKind(sema.DIndexedAssignmentCoercionBlock), &hir.Block{Statements: []hir.Stmt{hir.ExprStmt(completed)}}, b.Builtin().Unit)
	}
	// reportUnresolvedReference: ConeUnresolvedNameError(operation.operator).
	r := chooseAssign()
	b.ReportUnresolvedAugmentedOperator(r, source, augmentedOperatorToken(op))
	return r
}

// augmentedSourceKind is FirOperation.toAugmentedAssignSourceKind.
func augmentedSourceKind(op hir.AugmentedOperator) sema.Desugaring {
	switch op {
	case hir.OpPlusAssign:
		return sema.DDesugaredPlusAssign
	case hir.OpMinusAssign:
		return sema.DDesugaredMinusAssign
	case hir.OpTimesAssign:
		return sema.DDesugaredTimesAssign
	case hir.OpDivAssign:
		return sema.DDesugaredDivAssign
	}
	return sema.DDesugaredRemAssign
}

var augmentedTokens = [...]string{"+=", "-=", "*=", "/=", "%="}

// augmentedOperatorToken is FirOperation.operator of an augmented assignment.
func augmentedOperatorToken(op hir.AugmentedOperator) string { return augmentedTokens[op] }

var (
	assignOperatorNames = [...]sema.Name{sema.Identifier("plusAssign"), sema.Identifier("minusAssign"), sema.Identifier("timesAssign"), sema.Identifier("divAssign"), sema.Identifier("remAssign")}
	simpleOperatorNames = [...]sema.Name{sema.Identifier("plus"), sema.Identifier("minus"), sema.Identifier("times"), sema.Identifier("div"), sema.Identifier("rem")}
)

// assignOperatorName is FirOperationNameConventions.ASSIGNMENTS.
func assignOperatorName(op hir.AugmentedOperator) sema.Name { return assignOperatorNames[op] }

// simpleOperatorName is FirOperationNameConventions.ASSIGNMENTS_TO_SIMPLE_OPERATOR.
func simpleOperatorName(op hir.AugmentedOperator) sema.Name { return simpleOperatorNames[op] }
