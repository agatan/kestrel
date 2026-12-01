package body

// FirDeclarationsResolveTransformer.kt, continued: properties, accessors, backing fields,
// delegated properties and local variables.

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/towerdata"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
	"slices"
)

func backingFieldOf(sym sema.CallableSymbol) sema.CallableSymbol {
	if a, ok := sym.Data().Accessors.Get(); ok {
		return a.BackingField
	}
	return 0
}

func returnTypeOrZero(s sema.CallableSymbol) sema.TypeId {
	t, _ := s.Data().ReturnType.Get()
	return t
}

func (b *Transformer) isDefaultAccessor(r hir.DeclRef, a sema.DeclId) bool {
	if a == 0 {
		return true
	}
	acc, ok := b.Decl(sameArena(r, a)).Kind.(*hir.AccessorDecl)
	return ok && acc.IsDefault
}

// transformProperty is transformProperty (members, top-level and local variables).
func (b *Transformer) transformProperty(r hir.DeclRef) {
	p := *b.Decl(r).Kind.(*hir.PropertyDecl)
	if c := b.Ctx.ContainerIfAny(); p.IsLocal && (c == nil || c.Kind != ContainerClass) && !r.IsFile {
		b.transformLocalVariable(r)
		return
	}
	hasImplicitType := isImplicitTypeRef(b.typeRefOf(r, p.ReturnType))
	isConst := b.Decl(r).Modifiers.Has(hir.ModConst)
	// An explicit backing field without a type (field = mutableListOf()) has an implicit type too
	// (cannotHaveDeepImplicitTypeRefs).
	fieldHasImplicitType := false
	if p.BackingField != 0 {
		if bf, ok := b.Decl(sameArena(r, p.BackingField)).Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
			fieldHasImplicitType = isImplicitTypeRef(b.typeRefOf(r, bf.TypeRef))
		}
	}
	if !isConst && b.ImplicitTypeOnly && !hasImplicitType && !fieldHasImplicitType {
		return
	}
	sym := b.callableSymbolOf(r)
	if r.IsFile {
		initializerDone := p.Initializer != nil && b.Phase.Resolved(b.File.Id, p.Initializer.Body) != nil
		delegateDone := p.Delegate != nil && b.Phase.Resolved(b.File.Id, p.Delegate.Body) != nil
		// Another thread may have published the body before the property type (the type of a
		// delegated property comes from its getter, resolved after the delegate): skip only once
		// the type is known, else resolve again (first publication wins).
		if _, known := sym.Data().ReturnType.Get(); (initializerDone || delegateDone) && b.ImplicitTypeOnly && known {
			return
		}
	}
	run := func() { b.transformPropertyContent(r, &p, sym, hasImplicitType) }
	if field := backingFieldOf(sym); field != 0 && fieldHasImplicitType && r.IsFile {
		inner := run
		run = func() { b.Phase.withComputing(field, inner) }
	}
	if hasImplicitType && (r.IsFile || b.isLocalClassMember(r)) {
		b.Phase.withComputing(sym, run)
	} else {
		run()
	}
}

