package body

// FirDeclarationsResolveTransformer.kt, continued: functions, constructors, initializers, enum
// entries and fields.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type namedParam struct {
	ref    hir.DeclRef
	name   sema.Name
	symbol sema.CallableSymbol
}

// parametersOf are the value parameters of a function as (decl, name, symbol).
func (b *Transformer) parametersOf(owner hir.DeclRef, params []sema.DeclId) []namedParam {
	out := make([]namedParam, 0, len(params))
	for _, p := range params {
		pr := sameArena(owner, p)
		if s := b.valueParameterSymbol(pr); s != 0 {
			out = append(out, namedParam{pr, b.Decl(pr).Name, s})
		}
	}
	return out
}

func (b *Transformer) typeRefOf(r hir.DeclRef, t sema.TypeRefId) *hir.TypeRef {
	if r.IsFile {
		return b.File.Arena.TypeRef(t)
	}
	return b.Arena.TypeRef(t)
}

// transformNamedFunction is transformNamedFunction.
func (b *Transformer) transformNamedFunction(r hir.DeclRef) {
	f := *b.Decl(r).Kind.(*hir.FunctionDecl)
	hasImplicitType := isImplicitTypeRef(b.typeRefOf(r, f.ReturnType))
	if !hasImplicitType && b.ImplicitTypeOnly {
		return
	}
	sym := b.callableSymbolOf(r)
	// A body completed while inferring the return type does not complete its parameter
	// defaults. Like FIR's transformFunctionContent, resolve the signature content in the full
	// pass; resolveCode reuses the completed body.
	name := b.Decl(r).Name
	if c := b.Ctx.ContainerIfAny(); !r.IsFile && (c == nil || c.Kind != ContainerClass) {
		b.Ctx.StoreFunction(name, sym)
	}
	run := func() {
		key := b.DeclRefKey(r)
		cfaMark := b.cfaMark()
		// A body published by the IMPLICIT_TYPES phase was analyzed there (see cfa).
		cfaBodyIsPublished := r.IsFile && f.Body != nil && b.Phase.Resolved(b.File.Id, f.Body.Body) != nil
		b.WithTypeParametersOf(sym.Data().TypeParameters, func() {
			b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcFunction}, func() {
				if !b.ImplicitTypeOnly {
					b.transformDeclarationAnnotations(r)
					// The parameter annotations of non-local functions are resolved in the
					// ANNOTATION_ARGUMENTS phase, outside the scope of the parameters; those of local
					// functions in their body's (kotlinc 2.4 resolves @A(x) x: T of a local function
					// to the parameter, KT-78002).
					if r.IsFile {
						for _, p := range f.ValueParameters {
							b.transformDeclarationAnnotations(sameArena(r, p))
						}
					}
				}
				b.forFunctionBody(r, sym, f.ContextParameters, f.ValueParameters, func() {
					b.DFA.EnterFunction(b.DfaHost(), key)
					b.transformValueParameterDefaultValues(r, f.ValueParameters, !r.IsFile)
					if f.Body != nil {
						body := *f.Body
						var root sema.ExprId
						b.withFullResolution(func() {
							_, root = b.resolveCode(body, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, calls.ContextIndependent) })
						})
						if !r.IsFile {
							if fd, ok := b.Arena.Decl(r.Id).Kind.(*hir.FunctionDecl); ok {
								fd.Body = &hir.Code{Body: body.Body, Root: root}
							}
						}
					}
					g, ok := b.DFA.ExitFunction(b.DfaHost(), key)
					cfg := &b.DFA.GraphBuilder.Cfg
					b.recordUnreachableCode(cfg, key, g, ok)
					if cfaBodyIsPublished {
						b.cfaDiscard(cfaMark)
					} else {
						b.cfaFunctionCompleted(cfg, key, g, ok, cfaMark)
					}
				})
			})
		})
	}
	// A local function calling itself while its return type is inferred sees the recursion error
	// type too (fun f() = f(): TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM).
	if hasImplicitType {
		b.Phase.withComputing(sym, run)
	} else {
		run()
	}
	if _, ok := sym.Data().ReturnType.Get(); hasImplicitType && !ok {
		sym.Data().ReturnType.Set(b.implicitReturnTypeFromBody(r, sym, f.Body))
	}
}

