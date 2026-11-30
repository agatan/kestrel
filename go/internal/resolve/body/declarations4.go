package body

// FirDeclarationsResolveTransformer.kt, continued: anonymous functions.

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/towerdata"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// transformAnonymousFunctionExpression is transformAnonymousFunctionExpression.
func (b *Transformer) transformAnonymousFunctionExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	d := b.Kind(id).(*hir.AnonymousFunctionExpr).Decl
	f := *b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
	if f.Resolved != nil {
		return id
	}
	name := b.Arena.Decl(d).Name
	b.createLocalVariableSymbol(d, name, sema.CallableAnonymousFunction)
	tps := b.createLocalTypeParameters(append([]sema.DeclId(nil), f.TypeParameters...))
	result := id
	// context.withTypeParametersOf(anonymousFunction): fun <T> (t: T) {} (reported by
	// TYPE_PARAMETERS_NOT_ALLOWED) resolves T.
	b.WithTypeParametersOf(tps, func() {
		b.resolveLocalTypeParameterBounds(f.TypeParameters)
		// anonymousFunction.transformAnnotations (e.g. list.map @Suppress("x") { .. }), in the
		// IMPLICIT_TYPES phase too.
		b.transformLocalDeclarationAnnotations(d)
		b.ResolveTypeRefInBody(f.ReturnType)
		if f.Receiver != nil {
			b.ResolveTypeRefInBody(f.Receiver.TypeRef)
		}
		for _, list := range [][]sema.DeclId{f.ContextParameters, f.ValueParameters} {
			for _, p := range list {
				if vp, ok := b.Arena.Decl(p).Kind.(*hir.ValueParameterDecl); ok {
					b.ResolveTypeRefInBody(vp.TypeRef)
				}
				b.createLocalVariableSymbol(p, b.Arena.Decl(p).Name, sema.CallableValueParameter)
			}
		}
		switch mode.Kind {
		case calls.ModeContextDependent:
			key := dfa.DeclKey{Body: b.BodyId, Decl: d}
			b.DFA.EnterAnonymousFunctionExpression(b.DfaHost(), b.Xref(id), key)
			b.PendingLambdas[declInBody{b.BodyId, d}] = struct{}{}
			b.Ctx.AnonymousFunctionContexts[key] = b.Ctx.TowerDataContext().CreateSnapshot(true)
		case calls.ModeWithExpected:
			result = b.transformTopLevelAnonymousFunction(id, mode.Type)
		default:
			result = b.transformTopLevelAnonymousFunction(id, 0)
		}
	})
	return result
}

// transformTopLevelAnonymousFunction is transformTopLevelAnonymousFunctionExpression: lambdas that
// are not call arguments (expected 0: none).
func (b *Transformer) transformTopLevelAnonymousFunction(id sema.ExprId, expected sema.TypeId) sema.ExprId {
	if b.Supports(ts.ResolveTopLevelLambdasAsSyntheticCallArgument) {
		return b.ResolveAnonymousFunctionExpressionWithSyntheticOuterCall(id, expected)
	}
	return b.transformTopLevelAnonymousFunctionExpression(id, expected)
}

