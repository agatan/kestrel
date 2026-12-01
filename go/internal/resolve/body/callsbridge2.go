package body

// calls_bridge.rs, continued: operator ambiguities, delegated constructor calls, annotation
// calls and super receivers.

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/resolve/towerdata"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// ReportOperatorAmbiguity is ConeOperatorAmbiguityError on an augmented assignment.
func (b *Transformer) ReportOperatorAmbiguity(call sema.ExprId, source sema.Source, other sema.ExprId) {
	// candidateSymbols (the assignment operator, then the other form) by SYMBOLS_ON_NEXT_LINES.
	symbolOf := func(id sema.ExprId) sema.CallableSymbol {
		if c := b.candidateSymbol(id); c != 0 {
			return c
		}
		return b.ResolvedCallable(id)
	}
	rendered := ""
	for _, id := range []sema.ExprId{call, other} {
		if c := symbolOf(id); c != 0 {
			rendered += "\n" + resolver.RenderCallableSymbol(b.R, b.Session, c)
		}
	}
	d := b.Cone(ConeDiagnostic{Kind: ConeCall, Call: &CallDiagnostic{Factory: "ASSIGN_OPERATOR_AMBIGUITY", Args: []string{rendered}, Source: source, HasSource: true, Severity: resolver.SeverityError}})
	name, _, ok := b.calleeNameSource(call)
	if !ok {
		name = sema.NewName("<operator>")
	}
	b.SetCallee(call, hir.Reference{Kind: hir.RefConeError, Name: name, HasName: true, ConeDiagnostic: d, Source: source})
}

// ReportUnresolvedAugmentedOperator is ConeUnresolvedNameError(Name.identifier(operation.operator))
// replacing the callee of the chosen call of an indexed augmented assignment none of whose forms
// resolves.
func (b *Transformer) ReportUnresolvedAugmentedOperator(call sema.ExprId, source sema.Source, operator string) {
	name := sema.Identifier(operator)
	d := b.callCone(&calls.ConeCallDiagnostic{Kind: calls.ConeUnresolvedName, Name: name}, source, source, true)
	b.SetCallee(call, hir.Reference{Kind: hir.RefConeError, Name: name, HasName: true, ConeDiagnostic: d, Source: source})
}

// outerType is FirOuterClassManager.outerType(type): the type of the outer instance of an inner
// class type (false: none).
func (b *Transformer) outerType(t sema.TypeId) (sema.TypeId, bool) {
	id := t.ClassId()
	if id == 0 {
		return 0, false
	}
	class, ok := b.R.ClassLike(b.Session, id)
	if !ok {
		return 0, false
	}
	if class.Data().Like.Tag == sema.LikeClass && !b.R.IsInner(class) {
		return 0, false
	}
	containing, ok := b.R.ContainingClass(b.Session, class)
	if !ok {
		return 0, false
	}
	own := b.R.OwnTypeParameterCount(class)
	args := t.TypeArguments()
	var outer []sema.Projection
	if own < len(args) {
		outer = append(outer, args[own:]...)
	}
	return sema.ClassType(containing.ClassId(), outer, false), true
}