// implicitReturnTypeFromBody is the type of a function's single return statement
// (transformFunctionWithGivenSignature), approximated (approximateDeclarationType).
func (b *Transformer) implicitReturnTypeFromBody(r hir.DeclRef, sym sema.CallableSymbol, body *hir.Code) sema.TypeId {
	if body == nil {
		return errorTypeOf("empty body")
	}
	read := func(arena *hir.Body, root sema.ExprId) sema.TypeId {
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
	var t sema.TypeId
	if !r.IsFile {
		root := body.Root
		if f, ok := b.Decl(r).Kind.(*hir.FunctionDecl); ok && f.Body != nil {
			root = f.Body.Root
		}
		t = read(&b.Arena, root)
	} else if rb := b.Phase.Resolved(b.File.Id, body.Body); rb != nil {
		t = read(&rb.Arena, rb.Root)
	}
	if t == 0 {
		return errorTypeOf("empty body")
	}
	return b.ApproximateDeclarationType(sym, t, !r.IsFile)
}

func (b *Transformer) isLegacyContextReceiver(r hir.DeclRef) bool {
	v, ok := b.Decl(r).Kind.(*hir.ValueParameterDecl)
	return ok && v.Kind == hir.ParamLegacyContextReceiver
}

// forFunctionBody is forFunctionBody + withParameters: a local scope with the context and value
// parameters, the extension receiver and context parameters as implicit values.
func (b *Transformer) forFunctionBody(r hir.DeclRef, sym sema.CallableSymbol, contextParams, valueParams []sema.DeclId, f func()) {
	label := b.Decl(r).Name
	params := b.parametersOf(r, valueParams)
	contexts := b.parametersOf(r, contextParams)
	var receiver sema.TypeId
	if sig := SignatureOf(sym); sig != nil {
		receiver = sig.Receiver
	}
	contextValues := make([]ContextParameterValue, len(contexts))
	for i, c := range contexts {
		contextValues[i] = ContextParameterValue{Parameter: c.symbol, Type: b.ReturnTypeOf(c.symbol), IsLegacy: b.isLegacyContextReceiver(c.ref)}
	}
	b.WithTowerDataCleanup(func() {
		b.Ctx.AddLocalScope(towerdata.NewLocalScope())
		for _, list := range [][]namedParam{contexts, params} {
			for _, p := range list {
				if !b.isLegacyContextReceiver(p.ref) {
					b.Ctx.StoreVariable(p.name, p.symbol)
				}
			}
		}
		b.WithLabelAndReceiverType(label, sym, receiver, contextValues, f)
	})
}

// forSecondaryConstructorBody is forConstructorBody of a secondary constructor: its parameters as
// a local scope.
func (b *Transformer) forSecondaryConstructorBody(r hir.DeclRef, valueParams []sema.DeclId, f func()) {
	scope := b.constructorParametersScopeOf(b.parametersOf(r, valueParams))
	b.WithTowerDataCleanup(func() {
		b.Ctx.AddLocalScope(scope)
		f()
	})
}

func (b *Transformer) constructorParametersScopeOf(params []namedParam) towerdata.LocalScope {
	names := make([]sema.Name, len(params))
	syms := make([]sema.CallableSymbol, len(params))
	for i, p := range params {
		names[i], syms[i] = p.name, p.symbol
	}
	return ConstructorParametersScope(names, syms)
}

// addConstructorParametersContext is forConstructorParametersOrDelegatedConstructorCallChildren:
// the constructor's parameters, and for secondary constructors without
// ImprovedResolutionInSecondaryConstructors the inaccessible (but applicable) receiver of the
// owning class.
func (b *Transformer) addConstructorParametersContext(isPrimary bool, owningClass sema.ClassSymbol, params []namedParam) {
	if owningClass != 0 && !isPrimary && !b.Supports(ts.ImprovedResolutionInSecondaryConstructors) {
		v := towerdata.NewInaccessible(owningClass, memberscope.DefaultType(owningClass), hir.InaccessibleSecondaryConstructor, sema.SourceNone)
		b.Ctx.AddReceiver(owningClass.ClassId().ShortName(), v)
	}
	b.Ctx.AddLocalScope(b.constructorParametersScopeOf(params))
}

// transformValueParameterDefaultValues is transformValueParameter for the default values of a
// function's parameters (and their annotations when annotations).
func (b *Transformer) transformValueParameterDefaultValues(owner hir.DeclRef, params []sema.DeclId, annotations bool) {
	if b.ImplicitTypeOnly {
		return
	}
	// insideAnnotationConstructorDeclaration.
	insideAnnotationConstructorDeclaration := false
	if n := len(b.Ctx.Containers); n > 0 {
		if c := b.Ctx.Containers[n-1]; c.Kind == ContainerCallable && c.CallableKind == CcConstructor {
			insideAnnotationConstructorDeclaration = b.isAnnotationClassConstructor(c.Callable)
		}
	}
	for _, p := range params {
		pr := sameArena(owner, p)
		vp, ok := b.Decl(pr).Kind.(*hir.ValueParameterDecl)
		if !ok {
			continue
		}
		if annotations {
			b.transformDeclarationAnnotations(pr)
		}
		vp = b.Decl(pr).Kind.(*hir.ValueParameterDecl)
		if vp.DefaultValue == nil {
			continue
		}
		def := *vp.DefaultValue
		mode := calls.ContextIndependent
		if s := b.valueParameterSymbol(pr); s != 0 {
			if t, ok := s.Data().ReturnType.Get(); ok {
				mode = calls.WithExpectedType(t)
				if insideAnnotationConstructorDeclaration {
					// arrayLiteralPosition = AnnotationParameter (transformValueParameter).
					mode.ArrayLiteralPosition = calls.AnnotationParameterPosition
				}
			}
		}
		pkey := b.DeclRefKey(pr)
		b.DFA.EnterValueParameter(b.DfaHost(), pkey)
		_, root := b.resolveCode(def, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, mode) })
		b.DFA.ExitValueParameter(b.DfaHost(), pkey)
		if !pr.IsFile {
			if v, ok := b.Arena.Decl(pr.Id).Kind.(*hir.ValueParameterDecl); ok {
				v.DefaultValue = &hir.Code{Body: def.Body, Root: root}
			}
		}
	}
}

