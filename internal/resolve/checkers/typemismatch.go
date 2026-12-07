package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/type_mismatch.rs:
// FirInitializerTypeMismatchChecker, FirValueParameterDefaultValueTypeMismatchChecker,
// FirFunctionReturnTypeMismatchChecker, FirAssignmentTypeMismatchChecker and checkTypeMismatch,
// isSubtypeForTypeMismatch, reportReturnTypeMismatchInLambda of FirHelpers.kt (kotlinc 2.4.21).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// isSubtypeForTypeMismatch is isSubtypeForTypeMismatch.
func isSubtypeForTypeMismatch(ctx *Context, sub, sup sema.TypeId) bool {
	sub, sup = fullyExpanded(ctx, sub), fullyExpanded(ctx, sup)
	s := ts.NewTypeCheckerState(ctx.Types(), true, false, false, ts.NoHooks{})
	return ts.IsSubtypeOf(s, sub, sup)
}

func render2(a, b sema.TypeId) []string {
	r := resolver.NewTypeRenderer([]sema.TypeId{a, b})
	return []string{r.Render(a), r.Render(b)}
}

func isIncDec(s sema.Source) bool {
	return s.Kind == sema.SrcDesugared && s.D.Base() == sema.DDesugaredIncrementOrDecrement
}

func (ctx *Context) nodeKind(s sema.Source) (syntax.Kind, bool) {
	if s.Src.IsNone() || ctx.Tree == nil {
		return 0, false
	}
	return ctx.Tree.Kind(syntax.NodeID(s.Src)), true
}

// initializerTypeMismatchChecker is FirInitializerTypeMismatchChecker.
func initializerTypeMismatchChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok {
		return
	}
	// declaration.backingField?.let { checkInitializerOf(it) }: an explicit field with a type.
	if p.BackingField != 0 {
		field := d.Arena.Decl(p.BackingField)
		if bf, ok := field.Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault && bf.Initializer != nil {
			tr := d.Arena.TypeRef(bf.TypeRef)
			fieldType := tr.Ty
			if fieldType == 0 {
				if s := ctx.SymbolOf(d.Arena, p.BackingField); s.Kind == resolver.DeclCallable {
					fieldType, _ = s.Callable.Data().ReturnType.Get()
				}
			}
			if !isImplicitTypeRef(tr) && fieldType != 0 {
				if init, ok := codeRoot(ctx, d.Arena, *bf.Initializer); ok && !isErrorOrComponentCall(init) && !field.Source.Src.IsNone() {
					checkTypeMismatch(ctx, fieldType, nil, init, field.Source, true, r)
				}
			}
		}
	}
	if !d.Arena.TypeRef(p.ReturnType).Source.IsReal() || p.Initializer == nil {
		return
	}
	init, ok := codeRoot(ctx, d.Arena, *p.Initializer)
	if !ok || isErrorOrComponentCall(init) {
		return
	}
	source := d.Decl.Source
	if k, ok := ctx.nodeKind(source); !ok || k == syntax.DESTRUCTURING_DECLARATION {
		return
	}
	var propertyType sema.TypeId
	if c, ok := d.Callable(); ok {
		propertyType, _ = c.Data().ReturnType.Get()
	}
	if propertyType == 0 {
		propertyType = d.Arena.TypeRef(p.ReturnType).Ty
	}
	if propertyType == 0 {
		return
	}
	checkTypeMismatch(ctx, propertyType, nil, init, source, true, r)
}

func isErrorOrComponentCall(e ExprNode) bool {
	switch e.Expr.Kind.(type) {
	case *hir.ErrorExpr, *hir.ComponentCall:
		return true
	}
	return false
}