// transformTopLevelAnonymousFunctionExpression is transformTopLevelAnonymousFunctionInObsoleteWay:
// a lambda that is not a call argument, with its parameter, receiver and return types taken from
// the expected function type.
func (b *Transformer) transformTopLevelAnonymousFunctionExpression(id sema.ExprId, expected sema.TypeId) sema.ExprId {
	d := b.Kind(id).(*hir.AnonymousFunctionExpr).Decl
	f := *b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
	b.DFA.EnterAnonymousFunctionExpression(b.DfaHost(), b.Xref(id), b.Dkey(d))
	var info LambdaInfo
	hasInfo := false
	if expected != 0 {
		info, hasInfo = b.extractLambdaInfoFromFunctionType(expected, &f)
	}
	// receiverParameter?.takeIf { it.typeRef !is FirImplicitTypeRef } ?: atom.receiverType (not
	// when the first parameter is coerced to the receiver).
	var receiver sema.TypeId
	if f.Receiver != nil {
		receiver = b.Arena.TypeRef(f.Receiver.TypeRef).Ty
	}
	if receiver == 0 && hasInfo && !info.CoerceFirstParameterToExtensionReceiver {
		receiver = info.Receiver
	}
	valueParameters := append([]sema.DeclId(nil), f.ValueParameters...)
	// obtainValueParametersFromResolvedLambdaAtom: it, or the atom's parameter types (with the
	// coerced receiver first).
	var expectedParameters []sema.TypeId
	if hasInfo {
		if len(f.ValueParameters) == 0 && len(info.Parameters) == 1 {
			valueParameters = append(valueParameters, b.createItParameter(d, info.Parameters[0]))
		}
		if info.CoerceFirstParameterToExtensionReceiver {
			if info.Receiver == 0 {
				panic("body: coercion to an extension function type, but no receiver found")
			}
			expectedParameters = append(expectedParameters, info.Receiver)
		}
		expectedParameters = append(expectedParameters, info.Parameters...)
	}
	params := make([]sema.TypeId, len(valueParameters))
	for i, p := range valueParameters {
		var t sema.TypeId
		if vp, ok := b.Arena.Decl(p).Kind.(*hir.ValueParameterDecl); ok {
			t = b.Arena.TypeRef(vp.TypeRef).Ty
		}
		if t == 0 && i < len(expectedParameters) {
			t = expectedParameters[i]
		}
		if t == 0 {
			// ConeCannotInferValueParameterType.readableDescriptionAsTypeConstructor.
			t = errorTypeOf("Unknown type for value parameter " + b.Arena.Decl(p).Name.String())
		}
		if s := b.LocalSymbol(p); s.Kind == LocalCallable {
			s.Callable.Data().ReturnType.Set(t)
		}
		params[i] = t
	}
	b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl).ValueParameters = valueParameters
	declaredReturn := b.Arena.TypeRef(f.ReturnType).Ty
	expectedReturn := declaredReturn
	if expectedReturn == 0 && hasInfo {
		expectedReturn = info.ReturnType
	}
	returnType := b.transformAnonymousFunctionBody(id, d, receiver, expectedReturn)
	if declaredReturn != 0 {
		returnType = declaredReturn
	}
	// The raw builder represents suspend { ... } as a lambda with SUSPEND. Preserve its own
	// function kind even without a contextual expected type.
	kind := sema.FunctionKind
	if b.Arena.Decl(d).Modifiers.Has(hir.ModSuspend) {
		kind = sema.SuspendFunctionKind
	} else if hasInfo {
		kind = info.Kind
	}
	fnType := constructFunctionType(kind, receiver, params, returnType)
	if s := b.LocalSymbol(d); s.Kind == LocalCallable {
		s.Callable.Data().ReturnType.Set(returnType)
		sig := &sema.Signature{Receiver: receiver, ValueParameters: make([]sema.ValueParam, len(valueParameters))}
		for i, p := range valueParameters {
			var ps sema.CallableSymbol
			if x := b.LocalSymbol(p); x.Kind == LocalCallable {
				ps = x.Callable
			}
			sig.ValueParameters[i] = sema.ValueParam{Name: b.Arena.Decl(p).Name, Type: params[i], Symbol: ps}
		}
		s.Callable.Data().Signature.Set(sig)
	}
	af := b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
	af.ValueParameters = valueParameters
	af.Resolved = &hir.ResolvedAnonymousFunction{InlineStatus: hir.InlineStatusUnknown, FunctionType: fnType}
	b.SetTy(id, fnType)
	return id
}

func (b *Transformer) allocResolvedParameter(lambda sema.DeclId, name sema.Name, t sema.TypeId, kind hir.ValueParameterKind) sema.DeclId {
	source := b.Arena.Decl(lambda).Source
	typeRef := b.AllocTypeRef(hir.TypeRef{Source: sema.SourceNone, Kind: &hir.ResolvedTypeRef{Type: t}, Ty: t})
	return b.AllocDecl(hir.Decl{Source: source, Name: name, Origin: hir.OriginSource, Kind: &hir.ValueParameterDecl{TypeRef: typeRef, Kind: kind}})
}

// createItParameter is the implicit it parameter of a lambda with one parameter.
func (b *Transformer) createItParameter(lambda sema.DeclId, t sema.TypeId) sema.DeclId {
	name := sema.Identifier("it")
	it := b.allocResolvedParameter(lambda, name, t, hir.ParamRegular)
	b.createLocalVariableSymbol(it, name, sema.CallableValueParameter).Data().ReturnType.Set(t)
	return it
}

// createLambdaContextParameter is a context parameter a lambda takes from its expected function
// type (LambdaAnalyzerImpl: buildValueParameter named _, FirValueParameterKind.ContextParameter).
func (b *Transformer) createLambdaContextParameter(lambda sema.DeclId, t sema.TypeId) sema.CallableSymbol {
	name := sema.NewName("_")
	p := b.allocResolvedParameter(lambda, name, t, hir.ParamContextParameter)
	s := b.createLocalVariableSymbol(p, name, sema.CallableValueParameter)
	s.Data().ReturnType.Set(t)
	return s
}