// ResolveDelegatedConstructorCall is FirCallResolver.resolveDelegatingConstructorCall +
// completion.
func (b *Transformer) ResolveDelegatedConstructorCall(id sema.ExprId) sema.ExprId {
	k := b.Kind(id).(*hir.DelegatedConstructorCall)
	arguments := append([]hir.Argument(nil), k.Arguments...)
	isThis, constructedTypeRef, calleeSource := k.IsThis, k.ConstructedType, k.CalleeSource
	r := b.Xref(id)
	var lambdas []dfa.DeclKey
	for _, a := range arguments {
		if f, ok := b.Kind(a.Expr).(*hir.AnonymousFunctionExpr); ok {
			lambdas = append(lambdas, b.Dkey(f.Decl))
		}
	}
	b.DFA.EnterCallArguments(b.DfaHost(), r, false, lambdas)
	out := make([]hir.Argument, len(arguments))
	for i, a := range arguments {
		a.Expr = b.TransformExpr(a.Expr, calls.ContextDependent)
		out[i] = a
	}
	b.SetRawArguments(id, out)
	b.DFA.ExitCallArguments(b.DfaHost())
	var class sema.ClassSymbol
	if n := len(b.Ctx.ContainingClassDeclarations); n > 0 {
		class = b.Ctx.ContainingClassDeclarations[n-1]
	}
	tr := b.Arena.TypeRef(constructedTypeRef)
	if _, implicit := tr.Kind.(*hir.ImplicitTypeRef); !isThis && tr.Ty == 0 && implicit {
		b.selectImplicitSuperclass(id, constructedTypeRef)
	}
	var constructed sema.TypeId
	if isThis {
		if class != 0 {
			constructed = memberscope.DefaultType(class)
		}
	} else {
		t := b.Arena.TypeRef(constructedTypeRef).Ty
		if t == 0 {
			t, _ = b.ResolveTypeRefInBody(constructedTypeRef)
		}
		// superTypeRef.coneTypeSafe<ConeClassLikeType>()?.takeIf { it !is ConeErrorType }: a
		// dynamic (flexible) super type has no constructor to call (R21 of docs/GO_REWRITE.md).
		if t != 0 && !t.IsError() && t.Kind() == sema.KClass {
			constructed = b.FullyExpandedType(t)
		}
	}
	// callInfoForDelegatingConstructorCall: the arguments of the constructed type (for the
	// class's own type parameters) are the call's type arguments.
	var typeArguments []calls.TypeArgument
	if constructed != 0 {
		own := 0
		if c, ok := b.R.ClassLike(b.Session, constructed.ClassId()); ok && constructed.ClassId() != 0 {
			own = b.R.OwnTypeParameterCount(c)
		}
		for i, a := range constructed.TypeArguments() {
			if i >= own {
				break
			}
			if a.Kind == sema.ProjStar {
				typeArguments = append(typeArguments, calls.TypeArgument{Kind: calls.TypeArgStar, Source: sema.SourceNone})
			} else {
				typeArguments = append(typeArguments, calls.TypeArgument{Kind: calls.TypeArgType, Type: a.Type, Variance: sema.Invariant, Source: sema.SourceNone})
			}
		}
	}
	in := calls.CallInfoInit{CallSite: calls.CallSite{Kind: calls.SiteDelegatedConstructorCall, Expr: r}, CallKind: calls.KindDelegatingConstructorCall,
		Name: sema.NewName("<init>"), Arguments: b.callArguments(id), TypeArguments: typeArguments, ResolutionMode: calls.ContextIndependent, Origin: hir.OriginRegular}
	var ref calls.NamedReference
	b.WithTowerDataMode(ModeRegular, func() {
		var outer sema.TypeId
		if constructed != 0 {
			outer, _ = b.outerType(constructed)
		}
		ref = calls.ResolveDelegatingConstructorCall(b.callHost(), in, constructed, outer, calleeSource, !isThis)
	})
	// Upstream moves the source after completion; here before the reference is stored, because
	// the diagnostics of the reference take the call's source when they are built.
	if constructor := ref.Candidate.Symbol().CallableOrZero(); constructor != 0 {
		b.updateSourceOfUninitializedSupertypeCall(id, constructor)
	}
	b.storeNamedReference(id, ref, b.E(id).Source, true)
	completed := b.CompleteCall(id, calls.ContextIndependent, false)
	b.SetTy(completed, b.Builtin().Unit)
	b.analyzeRemainingLambdaArguments(completed)
	// exitDelegatedConstructorCall(result, data.forceFullCompletion): the call is resolved in
	// ContextIndependent mode by its declaration transformer.
	b.DFA.ExitDelegatedConstructorCall(b.DfaHost(), b.Xref(completed), true)
	return completed
}

type sourceType struct {
	source sema.Source
	ty     sema.TypeId
}

