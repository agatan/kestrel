package body

// FirExpressionsResolveTransformer.kt, continued: remaining lambdas, call arguments, integer
// operator calls, component calls.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// analyzeRemainingLambdaArguments: lambda arguments that completion did not analyze (unresolved
// or error calls): their bodies are resolved with unknown parameter types, like postponed
// arguments of an error candidate. Analyzing a lambda may expose further lambdas (in calls of
// its body that are never completed): repeat until every lambda of the tree is analyzed.
func (b *Transformer) analyzeRemainingLambdaArguments(call sema.ExprId) {
	for len(b.PendingLambdas) > 0 && b.analyzeRemainingLambdaArgumentsOnce(call) {
	}
}

func (b *Transformer) analyzeRemainingLambdaArgumentsOnce(call sema.ExprId) bool {
	analyzedAny := false
	var lambdas []sema.ExprId
	stack := []sema.ExprId{call}
	visited := map[sema.ExprId]struct{}{}
	// The anonymous functions of the tree met so far (a return is met after its target).
	inside := map[sema.DeclId]struct{}{}
	// The call of which a lambda is an argument.
	owners := map[sema.ExprId]sema.ExprId{}
	push := func(c sema.ExprId) { stack = append(stack, c) }
	for len(stack) > 0 {
		e := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if _, seen := visited[e]; seen {
			continue
		}
		visited[e] = struct{}{}
		kind := b.Kind(e)
		switch k := kind.(type) {
		case *hir.Return:
			// return@l call { } out of this tree: the returned expression is a return argument of
			// the lambda l, which is still being analyzed. It is resolved in dependent mode when
			// the return type of l is not known yet and completed with the call l is an argument
			// of, which analyzes its lambdas.
			if k.Target.Kind == hir.ReturnAnonymousFunction && !k.Target.Function.IsFile {
				if _, in := inside[k.Target.Function.Id]; !in {
					break
				}
			}
			ForEachChild(kind, push)
		case *hir.AnonymousFunctionExpr:
			inside[k.Decl] = struct{}{}
			lambdas = append(lambdas, e)
			// Calls in the body of an analyzed lambda may hold lambdas of their own.
			if _, analyzed := b.AnalyzedLambdas[declInBody{b.BodyId, k.Decl}]; analyzed {
				if f, ok := b.Arena.Decl(k.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && f.Body != nil {
					push(f.Body.Root)
				}
			}
		case *hir.Block:
			for _, s := range k.Statements {
				if s.IsDecl {
					if p, ok := b.Arena.Decl(s.Decl).Kind.(*hir.PropertyDecl); ok && p.Initializer != nil {
						push(p.Initializer.Root)
					}
				}
			}
			ForEachChild(kind, push)
		default:
			ForEachChild(kind, push)
		}
		if args, ok := b.RawArgumentsOf(e); ok {
			for _, a := range args {
				if _, has := owners[a.Expr]; !has {
					owners[a.Expr] = e
				}
				push(a.Expr)
			}
		}
	}
	for i := len(lambdas) - 1; i >= 0; i-- {
		expr := lambdas[i]
		k, ok := b.Kind(expr).(*hir.AnonymousFunctionExpr)
		if !ok {
			continue
		}
		d := k.Decl
		if _, analyzed := b.AnalyzedLambdas[declInBody{b.BodyId, d}]; analyzed {
			continue
		}
		f, ok := b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
		if !ok {
			continue
		}
		// The parameter types of a lambda of an error candidate (an unresolved or inapplicable
		// call) are type variables that nothing fixes before its analysis
		// (approximateLambdaInputType: CANNOT_INFER_VALUE_PARAMETER_TYPE). Lambdas left here for
		// other reasons are not reported: their calls resolved, so kotlinc infers the types.
		ofErrorCall := false
		if c, ok := owners[expr]; ok {
			if ref := b.CalleeOf(c); ref != nil {
				ofErrorCall = ref.Kind == hir.RefConeError || ref.Kind == hir.RefResolvedError || (ref.Kind == hir.RefWithCandidate && ref.ConeDiagnostic != 0)
			}
		}
		for _, p := range f.ValueParameters {
			if s := b.LocalSymbol(p); s.Kind == LocalCallable {
				name := b.Arena.Decl(p).Name
				var t sema.TypeId
				if ofErrorCall {
					t = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferValueParameterType, Name: name})
				} else {
					t = errorTypeOf("Unknown type for value parameter " + name.String())
				}
				s.Callable.Data().ReturnType.Set(t)
			}
		}
		analyzedAny = true
		t := b.transformAnonymousFunctionBody(expr, d, 0, 0)
		if b.Ty(expr) == 0 {
			b.SetTy(expr, constructFunctionType(sema.FunctionKind, 0, nil, t))
		}
	}
	return analyzedAny
}