// isAnnotationClassConstructor: constructor is a constructor of an annotation class.
func (b *Transformer) isAnnotationClassConstructor(constructor sema.CallableSymbol) bool {
	t, ok := constructor.Data().ReturnType.Get()
	if !ok || t.ClassId() == 0 {
		return false
	}
	c, ok := b.R.ClassLike(b.Session, t.ClassId())
	if !ok {
		return false
	}
	like := c.Data().Like
	return like.Tag == sema.LikeClass && like.Class == sema.KindAnnotationClass
}

func (b *Transformer) lastContainingClass() sema.ClassSymbol {
	if n := len(b.Ctx.ContainingClassDeclarations); n > 0 {
		return b.Ctx.ContainingClassDeclarations[n-1]
	}
	return 0
}

// transformConstructor is transformConstructor.
func (b *Transformer) transformConstructor(r hir.DeclRef) {
	if b.ImplicitTypeOnly {
		return
	}
	c := *b.Decl(r).Kind.(*hir.ConstructorDecl)
	sym := b.callableSymbolOf(r)
	owningClass := b.lastContainingClass()
	key := b.DeclRefKey(r)
	cfaMark := b.cfaMark()
	// withAnnotationContext around the primary constructor of an annotation class
	// (useArrayLiteralResolution()): its default values are annotation arguments.
	annotationContext := c.IsPrimary && b.useArrayLiteralResolution() && b.isAnnotationClassConstructor(sym)
	oldAnnotationContext := b.Ctx.IsInsideAnnotationContext
	if annotationContext {
		b.Ctx.IsInsideAnnotationContext = true
	}
	// forConstructor
	b.DFA.EnterFunction(b.DfaHost(), key)
	b.WithTowerDataMode(ModeConstructorHeader, func() {
		b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcConstructor}, func() {
			b.transformDeclarationAnnotations(r)
			params := b.parametersOf(r, c.ValueParameters)
			// forConstructorParameters
			b.WithTowerDataCleanup(func() {
				b.addConstructorParametersContext(c.IsPrimary, owningClass, params)
				b.transformValueParameterDefaultValues(r, c.ValueParameters, true)
			})
			// transformDelegatedConstructor
			if c.DelegatedCall != nil {
				call := *c.DelegatedCall
				var root sema.ExprId
				// forDelegatedConstructorCallChildren
				b.WithTowerDataCleanup(func() {
					b.addConstructorParametersContext(c.IsPrimary, owningClass, params)
					_, root = b.resolveCode(call, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, calls.ContextIndependent) })
				})
				if !r.IsFile {
					if cd, ok := b.Arena.Decl(r.Id).Kind.(*hir.ConstructorDecl); ok {
						cd.DelegatedCall = &hir.Code{Body: call.Body, Root: root}
					}
				}
			}
			// forConstructorBody
			if c.Body != nil {
				body := *c.Body
				scope := b.constructorParametersScopeOf(params)
				var root sema.ExprId
				run := func() {
					b.WithTowerDataCleanup(func() {
						b.Ctx.AddLocalScope(scope)
						_, root = b.resolveCode(body, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, calls.ContextIndependent) })
					})
				}
				if c.IsPrimary {
					run()
				} else {
					b.WithTowerDataMode(ModeRegular, run)
				}
				if !r.IsFile {
					if cd, ok := b.Arena.Decl(r.Id).Kind.(*hir.ConstructorDecl); ok {
						cd.Body = &hir.Code{Body: body.Body, Root: root}
					}
				}
			}
		})
	})
	b.Ctx.IsInsideAnnotationContext = oldAnnotationContext
	g, ok := b.DFA.ExitFunction(b.DfaHost(), key)
	cfg := &b.DFA.GraphBuilder.Cfg
	b.recordUnreachableCode(cfg, key, g, ok)
	b.cfaFunctionCompleted(cfg, key, g, ok, cfaMark)
}