// containingClassSuperTypeRefs are the explicit super type refs of the class being resolved (the
// innermost class container) with their resolved types, and the class's source.
func (b *Transformer) containingClassSuperTypeRefs() (sema.Source, []sourceType, bool) {
	var symbol sema.ClassSymbol
	var key dfa.DeclKey
	found := false
	for i := len(b.Ctx.Containers) - 1; i >= 0; i-- {
		if c := b.Ctx.Containers[i]; c.Kind == ContainerClass {
			symbol, key, found = c.Class, c.Decl, true
			break
		}
	}
	if !found {
		return sema.Source{}, nil, false
	}
	var decl *hir.Decl
	var arena *hir.Body
	switch {
	case key.Body == 0:
		arena = &b.File.Arena
	case key.Body == b.BodyId:
		arena = &b.Arena
	default:
		return sema.Source{}, nil, false
	}
	decl = arena.Decl(key.Decl)
	k, ok := decl.Kind.(*hir.ClassDecl)
	if !ok {
		return sema.Source{}, nil, false
	}
	types, ok := symbol.Data().Supertypes.Get()
	if !ok || len(types) != len(k.SuperTypes) {
		return sema.Source{}, nil, false
	}
	refs := make([]sourceType, len(k.SuperTypes))
	for i, r := range k.SuperTypes {
		refs[i] = sourceType{arena.TypeRef(r).Source, types[i]}
	}
	return decl.Source, refs, true
}

// selectImplicitSuperclass is transformDelegatedConstructorCall, isSuper && constructedTypeRef is
// FirImplicitTypeRef: the constructed type of a super call without a super type call entry is
// the first supertype that is a class, else Any.
func (b *Transformer) selectImplicitSuperclass(call sema.ExprId, constructedType sema.TypeRefId) {
	// isCallToDelegatedConstructorWithoutArguments
	withoutArguments := b.E(call).Source.IsDesugared(sema.DDelegatingConstructorCall)
	_, refs, _ := b.containingClassSuperTypeRefs()
	var selected *sourceType
	index := 0
	for i := range refs {
		t := refs[i].ty
		if t.IsError() {
			continue
		}
		// extractSuperTypeDeclaration: the regular class of the type, through type aliases.
		id := b.FullyExpandedType(t).ClassId()
		if id == 0 {
			continue
		}
		class, ok := b.R.ClassLike(b.Session, id)
		if !ok {
			continue
		}
		isExternalWithoutArguments := withoutArguments && b.R.ClassStatus(class).Has(sema.StatusExternal)
		if k, ok := b.R.ClassKind(class); ok && k == sema.KindClass && !isExternalWithoutArguments {
			selected, index = &refs[i], i
			break
		}
	}
	tr := b.Arena.TypeRef(constructedType)
	if selected != nil {
		tr.Ty, tr.Source = selected.ty, selected.source
		b.Kind(call).(*hir.DelegatedConstructorCall).SuperType = uint32(index + 1)
		return
	}
	// session.builtinTypes.anyType (FirImplicitAnyTypeRef).
	anyType := b.Builtin().Any
	tr.Kind = &hir.ImplicitBuiltinTypeRef{Class: anyType.ClassId()}
	tr.Source, tr.Ty = sema.SourceNone, anyType
}

// updateSourceOfUninitializedSupertypeCall: the implicit super call of a primary constructor has
// the whole class as (fake) source; it moves to the super type ref whose type is the return
// type of the called constructor.
func (b *Transformer) updateSourceOfUninitializedSupertypeCall(call sema.ExprId, constructor sema.CallableSymbol) {
	source := b.E(call).Source
	if source.Kind != sema.SrcDesugared {
		return
	}
	isPrimary := false
	for i := len(b.Ctx.Containers) - 1; i >= 0; i-- {
		c := b.Ctx.Containers[i]
		if c.Kind == ContainerCallable && c.CallableKind == CcConstructor {
			var decl *hir.Decl
			if c.Decl.Body == 0 {
				decl = b.File.Arena.Decl(c.Decl.Decl)
			} else {
				decl = b.Arena.Decl(c.Decl.Decl)
			}
			k, ok := decl.Kind.(*hir.ConstructorDecl)
			isPrimary = ok && k.IsPrimary
			break
		}
	}
	if !isPrimary {
		return
	}
	classSource, refs, ok := b.containingClassSuperTypeRefs()
	if !ok || source.Src != classSource.Src {
		return
	}
	rt, ok := constructor.Data().ReturnType.Get()
	if !ok {
		return
	}
	for _, r := range refs {
		if r.ty == rt {
			if r.source.IsReal() {
				b.E(call).Source = r.source.WithKind(sema.DDelegatingConstructorCall)
			}
			return
		}
	}
}