func (b *Transformer) transformPropertyContent(r hir.DeclRef, p *hir.PropertyDecl, sym sema.CallableSymbol, hasImplicitType bool) {
	key := b.DeclRefKey(r)
	cfaMark := b.cfaMark()
	// The annotations of a local class member with an implicit type are resolved after its
	// initializer, so @A(p) var p = "" sees the inferred type of p (kotlinc reports no
	// TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM there).
	annotationsAfterInitializer := hasImplicitType && b.isLocalClassMember(r)
	b.DFA.EnterProperty(b.DfaHost(), key)
	b.WithTypeParametersOf(sym.Data().TypeParameters, func() {
		b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcProperty}, func() {
			if !annotationsAfterInitializer {
				b.transformDeclarationAnnotations(r)
			}
			// forPropertyInitializer
			if p.Initializer != nil {
				init := *p.Initializer
				var expected sema.TypeId
				if !hasImplicitType {
					expected = returnTypeOrZero(sym)
				}
				mode := withExpectedTypeOrIndependent(expected)
				// An initializer published by the IMPLICIT_TYPES phase has no nodes in the graph
				// of its class or file: see cfa "Implicit types".
				replay := b.cfaInitializerNeedsReplay(r, init)
				var t sema.TypeId
				var root sema.ExprId
				b.ForPropertyInitializer(func() {
					transform := func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, mode) }
					if replay {
						t, root = b.cfaReplay(init, transform)
					} else {
						t, root = b.resolveCode(init, transform)
					}
				})
				if !r.IsFile {
					if pd, ok := b.Arena.Decl(r.Id).Kind.(*hir.PropertyDecl); ok {
						pd.Initializer = &hir.Code{Body: init.Body, Root: root}
					}
				}
				if _, known := sym.Data().ReturnType.Get(); hasImplicitType && !known {
					sym.Data().ReturnType.Set(b.variableTypeFromInitializer(sym, t, !r.IsFile))
				}
			}
			if annotationsAfterInitializer {
				b.transformDeclarationAnnotations(r)
			}
			// canResolveBackingFieldEarly: an explicit backing field is resolved in the
			// initializer scope (it sees the primary constructor parameters).
			field := backingFieldOf(sym)
			var explicitField sema.DeclId
			if p.BackingField != 0 {
				if bf, ok := b.Decl(sameArena(r, p.BackingField)).Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
					explicitField = p.BackingField
				}
			}
			if explicitField != 0 {
				propertyType := returnTypeOrZero(sym)
				b.ForPropertyInitializer(func() { b.transformBackingField(r, sameArena(r, explicitField), field, propertyType) })
			}
			getterDone, setterDone := false, false
			if p.Delegate != nil {
				delegate := *p.Delegate
				switch {
				case r.IsFile && b.Phase.Resolved(b.File.Id, delegate.Body) == nil:
					getterDone, setterDone = b.transformFileDelegatedProperty(r, sym, delegate, p.Getter, p.Setter, hasImplicitType)
				case r.IsFile && b.cfaDelegateNeedsReplay(r, delegate):
					// Like an initializer: the delegate published by the IMPLICIT_TYPES phase is
					// resolved again, privately, as it was first (with provideDelegate and the
					// getValue/setValue of the accessors in one inference session), to rebuild its
					// nodes in the graph of its owner; the accessor bodies are not published again.
					var declared sema.TypeId
					if !hasImplicitType {
						declared = returnTypeOrZero(sym)
					}
					b.cfaReplay(delegate, func(sema.ExprId) sema.ExprId {
						return b.transformDelegatedPropertyAccessors(r, sym, delegate, p.Getter, p.Setter, declared, false)
					})
				case r.IsFile:
					b.cfaOpaqueDelegate(r, delegate)
				default:
					var declared sema.TypeId
					if !hasImplicitType {
						declared = returnTypeOrZero(sym)
					}
					b.transformDelegatedPropertyAccessors(r, sym, delegate, p.Getter, p.Setter, declared, false)
					getterDone, setterDone = p.Getter != 0, p.Setter != 0
				}
			}
			propertyType := returnTypeOrZero(sym)
			// transformBackingField of the default backing field once the property type is known
			// (canResolveBackingFieldEarly): it gets the property type.
			if propertyType != 0 && field != 0 && explicitField == 0 {
				field.Data().ReturnType.Set(propertyType)
			}
			// resolveAccessors. For an implicit type (shouldResolveEverything false), a custom
			// setter body is not resolved, nor a getter body once the type is known (they may
			// refer back to declarations whose types are being computed).
			maySolveSetter := !b.ImplicitTypeOnly || (b.isDefaultAccessor(r, p.Getter) && b.isDefaultAccessor(r, p.Setter))
			mayResolveGetter := maySolveSetter || propertyType == 0
			if p.Getter != 0 && !getterDone && mayResolveGetter {
				b.transformAccessor(r, sym, sameArena(r, p.Getter), propertyType)
			}
			if _, known := sym.Data().ReturnType.Get(); hasImplicitType && !known {
				// storeVariableReturnType: from the getter's expression body.
				var t sema.TypeId
				if p.Getter != 0 {
					if g := b.accessorSymbol(sameArena(r, p.Getter)); g != 0 {
						t = returnTypeOrZero(g)
					}
				}
				if t == 0 {
					d := ConeDiagnostic{Kind: ConeLocalVariableNoTypeOrInitializer, Callable: sym}
					t = b.ErrorType(&d)
				}
				sym.Data().ReturnType.Set(t)
			}
			propertyType = returnTypeOrZero(sym)
			if propertyType != 0 && r.IsFile {
				b.storePropertyTypeInAccessors(r, p.Getter, p.Setter, propertyType)
			}
			if p.Setter != 0 && !setterDone && maySolveSetter {
				b.transformAccessor(r, sym, sameArena(r, p.Setter), propertyType)
			}
			if p.BackingField != 0 && explicitField == 0 {
				b.transformBackingField(r, sameArena(r, p.BackingField), field, propertyType)
			}
		})
	})
	g, ok := b.DFA.ExitProperty(b.DfaHost(), key)
	cfg := &b.DFA.GraphBuilder.Cfg
	b.recordUnreachableCode(cfg, key, g, ok)
	b.cfaPropertyCompleted(cfg, key, g, ok, cfaMark)
}