// valueParameterDefaultValueTypeMismatchChecker is
// FirValueParameterDefaultValueTypeMismatchChecker: the default value of a parameter is not of
// the parameter's type. The declared type comes from the owner's signature (header parameters
// have no symbol of their own).
func valueParameterDefaultValueTypeMismatchChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.ValueParameterDecl)
	if !ok || p.DefaultValue == nil {
		return
	}
	value, ok := codeRoot(ctx, d.Arena, *p.DefaultValue)
	if !ok {
		return
	}
	if _, isError := value.Expr.Kind.(*hir.ErrorExpr); isError {
		return
	}
	n := len(ctx.ContainingDeclarations)
	if n == 0 {
		return
	}
	owner := ctx.ContainingDeclarations[n-1]
	var parameters []sema.DeclId
	switch k := owner.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		parameters = k.ValueParameters
	case *hir.ConstructorDecl:
		parameters = k.ValueParameters
	case *hir.AccessorDecl:
		parameters = k.ValueParameters
	case *hir.AnonymousFunctionDecl:
		parameters = k.ValueParameters
	default:
		return
	}
	index := -1
	for i, x := range parameters {
		if x == d.Id {
			index = i
			break
		}
	}
	if index < 0 || owner.Symbol.Kind != resolver.DeclCallable {
		return
	}
	s, ok := owner.Symbol.Callable.Data().Signature.Get()
	if !ok || s == nil || index >= len(s.ValueParameters) {
		return
	}
	checkTypeMismatch(ctx, s.ValueParameters[index].Type, nil, value, d.Decl.Source, true, r)
}

// assignmentTypeMismatchChecker is FirAssignmentTypeMismatchChecker.
func assignmentTypeMismatchChecker(ctx *Context, e *ExprNode, r *Reporter) {
	a, ok := e.Expr.Kind.(*hir.Assignment)
	if !ok {
		return
	}
	rvalue := e.at(a.RValue)
	if rvalue.Expr.Source.Src.IsNone() {
		return
	}
	lType := e.Arena.Expr(a.LValue).Ty
	if lType == 0 {
		return
	}
	checkTypeMismatch(ctx, lType, e, rvalue, rvalue.Expr.Source, false, r)
}

// checkTypeMismatch is checkTypeMismatch.
func checkTypeMismatch(ctx *Context, lOriginal sema.TypeId, assignment *ExprNode, rValue ExprNode, source sema.Source, isInitializer bool, r *Reporter) {
	rType := rValue.Expr.Ty
	if rType == 0 {
		return
	}
	l, rt := lOriginal, rType
	if isIncDec(source) && !ts.IsMarkedOrFlexiblyNullable(l) && ts.IsMarkedOrFlexiblyNullable(rt) {
		l, rt = rt, l
	}
	if isSubtypeForTypeMismatch(ctx, rt, l) {
		return
	}
	// SETTER_PROJECTED_OUT: assignment to a property through a captured out/* receiver.
	if assignment != nil {
		if a, ok := assignment.Expr.Kind.(*hir.Assignment); ok {
			// FirVariableAssignment.unwrapLValue(): `a.b += c` reads a.b through a desugared
			// reference.
			lv := assignment.at(a.LValue)
			if d, ok := lv.Expr.Kind.(*hir.DesugaredAssignmentValueReference); ok {
				lv = assignment.at(d.Expression)
			}
			property := resolvedCallable(lv)
			var receiverType sema.TypeId
			if q, ok := lv.Expr.Kind.(*hir.QualifiedAccess); ok && q.Resolved != nil {
				recv := q.Resolved.ExtensionReceiver
				if recv == 0 {
					recv = q.Resolved.DispatchReceiver
				}
				if recv != 0 {
					receiverType = lv.Arena.Expr(recv).Ty
				}
			}
			if property != 0 && property.Kind() == sema.CallableProperty && receiverType != 0 && l.Kind() == sema.KCaptured {
				kind := ""
				switch l.Value().Constructor.Data().Projection.Kind {
				case sema.ProjStar:
					kind = "star"
				case sema.ProjOut:
					kind = "out"
				}
				if kind != "" {
					r.Report(assignment.Expr.Source, "SETTER_PROJECTED_OUT", renderType(receiverType), kind, property.Name().String())
					return
				}
			}
		}
	}
	if isNullLiteral(rValue) && !ts.IsMarkedOrFlexiblyNullable(l) {
		r.Report(rValue.Expr.Source, "NULL_FOR_NONNULL_TYPE", renderType(l))
		return
	}
	if isIncDec(source) || (assignment != nil && isIncDec(assignment.Expr.Source)) {
		if !ts.IsMarkedOrFlexiblyNullable(l) && ts.IsMarkedOrFlexiblyNullable(rt) {
			l, rt = rt, l
		}
		if ts.IsUnit(rt) {
			r.Report(source, "INC_DEC_SHOULD_NOT_RETURN_UNIT")
		} else {
			r.Report(source, "RESULT_TYPE_MISMATCH", render2(l, rt)...)
		}
		return
	}
	if reportReturnTypeMismatchInLambda(ctx, fullyExpanded(ctx, l), rValue, fullyExpanded(ctx, rt), r) {
		return
	}
	calleeIsForLoop := false
	switch k := rValue.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		calleeIsForLoop = calleeSourceIsForLoop(&k.Callee)
	case *hir.Call:
		calleeIsForLoop = calleeSourceIsForLoop(&k.Callee)
	}
	nodeKind, _ := ctx.nodeKind(source)
	factory := "INITIALIZER_TYPE_MISMATCH"
	switch {
	case !isInitializer:
		factory = "ASSIGNMENT_TYPE_MISMATCH"
	case nodeKind == syntax.BACKING_FIELD && !source.Src.IsNone():
		factory = "FIELD_INITIALIZER_TYPE_MISMATCH"
	case calleeIsForLoop && !ctx.Settings.CompilerBefore(2, 5, 0):
		// kotlinc before 2.5: INITIALIZER_TYPE_MISMATCH on the type of the loop parameter.
		factory = "TYPE_MISMATCH"
	}
	at := source
	if assignment != nil {
		at = assignment.Expr.Source
	}
	r.Report(at, factory, render2(l, rt)...)
}