// ResolveAndCompleteAnnotationCall is transformAnnotationCall (useArrayLiteralResolution():
// transformAnnotationCallPreCollectionLiterals): the arguments are resolved with the types of the
// parameters they map to, the call against the primary constructor of the annotation class,
// then completed; the argument mapping is written to Resolved.
func (b *Transformer) ResolveAndCompleteAnnotationCall(id sema.ExprId, ty sema.TypeId) sema.ExprId {
	k := b.Kind(id).(*hir.AnnotationCall)
	arguments := append([]hir.Argument(nil), k.Arguments...)
	callee, calleeSource, typeArguments := k.Callee, k.CalleeSource, append([]hir.TypeProjectionRef(nil), k.TypeArguments...)
	var class sema.ClassSymbol
	if id := ty.ClassId(); id != 0 && !ty.IsError() {
		class, _ = b.R.ClassLike(b.Session, id)
	}
	// CollectionLiterals (2.7) is not ported: a call with a collection literal argument only
	// gets its arguments resolved.
	if class != 0 && b.Supports(ts.CollectionLiterals) {
		for _, a := range arguments {
			if _, ok := b.Kind(a.Expr).(*hir.CollectionLiteral); ok {
				class = 0
				break
			}
		}
	}
	setResolved := func() {
		b.Kind(id).(*hir.AnnotationCall).Resolved = &hir.ResolvedAnnotation{Callee: hir.NamedRef(callee, calleeSource), Ty: ty}
	}
	if class == 0 {
		exprs := make([]sema.ExprId, len(arguments))
		for i, a := range arguments {
			exprs[i] = a.Expr
		}
		transformed := b.TransformAnnotationCallArguments(exprs)
		out := make([]hir.Argument, len(arguments))
		for i, a := range arguments {
			a.Expr = transformed[i]
			out[i] = a
		}
		b.SetRawArguments(id, out)
		// A class type whose class the session cannot see: ConeIllegalAnnotationError. An error
		// type keeps its error on the type.
		missingClass := false
		if !ty.IsError() && ty.Kind() == sema.KClass {
			_, ok := b.R.ClassLike(b.Session, ty.Data().Class)
			missingClass = !ok
		}
		if missingClass {
			setResolved()
			in := b.annotationCallInfo(id, callee, typeArguments)
			b.storeNamedReference(id, calls.IllegalAnnotationReference(b.callHost(), in, calleeSource), b.E(id).Source, true)
		}
		return id
	}
	setResolved()
	annotationClass, hasAnnotationClass := calls.AnnotationClassOf(b.callHost(), class)
	// The graph of transformAnnotationCall (enterAnnotationCall, enterCallArguments, completion,
	// exitAnnotationCall), not that of transformAnnotationCallPreCollectionLiterals, which kotlinc
	// 2.4.21 uses with these arguments: there a lambda of an incomplete nested call
	// (@Anno(listOf({ it }))) has no call level to wait in and is exited before completion
	// analyzes it, and kotlinc crashes (lambdaInCallInAnnotation.fail; R18 of
	// docs/GO_REWRITE.md).
	b.DFA.EnterAnnotationCall(b.DfaHost())
	var constructor sema.CallableSymbol
	if hasAnnotationClass {
		constructor, _ = calls.AnnotationConstructor(b.callHost(), annotationClass)
	}
	// transformAnnotationCallArgumentsPreCollectionLiterals.
	modes := b.annotationCallArgumentModes(id, constructor)
	// The lambdas that wait for the call: those resolved in dependent mode (one with an expected
	// type is resolved on its own, with a synthetic outer call).
	var lambdas []dfa.DeclKey
	for i, a := range arguments {
		if f, ok := b.Kind(a.Expr).(*hir.AnonymousFunctionExpr); ok && modes[i].Kind == calls.ModeContextDependent {
			lambdas = append(lambdas, b.Dkey(f.Decl))
		}
	}
	b.DFA.EnterCallArguments(b.DfaHost(), b.Xref(id), false, lambdas)
	out := make([]hir.Argument, len(arguments))
	for i, a := range arguments {
		a.Expr = b.TransformExpr(a.Expr, modes[i])
		out[i] = a
	}
	b.SetRawArguments(id, out)
	b.DFA.ExitCallArguments(b.DfaHost())
	in := b.annotationCallInfo(id, callee, typeArguments)
	ref := calls.ResolveAnnotationCall(b.callHost(), in, class, calleeSource)
	b.storeNamedReference(id, ref, b.E(id).Source, true)
	completed := b.CompleteCall(id, calls.ContextIndependent, false)
	b.analyzeRemainingLambdaArguments(completed)
	b.DFA.ExitAnnotationCall(b.DfaHost())
	b.SetTy(completed, ty)
	return completed
}

