package body

// FirExpressionsResolveTransformer.kt, continued: blocks, operators, assignments, callable
// references, class literals, annotation calls.

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// transformBlockInCurrentScope is transformBlockInCurrentScope.
func (b *Transformer) transformBlockInCurrentScope(id sema.ExprId, mode calls.Mode) {
	br := b.Xref(id)
	b.DFA.EnterBlock(b.DfaHost(), br)
	b.TransformAnnotationsOf(id)
	statements := b.Kind(id).(*hir.Block).Statements
	n := len(statements)
	out := make([]hir.Stmt, n)
	for i, s := range statements {
		m := calls.ContextIndependent
		if i+1 == n {
			m = mode
			if m.Kind == calls.ModeWithExpected {
				m.LastStatementInBlock = true
			}
		}
		out[i] = b.TransformStmt(s, m)
	}
	b.Kind(id).(*hir.Block).Statements = out
	if mode.Kind == calls.ModeWithExpected && b.isUnitOrFlexibleUnit(mode.Type) {
		// Unit-coercion
		b.SetTy(id, mode.Type)
		b.UnitCoercedBlocks[id] = struct{}{}
	} else {
		// writeResultType: the type of the last expression, Unit otherwise.
		t := b.Builtin().Unit
		if n > 0 && !out[n-1].IsDecl && b.IsFirExpression(out[n-1].Expr) {
			t = b.ResolvedTypeOf(out[n-1].Expr)
		}
		b.SetTy(id, t)
	}
	b.DFA.ExitBlock(b.DfaHost(), br)
}

// IsFirExpression: the node is a FirExpression (variable assignments and loops are statements).
func (b *Transformer) IsFirExpression(e sema.ExprId) bool {
	switch b.Kind(e).(type) {
	case *hir.Assignment, *hir.While, *hir.DoWhile:
		return false
	}
	return true
}

func (b *Transformer) isUnitOrFlexibleUnit(t sema.TypeId) bool {
	lower := t.LowerBoundIfFlexible()
	return lower.Kind() == sema.KClass && !lower.IsMarkedNullable() && lower.ClassId() == sema.StandardClassIDs().Unit
}

// transformComparisonExpression is transformComparisonExpression.
func (b *Transformer) transformComparisonExpression(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	c := b.TransformExpr(b.Kind(id).(*hir.Comparison).CompareToCall, calls.ContextIndependent)
	b.Kind(id).(*hir.Comparison).CompareToCall = c
	b.SetTy(id, b.Builtin().Boolean)
	b.DFA.ExitComparisonExpressionCall(b.DfaHost(), b.Xref(id))
	return id
}

// transformEqualityOperatorCall is transformEqualityOperatorCall.
func (b *Transformer) transformEqualityOperatorCall(id sema.ExprId, mode calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.Equality)
	left, right, op := k.Left, k.Right, k.Op
	b.DFA.EnterEqualityOperatorCall()
	l := b.TransformExpr(left, calls.ContextIndependent)
	b.DFA.ExitEqualityOperatorLhs()
	// resolutionModeForEqualityOperatorRhs
	lhsType := b.ResolvedTypeOf(l)
	dependentRhs := b.Supports(ts.ResolveEqualsRhsInDependentContextWithCompletion)
	var rhsMode calls.Mode
	if dependentRhs {
		rhsMode = calls.Mode{Kind: calls.ModeContextDependent, HintForContextSensitiveResolution: lhsType}
	} else {
		rhsMode = calls.WithExpectedType(b.Builtin().NullableAny)
		rhsMode.HintForContextSensitiveResolution = lhsType
	}
	r := b.TransformExpr(right, rhsMode)
	b.TransformAnnotationsOf(id)
	k = b.Kind(id).(*hir.Equality)
	k.Left, k.Right = l, r
	b.SetTy(id, b.Builtin().Boolean)
	if dependentRhs && !b.hasProperTypeForEqualityOperatorCallArgument(r) {
		b.GenerateCalleeForEqualityOperatorCall(id, mode)
		b.CompleteCall(id, mode, false)
	}
	b.DFA.ExitEqualityOperatorCall(b.DfaHost(), b.Xref(id), op, b.Xref(l), b.Xref(r), mode.ForceFullCompletion())
	return id
}