func calleeSourceIsForLoop(r *hir.Reference) bool {
	var s sema.Source
	switch r.Kind {
	case hir.RefImplicitThis, hir.RefToSymbol:
		return false
	case hir.RefResolvedError:
		if r.ResolvedError == nil {
			return false
		}
		s = r.ResolvedError.Source
	case hir.RefBoundThis:
		if r.BoundThis == nil {
			return false
		}
		s = r.BoundThis.Source
	default:
		s = r.Source
	}
	return s.Kind == sema.SrcDesugared && s.D == sema.DDesugaredForLoop
}

func isFunctionTypeClass(t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	if _, ok := sema.FunctionTypeKindOf(t.ClassId()); ok {
		return true
	}
	return t.ClassId() == sema.StandardClassIDs().Function
}

// reportReturnTypeMismatchInLambda is reportReturnTypeMismatchInLambda: reports on the lambda's
// returned expressions instead of the whole lambda.
func reportReturnTypeMismatchInLambda(ctx *Context, l sema.TypeId, rValue ExprNode, rt sema.TypeId, r *Reporter) bool {
	lambda, ok := rValue.Expr.Kind.(*hir.AnonymousFunctionExpr)
	if !ok || !isFunctionTypeClass(l) {
		return false
	}
	largs := l.TypeArguments()
	if len(largs) == 0 {
		return false
	}
	expectedReturn, ok := largs[len(largs)-1].TypeOrNone()
	if !ok {
		return false
	}
	args := append([]sema.Projection(nil), rt.TypeArguments()...)
	if len(args) == 0 {
		return false
	}
	args[len(args)-1] = sema.Projection{Kind: sema.ProjInvariant, Type: expectedReturn}
	if !isSubtypeForTypeMismatch(ctx, ts.WithArguments(rt, args), l) {
		return false
	}
	reported := false
	for _, e := range returnedExpressions(rValue, lambda.Decl) {
		if e.Expr.Ty == 0 {
			continue
		}
		if !isSubtypeForTypeMismatch(ctx, e.Expr.Ty, expectedReturn) {
			reported = true
			r.Report(e.Expr.Source, "RETURN_TYPE_MISMATCH", render2(expectedReturn, e.Expr.Ty)...)
		}
	}
	return reported
}