// annotationCallArgumentModes are the modes of transformAnnotationCallArgumentsPreCollectionLiterals:
// an argument of a call of an annotation constructor is resolved with the type of the parameter
// it maps to, so that array literals get their expected type.
func (b *Transformer) annotationCallArgumentModes(id sema.ExprId, constructor sema.CallableSymbol) []calls.Mode {
	arguments, _ := b.RawArgumentsOf(id)
	modes := make([]calls.Mode, len(arguments))
	if constructor == 0 || len(arguments) == 0 {
		for i := range modes {
			modes[i] = calls.ContextDependent
		}
		return modes
	}
	callArgs := b.callArguments(id)
	atoms := make([]*calls.Atom, len(callArgs))
	for i := range callArgs {
		atoms[i] = calls.CreateRawAtom(b.callHost(), &callArgs[i])
	}
	mapping := calls.MapArguments(b.callHost(), atoms, constructor, calls.OriginScope{}, false, false)
	sig := calls.SignatureOfCallable(constructor)
	byArgument := mapping.ToArgumentToParameterMapping()
	for i, atom := range atoms {
		a := arguments[i]
		var param calls.ParamRef
		hasParam := false
		for _, x := range byArgument {
			if x.Argument == atom {
				param, hasParam = x.Param, true
				break
			}
		}
		if !hasParam {
			modes[i] = calls.ContextDependent
			continue
		}
		isVararg := false
		for _, pa := range mapping.ParameterToCallArgumentMap {
			if pa.Param == param && pa.Argument.Kind == calls.ResolvedArgVararg {
				isVararg = true
				break
			}
		}
		wrapped := a.Kind != hir.ArgPositional && a.Kind != hir.ArgTrailingLambda
		v := param.Get(sig)
		t := v.Type
		if v.VarargElement != 0 && isVararg && !wrapped {
			t = v.VarargElement
		}
		m := calls.WithExpectedType(t)
		m.ForceFullCompletion_ = false
		m.ArrayLiteralPosition = calls.AnnotationArgumentPosition
		modes[i] = m
	}
	return modes
}

// TransformCallArgumentsInsideAnnotationContext is transformCallArgumentsInsideAnnotationContext:
// a nested call of an annotation constructor is treated like an annotation call; another call
// (arrayOf) hands the element type of the expected array type to its arguments.
func (b *Transformer) TransformCallArgumentsInsideAnnotationContext(id sema.ExprId, w calls.Mode) {
	expected := b.FullyExpandedType(w.Type)
	var annotationClass sema.ClassSymbol
	hasAnnotationClass := false
	if c := expected.ClassId(); c != 0 && !expected.IsError() {
		if class, ok := b.R.ClassLike(b.Session, c); ok {
			annotationClass, hasAnnotationClass = calls.AnnotationClassOf(b.callHost(), class)
		}
	}
	if !hasAnnotationClass {
		mode := calls.ContextDependent
		if element, ok := b.arrayElementType(w.Type); ok {
			mode = w
			mode.Type = element
		}
		b.transformCallArguments(id, mode)
		return
	}
	constructor, _ := calls.AnnotationConstructor(b.callHost(), annotationClass)
	modes := b.annotationCallArgumentModes(id, constructor)
	arguments, _ := b.RawArgumentsOf(id)
	out := make([]hir.Argument, len(arguments))
	for i, a := range arguments {
		if a.Kind == hir.ArgTrailingLambda {
			b.TrailingLambdas[exprInBody{b.BodyId, a.Expr}] = struct{}{}
		}
		a.Expr = b.TransformExpr(a.Expr, modes[i])
		out[i] = a
	}
	b.SetRawArguments(id, out)
}