// transformAnonymousInitializer is transformAnonymousInitializer (withAnonymousInitializer).
func (b *Transformer) transformAnonymousInitializer(r hir.DeclRef) {
	if b.ImplicitTypeOnly {
		return
	}
	k := b.Decl(r).Kind.(*hir.AnonymousInitializerDecl)
	b.transformDeclarationAnnotations(r)
	if k.Body == nil {
		return
	}
	body := *k.Body
	key := b.DeclRefKey(r)
	class := b.lastContainingClass()
	b.WithTowerDataCleanup(func() {
		if scope := b.Ctx.Regular.PrimaryConstructorPureParametersScope; scope != nil {
			b.Ctx.AddLocalScope(*scope)
		}
		b.Ctx.AddLocalScope(towerdata.NewLocalScope())
		if class != 0 {
			b.Ctx.ReplaceTowerDataContext(b.Ctx.TowerDataContext().AddAnonymousInitializer(class))
		}
		b.WithContainer(Container{Kind: ContainerAnonymousInitializer, Decl: key}, func() {
			b.DFA.EnterInitBlock(b.DfaHost(), key)
			_, root := b.resolveCode(body, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, calls.ContextIndependent) })
			b.DFA.ExitInitBlock(b.DfaHost(), key)
			if !r.IsFile {
				if ai, ok := b.Arena.Decl(r.Id).Kind.(*hir.AnonymousInitializerDecl); ok {
					ai.Body = &hir.Code{Body: body.Body, Root: root}
				}
			}
		})
	})
}

