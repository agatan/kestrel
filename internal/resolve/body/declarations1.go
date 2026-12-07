package body

// Port of FirDeclarationsResolveTransformer.kt (and the with*/for* functions of
// BodyResolveContext.kt it uses) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
// Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Go.
//
// Declarations are addressed by DeclRef: file refs for non-local declarations (their symbols come
// from the source provider, their headers from the TYPES phase, each executable body is a separate
// arena resolved with WithBody), local refs for declarations of the current arena (their symbols
// and headers are created here).
//
// Not ported: scripts, REPL, code fragments, header mode, contract resolution (contracts are
// resolved by the DFA package from the raw description), plugin status transformers.

import (
	"fmt"
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ResolveFile resolves the bodies of a file: IMPLICIT_TYPES (implicitTypeOnly) or BODY_RESOLVE.
func ResolveFile(p *Phase, session sema.SessionId, fileIdx uint32, implicitTypeOnly bool) {
	// A file's bodies are released only once it is done, after this.
	lease, ok := p.AcquireBody(p.R.Session(session).File(fileIdx).Id)
	if !ok {
		panic(fmt.Sprintf("body: file %d of session %d is resolved after its bodies were released", fileIdx, session))
	}
	defer lease.Release()
	t := NewTransformer(p, session, fileIdx, implicitTypeOnly)
	t.transformFile()
	t.Release()
}

// enterFile is withFile: the importing scopes of the file.
func (b *Transformer) enterFile() {
	scopes := resolver.FileScopesOf(b.R, b.Session, b.FileIdx).Scopes
	elements := make([]towerdata.Element, len(scopes))
	imports := make([]*resolver.Scope, len(scopes))
	for i := range scopes {
		imports[i] = &scopes[i]
		elements[len(scopes)-1-i] = towerdata.OfScope(towerdata.Scope{Kind: towerdata.ClassifierScope, Classifier: &scopes[i]}, false)
	}
	b.Ctx.FileImportsScope = imports
	b.Ctx.AddNonLocalTowerDataElements(elements)
	b.Ctx.Containers = append(b.Ctx.Containers, Container{Kind: ContainerFile})
}

// transformFile is transformFile.
func (b *Transformer) transformFile() {
	b.enterFile()
	b.DFA.EnterFile(b.DfaHost(), !b.ImplicitTypeOnly)
	if !b.ImplicitTypeOnly {
		b.transformFileAnnotations(b.File.FileAnnotations, nil)
	}
	// A top-level declaration's calls, constraint systems and flows are done with once it is
	// transformed (its bodies are published; the file's graph keeps only its structure): the
	// arenas go back to the mark after the file was entered (workerArenas).
	mark, nodes := b.arenas.mark(), b.DFA.NodeCount()
	for _, d := range b.File.Declarations {
		b.transformDeclaration(hir.FileRef(d))
		if b.arenas.reset(mark) {
			b.DFA.ForgetFlows(nodes)
		}
	}
	g, ok := b.DFA.ExitFile(b.DfaHost())
	cfg := &b.DFA.GraphBuilder.Cfg
	b.recordUnreachableCode(cfg, dfa.DeclKey{}, g, ok)
	b.cfaFileCompleted(cfg, g, ok)
}

func isAnnotationClassSymbol(b *Transformer, c sema.ClassSymbol) bool {
	k, ok := b.R.ClassKind(c)
	return ok && k == sema.KindAnnotationClass
}

// transformFileAnnotations resolves annotation calls of non-local declarations: a copy of the
// call is resolved in its argument arena (ResolvedBody.AnnotationCall); the call stays in the
// file arena.
// repeated are the annotations whose arena reports its diagnostics once more
// (ResolvedBody.DiagnosticRepeat), decided before the arena is published.
func (b *Transformer) transformFileAnnotations(annotations []sema.ExprId, repeated map[sema.ExprId]bool) {
	for _, a := range annotations {
		call := b.File.Arena.Expr(a)
		k, ok := call.Kind.(*hir.AnnotationCall)
		if !ok {
			continue
		}
		// An unresolved annotation type is reported on the type (ConeUnreportedDuplicateDiagnostic):
		// only its arguments are resolved.
		class, hasClass := b.R.AnnotationClassOf(b.Session, b.FileIdx, a)
		hasClass = hasClass && k.Error == nil
		// A call with type arguments: an annotation class has no type parameters, so the type is
		// an error reported on the type ref; any other class is ConeIllegalAnnotationError.
		if hasClass && len(k.TypeArguments) > 0 {
			if c, ok := b.R.ClassLike(b.Session, class); !ok || isAnnotationClassSymbol(b, c) {
				hasClass = false
			}
		}
		if !hasClass && len(k.Arguments) == 0 {
			continue
		}
		body := k.ArgumentsBody
		var root sema.ExprId
		if len(k.Arguments) > 0 {
			root = k.Arguments[0].Expr
		} else {
			// The copy of the call is the only expression of the arena.
			root = sema.ExprIdOf(len(b.File.Body(body).Exprs))
		}
		source := call.Source
		callKind := *k
		typeRef := *b.File.Arena.TypeRef(k.TypeRef)
		var repeat uint8
		if repeated[a] {
			repeat = 1
		}
		b.WithAnnotationArgumentsBody(hir.Code{Body: body, Root: root}, repeat, func(root sema.ExprId) (sema.ExprId, sema.ExprId) {
			old := b.Ctx.IsInsideAnnotationContext
			b.Ctx.IsInsideAnnotationContext = true
			var resolved sema.ExprId
			if hasClass {
				ty := sema.ClassType(class, nil, false)
				tr := typeRef
				tr.Ty = ty
				kind := callKind
				kind.TypeRef = b.AllocTypeRef(tr)
				// The type arguments are header type refs of the file arena; the call of a
				// class that is no annotation class gets an error candidate without them.
				kind.TypeArguments = nil
				copy := b.Alloc(source, &kind, ty)
				resolved = b.ResolveAndCompleteAnnotationCall(copy, ty)
			} else {
				exprs := make([]sema.ExprId, len(callKind.Arguments))
				for i, x := range callKind.Arguments {
					exprs[i] = x.Expr
				}
				transformed := b.TransformAnnotationCallArguments(exprs)
				// The checkers visit the transformed arguments (a qualifier replaces the raw
				// access): an unresolved copy of the call holds them.
				kind := callKind
				kind.TypeRef = b.AllocTypeRef(typeRef)
				kind.TypeArguments = nil
				kind.Arguments = make([]hir.Argument, len(callKind.Arguments))
				for i, x := range callKind.Arguments {
					x.Expr = transformed[i]
					kind.Arguments[i] = x
				}
				if len(kind.Arguments) > 0 {
					resolved = b.Alloc(source, &kind, 0)
				}
			}
			b.Ctx.IsInsideAnnotationContext = old
			r := root
			if resolved != 0 && root.Idx() >= len(b.File.Body(body).Exprs) {
				r = resolved
			}
			return r, resolved
		})
	}
}

// transformDeclarationAnnotations resolves annotations of a declaration: arenas of non-local
// annotation arguments, or the annotation calls of a local declaration.
func (b *Transformer) transformDeclarationAnnotations(r hir.DeclRef) {
	if b.ImplicitTypeOnly {
		return
	}
	if !r.IsFile {
		b.transformLocalDeclarationAnnotations(r.Id)
		return
	}
	decl := b.Decl(r)
	var repeated map[sema.ExprId]bool
	if p, ok := decl.Kind.(*hir.PropertyDecl); ok && p.FromParameter != 0 {
		repeated = b.repeatedParameterPropertyAnnotations(p, decl.Annotations)
	}
	b.transformFileAnnotations(decl.Annotations, repeated)
	// FirAnnotationArgumentsTransformer also resolves the annotations of the declaration's type
	// refs, receiver and type parameters.
	arena := &b.File.Arena
	if inHeader := headerTypeAnnotations(arena, arena.Decl(r.Id)); len(inHeader) > 0 {
		b.transformFileAnnotations(inHeader, nil)
	}
}

// repeatedParameterPropertyAnnotations: the raw builder gives the property of a val/var
// parameter copies of the parameter's annotations (buildAnnotationCallCopy), resolved and
// checked on their own. FirTypeResolveTransformer.moveOrDeleteIrrelevantAnnotations keeps the
// parameter's copy of an annotation without use-site target when it applies to constructor
// parameters, and the property's copy (or moves it to the backing field) in the
// property-param mode when it also applies to the property (or the field): then kotlinc reports
// the diagnostics of the call twice. The diagnostics of the parameter's copy are those of the
// property's in all other cases.
func (b *Transformer) repeatedParameterPropertyAnnotations(p *hir.PropertyDecl, annotations []sema.ExprId) map[sema.ExprId]bool {
	if !b.languageFeature("PropertyParamAnnotationDefaultTargetMode", ts.LanguageVersion{Major: 2, Minor: 4}) {
		return nil
	}
	repeated := map[sema.ExprId]bool{}
	inAnnotationClass := false
	if c := b.Ctx.ContainerIfAny(); c != nil && c.Kind == ContainerClass && !c.IsAnonymousObject {
		inAnnotationClass = isAnnotationClassSymbol(b, c.Class)
	}
	for _, a := range annotations {
		k, ok := b.File.Arena.Expr(a).Kind.(*hir.AnnotationCall)
		if !ok || k.UseSiteTarget != hir.TargetNone {
			continue
		}
		targets := resolver.AllUseSiteTargets
		if class, ok := b.R.AnnotationClassOf(b.Session, b.FileIdx, a); ok {
			if c, ok := b.R.ClassLike(b.Session, class); ok {
				targets = resolver.UseSiteTargetsOfAnnotationClass(c)
			}
		}
		if !targets.ConstructorParameter {
			continue
		}
		movedToField := p.BackingField != 0 && targets.Field && !targets.Property && !inAnnotationClass
		if !targets.Property && !movedToField {
			continue
		}
		repeated[a] = true
	}
	return repeated
}

// languageFeature: name is enabled explicitly, or since a language version.
func (b *Transformer) languageFeature(name string, since ts.LanguageVersion) bool {
	l := b.R.Language(b.Session)
	if on, ok := l.ExplicitFeatures[name]; ok {
		return on
	}
	return since.AtMost(l.LanguageVersion)
}

// transformLocalDeclarationAnnotations: the annotations of a local declaration, of its type
// parameters, receiver and header type refs.
func (b *Transformer) transformLocalDeclarationAnnotations(d sema.DeclId) {
	b.transformLocalAnnotations(d)
	// transformTypeParameter: the annotations of the type parameters of a local class or
	// callable.
	var typeParameters []sema.DeclId
	switch k := b.Arena.Decl(d).Kind.(type) {
	case *hir.ClassDecl:
		typeParameters = k.TypeParameters
	case *hir.FunctionDecl:
		typeParameters = k.TypeParameters
	case *hir.PropertyDecl:
		typeParameters = k.TypeParameters
	case *hir.TypeAliasDecl:
		typeParameters = k.TypeParameters
	}
	for _, p := range append([]sema.DeclId(nil), typeParameters...) {
		b.transformLocalAnnotations(p)
	}
	// The annotations of the receiver and of the header type refs (those resolved while the
	// signature was prepared were deferred to here).
	b.transformTypeAnnotations(headerTypeAnnotations(&b.Arena, b.Arena.Decl(d)))
}

func (b *Transformer) transformLocalAnnotations(d sema.DeclId) {
	annotations := b.Arena.Decl(d).Annotations
	if len(annotations) == 0 {
		return
	}
	out := make([]sema.ExprId, len(annotations))
	for i, a := range annotations {
		out[i] = b.TransformExpr(a, calls.ContextIndependent)
	}
	b.Arena.Decl(d).Annotations = out
}

// transformDeclaration is the transformDeclaration dispatch.
func (b *Transformer) transformDeclaration(r hir.DeclRef) {
	switch k := b.Decl(r).Kind.(type) {
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			b.transformAnonymousObjectDecl(r)
		} else {
			b.transformRegularClass(r)
		}
	case *hir.TypeAliasDecl:
		// A nested type alias is static: its annotations do not see the instance members of the
		// containing class (as those of a nested class), unless it is inner.
		if r.IsFile && !b.Decl(r).Modifiers.Has(hir.ModInner) {
			sym := b.classSymbolOf(r)
			b.WithSwitchedTowerDataModeForStaticNestedClass(sym, func() { b.transformDeclarationAnnotations(r) })
		} else {
			b.transformDeclarationAnnotations(r)
		}
	case *hir.FunctionDecl:
		b.transformNamedFunction(r)
	case *hir.ConstructorDecl:
		b.transformConstructor(r)
	case *hir.PropertyDecl:
		b.transformProperty(r)
	case *hir.EnumEntryDecl:
		b.transformEnumEntry(r)
	case *hir.AnonymousInitializerDecl:
		b.transformAnonymousInitializer(r)
	case *hir.FieldDecl:
		b.transformField(r)
	case *hir.DanglingModifierListDecl:
		b.transformDeclarationAnnotations(r)
	}
}