// variableTypeFromInitializer is the type of a variable from its resolved initializer
// (storeVariableReturnType + approximateDeclarationType; t 0: none).
func (b *Transformer) variableTypeFromInitializer(sym sema.CallableSymbol, t sema.TypeId, isLocal bool) sema.TypeId {
	if t == 0 {
		return errorTypeOf("No result type for initializer")
	}
	return b.ApproximateDeclarationType(sym, t, isLocal)
}

// storePropertyTypeInAccessors: the getter's and setter parameter's types of a property whose
// type became known.
func (b *Transformer) storePropertyTypeInAccessors(r hir.DeclRef, getter, setter sema.DeclId, t sema.TypeId) {
	if getter != 0 {
		if g := b.accessorSymbol(sameArena(r, getter)); g != 0 {
			g.Data().ReturnType.Set(t)
		}
	}
	if setter != 0 {
		sr := sameArena(r, setter)
		if s := b.accessorSymbol(sr); s != 0 {
			s.Data().ReturnType.Set(b.Builtin().Unit)
		}
		if a, ok := b.Decl(sr).Kind.(*hir.AccessorDecl); ok {
			for _, vp := range append([]sema.DeclId(nil), a.ValueParameters...) {
				if ps := b.valueParameterSymbol(sameArena(r, vp)); ps != 0 {
					ps.Data().ReturnType.Set(t)
				}
			}
		}
	}
}

func (b *Transformer) accessorSymbol(r hir.DeclRef) sema.CallableSymbol {
	if s := b.DeclRefSymbol(r); s.Kind == LocalCallable {
		return s.Callable
	}
	return 0
}

func (b *Transformer) contextParameterValues(property hir.DeclRef, contextParams []sema.DeclId) []ContextParameterValue {
	ps := b.parametersOf(property, contextParams)
	out := make([]ContextParameterValue, len(ps))
	for i, p := range ps {
		out[i] = ContextParameterValue{Parameter: p.symbol, Type: b.ReturnTypeOf(p.symbol), IsLegacy: b.isLegacyContextReceiver(p.ref)}
	}
	return out
}

// WithPropertyAccessorForContract is withProperty + withPropertyAccessor(property, accessor) of
// FirDeclarationsContractResolveTransformer.transformPropertyAccessor for an accessor of a
// property of the file arena: f runs where the accessor's contract is resolved (the property's
// label and receiver, context parameters and the setter's parameter in scope; false: not a
// property accessor).
func (b *Transformer) WithPropertyAccessorForContract(property, accessor sema.DeclId, f func()) bool {
	pr, ar := hir.FileRef(property), hir.FileRef(accessor)
	p, ok := b.Decl(pr).Kind.(*hir.PropertyDecl)
	if !ok {
		return false
	}
	a, ok := b.Decl(ar).Kind.(*hir.AccessorDecl)
	if !ok {
		return false
	}
	propertySym := b.callableSymbolOf(pr)
	sym := b.accessorSymbol(ar)
	if sym == 0 {
		return false
	}
	var receiver sema.TypeId
	if sig := SignatureOf(propertySym); sig != nil {
		receiver = sig.Receiver
	}
	label := b.Decl(pr).Name
	propertyKey, key := b.DeclRefKey(pr), b.DeclRefKey(ar)
	propertyType := returnTypeOrZero(propertySym)
	b.WithTypeParametersOf(propertySym.Data().TypeParameters, func() {
		b.WithContainer(Container{Kind: ContainerCallable, Callable: propertySym, Decl: propertyKey, CallableKind: CcProperty}, func() {
			b.WithTowerDataCleanup(func() {
				b.Ctx.AddLocalScope(towerdata.NewLocalScope())
				for _, cp := range p.ContextParameters {
					if s := b.valueParameterSymbol(hir.FileRef(cp)); s != 0 {
						b.Ctx.StoreVariable(b.Decl(hir.FileRef(cp)).Name, s)
					}
				}
				b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcPropertyAccessor}, func() {
					params := b.parametersOf(ar, a.ValueParameters)
					contextValues := b.contextParameterValues(pr, p.ContextParameters)
					b.WithLabelAndReceiverType(label, propertySym, receiver, contextValues, func() {
						b.WithTowerDataCleanup(func() {
							b.Ctx.AddLocalScope(towerdata.NewLocalScope())
							for _, x := range params {
								if propertyType != 0 {
									x.symbol.Data().ReturnType.Set(propertyType)
								}
								b.Ctx.StoreVariable(x.name, x.symbol)
							}
							f()
						})
					})
				})
			})
		})
	})
	return true
}