func (b *Transformer) hasProperTypeForEqualityOperatorCallArgument(id sema.ExprId) bool {
	t := b.Ty(id)
	if t == 0 {
		return false
	}
	return !ts.Contains(t, func(x sema.TypeId) bool {
		k := x.Kind()
		return k == sema.KTypeVariable || k == sema.KError || k == sema.KIntegerLiteral
	})
}

// transformTypeOperatorCall is transformTypeOperatorCall.
func (b *Transformer) transformTypeOperatorCall(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.TypeOperatorCall)
	op, argument, typeRef := k.Op, k.Argument, k.TypeRef
	var conversion sema.TypeId
	var hasConversion bool
	if op == hir.OpIs || op == hir.OpNotIs {
		conversion, hasConversion = b.ResolveTypeRefOfIsOperator(typeRef)
	} else {
		conversion, hasConversion = b.ResolveTypeRefInBodyWithBareTypes(typeRef)
	}
	hasConversion = hasConversion && conversion != 0
	// transformTypeOperatorCallChildren.
	argMode := calls.ContextIndependent
	if op == hir.OpAs || op == hir.OpSafeAs {
		isCall := false
		switch a := b.Kind(argument).(type) {
		case *hir.Call:
			isCall = true
		case *hir.SafeCall:
			_, isCall = b.Kind(a.Selector).(*hir.Call)
		}
		expectedOk := false
		if hasConversion {
			expectedOk = conversion.Kind() != sema.KClass || len(conversion.TypeArguments()) > 0
			if !expectedOk {
				if c := conversion.ClassId(); c != 0 {
					if s, ok := b.R.ClassLike(b.Session, c); ok && len(s.Data().TypeParameters) == 0 {
						expectedOk = true
					}
				}
			}
		}
		if isCall && expectedOk {
			t := conversion
			if op == hir.OpSafeAs {
				t = b.TC.WithNullability(t, true)
			}
			argMode = calls.Mode{Kind: calls.ModeWithExpected, Type: t, ExpectedTypeSource: b.Arena.TypeRef(typeRef).Source, FromCast: true, ForceFullCompletion_: true}
		}
	}
	b.TransformAnnotationsOf(id)
	a := b.TransformExpr(argument, argMode)
	b.Kind(id).(*hir.TypeOperatorCall).Argument = a
	if hasConversion {
		conversion = b.withTypeArgumentsForBareType(conversion, a, typeRef)
	} else {
		conversion = errorTypeOf("no conversion type")
	}
	b.Arena.TypeRef(typeRef).Ty = conversion
	var t sema.TypeId
	switch op {
	case hir.OpIs, hir.OpNotIs:
		t = b.Builtin().Boolean
	case hir.OpAs:
		t = conversion
	default:
		t = b.TC.WithNullability(conversion, true)
	}
	b.SetTy(id, t)
	b.DFA.ExitTypeOperatorCall(b.DfaHost(), b.Xref(id), op, b.Xref(a), conversion)
	return id
}

// renderStarProjectedClass is FirDiagnosticRenderers.STAR_PROJECTED_CLASS: the relative class name
// with a star for each type parameter after the class that declares it (Outer<*>.Inner).
func (b *Transformer) renderStarProjectedClass(class sema.ClassSymbol) string {
	chain := []sema.ClassSymbol{class}
	for {
		o, ok := chain[len(chain)-1].ClassId().Outer()
		if !ok {
			break
		}
		outer, ok := b.R.ClassLike(b.Session, o)
		if !ok {
			break
		}
		chain = append(chain, outer)
	}
	var sb strings.Builder
	for i := len(chain) - 1; i >= 0; i-- {
		c := chain[i]
		if sb.Len() > 0 {
			sb.WriteByte('.')
		}
		sb.WriteString(c.ClassId().ShortName().String())
		if own := b.R.OwnTypeParameterCount(c); own > 0 {
			sb.WriteByte('<')
			for j := 0; j < own; j++ {
				if j > 0 {
					sb.WriteString(", ")
				}
				sb.WriteByte('*')
			}
			sb.WriteByte('>')
		}
	}
	return sb.String()
}