// transformLocalDeclaration: a local declaration statement of the current arena.
func (b *Transformer) transformLocalDeclaration(d sema.DeclId, _ calls.Mode) {
	r := hir.LocalRef(d)
	switch k := b.Arena.Decl(d).Kind.(type) {
	case *hir.ClassDecl:
		if !k.IsAnonymousObject {
			b.transformRegularClass(r)
			return
		}
	case *hir.TypeAliasDecl:
		// transformTypeAlias: the annotations of the type alias, its type parameters and its
		// expanded type ref (the alias itself is resolved by the local class-like phases).
		b.transformDeclarationAnnotations(r)
		return
	case *hir.FunctionDecl:
		b.transformNamedFunction(r)
		return
	case *hir.PropertyDecl:
		b.transformProperty(r)
		return
	}
	b.transformDeclaration(r)
}

// resolveCode runs f on a body: in place for a local body (code of the current arena), on its
// own arena otherwise. Returns the type of the resolved root and the root.
func (b *Transformer) resolveCode(code hir.Code, f func(root sema.ExprId) sema.ExprId) (sema.TypeId, sema.ExprId) {
	switch {
	case code.Body == b.BodyId && b.BodyId != 0:
		root := f(code.Root)
		return b.Ty(root), root
	case b.DeferredPublication != nil:
		var root sema.ExprId
		resolved := b.WithPrivateBody(code, func(r sema.ExprId) { root = f(r) })
		resolved.Root = root
		*b.DeferredPublication = append(*b.DeferredPublication, resolved)
		return resolved.Arena.Expr(root).Ty, root
	}
	rb := b.WithBody(code, f)
	return rb.Arena.Expr(rb.Root).Ty, rb.Root
}