// transformAccessor is transformAccessor (withPropertyAccessor; propertyType 0: unknown).
func (b *Transformer) transformAccessor(property hir.DeclRef, propertySym sema.CallableSymbol, accessor hir.DeclRef, propertyType sema.TypeId) {
	a := *b.Decl(accessor).Kind.(*hir.AccessorDecl)
	sym := b.accessorSymbol(accessor)
	if sym == 0 {
		return
	}
	p := b.Decl(property).Kind.(*hir.PropertyDecl)
	contextParams, hasDelegate := append([]sema.DeclId(nil), p.ContextParameters...), p.Delegate != nil
	key := b.DeclRefKey(accessor)
	cfaMark := b.cfaMark()
	var receiver sema.TypeId
	if sig := SignatureOf(propertySym); sig != nil {
		receiver = sig.Receiver
	}
	label := b.Decl(property).Name
	hasBody := a.Body != nil && !a.IsDefault
	b.WithTowerDataCleanup(func() {
		if hasBody || !a.IsGetter {
			b.Ctx.AddLocalScope(towerdata.NewLocalScope())
		}
		if hasBody {
			for _, cp := range contextParams {
				cr := sameArena(property, cp)
				if s := b.valueParameterSymbol(cr); s != 0 {
					b.Ctx.StoreVariable(b.Decl(cr).Name, s)
				}
			}
			// returnTypeRef !is FirImplicitTypeRef: declared, or already inferred from the
			// initializer (implicit types are resolved before the accessors).
			_, hasReturnType := propertySym.Data().ReturnType.Get()
			if receiver == 0 && hasReturnType && !hasDelegate && len(contextParams) == 0 {
				if bf := backingFieldOf(propertySym); bf != 0 {
					b.Ctx.StoreBackingField(bf)
				}
			}
		}
		b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcPropertyAccessor}, func() {
			// The annotations of an accessor without a body too (@get:A(x) val p = 0: the raw
			// builder moves them to the default accessor), and of the setter's parameter.
			if !b.ImplicitTypeOnly {
				b.transformDeclarationAnnotations(accessor)
				if accessor.IsFile {
					for _, vp := range a.ValueParameters {
						b.transformDeclarationAnnotations(sameArena(accessor, vp))
					}
				}
			}
			if !hasBody {
				return
			}
			params := b.parametersOf(accessor, a.ValueParameters)
			// withLabelAndReceiverType(property.name, property, ...): the property's context
			// parameters are implicit values of its accessors.
			contextValues := b.contextParameterValues(property, contextParams)
			b.DFA.EnterFunction(b.DfaHost(), key)
			b.WithLabelAndReceiverType(label, propertySym, receiver, contextValues, func() {
				b.WithTowerDataCleanup(func() {
					b.Ctx.AddLocalScope(towerdata.NewLocalScope())
					for _, x := range params {
						if propertyType != 0 {
							x.symbol.Data().ReturnType.Set(propertyType)
						}
						b.Ctx.StoreVariable(x.name, x.symbol)
					}
					// The setter parameter annotations of a local property are resolved in the
					// accessor's scope, as those of local functions (KT-78002).
					if !accessor.IsFile && !b.ImplicitTypeOnly {
						for _, vp := range a.ValueParameters {
							b.transformDeclarationAnnotations(sameArena(accessor, vp))
						}
					}
					body := *a.Body
					var root sema.ExprId
					b.withFullResolution(func() {
						_, root = b.resolveCode(body, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, calls.ContextIndependent) })
					})
					if !accessor.IsFile {
						if ad, ok := b.Arena.Decl(accessor.Id).Kind.(*hir.AccessorDecl); ok {
							ad.Body = &hir.Code{Body: body.Body, Root: root}
						}
					}
					if _, known := sym.Data().ReturnType.Get(); a.IsGetter && !known && !b.DeferGetterReturnType {
						sym.Data().ReturnType.Set(b.implicitReturnTypeFromAccessorBody(accessor, sym, body))
					}
				})
			})
			g, ok := b.DFA.ExitFunction(b.DfaHost(), key)
			cfg := &b.DFA.GraphBuilder.Cfg
			b.recordUnreachableCode(cfg, key, g, ok)
			b.cfaFunctionCompleted(cfg, key, g, ok, cfaMark)
		})
	})
}