func (b *Transformer) noTypeArgumentsOnRhs(typeRef sema.TypeRefId, expected int, class sema.ClassSymbol) sema.TypeId {
	d := ConeDiagnostic{Kind: ConeNoTypeArgumentsOnRhs, Expected: expected, Reason: b.renderStarProjectedClass(class)}
	t := b.ErrorType(&d)
	b.BodyTypeRefErrors = append(b.BodyTypeRefErrors, TypeRefError{typeRef, b.Cone(d)})
	return t
}

// withTypeArgumentsForBareType is withTypeArgumentsForBareType.
func (b *Transformer) withTypeArgumentsForBareType(t sema.TypeId, argument sema.ExprId, typeRef sema.TypeRefId) sema.TypeId {
	expanded := b.FullyExpandedType(t)
	if expanded.Kind() != sema.KClass || len(expanded.TypeArguments()) > 0 {
		return t
	}
	class, ok := b.R.ClassLike(b.Session, expanded.ClassId())
	if !ok {
		return t
	}
	// Local inner classes do not list the type parameters they capture from their outer classes
	// here; upstream they do, and a bare type cannot infer them.
	if len(class.Data().TypeParameters) == 0 {
		captured := 0
		inner := class
		for b.R.IsInner(inner) {
			o, ok := inner.ClassId().Outer()
			if !ok {
				break
			}
			outer, ok := b.R.ClassLike(b.Session, o)
			if !ok {
				break
			}
			captured += b.R.OwnTypeParameterCount(outer)
			inner = outer
		}
		if captured == 0 || !class.ClassId().IsLocal() {
			return t
		}
		// The arguments come from a left operand of (a subclass of) the class itself.
		var originalClasses []sema.ClassSymbol
		original := b.ResolvedTypeOf(b.UnwrapExpression(argument))
		b.collectSymbolsForType(original, &originalClasses)
		if original.IsError() {
			return t
		}
		for _, c := range originalClasses {
			if b.isSubclassOf(c, class) {
				return t
			}
		}
		return b.noTypeArgumentsOnRhs(typeRef, captured, class)
	}
	original := b.ResolvedTypeOf(b.UnwrapExpression(argument))
	// inferenceSession.getAndSemiFixCurrentResultIfTypeVariable(originalType) ?: originalType
	if b.InferenceSession != nil && b.InferenceSession.PCLA != nil {
		if fixed := b.InferenceSession.PCLA.GetAndSemiFixCurrentResultIfTypeVariable(original); fixed != 0 {
			original = fixed
		}
	}
	if n, ok := b.computeRepresentativeTypeForBareType(expanded, original); ok {
		if len(n.TypeArguments()) == 0 {
			return t
		}
		return n
	}
	// A local class whose type parameters are all captured from enclosing functions (not its own
	// nor those of its outer classes) gets its default type.
	outerClasses := []sema.ClassSymbol{class}
	for o, ok := class.ClassId().Outer(); ok && o.IsLocal(); {
		oc, found := b.R.ClassLike(b.Session, o)
		if !found {
			break
		}
		outerClasses = append(outerClasses, oc)
		o, ok = oc.ClassId().Outer()
	}
	capturesOnlyFunctionParameters := true
	for _, p := range class.Data().TypeParameters {
		if owner, ok := p.Data().Owner.Get(); ok && owner.Kind == sema.OwnerClass {
			for _, c := range outerClasses {
				if c == owner.Class {
					capturesOnlyFunctionParameters = false
				}
			}
		}
	}
	if class.Data().Origin.Kind == sema.OriginLocal && capturesOnlyFunctionParameters {
		return memberscope.DefaultType(class)
	}
	return b.noTypeArgumentsOnRhs(typeRef, len(class.Data().TypeParameters), class)
}