func (b *Transformer) classSymbolOf(r hir.DeclRef) sema.ClassSymbol {
	if r.IsFile {
		return b.FileClass(r.Id)
	}
	var outer sema.ClassId
	if n := len(b.Ctx.Containers); n > 0 {
		if c := b.Ctx.Containers[n-1]; c.Kind == ContainerClass && c.Decl.Body == b.BodyId && b.BodyId != 0 {
			outer = c.Class.ClassId()
		}
	}
	sym := b.createLocalClassSymbol(r.Id, outer)
	// The class is in its local scope while its supertypes are resolved
	// (class Node : Comparable<Node>).
	b.Ctx.StoreClassOrTypealiasIfNotNested(b.Decl(r).Name, sym)
	b.resolveLocalClassSupertypes(r.Id)
	return sym
}

func (b *Transformer) exitClassGraph(key dfa.DeclKey, sym sema.ClassSymbol, cfaMark cfaMarkT) {
	res, ok := b.DFA.ExitClass(b.DfaHost(), key)
	if !ok {
		return
	}
	cfg := &b.DFA.GraphBuilder.Cfg
	b.recordUnreachableCode(cfg, key, res.MemberGraph, true)
	b.recordUnreachableCode(cfg, key, res.StaticGraph, res.HasStatic)
	b.cfaClassCompleted(cfg, key, sym, res, cfaMark)
}