// lambdaArgumentsOf are the anonymous functions among the arguments of a call
// (enterCallArguments).
func (b *Transformer) lambdaArgumentsOf(id sema.ExprId) []dfa.DeclKey {
	args, _ := b.RawArgumentsOf(id)
	var out []dfa.DeclKey
	for _, a := range args {
		if f, ok := b.Kind(a.Expr).(*hir.AnonymousFunctionExpr); ok {
			out = append(out, b.Dkey(f.Decl))
		}
	}
	return out
}

// transformCallArguments is transformCallArguments(expression, data).
func (b *Transformer) transformCallArguments(id sema.ExprId, mode calls.Mode) {
	args, ok := b.RawArgumentsOf(id)
	if !ok {
		return
	}
	out := make([]hir.Argument, len(args))
	for i, a := range args {
		if a.Kind == hir.ArgTrailingLambda {
			b.TrailingLambdas[exprInBody{b.BodyId, a.Expr}] = struct{}{}
		}
		a.Expr = b.TransformExpr(a.Expr, mode)
		out[i] = a
	}
	b.SetRawArguments(id, out)
}

func (b *Transformer) transformCallChildrenContextIndependent(id sema.ExprId) {
	if r := b.ExplicitReceiverOf(id); r != 0 {
		b.SetExplicitReceiver(id, b.TransformExpr(r, calls.ContextIndependent))
	}
	b.transformCallArguments(id, calls.ContextIndependent)
}

// transformTypeArgumentsOf is transformTypeArguments: resolves explicit type arguments of a
// call/access.
func (b *Transformer) transformTypeArgumentsOf(id sema.ExprId) {
	var args []hir.TypeProjectionRef
	switch k := b.Kind(id).(type) {
	case *hir.QualifiedAccess:
		args = k.TypeArguments
	case *hir.Call:
		args = k.TypeArguments
	case *hir.CallableReference:
		args = k.TypeArguments
	default:
		return
	}
	for _, a := range args {
		switch a.Kind {
		case hir.ProjInvariant, hir.ProjIn, hir.ProjOut:
			b.ResolveTypeRefInBody(a.TypeRef)
		}
	}
}

// transformToIntegerOperatorCallOrApproximateItIfNeeded is
// transformToIntegerOperatorCallOrApproximateItIfNeeded.
func (b *Transformer) transformToIntegerOperatorCallOrApproximateItIfNeeded(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if _, ok := b.Kind(id).(*hir.Call); !ok {
		return id
	}
	receiver := b.ExplicitReceiverOf(id)
	if receiver == 0 || !b.isIntegerLiteralOrOperatorCall(receiver) {
		return id
	}
	// calleeReference.toResolvedNamedFunctionSymbol(): also the symbol of a
	// FirResolvedErrorReference (1 plus 1: INFIX_MODIFIER_REQUIRED).
	var symbol sema.CallableSymbol
	if ref := b.CalleeOf(id); ref != nil {
		switch ref.Kind {
		case hir.RefResolvedNamed:
			if ref.ResolvedSymbol.Kind == hir.SymCallable {
				symbol = ref.ResolvedSymbol.Callable
			}
		case hir.RefResolvedError:
			if ref.ResolvedError.Symbol.Kind == hir.SymCallable {
				symbol = ref.ResolvedError.Symbol.Callable
			}
		}
	}
	if symbol == 0 {
		return id
	}
	isUnsigned, ok := wrappedIntegerOperator(symbol)
	if !ok {
		return id
	}
	if args, _ := b.RawArgumentsOf(id); len(args) > 1 {
		return id
	}
	operatorType := ts.CreateIntegerLiteralOperator(isUnsigned, false)
	approximationIsNeeded := true
	switch mode.Kind {
	case calls.ModeReceiverResolution:
		approximationIsNeeded = mode.ForCallableReference
	case calls.ModeContextDependent:
		approximationIsNeeded = false
	}
	b.SetTy(id, operatorType)
	marker := b.Alloc(b.E(id).Source, &hir.IntegerLiteralOperatorCall{Call: id}, operatorType)
	if approximationIsNeeded {
		b.approximateIntegerLiteralAndOperator(marker, mode.ExpectedType())
	}
	return marker
}