// annotationCallInfo is toCallInfo(annotation, reference) of FirCallResolver.
func (b *Transformer) annotationCallInfo(id sema.ExprId, callee sema.Name, typeArguments []hir.TypeProjectionRef) calls.CallInfoInit {
	args := make([]calls.TypeArgument, len(typeArguments))
	for i, a := range typeArguments {
		switch a.Kind {
		case hir.ProjStar:
			args[i] = calls.TypeArgument{Kind: calls.TypeArgStar, Source: a.Source}
		case hir.ProjPlaceholder:
			args[i] = calls.TypeArgument{Kind: calls.TypeArgPlaceholder, Source: a.Source}
		default:
			t := b.Arena.TypeRef(a.TypeRef).Ty
			if t == 0 {
				t = unresolvedErrorType("type argument")
			}
			args[i] = calls.TypeArgument{Kind: calls.TypeArgType, Type: t, Variance: projectionRefVariance(a.Kind), Source: a.Source}
		}
	}
	return calls.CallInfoInit{CallSite: calls.CallSite{Kind: calls.SiteAnnotationCall, Expr: b.Xref(id)}, CallKind: calls.KindFunction, Name: callee,
		Arguments: b.callArguments(id), TypeArguments: args, ResolutionMode: calls.ContextIndependent, Origin: hir.OriginRegular}
}

// TransformAnnotationCallArguments: the arguments of an annotation call resolved in dependent
// mode inside the annotation call's fake graph, then completed with the annotation call.
func (b *Transformer) TransformAnnotationCallArguments(arguments []sema.ExprId) []sema.ExprId {
	return b.TransformArgumentsOfFakeCall(arguments, calls.ContextDependent)
}

// TransformArgumentsOfFakeCall: arguments of a call that is never evaluated (annotation calls):
// a fake graph with its own argument level; the arguments are completed in independent mode.
func (b *Transformer) TransformArgumentsOfFakeCall(arguments []sema.ExprId, mode calls.Mode) []sema.ExprId {
	if len(arguments) == 0 {
		return nil
	}
	b.DFA.EnterAnnotationCall(b.DfaHost())
	var lambdas []dfa.DeclKey
	for _, a := range arguments {
		if f, ok := b.Kind(a).(*hir.AnonymousFunctionExpr); ok {
			lambdas = append(lambdas, b.Dkey(f.Decl))
		}
	}
	call := b.Xref(arguments[0])
	b.DFA.EnterCallArguments(b.DfaHost(), call, false, lambdas)
	out := make([]sema.ExprId, len(arguments))
	for i, a := range arguments {
		out[i] = b.TransformExpr(a, mode)
	}
	b.DFA.ExitCallArguments(b.DfaHost())
	for _, e := range out {
		e = b.CompleteCall(e, calls.ContextIndependent, false)
		b.analyzeRemainingLambdaArguments(e)
	}
	b.DFA.ExitAnnotationCall(b.DfaHost())
	return out
}