// transformRegularClass is transformRegularClass.
func (b *Transformer) transformRegularClass(r hir.DeclRef) {
	if !r.IsFile && b.ImplicitTypeOnly {
		b.withFullResolution(func() { b.transformRegularClass(r) })
		return
	}
	sym := b.classSymbolOf(r)
	c := b.Decl(r).Kind.(*hir.ClassDecl)
	declarations := append([]sema.DeclId(nil), c.Declarations...)
	isLocal := !r.IsFile
	if isLocal {
		b.resolveLocalClassMemberHeaders(r, sym)
	}
	b.WithContainingClass(sym, func() {
		if isLocal || !b.ImplicitTypeOnly {
			b.WithSwitchedTowerDataModeForStaticNestedClass(sym, func() { b.transformDeclarationAnnotations(r) })
		}
		// forRegularClassBody
		label := b.Decl(r).Name
		pure, all := b.primaryConstructorParameterScopes(r, declarations)
		b.WithSwitchedTowerDataModeForStaticNestedClass(sym, func() {
			b.WithScopesForClass(sym, label, pure, all, func() {
				key := b.DeclRefKey(r)
				cfaMark := b.cfaMark()
				b.DFA.EnterClass(b.DfaHost(), key, !b.ImplicitTypeOnly)
				b.WithContainer(Container{Kind: ContainerClass, Class: sym, Decl: key}, func() {
					var jumps []sema.DeclId
					if isLocal {
						jumps = b.enterLocalClassBody(declarations)
					}
					for _, m := range declarations {
						if isLocal && b.isJumpedLocalMember(m) {
							continue
						}
						b.transformDeclaration(sameArena(r, m))
					}
					if isLocal {
						b.exitLocalClassBody(jumps)
					}
				})
				b.exitClassGraph(key, sym, cfaMark)
			})
		})
	})
}