func (b *Transformer) implicitReturnTypeFromAccessorBody(accessor hir.DeclRef, sym sema.CallableSymbol, body hir.Code) sema.TypeId {
	// Only an expression body gives the type: get() { return 1 } has the same shape as the
	// desugared get() = 1.
	a, ok := b.Decl(accessor).Kind.(*hir.AccessorDecl)
	if ok && a.HasExpressionBody {
		if t := b.accessorBodyResultType(accessor, body); t != 0 {
			return b.ApproximateDeclarationType(sym, t, false)
		}
	}
	return errorTypeOf("getter without expression body")
}

func singleReturnType(arena *hir.Body, root sema.ExprId) sema.TypeId {
	blk, ok := arena.Expr(root).Kind.(*hir.Block)
	if !ok || len(blk.Statements) != 1 || blk.Statements[0].IsDecl {
		return 0
	}
	ret, ok := arena.Expr(blk.Statements[0].Expr).Kind.(*hir.Return)
	if !ok {
		return 0
	}
	return arena.Expr(ret.Result).Ty
}

// accessorBodyResultType is the type of the returned expression of an expression-bodied
// accessor (0: none).
func (b *Transformer) accessorBodyResultType(accessor hir.DeclRef, body hir.Code) sema.TypeId {
	if !accessor.IsFile {
		root := body.Root
		if a, ok := b.Decl(accessor).Kind.(*hir.AccessorDecl); ok && a.Body != nil {
			root = a.Body.Root
		}
		return singleReturnType(&b.Arena, root)
	}
	if b.DeferredPublication != nil {
		for _, rb := range *b.DeferredPublication {
			if rb.Body == body.Body {
				return singleReturnType(&rb.Arena, rb.Root)
			}
		}
	}
	if rb := b.Phase.Resolved(b.File.Id, body.Body); rb != nil {
		return singleReturnType(&rb.Arena, rb.Root)
	}
	return 0
}

// transformBackingField is transformBackingField with an explicit initializer (field = ...). The
// initializer is resolved against the field's own type when it has one, else against the
// property type; an explicit field without a type gets the initializer's type.
func (b *Transformer) transformBackingField(property, r hir.DeclRef, field sema.CallableSymbol, propertyType sema.TypeId) {
	k, ok := b.Decl(r).Kind.(*hir.BackingFieldDecl)
	if !ok {
		return
	}
	initializer, isDefault := k.Initializer, k.IsDefault
	// @field:A(x) and @delegate:A(x) (the raw builder moves them to the field).
	if !b.ImplicitTypeOnly {
		b.transformDeclarationAnnotations(r)
	}
	var fieldType sema.TypeId
	if field != 0 {
		fieldType = returnTypeOrZero(field)
	}
	var initializerType sema.TypeId
	if initializer != nil {
		init := *initializer
		expected := fieldType
		if expected == 0 {
			expected = propertyType
		}
		mode := withExpectedTypeOrIndependent(expected)
		transform := func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, mode) }
		// Published by the IMPLICIT_TYPES phase when the field type is implicit (as property
		// initializers): replayed for the graph of the file or class.
		if b.cfaInitializerNeedsReplay(property, init) {
			initializerType, _ = b.cfaReplay(init, transform)
		} else {
			initializerType, _ = b.resolveCode(init, transform)
		}
	}
	if field == 0 || isDefault || fieldType != 0 {
		return
	}
	var t sema.TypeId
	if initializerType != 0 {
		t = b.ApproximateDeclarationType(field, initializerType, false)
	} else {
		t = errorTypeOf("Cannot infer variable type without an initializer")
	}
	field.Data().ReturnType.Set(t)
}