// transformCheckNotNullCall is transformCheckNotNullCall.
func (b *Transformer) transformCheckNotNullCall(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if b.hasResolvedType(id) {
		return id
	}
	b.DFA.EnterCheckNotNullCall()
	b.TransformAnnotationsOf(id)
	a := b.TransformExpr(b.Kind(id).(*hir.CheckNotNull).Argument, calls.ContextDependent)
	b.Kind(id).(*hir.CheckNotNull).Argument = a
	b.GenerateCalleeForCheckNotNullCall(id, mode)
	b.CompleteCall(id, mode, false)
	if mode.ForceFullCompletion() {
		b.analyzeRemainingLambdaArguments(id)
	}
	b.DFA.ExitCheckNotNullCall(b.DfaHost(), b.Xref(id), b.Xref(a), mode.ForceFullCompletion())
	return id
}

// transformBooleanOperatorExpression is transformBooleanOperatorExpression.
func (b *Transformer) transformBooleanOperatorExpression(id sema.ExprId, _ calls.Mode) sema.ExprId {
	boolean := b.Builtin().Boolean
	k := b.Kind(id).(*hir.BooleanOperator)
	left, right, isAnd := k.Left, k.Right, k.IsAnd
	br := b.Xref(id)
	b.DFA.EnterBooleanOperatorExpression(b.DfaHost(), br, isAnd)
	l := b.TransformExpr(left, calls.WithExpectedType(boolean))
	lr := b.Xref(l)
	lv, lk := b.booleanLiteralValue(l)
	b.DFA.ExitLeftBooleanOperatorExpressionArgument(b.DfaHost(), br, isAnd, lr, lv, lk)
	r := b.TransformExpr(right, calls.WithExpectedType(boolean))
	rv, rk := b.booleanLiteralValue(r)
	b.DFA.ExitBooleanOperatorExpression(b.DfaHost(), br, isAnd, lr, b.Xref(r), lv, lk, rv, rk)
	k = b.Kind(id).(*hir.BooleanOperator)
	k.Left, k.Right = l, r
	b.TransformAnnotationsOf(id)
	b.SetTy(id, boolean)
	return id
}

// booleanLiteralValue is booleanLiteralValue of an operand (known false: not a literal).
func (b *Transformer) booleanLiteralValue(e sema.ExprId) (value, known bool) {
	if l, ok := b.Kind(e).(*hir.Literal); ok && l.Value.Kind == hir.ValBool {
		return l.Value.I != 0, true
	}
	return false, false
}

// transformVariableAssignment is transformVariableAssignment.
func (b *Transformer) transformVariableAssignment(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.Assignment)
	lvalue, rvalue := k.LValue, k.RValue
	l := b.transformLValue(lvalue)
	expected := b.ResolvedTypeOf(l)
	oldRhs := b.Ctx.IsInsideAssignmentRhs
	b.Ctx.IsInsideAssignmentRhs = true
	r := b.TransformExpr(rvalue, calls.WithExpectedType(expected))
	b.Ctx.IsInsideAssignmentRhs = oldRhs
	k = b.Kind(id).(*hir.Assignment)
	k.LValue, k.RValue = l, r
	// inferenceSession.addSubtypeConstraintIfCompatible(rValue.resolvedType, lValue.resolvedType, variableAssignment)
	if b.InferenceSession != nil && b.InferenceSession.PCLA != nil {
		b.InferenceSession.PCLA.AddSubtypeConstraintIfCompatible(b.ResolvedTypeOf(r), b.ResolvedTypeOf(l))
	}
	property := b.VariableSymbolOf(b.UnwrapExpression(l))
	b.DFA.ExitVariableAssignment(b.DfaHost(), b.Xref(id), b.Xref(l), b.Xref(r), dfa.CallableSym(property), property != 0)
	return id
}

// transformLValue is transformLValue(transformer, ResolutionMode.AssignmentLValue(variableAssignment)).
func (b *Transformer) transformLValue(lvalue sema.ExprId) sema.ExprId {
	lv := calls.Mode{Kind: calls.ModeAssignmentLValue}
	if _, ok := b.Kind(lvalue).(*hir.DesugaredAssignmentValueReference); ok {
		return b.transformDesugaredAssignmentValueReference(lvalue, lv)
	}
	return b.TransformExpr(lvalue, lv)
}