// FindTypeForSuperCandidates is the type of an unqualified super with several supertypes
// (transformSuperReceiver): the single supertype findTypesForSuperCandidates selects by the
// members named like the containing call, an error type otherwise.
func (b *Transformer) FindTypeForSuperCandidates(superTypes []sema.TypeId, containingCall sema.ExprId, superTypeRef sema.TypeRefId, superSource sema.Source) sema.TypeId {
	types := b.findTypesForSuperCandidates(superTypes, containingCall)
	switch len(types) {
	case 0:
		// Errors on the callee are reported (ConeUnreportedDuplicateDiagnostic).
		return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Unresolved super method"})
	case 1:
		single := types[0]
		// toFirResolvedTypeRef(super source): an unresolved supertype becomes an error type ref
		// on super, reported there.
		if single.Kind() == sema.KError {
			if e := single.Data().Error(); e.Tag == sema.ErrUnresolvedType {
				unresolved := &calls.ConeCallDiagnostic{Kind: calls.ConeUnresolvedName, Name: sema.NewName(e.Text)}
				id := b.callCone(unresolved, superSource, sema.Source{}, false)
				// A ConeUnresolvedTypeQualifierError, not a ConeUnresolvedNameError: the call on
				// super is still reported (cannotBeResolved).
				if d := b.ConeOf(id); d.Kind == ConeCall {
					d.Call.IsUnresolvedName = false
				}
				b.Arena.TypeRef(superTypeRef).Source = superSource
				b.BodyTypeRefErrors = append(b.BodyTypeRefErrors, TypeRefError{superTypeRef, id})
			}
		}
		return single
	}
	d := ConeDiagnostic{Kind: ConeAmbiguousSuper, Types: types}
	t := b.ErrorType(&d)
	id := b.Cone(d)
	// The error type ref replacing the implicit one has the source of super.
	b.Arena.TypeRef(superTypeRef).Source = superSource
	b.BodyTypeRefErrors = append(b.BodyTypeRefErrors, TypeRefError{superTypeRef, id})
	return t
}

// findTypesForSuperCandidates is findTypesForSuperCandidates.
func (b *Transformer) findTypesForSuperCandidates(superTypes []sema.TypeId, containingCall sema.ExprId) []sema.TypeId {
	// The callee of the containing call is not resolved yet.
	var name sema.Name
	callArguments, isCall := 0, false
	switch k := b.Kind(containingCall).(type) {
	case *hir.Call:
		if k.Callee.Kind == hir.RefNamed {
			name = k.Callee.Name
		}
		callArguments, isCall = len(k.Arguments), true
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefNamed {
			name = k.Callee.Name
		}
	}
	// isCallingMethodOfAny: ARITY_OF_METHODS_OF_ANY[name] == arguments.size.
	isMethodOfAny := false
	if name != 0 && isCall {
		switch name.String() {
		case "hashCode", "toString":
			isMethodOfAny = callArguments == 0
		case "equals":
			isMethodOfAny = callArguments == 1
		}
	}
	if len(superTypes) <= 1 && !isMethodOfAny {
		return append([]sema.TypeId(nil), superTypes...)
	}
	if name == 0 {
		return nil
	}
	ss := b.CallSession.Scopes
	members := func(t sema.TypeId, functions, properties bool) []sema.CallableSymbol {
		var out []sema.CallableSymbol
		scope := ss.TypeScope(t, memberscope.CalculatorDoNothing)
		if scope == nil {
			return nil
		}
		if functions {
			scope.ProcessFunctionsByName(name, func(s sema.CallableSymbol) { out = append(out, s) })
		}
		if properties {
			scope.ProcessPropertiesByName(name, func(s sema.CallableSymbol) { out = append(out, s) })
		}
		return out
	}
	switch {
	case isCall && isMethodOfAny:
		// resolveSupertypesForMethodOfAny.
		found := b.resolveSupertypesByMembers(superTypes, false, func(t sema.TypeId) []sema.CallableSymbol { return members(t, true, false) })
		if len(found) == 0 {
			return []sema.TypeId{b.TC.AnyType()}
		}
		return found
	case isCall:
		// resolveSupertypesByCalleeName.
		return b.resolveSupertypesByMembers(superTypes, true, func(t sema.TypeId) []sema.CallableSymbol { return members(t, true, true) })
	}
	// resolveSupertypesByPropertyName.
	return b.resolveSupertypesByMembers(superTypes, true, func(t sema.TypeId) []sema.CallableSymbol { return members(t, false, true) })
}