// provideDelegateInSessionIfSuccessful is getResolvedProvideDelegateIfSuccessful inside a
// delegate inference session: the call is resolved without completion and selected when its
// candidate is successful (0: not successful).
func (b *Transformer) provideDelegateInSessionIfSuccessful(provideDelegateCall, delegate sema.ExprId) sema.ExprId {
	diagnostics := len(b.Diagnostics)
	b.SetExplicitReceiver(provideDelegateCall, delegate)
	call := b.transformFunctionCallInternal(provideDelegateCall, calls.ReceiverResolution, CallProvideDelegate)
	c := b.Calls.candidateOf(b.Xref(call))
	if c != nil {
		k := c.Symbol().Kind
		if k != calls.SymbolErrorFunction && k != calls.SymbolErrorProperty && c.IsSuccessful() {
			ty := calls.InitialTypeOfCandidate(b.callHost(), c)
			if b.InferenceSession == nil || b.InferenceSession.Delegate == nil {
				panic("body: provideDelegate outside a delegate session")
			}
			b.SetTy(call, b.InferenceSession.Delegate.ProvideDelegateResultType(c, ty))
			b.detachImplicitInvokeOfProvideDelegate(call, delegate)
			return call
		}
	}
	b.Diagnostics = b.Diagnostics[:diagnostics]
	return 0
}

// detachImplicitInvokeOfProvideDelegate: resolveCallAndSelectCandidate turns a call resolved to
// `receiver.invoke(...)` into a copy (copyAsImplicitInvokeCall), which the delegate session
// completes, while getResolvedProvideDelegateIfSuccessful keeps the original provideDelegate
// call: its explicit receiver stays the delegate, its callee the reference with the candidate,
// and it gets no receivers (so no NOT_FUNCTION_AS_OPERATOR on a provideDelegate property).
func (b *Transformer) detachImplicitInvokeOfProvideDelegate(call, delegate sema.ExprId) {
	k, ok := b.Kind(call).(*hir.Call)
	if !ok || !k.IsImplicitInvoke {
		return
	}
	invoke := *k
	invoke.Arguments = slices.Clone(k.Arguments)
	detached := b.Alloc(b.E(call).Source, &invoke, b.Ty(call))
	b.InferenceSession.Delegate.RetargetPartiallyResolvedCall(b.Xref(call), b.Xref(detached))
	k.ExplicitReceiver = delegate
	k.IsImplicitInvoke = false
}

// transformFileDelegatedProperty: file properties own several arenas; keep all of them private
// until the delegate session has completed and written its results.
func (b *Transformer) transformFileDelegatedProperty(r hir.DeclRef, sym sema.CallableSymbol, delegate hir.Code, getter, setter sema.DeclId, hasImplicitType bool) (bool, bool) {
	var declared sema.TypeId
	if !hasImplicitType {
		declared = returnTypeOrZero(sym)
	}
	var root sema.ExprId
	resolved := b.WithPrivateBody(delegate, func(sema.ExprId) {
		root = b.transformDelegatedPropertyAccessors(r, sym, delegate, getter, setter, declared, false)
	})
	resolved.Root = root
	b.Phase.Publish(b.File.Id, resolved)
	return getter != 0, setter != 0
}