// isLocalClassMember: a member of a local class or anonymous object (Computing status for its
// implicit type: other members may ask for it before it is transformed).
func (b *Transformer) isLocalClassMember(r hir.DeclRef) bool {
	if r.IsFile {
		return false
	}
	c := b.Ctx.ContainerIfAny()
	return c != nil && c.Kind == ContainerClass
}

// primaryConstructorParameterScopes is scopesWithPrimaryConstructorParameters (pure parameters,
// all parameters; nil: no primary constructor).
func (b *Transformer) primaryConstructorParameterScopes(class hir.DeclRef, members []sema.DeclId) (*towerdata.LocalScope, *towerdata.LocalScope) {
	var ctor *hir.ConstructorDecl
	for _, m := range members {
		if c, ok := b.Decl(sameArena(class, m)).Kind.(*hir.ConstructorDecl); ok {
			ctor = c
			break
		}
	}
	if ctor == nil || !ctor.IsPrimary {
		return nil, nil
	}
	pure, all := towerdata.NewLocalScope(), towerdata.NewLocalScope()
	for _, p := range append([]sema.DeclId(nil), ctor.ValueParameters...) {
		pr := sameArena(class, p)
		name := b.Decl(pr).Name
		sym := b.valueParameterSymbol(pr)
		if sym == 0 {
			continue
		}
		all = all.StoreVariable(name, sym)
		if vp, ok := b.Decl(pr).Kind.(*hir.ValueParameterDecl); ok && !vp.HasValOrVar {
			pure = pure.StoreVariable(name, sym)
		}
	}
	return &pure, &all
}

func sameArena(r hir.DeclRef, d sema.DeclId) hir.DeclRef { return hir.DeclRef{Id: d, IsFile: r.IsFile} }

// valueParameterSymbol is the symbol of a value parameter (created for local declarations; 0:
// none).
func (b *Transformer) valueParameterSymbol(r hir.DeclRef) sema.CallableSymbol {
	if r.IsFile {
		if s := b.FileDeclSymbol(r.Id); s.Kind == resolver.DeclCallable {
			return s.Callable
		}
		return 0
	}
	return b.createLocalVariableSymbol(r.Id, b.Arena.Decl(r.Id).Name, sema.CallableValueParameter)
}

// transformAnonymousObject is transformAnonymousObject for the declaration of an object
// expression or enum entry body.
func (b *Transformer) transformAnonymousObject(decl sema.DeclId, _ calls.Mode) sema.ClassSymbol {
	var sym sema.ClassSymbol
	b.withFullResolution(func() { sym = b.transformAnonymousObjectDecl(hir.LocalRef(decl)) })
	return sym
}

// withFullResolution is withFullBodyResolve (implicitTypeOnly = false): function, accessor and
// lambda bodies and local classes are resolved completely, also while an implicit type is being
// computed, as the body is published with the enclosing declaration and not resolved again.
func (b *Transformer) withFullResolution(f func()) {
	old := b.ImplicitTypeOnly
	b.ImplicitTypeOnly = false
	f()
	b.ImplicitTypeOnly = old
}

func (b *Transformer) transformAnonymousObjectDecl(r hir.DeclRef) sema.ClassSymbol {
	if r.IsFile {
		panic("body: anonymous object in the file arena")
	}
	d := r.Id
	sym := b.createLocalClassSymbol(d, 0)
	b.resolveLocalClassSupertypes(d)
	// The annotations of the supertype refs.
	b.transformDeclarationAnnotations(r)
	b.resolveLocalClassMemberHeaders(r, sym)
	declarations := append([]sema.DeclId(nil), b.Decl(r).Kind.(*hir.ClassDecl).Declarations...)
	b.WithContainingClass(sym, func() {
		b.WithScopesForClass(sym, 0, nil, nil, func() {
			key := b.DeclRefKey(r)
			cfaMark := b.cfaMark()
			b.DFA.EnterClass(b.DfaHost(), key, !b.ImplicitTypeOnly)
			b.WithContainer(Container{Kind: ContainerClass, Class: sym, Decl: key, IsAnonymousObject: true}, func() {
				jumps := b.enterLocalClassBody(declarations)
				for _, m := range declarations {
					if !b.isJumpedLocalMember(m) {
						b.transformDeclaration(hir.LocalRef(m))
					}
				}
				b.exitLocalClassBody(jumps)
			})
			b.exitClassGraph(key, sym, cfaMark)
		})
	})
	return sym
}