// resolveAnonymousFunctionBody is transformAnonymousFunctionBody: resolve the body without
// computing a common return type. Call arguments may still return unfixed inference variables;
// their return expressions are constrained by lambda completion instead (0: none).
func (b *Transformer) resolveAnonymousFunctionBody(expr sema.ExprId, d sema.DeclId, receiver, expectedReturn sema.TypeId) {
	f := *b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
	var sym sema.CallableSymbol
	if s := b.LocalSymbol(d); s.Kind == LocalCallable {
		sym = s.Callable
	} else {
		sym = b.createLocalVariableSymbol(d, sema.NewName("<anonymous>"), sema.CallableAnonymousFunction)
	}
	// K2's transformAnonymousFunctionBody updates the implicit return type before resolving the
	// body, so explicit return@label expressions see the same expected type as the last
	// expression. Keep this in the mutable arena until completion: PCLA can still supply an
	// unfixed type variable here.
	if expectedReturn != 0 {
		if tr := b.Arena.TypeRef(f.ReturnType); isImplicitTypeRef(tr) {
			tr.Ty = expectedReturn
		}
	}
	var label sema.Name
	if f.Label != nil {
		label = f.Label.Name
	}
	key := dfa.DeclKey{Body: b.BodyId, Decl: d}
	b.AnalyzedLambdas[declInBody{b.BodyId, d}] = struct{}{}
	delete(b.PendingLambdas, declInBody{b.BodyId, d})
	b.withFullResolution(func() {
		b.WithTowerDataCleanup(func() {
			b.Ctx.AddLocalScope(towerdata.NewLocalScope())
			b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcAnonymousFunction}, func() {
				cfaMark := b.cfaMark()
				cfaRepeatable := b.cfaEnterAnonymousFunction(key)
				b.DFA.EnterFunction(b.DfaHost(), key)
				// The declared context parameters of an anonymous function, else those the
				// lambda took from its expected type.
				var contextValues []ContextParameterValue
				if len(f.ContextParameters) == 0 {
					for _, c := range b.LambdaContextParameters[declInBody{b.BodyId, d}] {
						contextValues = append(contextValues, ContextParameterValue{Parameter: c.Symbol, Type: c.Type})
					}
				} else {
					for _, p := range f.ContextParameters {
						if s := b.LocalSymbol(p); s.Kind == LocalCallable {
							contextValues = append(contextValues, ContextParameterValue{Parameter: s.Callable, Type: b.ReturnTypeOf(s.Callable)})
						}
					}
				}
				b.WithLabelAndReceiverType(label, sym, receiver, contextValues, func() {
					af := b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
					for _, list := range [][]sema.DeclId{af.ContextParameters, af.ValueParameters} {
						for _, p := range list {
							if s := b.LocalSymbol(p); s.Kind == LocalCallable {
								b.Ctx.StoreVariable(b.Arena.Decl(p).Name, s.Callable)
							}
						}
					}
					if f.Body != nil {
						body := *f.Body
						mode := calls.ContextDependent
						if expectedReturn != 0 {
							mode = calls.WithExpectedType(expectedReturn)
						}
						root := b.TransformExpr(body.Root, mode)
						b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl).Body = &hir.Code{Body: body.Body, Root: root}
					}
				})
				g, ok := b.DFA.ExitFunction(b.DfaHost(), key)
				cfg := &b.DFA.GraphBuilder.Cfg
				b.recordUnreachableCode(cfg, key, g, ok)
				b.cfaFunctionCompleted(cfg, key, g, ok, cfaMark)
				if cfaRepeatable {
					b.cfaExitRepeatable()
				}
			})
		})
	})
}

// transformAnonymousFunctionBody is the legacy top-level lambda resolution: computes its return
// type after the body.
func (b *Transformer) transformAnonymousFunctionBody(expr sema.ExprId, d sema.DeclId, receiver, expectedReturn sema.TypeId) sema.TypeId {
	b.resolveAnonymousFunctionBody(expr, d, receiver, expectedReturn)
	var returns []sema.ExprId
	if f, ok := b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl); ok && f.Body != nil {
		b.collectReturnExpressions(f.Body.Root, d, &returns)
		if last := b.LastExpression(f.Body.Root); last != 0 {
			if _, isReturn := b.Kind(last).(*hir.Return); !isReturn {
				returns = append(returns, last)
			}
		}
	}
	// computeReturnType
	// A lambda expected to return Unit or a flexible Unit returns Unit (KT-66909: no null from a
	// flexible Unit lambda).
	if expectedReturn != 0 && b.isUnitOrFlexibleUnit(expectedReturn) {
		return b.Builtin().Unit
	}
	var types []sema.TypeId
	for _, e := range returns {
		if t := b.Ty(e); t != 0 {
			types = append(types, t)
		}
	}
	if len(types) == 0 {
		return b.Builtin().Unit
	}
	// The lambdas of unresolved calls come here (analyzeRemainingLambdaArguments): their bodies
	// are resolved in the dependent mode, and nothing completes the calls among their return
	// expressions afterwards. A result type that still holds a type variable of such a call has no
	// common supertype with the others; the lambda's return type is unknown then.
	for _, t := range types {
		if ts.Contains(t, func(x sema.TypeId) bool { return x.Kind() == sema.KTypeVariable }) {
			return errorTypeOf("lambda result of an uncompleted call")
		}
	}
	return ts.CommonSuperType(b.TC, types)
}

// collectReturnExpressions are the results of return@lambda expressions in a lambda body.
func (b *Transformer) collectReturnExpressions(root sema.ExprId, lambda sema.DeclId, out *[]sema.ExprId) {
	stack := []sema.ExprId{root}
	for len(stack) > 0 {
		e := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		kind := b.Kind(e)
		if r, ok := kind.(*hir.Return); ok && r.Target.Kind == hir.ReturnAnonymousFunction && !r.Target.Function.IsFile && r.Target.Function.Id == lambda {
			*out = append(*out, r.Result)
		}
		ForEachChild(kind, func(c sema.ExprId) { stack = append(stack, c) })
	}
}