// transformDesugaredAssignmentValueReference: FirDesugaredAssignmentValueReferenceExpression has
// the type of the referenced expression.
func (b *Transformer) transformDesugaredAssignmentValueReference(id sema.ExprId, _ calls.Mode) sema.ExprId {
	expression := b.Kind(id).(*hir.DesugaredAssignmentValueReference).Expression
	if !b.hasResolvedType(expression) {
		e := b.TransformExpr(expression, calls.ContextIndependent)
		b.Kind(id).(*hir.DesugaredAssignmentValueReference).Expression = e
		expression = e
	}
	b.SetTy(id, b.ResolvedTypeOf(expression))
	return id
}

// transformCallableReferenceAccess is transformCallableReferenceAccess.
func (b *Transformer) transformCallableReferenceAccess(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if c := b.CalleeOf(id); c != nil {
		switch c.Kind {
		case hir.RefResolvedNamed:
			return id
		case hir.RefResolved:
			return b.transformPropertyReferenceOfDelegateAccessor(id, c.Name, c.Target, c.Source)
		}
	}
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.CallableReference)
	explicitReceiver, hasErrorArguments, hasQuestionMarkAtLhs := k.ExplicitReceiver, k.HasErrorArguments, k.HasQuestionMarkAtLhs
	if hasErrorArguments {
		args := k.ErrorArguments
		out := make([]sema.ExprId, len(args))
		for i, a := range args {
			out[i] = b.TransformExpr(a, calls.ContextIndependent)
		}
		b.Kind(id).(*hir.CallableReference).ErrorArguments = out
	}
	if explicitReceiver != 0 {
		lhs := b.transformAsExplicitReceiver(explicitReceiver, calls.Mode{Kind: calls.ModeReceiverResolution, ForCallableReference: true}, false)
		if hasQuestionMarkAtLhs {
			if q, ok := b.Kind(lhs).(*hir.ResolvedQualifierExpr); ok {
				q.Q.IsNullableLhsForCallableReference = true
			}
		}
		b.SetExplicitReceiver(id, lhs)
	}
	result := id
	if mode.IsContextDependent() {
		// storeCallableReferenceContext
		b.Ctx.CallableReferenceContexts[b.Xref(id)] = b.Ctx.TowerDataContext().CreateSnapshot(false)
	} else {
		result = b.ResolveCallableReferenceWithSyntheticOuterCall(id, mode.ExpectedType())
	}
	b.DFA.ExitCallableReference(b.DfaHost(), b.Xref(result))
	return result
}

// transformPropertyReferenceOfDelegateAccessor: the ::property argument of the
// getValue/setValue/provideDelegate calls of delegated property accessors (created resolved by
// the raw builder): its type is the KPropertyN type of the property
// (replacePropertyReferenceTypeInDelegateAccessors), with a star projection while the property
// type is not known yet.
func (b *Transformer) transformPropertyReferenceOfDelegateAccessor(id sema.ExprId, name sema.Name, target hir.DeclRef, source sema.Source) sema.ExprId {
	s := b.DeclRefSymbol(target)
	if s.Kind != LocalCallable {
		return id
	}
	p := s.Callable
	b.SetCallee(id, resolvedNamedRef(name, callableSym(p), hir.ResolvedReferenceKind{Kind: hir.RefCallable}, source))
	ids := sema.StandardClassIDs()
	propertyType := sema.StarProjection
	if t, ok := p.Data().ReturnType.Get(); ok {
		propertyType = sema.InvariantOf(t)
	}
	isVar := b.IsVar(p)
	var receiver sema.TypeId
	if sig := SignatureOf(p); sig != nil {
		receiver = sig.Receiver
	}
	if receiver == 0 && p.Data().DispatchClass != 0 {
		if c, ok := b.R.ClassLike(b.Session, p.Data().DispatchClass); ok {
			args := make([]sema.Projection, len(c.Data().TypeParameters))
			for i := range args {
				args[i] = sema.StarProjection
			}
			receiver = sema.ClassType(c.ClassId(), args, false)
		}
	}
	var t sema.TypeId
	switch {
	case receiver != 0 && !isVar:
		t = sema.ClassType(ids.KProperty1, []sema.Projection{sema.InvariantOf(receiver), propertyType}, false)
	case receiver != 0:
		t = sema.ClassType(ids.KMutableProperty1, []sema.Projection{sema.InvariantOf(receiver), propertyType}, false)
	case !isVar:
		t = sema.ClassType(ids.KProperty0, []sema.Projection{propertyType}, false)
	default:
		t = sema.ClassType(ids.KMutableProperty0, []sema.Projection{propertyType}, false)
	}
	b.SetTy(id, t)
	return id
}