// transformDelegatedPropertyAccessors is transformPropertyAccessorsWithDelegate: resolve the
// delegate in dependent mode, then provideDelegate/getValue (and setValue only for explicitly
// typed properties) in one inference session. Publish property/accessor types only after
// completion (declared 0: implicit type).
func (b *Transformer) transformDelegatedPropertyAccessors(r hir.DeclRef, sym sema.CallableSymbol, delegate hir.Code, getter, setter sema.DeclId, declared sema.TypeId, isLocalVariable bool) sema.ExprId {
	isFile := r.IsFile
	b.DFA.EnterDelegateExpression()
	root := delegate.Root
	expression := root
	var provideDelegateCall sema.ExprId
	if w, ok := b.Kind(root).(*hir.WrappedDelegate); ok {
		expression, provideDelegateCall = w.Expression, w.ProvideDelegateCall
	}
	delegateMode := calls.Mode{Kind: calls.ModeDelegate}
	var e sema.ExprId
	if !isLocalVariable {
		b.ForPropertyInitializer(func() { e = b.TransformExpr(expression, delegateMode) })
	} else {
		e = b.TransformExpr(expression, delegateMode)
	}
	b.approximateIntegerLiteralAndOperator(e, 0)
	session := calls.NewDelegateSession(b.callHost(), b.Xref(e), true)
	outer := b.InferenceSession
	b.InferenceSession = &calls.InferenceSession{Delegate: session}
	if provideDelegateCall != 0 {
		if call := b.provideDelegateInSessionIfSuccessful(provideDelegateCall, e); call != 0 {
			e = call
		}
		b.Kind(root).(*hir.WrappedDelegate).Expression = e
	} else {
		root = e
	}
	if t := b.Ty(e); t != 0 {
		b.SetTy(root, t)
	}
	if !r.IsFile {
		if pd, ok := b.Arena.Decl(r.Id).Kind.(*hir.PropertyDecl); ok {
			pd.Delegate = &hir.Code{Body: delegate.Body, Root: root}
		}
	}
	if declared != 0 && getter != 0 {
		if gs := b.accessorSymbol(sameArena(r, getter)); gs != 0 {
			gs.Data().ReturnType.Set(declared)
		}
	}
	var previousBodies *[]*ResolvedBody
	if isFile {
		previousBodies = b.DeferredPublication
		b.DeferredPublication = &[]*ResolvedBody{}
	}
	deferred := b.DeferGetterReturnType
	b.DeferGetterReturnType = true
	if getter != 0 {
		b.transformAccessor(r, sym, sameArena(r, getter), declared)
	}
	if declared != 0 && setter != 0 {
		b.transformAccessor(r, sym, sameArena(r, setter), declared)
	}
	b.DeferGetterReturnType = deferred
	b.InferenceSession = outer
	currentType := declared
	if currentType == 0 && getter != 0 {
		g := sameArena(r, getter)
		if a, ok := b.Decl(g).Kind.(*hir.AccessorDecl); ok && a.Body != nil {
			currentType = b.accessorBodyResultType(g, *a.Body)
		}
	}
	completion := session.CompleteSessionOrPostponeIfNonRoot(b.callHost())
	completed := !completion.Postponed
	if completed {
		for _, w := range completion.Writes {
			b.applyCompletionWrite(w)
		}
		// Delegate-field accesses are leaves, so the call results writer does not visit their
		// types. They must carry the completed delegate type too.
		substituteFields := func(arena *hir.Body) {
			for i := range arena.Exprs {
				x := &arena.Exprs[i]
				if q, ok := x.Kind.(*hir.QualifiedAccess); ok && q.Callee.Kind == hir.RefDelegateField && q.Callee.Target == r && x.Ty != 0 {
					x.Ty = ts.SubstituteOrSelf(completion.Substitutor, b.TC, x.Ty)
				}
			}
		}
		substituteFields(&b.Arena)
		if b.DeferredPublication != nil {
			for _, rb := range *b.DeferredPublication {
				substituteFields(&rb.Arena)
			}
		}
		if currentType != 0 {
			currentType = ts.SubstituteOrSelf(completion.Substitutor, b.TC, currentType)
		}
	}
	if w, ok := b.Kind(root).(*hir.WrappedDelegate); ok {
		e = w.Expression
	} else {
		e = root
	}
	if t := b.Ty(e); t != 0 {
		b.SetTy(root, t)
	}
	if declared == 0 {
		var t sema.TypeId
		if currentType != 0 {
			t = b.ApproximateDeclarationType(sym, currentType, !isFile)
		} else {
			t = errorTypeOf("delegated property without getter type")
		}
		sym.Data().ReturnType.Set(t)
	}
	t := returnTypeOrZero(sym)
	if t != 0 {
		b.storePropertyTypeInAccessors(r, getter, setter, t)
	}
	if declared == 0 && setter != 0 {
		b.transformAccessor(r, sym, sameArena(r, setter), t)
	}
	if completed {
		b.analyzeRemainingLambdaArguments(e)
	}
	b.DFA.ExitDelegateExpression(b.DfaHost(), b.Xref(root))
	if isFile {
		bodies := *b.DeferredPublication
		b.DeferredPublication = previousBodies
		// A replay (cfaReplay) only rebuilds the graph nodes: the accessor bodies are published
		// already.
		if !b.cfaIsReplaying() {
			for _, rb := range bodies {
				b.Phase.Publish(b.File.Id, rb)
			}
		}
	}
	return root
}