// transformEnumEntry is transformEnumEntry (withEnumEntry).
func (b *Transformer) transformEnumEntry(r hir.DeclRef) {
	if b.ImplicitTypeOnly {
		return
	}
	k := b.Decl(r).Kind.(*hir.EnumEntryDecl)
	b.transformDeclarationAnnotations(r)
	if k.Initializer == nil {
		return
	}
	init := *k.Initializer
	sym := b.callableSymbolOf(r)
	key := b.DeclRefKey(r)
	b.WithTowerDataMode(ModeEnumEntry, func() {
		b.WithContainer(Container{Kind: ContainerCallable, Callable: sym, Decl: key, CallableKind: CcEnumEntry}, func() {
			b.DFA.EnterEnumEntry(b.DfaHost(), key)
			b.resolveCode(init, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, calls.ContextIndependent) })
			b.DFA.ExitEnumEntry(b.DfaHost(), key)
		})
	})
}

// transformField is transformField (supertype delegation fields $$delegate_N).
func (b *Transformer) transformField(r hir.DeclRef) {
	if b.ImplicitTypeOnly {
		return
	}
	k := b.Decl(r).Kind.(*hir.FieldDecl)
	initializer, typeRef := k.Initializer, k.TypeRef
	var expected sema.TypeId
	if r.IsFile {
		if s := b.FileDeclSymbol(r.Id); s.Kind == resolver.DeclCallable {
			expected, _ = s.Callable.Data().ReturnType.Get()
		} else {
			// A $$delegate_N field of a class of the file has no symbol: its type ref is the
			// delegated super type ref, already resolved with the class's super types.
			expected = b.delegatedSuperTypeOfFileField(r.Id)
		}
	} else {
		expected, _ = b.ResolveTypeRefInBody(typeRef)
	}
	mode := withExpectedTypeOrIndependent(expected)
	b.WithTowerDataMode(ModeConstructorHeader, func() {
		b.WithTowerDataCleanup(func() {
			if scope := b.Ctx.Regular.PrimaryConstructorAllParametersScope; scope != nil {
				b.Ctx.AddLocalScope(*scope)
			}
			key := b.DeclRefKey(r)
			b.DFA.EnterField(b.DfaHost(), key)
			// withContainer(field) of transformField: the field is the container of its
			// initializer, so the vals declared in it are local variables, not class members.
			var root sema.ExprId
			b.WithContainer(Container{Kind: ContainerField, Decl: key}, func() {
				_, root = b.resolveCode(initializer, func(root sema.ExprId) sema.ExprId { return b.TransformExpr(root, mode) })
			})
			// The resolved root (a smart cast may wrap it) replaces the raw one of a local field.
			if !r.IsFile {
				if fd, ok := b.Arena.Decl(r.Id).Kind.(*hir.FieldDecl); ok {
					fd.Initializer.Root = root
				}
			}
			b.DFA.ExitField(b.DfaHost(), key)
		})
	})
}

// delegatedSuperTypeOfFileField is the resolved super type a delegate field d of the containing
// class of the file stands for (DelegateFields maps it to the index of its super type ref; 0:
// none).
func (b *Transformer) delegatedSuperTypeOfFileField(d sema.DeclId) sema.TypeId {
	c := b.Ctx.ContainerIfAny()
	if c == nil || c.Kind != ContainerClass || c.Decl.Body != 0 {
		return 0
	}
	k, ok := b.File.Arena.Decl(c.Decl.Decl).Kind.(*hir.ClassDecl)
	if !ok {
		return 0
	}
	for _, f := range k.DelegateFields {
		if f.Field != d {
			continue
		}
		types, ok := c.Class.Data().Supertypes.Get()
		if !ok || len(types) != len(k.SuperTypes) || int(f.Index) >= len(types) {
			return 0
		}
		return types[f.Index]
	}
	return 0
}

var _ = dfa.DeclKey{}