// returnedExpressions is FirAnonymousFunctionSymbol.getReturnedExpressions(): results of the
// returns targeting the lambda in its body.
func returnedExpressions(lambdaExpr ExprNode, lambda sema.DeclId) []ExprNode {
	f, ok := lambdaExpr.Arena.Decl(lambda).Kind.(*hir.AnonymousFunctionDecl)
	if !ok || f.Body == nil {
		return nil
	}
	var out []ExprNode
	contains := func(id sema.ExprId) bool {
		for _, x := range out {
			if x.Id == id {
				return true
			}
		}
		return false
	}
	// The last statement of a lambda body is returned (FIR wraps it into a return during
	// resolution), unless the lambda returns Unit or Unit! (coercion to Unit: the statement
	// stays a statement, kt66534.kt).
	if b, ok := lambdaExpr.Arena.Expr(f.Body.Root).Kind.(*hir.Block); ok && len(b.Statements) > 0 && !lambdaReturnsUnit(f) {
		if last := b.Statements[len(b.Statements)-1]; !last.IsDecl {
			switch lambdaExpr.Arena.Expr(last.Expr).Kind.(type) {
			case *hir.Return, *hir.Throw, *hir.Break, *hir.Continue:
			default:
				out = append(out, lambdaExpr.at(last.Expr))
			}
		}
	}
	stack := []sema.ExprId{f.Body.Root}
	for len(stack) > 0 {
		id := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		e := lambdaExpr.at(id)
		if ret, ok := e.Expr.Kind.(*hir.Return); ok && ret.Target.Kind == hir.ReturnAnonymousFunction && !ret.Target.Function.IsFile && ret.Target.Function.Id == lambda && !contains(ret.Result) {
			out = append(out, e.at(ret.Result))
		}
		forEachChild(e.Expr.Kind, func(c sema.ExprId) { stack = append(stack, c) })
	}
	return out
}

// lambdaReturnsUnit: the resolved return type of a lambda is Unit or a flexible Unit.
func lambdaReturnsUnit(f *hir.AnonymousFunctionDecl) bool {
	if f.Resolved == nil || f.Resolved.FunctionType == 0 {
		return false
	}
	args := f.Resolved.FunctionType.TypeArguments()
	if len(args) == 0 {
		return false
	}
	t, ok := args[len(args)-1].TypeOrNone()
	return ok && isUnitOrFlexibleUnit(t)
}

// isUnitOrFlexibleUnit is ConeKotlinType.isUnitOrFlexibleUnit.
func isUnitOrFlexibleUnit(t sema.TypeId) bool { return ts.IsUnit(t.LowerBoundIfFlexible()) }

// returnTarget is the function a return targets: its arena, declaration and symbol.
func returnTarget(ctx *Context, e *ExprNode, target hir.ReturnTarget) (Arena, sema.DeclId, sema.CallableSymbol, bool) {
	if target.Kind == hir.ReturnError {
		return Arena{}, 0, 0, false
	}
	a := e.Arena
	if target.Function.IsFile {
		a = Arena{A: &ctx.File.Arena}
	}
	id := target.Function.Id
	var symbol sema.CallableSymbol
	if s := ctx.SymbolOf(a, id); s.Kind == resolver.DeclCallable {
		symbol = s.Callable
	}
	return a, id, symbol, true
}