// resolveLocalClassMemberHeaders is the TYPES phase for the members of a local class: signatures
// and explicit return types.
func (b *Transformer) resolveLocalClassMemberHeaders(r hir.DeclRef, sym sema.ClassSymbol) {
	c, ok := b.Decl(r).Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	declarations := append([]sema.DeclId(nil), c.Declarations...)
	b.WithScopesForClass(sym, 0, nil, nil, func() {
		// SUPERTYPES of all nested classes before the member headers (TYPES): a member or a
		// nested class may refer to a nested class declared after it.
		for _, m := range declarations {
			if k, ok := b.Arena.Decl(m).Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject {
				b.resolveLocalClassSupertypes(m)
			}
		}
		for _, m := range declarations {
			switch k := b.Arena.Decl(m).Kind.(type) {
			case *hir.FunctionDecl, *hir.PropertyDecl, *hir.ConstructorDecl:
				b.prepareLocalCallableSignature(m, sym)
			case *hir.EnumEntryDecl:
				if s := b.LocalSymbol(m); s.Kind == LocalCallable {
					s.Callable.Data().ReturnType.Set(memberscope.DefaultType(sym))
				}
			case *hir.ClassDecl:
				// runAllPhasesForLocalClassLikeDeclarations covers the nested classes too: members
				// may use them before their declaration is transformed.
				if !k.IsAnonymousObject {
					if s := b.LocalSymbol(m); s.Kind == LocalClass {
						b.resolveLocalClassMemberHeaders(hir.LocalRef(m), s.Class)
					}
				}
			}
		}
	})
}

// prepareLocalCallableSignature is prepareSignatureForBodyResolve of a local callable: creates
// the symbols of its value parameters and stores the resolved signature and explicit return type
// in its symbol (ownerClass 0: not a member).
func (b *Transformer) prepareLocalCallableSignature(d sema.DeclId, ownerClass sema.ClassSymbol) {
	var dispatch sema.ClassId
	if ownerClass != 0 {
		dispatch = ownerClass.ClassId()
	}
	sym := b.createLocalFunctionSymbol(d, dispatch, ownerClass != 0)
	if _, ok := sym.Data().Signature.Get(); ok {
		return
	}
	decl := b.Arena.Decl(d)
	var tps, contextParams, valueParams []sema.DeclId
	var receiver *hir.ReceiverParameter
	var returnType sema.TypeRefId
	isProperty, isConstructor := false, false
	var getter, setter sema.DeclId
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		tps, receiver, contextParams, valueParams, returnType = k.TypeParameters, k.Receiver, k.ContextParameters, k.ValueParameters, k.ReturnType
	case *hir.PropertyDecl:
		tps, receiver, contextParams, returnType = k.TypeParameters, k.Receiver, k.ContextParameters, k.ReturnType
		isProperty, getter, setter = true, k.Getter, k.Setter
	case *hir.ConstructorDecl:
		contextParams, valueParams = k.ContextParameters, k.ValueParameters
		isConstructor = true
	default:
		return
	}
	tps, contextParams, valueParams = append([]sema.DeclId(nil), tps...), append([]sema.DeclId(nil), contextParams...), append([]sema.DeclId(nil), valueParams...)
	deferred := b.DeferTypeAnnotations
	b.DeferTypeAnnotations = true
	var ret sema.TypeId
	hasRet := false
	b.WithTypeParametersOf(sym.Data().TypeParameters, func() {
		b.resolveLocalTypeParameterBounds(tps)
		var receiverType sema.TypeId
		if receiver != nil {
			receiverType, _ = b.ResolveTypeRefInBody(receiver.TypeRef)
		}
		sig := &sema.Signature{Receiver: receiverType, ContextParameters: make([]sema.ValueParam, len(contextParams)), ValueParameters: make([]sema.ValueParam, len(valueParams))}
		for i, p := range contextParams {
			sig.ContextParameters[i] = b.localValueParam(p)
		}
		for i, p := range valueParams {
			sig.ValueParameters[i] = b.localValueParam(p)
		}
		sym.Data().Signature.Set(sig)
		if !isConstructor {
			ret, hasRet = b.ResolveTypeRefInBody(returnType)
			hasRet = hasRet && ret != 0
		}
	})
	b.DeferTypeAnnotations = deferred
	switch {
	case isConstructor:
		if ownerClass != 0 {
			sym.Data().ReturnType.Set(memberscope.DefaultType(ownerClass))
		}
	case hasRet:
		sym.Data().ReturnType.Set(ret)
	}
	if isProperty && hasRet {
		b.storePropertyTypeInAccessors(hir.LocalRef(d), getter, setter, ret)
	}
	if ownerClass != 0 {
		b.resolveLocalOverrideStatus(d, sym, ownerClass)
	}
}