// isIntegerLiteralOrOperatorCall is isIntegerLiteralOrOperatorCall.
func (b *Transformer) isIntegerLiteralOrOperatorCall(id sema.ExprId) bool {
	switch k := b.Kind(id).(type) {
	case *hir.Literal:
		if k.Kind == hir.LitIntegerLiteral || k.Kind == hir.LitUnsignedIntegerLiteral {
			return true
		}
	case *hir.IntegerLiteralOperatorCall:
		return true
	}
	t := b.Ty(id)
	return t != 0 && t.Kind() == sema.KIntegerLiteral
}

// approximateIntegerLiteralAndOperator is IntegerLiteralAndOperatorApproximationTransformer on
// an integer literal or operator call: replaces integer literal types by the approximated type
// (expected 0: none).
func (b *Transformer) approximateIntegerLiteralAndOperator(id sema.ExprId, expected sema.TypeId) {
	t := b.Ty(id)
	if t == 0 || t.Kind() != sema.KIntegerLiteral {
		return
	}
	approximated := ts.GetApproximatedIntegerLiteralType(t, expected)
	b.SetTy(id, approximated)
	switch k := b.Kind(id).(type) {
	case *hir.Literal:
		b.replaceLiteralKind(id, approximated)
	case *hir.IntegerLiteralOperatorCall:
		call := k.Call
		b.SetTy(call, approximated)
		if r := b.ExplicitReceiverOf(call); r != 0 {
			b.approximateIntegerLiteralAndOperator(r, approximated)
		}
		args, _ := b.RawArgumentsOf(call)
		for _, a := range args {
			b.approximateIntegerLiteralAndOperator(a.Expr, approximated)
		}
	}
}

// transformComponentCall is transformComponentCall. Name-based destructuring of value classes is
// not enabled by default; super.transformComponentCall is transformFunctionCall: the data flow of
// a call (so that a contract of componentN applies).
func (b *Transformer) transformComponentCall(id sema.ExprId, mode calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	receiver := b.Kind(id).(*hir.ComponentCall).Receiver
	cr := b.Xref(id)
	b.DFA.EnterCallArguments(b.DfaHost(), cr, true, nil)
	r := b.transformAsExplicitReceiver(receiver, calls.ReceiverResolution, false)
	b.Kind(id).(*hir.ComponentCall).Receiver = r
	b.DFA.ExitCallExplicitReceiver()
	b.DFA.ExitCallArguments(b.DfaHost())
	result := b.ResolveCallAndSelectCandidate(id, mode)
	b.DFA.EnterFunctionCall(b.DfaHost(), b.Xref(result))
	completed := b.CompleteCall(result, mode, false)
	b.DFA.ExitFunctionCall(b.DfaHost(), b.Xref(completed), true, mode.ForceFullCompletion())
	return b.addSmartcastIfNeeded(completed, mode)
}

// transformBlock is transformBlock.
func (b *Transformer) transformBlock(id sema.ExprId, mode calls.Mode) sema.ExprId {
	b.forBlock(func() { b.transformBlockInCurrentScope(id, mode) })
	return id
}

// forBlock is BodyResolveContext.forBlock: a new local scope.
func (b *Transformer) forBlock(f func()) {
	b.WithTowerDataCleanup(func() {
		b.Ctx.AddLocalScope(towerdata.NewLocalScope())
		f()
	})
}