// functionReturnTypeMismatchChecker is FirFunctionReturnTypeMismatchChecker.
func functionReturnTypeMismatchChecker(ctx *Context, e *ExprNode, r *Reporter) {
	ret, ok := e.Expr.Kind.(*hir.Return)
	if !ok {
		return
	}
	if s := e.Expr.Source; s.IsDesugared(sema.DDelegatedPropertyGetter) || s.IsDesugared(sema.DDelegatedPropertySetter) {
		return
	}
	a, declId, symbol, ok := returnTarget(ctx, e, ret.Target)
	if !ok {
		return
	}
	decl := a.Decl(declId)
	explicitReturnType := true
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		explicitReturnType = !isImplicitTypeRef(a.TypeRef(k.ReturnType))
	case *hir.AnonymousFunctionDecl:
		explicitReturnType = !isImplicitTypeRef(a.TypeRef(k.ReturnType))
	}
	isReal := e.Expr.Source.IsReal()
	_, isAccessor := decl.Kind.(*hir.AccessorDecl)
	if !explicitReturnType && !isReal && !isAccessor {
		return
	}
	result := e.at(ret.Result)
	if w, ok := result.Expr.Kind.(*hir.When); ok && (w.Exhaustiveness == nil || !w.Exhaustiveness.IsExhaustive()) {
		return
	}
	var functionReturnType sema.TypeId
	switch k := decl.Kind.(type) {
	case *hir.ConstructorDecl:
		functionReturnType = ts.Standard().Unit
	case *hir.AnonymousFunctionDecl:
		if k.Resolved == nil || k.Resolved.FunctionType == 0 {
			return
		}
		args := k.Resolved.FunctionType.TypeArguments()
		if len(args) == 0 {
			return
		}
		t, ok := args[len(args)-1].TypeOrNone()
		if !ok {
			return
		}
		functionReturnType = fullyExpanded(ctx, t)
	default:
		if symbol == 0 {
			return
		}
		t, ok := symbol.Data().ReturnType.Get()
		if !ok {
			return
		}
		functionReturnType = fullyExpanded(ctx, t)
	}
	if f, ok := decl.Kind.(*hir.AnonymousFunctionDecl); ok {
		// ImplicitReturn.FromLastStatement into a Unit lambda (an expression body's implicit
		// return is ImplicitReturn.FromExpressionBody).
		fromLastStatement := !isReal && !e.Expr.Source.IsDesugared(sema.DImplicitReturnFromExpressionBody)
		if fromLastStatement && isUnitOrFlexibleUnit(functionReturnType) {
			return
		}
		if f.IsLambda {
			_, isUnitExpr := result.Expr.Kind.(*hir.Unit)
			implicitUnit := isUnitExpr && result.Expr.Source.IsDesugared(sema.DImplicitUnitReturn)
			if !(isUnitOrFlexibleUnit(functionReturnType) || implicitUnit) {
				return
			}
		}
	}
	returnType := result.Expr.Ty
	if returnType == 0 {
		return
	}
	if !isSubtypeForTypeMismatch(ctx, returnType, functionReturnType) {
		if isNullLiteral(result) && !ts.IsMarkedOrFlexiblyNullable(functionReturnType) {
			r.Report(result.Expr.Source, "NULL_FOR_NONNULL_TYPE", renderType(functionReturnType))
			return
		}
		if sc, ok := result.Expr.Kind.(*hir.SmartCast); ok && sc.Stability != hir.StableValue && isSubtypeForTypeMismatch(ctx, sc.SmartcastType, functionReturnType) {
			r.Report(result.Expr.Source, "SMARTCAST_IMPOSSIBLE", renderType(functionReturnType), calleeNameOf(result.at(sc.Original)), stabilityDescription(sc.Stability), "")
			return
		}
		r.Report(result.Expr.Source, "RETURN_TYPE_MISMATCH", render2(functionReturnType, returnType)...)
	} else if result.Expr.Source.IsDesugared(sema.DImplicitUnitReturn) && !ts.IsUnit(functionReturnType.LowerBoundIfFlexible()) {
		r.Report(result.Expr.Source, "RETURN_TYPE_MISMATCH", render2(functionReturnType, returnType)...)
	}
}

// calleeNameOf is CALLEE_NAME.
func calleeNameOf(e ExprNode) string {
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.Call:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	case *hir.SmartCast:
		return calleeNameOf(e.at(k.Original))
	default:
		return "???"
	}
	switch callee.Kind {
	case hir.RefNamed, hir.RefResolved, hir.RefWithCandidate, hir.RefResolvedNamed, hir.RefConeError:
		return callee.Name.String()
	case hir.RefResolvedError:
		if callee.ResolvedError != nil {
			return callee.ResolvedError.Name.String()
		}
	case hir.RefError:
		if callee.HasName {
			return callee.Name.String()
		}
	case hir.RefThis, hir.RefBoundThis, hir.RefImplicitThis:
		return "this"
	case hir.RefSuper:
		return "super"
	}
	return "???"
}

// stabilityDescription is SmartcastStability.description.
func stabilityDescription(s hir.SmartcastStability) string {
	switch s {
	case hir.StableValue:
		return "stable val"
	case hir.ExpectProperty:
		return "expect property"
	case hir.PropertyWithGetter:
		return "property that has an open or custom getter"
	case hir.AlienPublicProperty:
		return "public API property declared in different module"
	case hir.CapturedVariable:
		return "local variable that is mutated in a capturing closure"
	case hir.MutableProperty:
		return "mutable property that could be mutated concurrently"
	case hir.DelegatedProperty:
		return "delegated property"
	}
	return ""
}