// resolveLocalOverrideStatus is FirStatusResolver.resolveStatus for an overriding member
// function of a local class or anonymous object: the declared status plus
// MODIFIERS_FROM_OVERRIDDEN (operator, infix) of the supertype members it overrides. The
// symbol's status is unset until here; the override check runs on a copy with the declared
// status.
func (b *Transformer) resolveLocalOverrideStatus(d sema.DeclId, sym sema.CallableSymbol, class sema.ClassSymbol) {
	if _, ok := sym.Data().Status.Get(); ok {
		return
	}
	decl := b.Arena.Decl(d)
	status := LocalStatus(decl.Modifiers, true, 0, false)
	if m, ok := b.localMemberDefaultModality(decl, class); ok {
		status.Modality = m
	}
	data := sym.Data()
	sig, _ := data.Signature.Get()
	probe := sema.AllocCallable(sema.CallableFunction, data.Id, data.Origin, func(p *sema.CallableData) {
		p.DispatchClass = data.DispatchClass
		p.TypeParameters = data.TypeParameters
		p.Status.Set(status)
		p.Signature.Set(sig)
		if t, ok := data.ReturnType.Get(); ok {
			p.ReturnType.Set(t)
		}
		p.Annotations.Set(nil)
	})
	ss := b.CallSession.Scopes
	name := data.Id.Name
	for _, supertype := range ss.LookupSuperTypes(class, true) {
		scope := ss.ScopeForSupertype(supertype, class)
		if scope == nil {
			continue
		}
		scope.ProcessFunctionsByName(name, func(base sema.CallableSymbol) {
			if ss.IntersectionOverrideChecker.IsOverriddenFunction(probe, base) {
				status.Flags |= memberscope.Status(base).Flags & (sema.StatusOperator | sema.StatusInfix)
			}
		})
	}
	sym.Data().Status.Set(status)
}

// localValueParam is a value parameter of a local function: symbol, resolved type (array type for
// varargs).
func (b *Transformer) localValueParam(p sema.DeclId) sema.ValueParam {
	decl := b.Arena.Decl(p)
	vp, ok := decl.Kind.(*hir.ValueParameterDecl)
	if !ok {
		panic("body: value parameter expected")
	}
	name := decl.Name
	isVararg, hasDefault, isCrossinline, isNoinline := vp.IsVararg, vp.DefaultValue != nil, vp.IsCrossinline, vp.IsNoinline
	typeRef := vp.TypeRef
	sym := b.createLocalVariableSymbol(p, name, sema.CallableValueParameter)
	declared, ok := b.ResolveTypeRefInBody(typeRef)
	ok = ok && declared != 0
	ty := declared
	if !ok {
		ty = errorTypeOf("value parameter without type")
	}
	var varargElement sema.TypeId
	if isVararg {
		varargElement = ty
		ty = resolver.CreateArrayType(sema.OutOf(b.FullyExpandedType(ty)))
	}
	if ok {
		sym.Data().ReturnType.Set(ty)
	}
	return sema.ValueParam{Name: name, Type: ty, VarargElement: varargElement, HasDefault: hasDefault, IsCrossinline: isCrossinline, IsNoinline: isNoinline, Symbol: sym}
}

func (b *Transformer) callableSymbolOf(r hir.DeclRef) sema.CallableSymbol {
	if r.IsFile {
		return b.FileCallable(r.Id)
	}
	if s := b.LocalSymbol(r.Id); s.Kind == LocalNone {
		var owner sema.ClassSymbol
		if n := len(b.Ctx.Containers); n > 0 && b.Ctx.Containers[n-1].Kind == ContainerClass {
			owner = b.Ctx.Containers[n-1].Class
		}
		b.prepareLocalCallableSignature(r.Id, owner)
	}
	s := b.LocalSymbol(r.Id)
	if s.Kind != LocalCallable {
		panic("body: local callable without a callable symbol")
	}
	return s.Callable
}