// resolveSupertypesByMembers is resolveSupertypesByMembers.
func (b *Transformer) resolveSupertypesByMembers(superTypes []sema.TypeId, allowNonConcreteInterfaceMembers bool, getMembers func(sema.TypeId) []sema.CallableSymbol) []sema.TypeId {
	anyId := sema.StandardClassIDs().Any
	var concrete, nonConcrete []sema.TypeId
	for _, t := range superTypes {
		members := getMembers(t)
		if len(members) == 0 {
			continue
		}
		isConcrete, isNonConcrete := false, false
		for _, m := range members {
			if b.isConcreteSuperMember(t, m) {
				isConcrete = true
				break
			}
		}
		if !isConcrete {
			for _, m := range members {
				if dc := m.Data().DispatchClass; dc != 0 && dc != anyId {
					isNonConcrete = true
					break
				}
			}
		}
		if isConcrete {
			concrete = append(concrete, t)
		} else if isNonConcrete {
			nonConcrete = append(nonConcrete, t)
		}
	}
	kept := concrete[:0]
	for _, c := range concrete {
		sub := false
		for _, n := range nonConcrete {
			if ts.IsSubtypeOfCtx(b.TC, n, c, false) {
				sub = true
				break
			}
		}
		if !sub {
			kept = append(kept, c)
		}
	}
	concrete = kept
	if len(concrete) > 0 {
		return concrete
	}
	if allowNonConcreteInterfaceMembers {
		return nonConcrete
	}
	// Objects and enum classes cannot be inherited / have specific equals/hashCode.
	var out []sema.TypeId
	for _, t := range nonConcrete {
		if c, ok := b.regularClassOfSuperType(t); ok {
			if k, ok := b.R.ClassKind(c); ok && k == sema.KindClass {
				out = append(out, t)
			}
		}
	}
	return out
}

// regularClassOfSuperType is toRegularClassSymbol() of a supertype.
func (b *Transformer) regularClassOfSuperType(t sema.TypeId) (sema.ClassSymbol, bool) {
	id := b.FullyExpandedType(t).ClassId()
	if id == 0 {
		return 0, false
	}
	c, ok := b.R.ClassLike(b.Session, id)
	if !ok {
		return 0, false
	}
	if _, ok := b.R.ClassKind(c); !ok {
		return 0, false
	}
	return c, true
}

// isConcreteSuperMember is isConcreteMember: not abstract, and not a member of Any seen through
// an interface.
func (b *Transformer) isConcreteSuperMember(superType sema.TypeId, member sema.CallableSymbol) bool {
	if memberscope.Status(member).Modality == sema.Abstract {
		return false
	}
	class, ok := b.regularClassOfSuperType(superType)
	if !ok {
		return true
	}
	if k, _ := b.R.ClassKind(class); k != sema.KindInterface {
		return true
	}
	return memberscope.UnwrapFakeOverrides(member).Data().DispatchClass != sema.StandardClassIDs().Any
}

// implicitReceiverExpressionOf is ImplicitValue.computeExpression(): an implicit this receiver
// expression, or an inaccessible receiver expression for an inaccessible receiver.
func (b *Transformer) implicitReceiverExpressionOf(v *towerdata.ImplicitValue) sema.ExprId {
	bound := thisOwner(v.Bound)
	if v.Kind == towerdata.Inaccessible {
		e := b.Alloc(sema.SourceNone, &hir.InaccessibleReceiver{Bound: bound, Kind: v.InaccessibleKind}, v.Type())
		b.ImplicitValuesOf[b.Xref(e)] = v
		return e
	}
	callee := hir.Reference{Kind: hir.RefBoundThis, Source: v.Source, BoundThis: &hir.BoundThis{HasBound: true, Bound: bound, IsImplicit: true, Source: v.Source}}
	e := b.Alloc(sema.SourceNone, &hir.QualifiedAccess{Callee: callee}, v.Type())
	b.ImplicitValuesOf[b.Xref(e)] = v
	return e
}