// transformGetClassCall is transformGetClassCall.
func (b *Transformer) transformGetClassCall(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	argument := b.Kind(id).(*hir.GetClass).Argument
	dataForLhs := calls.ContextIndependent
	if l, ok := b.Kind(argument).(*hir.Literal); ok {
		dataForLhs = calls.WithExpectedType(b.LiteralKindType(l.Kind))
	}
	lhs := b.transformAsExplicitReceiver(argument, dataForLhs, true)
	b.Kind(id).(*hir.GetClass).Argument = lhs
	var typeOfExpression sema.Projection
	switch k := b.Kind(lhs).(type) {
	case *hir.ResolvedQualifierExpr:
		b.callHost().MarkQualifierNotUsedAsExpression(b.Xref(lhs))
		q := k.Q
		// lhs.typeArguments: the arguments written on the qualifier (the resolved ones the
		// qualifier carries, else the written type refs).
		var args []sema.Projection
		switch {
		case len(q.TypeArguments) > 0:
			args = append(args, q.TypeArguments...)
		case len(q.TypeArgumentRefs) > 0:
			args = make([]sema.Projection, len(q.TypeArgumentRefs))
			for i, a := range q.TypeArgumentRefs {
				written := func() sema.TypeId {
					if t := b.Arena.TypeRef(a.TypeRef).Ty; t != 0 {
						return t
					}
					return errorTypeOf("type argument")
				}
				switch a.Kind {
				case hir.ProjInvariant:
					args[i] = sema.InvariantOf(written())
				case hir.ProjIn:
					args[i] = sema.InOf(written())
				case hir.ProjOut:
					args[i] = sema.OutOf(written())
				default:
					args[i] = sema.StarProjection
				}
			}
		default:
			if q.Symbol != 0 {
				args = make([]sema.Projection, len(q.Symbol.Data().TypeParameters))
				for i := range args {
					args[i] = sema.StarProjection
				}
			}
		}
		if q.Symbol != 0 {
			t := sema.ClassType(q.Symbol.ClassId(), args, false)
			b.SetTy(lhs, t)
			typeOfExpression = sema.InvariantOf(t)
		} else {
			typeOfExpression = sema.InvariantOf(b.ResolvedTypeOf(lhs))
		}
	case *hir.ResolvedReifiedParameterReference:
		typeOfExpression = sema.InvariantOf(sema.TypeParameterType(k.Param, false))
	default:
		t := b.ResolvedTypeOf(lhs)
		if t.IsError() {
			typeOfExpression = sema.InvariantOf(t)
		} else {
			typeOfExpression = sema.OutOf(t)
		}
	}
	b.SetTy(id, sema.ClassType(sema.StandardClassIDs().KClass, []sema.Projection{typeOfExpression}, false))
	b.DFA.ExitGetClassCall(b.DfaHost(), b.Xref(id))
	return id
}

// transformAnnotationCall is transformAnnotationCall.
func (b *Transformer) transformAnnotationCall(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.AnnotationCall)
	if k.Resolved != nil {
		return id
	}
	typeRef, hasError := k.TypeRef, k.Error != nil
	ty, ok := b.ResolveTypeRefInBody(typeRef)
	if !ok || ty == 0 {
		ty = errorTypeOf("annotation type")
	}
	b.SetTy(id, ty)
	if hasError {
		return id
	}
	old := b.Ctx.IsInsideAnnotationContext
	b.Ctx.IsInsideAnnotationContext = true
	r := b.ResolveAndCompleteAnnotationCall(id, ty)
	b.Ctx.IsInsideAnnotationContext = old
	return r
}