func (b *Transformer) transformLocalVariable(r hir.DeclRef) {
	d := r.Id
	p := *b.Arena.Decl(d).Kind.(*hir.PropertyDecl)
	name := b.Arena.Decl(d).Name
	sym := b.createLocalVariableSymbol(d, name, sema.CallableLocalVariable)
	key := b.Dkey(d)
	b.DFA.EnterLocalVariableDeclaration(b.DfaHost(), key)
	// The annotations of the type ref are transformed once, with the other annotations of the
	// variable (transformDeclarationAnnotations): transformed here too, the arguments of an
	// unresolved one were resolved twice, and an anonymous object among them joined the flows of
	// two fake graphs (the Rust port panics: "no common ancestor of flows").
	deferred := b.DeferTypeAnnotations
	b.DeferTypeAnnotations = true
	declared, ok := b.ResolveTypeRefInBody(p.ReturnType)
	b.DeferTypeAnnotations = deferred
	if !ok {
		declared = 0
	}
	if declared != 0 {
		sym.Data().ReturnType.Set(declared)
	}
	b.transformDeclarationAnnotations(r)
	switch {
	case p.Delegate != nil:
		// transformPropertyAccessorsWithDelegate: the type of an implicitly typed delegated
		// variable is the type of its getter (getValue).
		b.createLocalVariableAccessorSymbols(d, sym)
		b.transformDelegatedPropertyAccessors(r, sym, *p.Delegate, p.Getter, p.Setter, declared, true)
	case p.Initializer != nil:
		init := *p.Initializer
		root := b.TransformExpr(init.Root, withExpectedTypeOrIndependent(declared))
		if pd, ok := b.Arena.Decl(d).Kind.(*hir.PropertyDecl); ok {
			pd.Initializer = &hir.Code{Body: init.Body, Root: root}
		}
		if declared == 0 {
			t := b.Ty(b.UnwrapSmartcastExpression(root))
			sym.Data().ReturnType.Set(b.variableTypeFromInitializer(sym, t, true))
		}
	case declared == 0:
		// buildErrorTypeRef { diagnostic = ConeLocalVariableNoTypeOrInitializer; source = variable.source }
		diagnostic := ConeDiagnostic{Kind: ConeLocalVariableNoTypeOrInitializer, Callable: sym}
		sym.Data().ReturnType.Set(b.ErrorType(&diagnostic))
		id := b.Cone(diagnostic)
		b.Arena.TypeRef(p.ReturnType).Source = b.Arena.Decl(d).Source
		b.BodyTypeRefErrors = append(b.BodyTypeRefErrors, TypeRefError{p.ReturnType, id})
	}
	if t, ok := sym.Data().ReturnType.Get(); ok {
		b.Arena.TypeRef(p.ReturnType).Ty = t
	}
	// transformOtherChildren: the type parameters a local variable may declare (an error,
	// LOCAL_VARIABLE_WITH_TYPE_PARAMETERS) get their bounds resolved in the enclosing scope.
	if len(p.TypeParameters) > 0 {
		tps := append([]sema.DeclId(nil), p.TypeParameters...)
		b.createLocalTypeParameters(tps)
		b.resolveLocalTypeParameterBounds(tps)
	}
	b.Ctx.StoreVariable(name, sym)
	pd := b.Arena.Decl(d).Kind.(*hir.PropertyDecl)
	var initializer = pd.Initializer
	if initializer == nil {
		initializer = pd.Delegate
	}
	var initRef dfa.ExprRef
	if initializer != nil {
		initRef = b.Xref(initializer.Root)
	}
	b.DFA.ExitLocalVariableDeclaration(b.DfaHost(), key, sym, initRef, initializer != nil, declared != 0)
	b.cfaDeclareLocal(sym)
	// requiresInitialization(isForInitialization = false)
	if p.Initializer == nil && p.Delegate == nil && !p.IsCatchParameter {
		b.cfaDeclareUninitializedLocal(sym)
	}
}