// headerTypeAnnotations are the annotation calls in the header of a declaration other than its
// own: those of its type refs (nested ones included), of its receiver and of its type parameters
// with their bounds. Value parameters are declarations of their own.
func headerTypeAnnotations(arena *hir.Body, decl *hir.Decl) []sema.ExprId {
	var out []sema.ExprId
	typeRef := func(t sema.TypeRefId) *hir.TypeRef { return arena.TypeRef(t) }
	typeParameters := func(ps []sema.DeclId) {
		for _, p := range ps {
			d := arena.Decl(p)
			out = append(out, d.Annotations...)
			if tp, ok := d.Kind.(*hir.TypeParameterDecl); ok {
				for _, bound := range tp.Bounds {
					typeRefAnnotations(typeRef, bound, &out)
				}
			}
		}
	}
	receiver := func(r *hir.ReceiverParameter) {
		if r != nil {
			out = append(out, r.Annotations...)
			typeRefAnnotations(typeRef, r.TypeRef, &out)
		}
	}
	switch k := decl.Kind.(type) {
	case *hir.ClassDecl:
		typeParameters(k.TypeParameters)
		for _, t := range k.SuperTypes {
			typeRefAnnotations(typeRef, t, &out)
		}
	case *hir.TypeAliasDecl:
		typeParameters(k.TypeParameters)
		typeRefAnnotations(typeRef, k.Expanded, &out)
	case *hir.FunctionDecl:
		typeParameters(k.TypeParameters)
		receiver(k.Receiver)
		typeRefAnnotations(typeRef, k.ReturnType, &out)
	case *hir.PropertyDecl:
		typeParameters(k.TypeParameters)
		receiver(k.Receiver)
		if k.FromParameter == 0 {
			typeRefAnnotations(typeRef, k.ReturnType, &out)
		}
	case *hir.ValueParameterDecl:
		typeRefAnnotations(typeRef, k.TypeRef, &out)
	}
	return out
}

// typeRefAnnotations are the annotation calls of a type ref and of the type refs nested in it.
func typeRefAnnotations(typeRef func(sema.TypeRefId) *hir.TypeRef, t sema.TypeRefId, out *[]sema.ExprId) {
	if t == 0 {
		return
	}
	tr := typeRef(t)
	*out = append(*out, tr.Annotations...)
	switch k := tr.Kind.(type) {
	case *hir.UserTypeRef:
		for _, part := range k.Qualifier {
			for _, a := range part.TypeArguments {
				if a.Kind != hir.ProjStar && a.Kind != hir.ProjPlaceholder {
					typeRefAnnotations(typeRef, a.TypeRef, out)
				}
			}
		}
	case *hir.FunctionTypeRef:
		typeRefAnnotations(typeRef, k.Receiver, out)
		for _, c := range k.ContextParameters {
			typeRefAnnotations(typeRef, c, out)
		}
		for _, p := range k.Parameters {
			typeRefAnnotations(typeRef, p.TypeRef, out)
		}
		typeRefAnnotations(typeRef, k.ReturnType, out)
	case *hir.IntersectionTypeRef:
		typeRefAnnotations(typeRef, k.Left, out)
		typeRefAnnotations(typeRef, k.Right, out)
	case *hir.UnionTypeRef:
		for _, x := range k.Types {
			typeRefAnnotations(typeRef, x, out)
		}
	case *hir.ErrorTypeRef:
		typeRefAnnotations(typeRef, k.PartiallyResolved, out)
	}
}

// constructFunctionType builds a functional type (receiver 0: none).
func constructFunctionType(kind sema.FunctionTypeKind, receiver sema.TypeId, params []sema.TypeId, returnType sema.TypeId) sema.TypeId {
	args := make([]sema.Projection, 0, len(params)+2)
	arity := len(params)
	var attrs sema.Attrs
	if receiver != 0 {
		args = append(args, sema.InvariantOf(receiver))
		arity++
		attrs.Flags |= sema.AttrExtensionFunctionType
	}
	for _, p := range params {
		args = append(args, sema.InvariantOf(p))
	}
	args = append(args, sema.InvariantOf(returnType))
	return sema.ClassTypeWithAttrs(kind.NumberedClassId(arity), args, false, &attrs)
}

// withExpectedTypeOrIndependent is withExpectedType(typeRef): ContextIndependent for implicit
// type refs (0).
func withExpectedTypeOrIndependent(t sema.TypeId) calls.Mode {
	if t == 0 {
		return calls.ContextIndependent
	}
	return calls.WithExpectedType(t)
}
