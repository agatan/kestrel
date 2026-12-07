package resolver

// Port of phases/types.rs: the TYPES phase (FirTypeResolveTransformer) for one file: type
// parameter bounds (with unboundCyclesInTypeParametersSupertypes), signatures and return types
// of non-local callables, accessors and the annotation classes of the file's annotation calls.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type typesWalker struct {
	r       *Resolver
	session sema.SessionId
	file    *hir.File
	syms    *FileSymbols
	tr      *TypeResolver
	// scopes are all current scopes, innermost first.
	scopes []Scope
	// staticScopes are staticScopes: scopes without type parameter scopes of outer
	// declarations.
	staticScopes []Scope
	classStack   []sema.ClassSymbol
	// annotationClasses are the resolved annotation classes of the file's annotation calls.
	annotationClasses map[sema.ExprId]sema.ClassId
	// cyclicBounds are the declared bounds of type parameters with cyclic bounds.
	cyclicBounds map[sema.TypeParamId][]sema.TypeId
}

// ResolveTypesOfFile runs the TYPES phase for one file.
func ResolveTypesOfFile(r *Resolver, session sema.SessionId, fileIdx uint32) {
	s := r.Session(session)
	file := s.File(fileIdx)
	fileScopes := FileScopesOf(r, session, fileIdx).Scopes
	w := &typesWalker{r: r, session: session, file: file, syms: &s.Sources.FileSymbols[fileIdx], tr: NewTypeResolver(r, session, fileIdx, true),
		scopes: fileScopes, staticScopes: fileScopes,
		annotationClasses: map[sema.ExprId]sema.ClassId{}, cyclicBounds: map[sema.TypeParamId][]sema.TypeId{}}
	for _, a := range file.FileAnnotations {
		w.annotation(a)
	}
	for _, d := range file.Declarations {
		w.declaration(d)
	}
	r.Sink.ReportAll(w.tr.Diagnostics)
	w.tr.Diagnostics = nil
	for _, x := range w.tr.TypeAnnotationClasses {
		w.annotationClasses[x.Expr] = x.Class
	}
	s.annotationClasses[fileIdx].Set(w.annotationClasses)
	s.cyclicTypeParameterBounds[fileIdx].Set(w.cyclicBounds)
	aliased := make(map[sema.ExprId]sema.TypeId, len(w.tr.AliasedAnnotationTypes))
	for _, x := range w.tr.AliasedAnnotationTypes {
		aliased[x.Expr] = x.Type
	}
	s.aliasedAnnotationTypes[fileIdx].Set(aliased)
}

func (w *typesWalker) cfg() *TypeResolutionConfiguration {
	return &TypeResolutionConfiguration{Scopes: w.scopes, ContainingClasses: w.classStack}
}

// resolve is transformTypeRef; diagnostics of copies made by the raw builder (fake sources)
// are dropped: the original ref reports them.
func (w *typesWalker) resolve(id sema.TypeRefId) (sema.TypeId, bool) {
	real := w.file.Arena.TypeRef(id).Source.IsReal()
	before := len(w.tr.Diagnostics)
	t, ok := w.tr.ResolveTypeRef(w.cfg(), id)
	if !real {
		w.tr.Diagnostics = w.tr.Diagnostics[:before]
	}
	return t.Type, ok
}

func (w *typesWalker) annotation(a sema.ExprId) {
	if c, ok := w.tr.ResolveAnnotationType(w.cfg(), a); ok {
		w.annotationClasses[a] = c
	}
}

func (w *typesWalker) annotations(as []sema.ExprId) {
	for _, a := range as {
		w.annotation(a)
	}
}

func (w *typesWalker) typeParamIds(params []sema.DeclId) []sema.TypeParamId {
	out := make([]sema.TypeParamId, len(params))
	for i, p := range params {
		s := w.syms.Get(p)
		if s.Kind != DeclTypeParameter {
			panic(fmt.Sprintf("resolver: type parameter %v maps to %+v", p, s))
		}
		out[i] = s.Param
	}
	return out
}

func (w *typesWalker) callable(d sema.DeclId) sema.CallableSymbol {
	s := w.syms.Get(d)
	if s.Kind != DeclCallable {
		panic(fmt.Sprintf("resolver: declaration %v maps to %+v", d, s))
	}
	return s.Callable
}

// withScopeCleanup is withScopeCleanup. Scope lists are never modified in place (scopes are
// prepended into new slices), so restoring the slice headers restores the lists.
func (w *typesWalker) withScopeCleanup(f func()) {
	scopes, static := w.scopes, w.staticScopes
	f()
	w.scopes, w.staticScopes = scopes, static
}

// addTypeParametersScope is addTypeParametersScope.
func (w *typesWalker) addTypeParametersScope(params []sema.TypeParamId) {
	if s, ok := TypeParameterScope(params); ok {
		w.scopes = append([]Scope{s}, w.scopes...)
	}
}

// addScopes is addScopes (list from outer to inner).
func (w *typesWalker) addScopes(list []Scope) {
	w.scopes = prependReversed(list, w.scopes)
	w.staticScopes = prependReversed(list, w.staticScopes)
}

// prependReversed is list reversed, then rest, in a new slice (rest is never modified).
func prependReversed(list, rest []Scope) []Scope {
	if len(list) == 0 {
		return rest
	}
	out := make([]Scope, 0, len(list)+len(rest))
	for i := len(list) - 1; i >= 0; i-- {
		out = append(out, list[i])
	}
	return append(out, rest...)
}

func mustSet[T any](o *sema.Once[T], v T, what string) {
	if !o.Set(v) {
		panic("resolver: " + what + " set twice")
	}
}

func (w *typesWalker) declaration(d sema.DeclId) {
	decl := w.file.Arena.Decl(d)
	switch k := decl.Kind.(type) {
	case *hir.ClassDecl:
		w.regularClass(d, k)
	case *hir.TypeAliasDecl:
		tps := w.typeParamIds(k.TypeParameters)
		annotations := append(append([]sema.ExprId(nil), decl.Annotations...), w.file.Arena.TypeRef(k.Expanded).Annotations...)
		w.withScopeCleanup(func() {
			w.addTypeParametersScope(tps)
			w.resolveTypeParameterBounds(k.TypeParameters)
			w.annotations(annotations)
		})
	case *hir.FunctionDecl:
		w.function(d, decl, k)
	case *hir.PropertyDecl:
		w.property(d, decl, k)
	case *hir.ConstructorDecl:
		w.constructor(d, decl, k)
	case *hir.EnumEntryDecl:
		sym := w.callable(d)
		if t, ok := w.resolve(k.ReturnType); ok {
			sym.Data().ReturnType.Set(t)
		}
		w.annotations(decl.Annotations)
	case *hir.AnonymousInitializerDecl, *hir.DanglingModifierListDecl:
		w.annotations(decl.Annotations)
	}
}

func (w *typesWalker) regularClass(d sema.DeclId, c *hir.ClassDecl) {
	sym := w.syms.Get(d)
	if sym.Kind != DeclClass {
		panic(fmt.Sprintf("resolver: class %v maps to %+v", d, sym))
	}
	class := sym.Class
	removeOuter := !w.file.Arena.Decl(d).Modifiers.Has(hir.ModInner) && !c.IsLocal
	own := w.typeParamIds(c.TypeParameters)
	annotations := w.file.Arena.Decl(d).Annotations
	if raw, ok := publishedRaw(w.r, class); ok {
		for _, x := range raw.TypeAnnotationClasses {
			w.annotationClasses[x.Expr] = x.Class
		}
	}
	w.classStack = append(w.classStack, class)
	w.withScopeCleanup(func() {
		if removeOuter {
			w.scopes = w.staticScopes
		}
		w.addTypeParametersScope(own)
		w.resolveTypeParameterBounds(c.TypeParameters)
	})
	w.withScopeCleanup(func() {
		if removeOuter {
			w.scopes = w.staticScopes
		}
		w.withScopeCleanup(func() { w.annotations(annotations) })
		r, session := w.r, w.session
		superTypes := LookupSuperClasses(r, session, class, func(k sema.ClassSymbol) []sema.TypeId {
			var out []sema.TypeId
			for _, t := range r.Supertypes(k) {
				if t.Kind() == sema.KClass {
					out = append(out, r.FullyExpandedType(session, t, r.AliasExpansion))
				}
			}
			return out
		})
		var toAdd []Scope
		for i := len(superTypes) - 1; i >= 0; i-- {
			if sc, ok := SupertypeNestedClassifierScope(r, session, superTypes[i].Type); ok {
				toAdd = append(toAdd, sc)
			}
		}
		if c.Companion != 0 {
			if cs := w.syms.Get(c.Companion); cs.Kind == DeclClass {
				if sc, ok := NestedClassifierScope(cs.Class); ok {
					toAdd = append(toAdd, sc)
				}
			}
		}
		if sc, ok := NestedClassifierScope(class); ok {
			toAdd = append(toAdd, sc)
		}
		w.addScopes(toAdd)
		w.addTypeParametersScope(own)
		for _, m := range c.Declarations {
			w.declaration(m)
		}
		for _, cp := range c.ContextParameters {
			w.valueParameterType(cp)
		}
	})
	w.classStack = w.classStack[:len(w.classStack)-1]
}

type paramBounds struct {
	param  sema.TypeParamId
	bounds []sema.TypeId
}

// resolveTypeParameterBounds is resolveTypeParameterBounds (first round) +
// unboundCyclesInTypeParametersSupertypes.
func (w *typesWalker) resolveTypeParameterBounds(params []sema.DeclId) {
	ids := w.typeParamIds(params)
	all := make([]paramBounds, 0, len(params))
	for i, p := range params {
		decl := w.file.Arena.Decl(p)
		tp := decl.Kind.(*hir.TypeParameterDecl)
		w.annotations(decl.Annotations)
		resolved := make([]sema.TypeId, len(tp.Bounds))
		for j, b := range tp.Bounds {
			t, ok := w.resolve(b)
			if !ok {
				panic("resolver: implicit type parameter bound")
			}
			resolved[j] = t
		}
		all = append(all, paramBounds{ids[i], resolved})
	}
	for _, pb := range all {
		var visited []sema.TypeParamId
		cyclic := hasSupertypePathToParameter(all, pb.param, pb.param, &visited)
		bounds := pb.bounds
		if cyclic {
			w.cyclicBounds[pb.param] = pb.bounds
			bounds = []sema.TypeId{errorOther("Type parameter " + pb.param.Name().String() + " has cyclic bounds")}
		}
		mustSet(&pb.param.Data().Bounds, bounds, "type parameter bounds")
	}
}

func (w *typesWalker) receiver(r *hir.ReceiverParameter) sema.TypeId {
	if r == nil {
		return 0
	}
	w.annotations(r.Annotations)
	t, _ := w.resolve(r.TypeRef)
	return t
}

func (w *typesWalker) valueParameterType(p sema.DeclId) (sema.TypeId, bool) {
	decl := w.file.Arena.Decl(p)
	vp, ok := decl.Kind.(*hir.ValueParameterDecl)
	if !ok {
		panic("resolver: value parameter expected")
	}
	t, ok := w.resolve(vp.TypeRef)
	w.annotations(decl.Annotations)
	return t, ok
}

// valueParameters are the value parameters with vararg types mapped to arrays
// (transformVarargTypeToArrayType).
func (w *typesWalker) valueParameters(params []sema.DeclId) []sema.ValueParam {
	out := make([]sema.ValueParam, 0, len(params))
	for _, p := range params {
		t, ok := w.valueParameterType(p)
		decl := w.file.Arena.Decl(p)
		param := w.makeValueParam(decl.Name, decl.Kind.(*hir.ValueParameterDecl), t, ok)
		w.publishValueParameterSymbol(p, &param)
		out = append(out, param)
	}
	return out
}

func (w *typesWalker) makeValueParam(name sema.Name, vp *hir.ValueParameterDecl, t sema.TypeId, ok bool) sema.ValueParam {
	if !ok {
		t = errorOther("value parameter without type")
	}
	p := sema.ValueParam{Name: name, Type: t, HasDefault: vp.DefaultValue != nil, IsCrossinline: vp.IsCrossinline, IsNoinline: vp.IsNoinline}
	if vp.IsVararg {
		element := w.r.FullyExpandedType(w.session, t, w.r.AliasExpansion)
		p.Type, p.VarargElement = CreateArrayType(sema.OutOf(element)), t
	}
	return p
}

// publishValueParameterSymbol links the parameter to its symbol and stores its type there
// (FirValueParameter.returnTypeRef).
func (w *typesWalker) publishValueParameterSymbol(p sema.DeclId, param *sema.ValueParam) {
	if s := w.syms.Get(p); s.Kind == DeclCallable {
		param.Symbol = s.Callable
		s.Callable.Data().ReturnType.Set(param.Type)
	}
}

func (w *typesWalker) contextParameters(params []sema.DeclId) []sema.ValueParam {
	if len(params) == 0 {
		return nil
	}
	return w.valueParameters(params)
}

func (w *typesWalker) function(d sema.DeclId, decl *hir.Decl, f *hir.FunctionDecl) {
	sym := w.callable(d)
	tps := w.typeParamIds(f.TypeParameters)
	w.withScopeCleanup(func() {
		w.addTypeParametersScope(tps)
		w.resolveTypeParameterBounds(f.TypeParameters)
		rt, hasRT := w.resolve(f.ReturnType)
		receiver := w.receiver(f.Receiver)
		contexts := w.contextParameters(f.ContextParameters)
		values := w.valueParameters(f.ValueParameters)
		w.annotations(decl.Annotations)
		mustSet(&sym.Data().Signature, &sema.Signature{Receiver: receiver, ContextParameters: contexts, ValueParameters: values}, "signature")
		if hasRT {
			sym.Data().ReturnType.Set(rt)
		}
	})
}

func (w *typesWalker) constructor(d sema.DeclId, decl *hir.Decl, c *hir.ConstructorDecl) {
	sym := w.callable(d)
	w.withScopeCleanup(func() {
		contexts := w.contextParameters(c.ContextParameters)
		values := w.valueParameters(c.ValueParameters)
		rt, hasRT := w.resolve(c.ReturnType)
		w.annotations(decl.Annotations)
		mustSet(&sym.Data().Signature, &sema.Signature{ContextParameters: contexts, ValueParameters: values}, "signature")
		if hasRT {
			sym.Data().ReturnType.Set(rt)
		}
	})
}

func (w *typesWalker) property(d sema.DeclId, decl *hir.Decl, p *hir.PropertyDecl) {
	sym := w.callable(d)
	tps := w.typeParamIds(p.TypeParameters)
	w.withScopeCleanup(func() {
		w.addTypeParametersScope(tps)
		w.resolveTypeParameterBounds(p.TypeParameters)
		rt, hasRT := w.resolve(p.ReturnType)
		receiver := w.receiver(p.Receiver)
		contexts := w.contextParameters(p.ContextParameters)
		var getterType sema.TypeId
		hasGetterType := false
		if p.Getter != 0 {
			getterType, hasGetterType = w.accessor(p.Getter, rt, hasRT)
		}
		if p.Setter != 0 {
			w.accessor(p.Setter, rt, hasRT)
		}
		w.annotations(decl.Annotations)
		if p.BackingField != 0 {
			w.annotations(w.file.Arena.Decl(p.BackingField).Annotations)
		}
		if p.FromParameter != 0 && hasRT {
			if vp, ok := w.file.Arena.Decl(p.FromParameter).Kind.(*hir.ValueParameterDecl); ok && vp.IsVararg {
				rt = CreateArrayType(sema.OutOf(w.r.FullyExpandedType(w.session, rt, w.r.AliasExpansion)))
			}
		}
		var explicitFieldType sema.TypeRefId
		if p.BackingField != 0 {
			if bf, ok := w.file.Arena.Decl(p.BackingField).Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
				explicitFieldType = bf.TypeRef
			}
		}
		if explicitFieldType != 0 {
			acc, _ := sym.Data().Accessors.Get()
			_, implicit := w.file.Arena.TypeRef(explicitFieldType).Kind.(*hir.ImplicitTypeRef)
			if acc.BackingField != 0 && !implicit {
				if t, ok := w.resolve(explicitFieldType); ok {
					if !acc.BackingField.Data().ReturnType.Set(t) {
						panic("resolver: backing field type set twice")
					}
				}
			}
		}
		if !hasRT && p.Initializer == nil && p.Delegate == nil && hasGetterType {
			rt, hasRT = getterType, true
		}
		mustSet(&sym.Data().Signature, &sema.Signature{Receiver: receiver, ContextParameters: contexts}, "signature")
		if hasRT {
			sym.Data().ReturnType.Set(rt)
			if acc, ok := sym.Data().Accessors.Get(); ok {
				if acc.Getter != 0 {
					if _, ok := acc.Getter.Data().ReturnType.Get(); !ok {
						acc.Getter.Data().ReturnType.Set(rt)
					}
				}
				if acc.BackingField != 0 && explicitFieldType == 0 {
					if _, ok := acc.BackingField.Data().ReturnType.Get(); !ok {
						acc.BackingField.Data().ReturnType.Set(rt)
					}
				}
			}
		}
	})
}

// accessor resolves a property accessor: explicit return / setter parameter types. It returns
// the getter's explicit return type.
func (w *typesWalker) accessor(a sema.DeclId, propertyType sema.TypeId, hasPropertyType bool) (sema.TypeId, bool) {
	decl := w.file.Arena.Decl(a)
	acc, ok := decl.Kind.(*hir.AccessorDecl)
	if !ok {
		panic("resolver: accessor expected")
	}
	sym := w.callable(a)
	var own sema.TypeId
	hasOwn := false
	if w.file.Arena.TypeRef(acc.ReturnType).Source.IsReal() {
		own, hasOwn = w.resolve(acc.ReturnType)
	}
	params := make([]sema.ValueParam, 0, len(acc.ValueParameters))
	for _, vp := range acc.ValueParameters {
		pd := w.file.Arena.Decl(vp)
		v := pd.Kind.(*hir.ValueParameterDecl)
		t, hasT := propertyType, hasPropertyType
		if w.file.Arena.TypeRef(v.TypeRef).Source.IsReal() {
			t, hasT = w.resolve(v.TypeRef)
		}
		w.annotations(pd.Annotations)
		param := w.makeValueParam(pd.Name, v, t, hasT)
		if hasT {
			w.publishValueParameterSymbol(vp, &param)
		} else if s := w.syms.Get(vp); s.Kind == DeclCallable {
			param.Symbol = s.Callable
		}
		params = append(params, param)
	}
	w.annotations(decl.Annotations)
	mustSet(&sym.Data().Signature, &sema.Signature{ValueParameters: params}, "accessor signature")
	switch {
	case acc.IsGetter && hasOwn:
		mustSetReturnType(sym, own)
	case acc.IsGetter && hasPropertyType:
		mustSetReturnType(sym, propertyType)
	case !acc.IsGetter && hasOwn:
		mustSetReturnType(sym, own)
	case !acc.IsGetter:
		mustSetReturnType(sym, ts.Standard().Unit)
	}
	if acc.IsGetter {
		return own, hasOwn
	}
	return 0, false
}

func mustSetReturnType(s sema.CallableSymbol, t sema.TypeId) {
	if !s.Data().ReturnType.Set(t) {
		panic("resolver: accessor return type set twice")
	}
}

// hasSupertypePathToParameter is hasSupertypePathToParameter.
func hasSupertypePathToParameter(all []paramBounds, current, target sema.TypeParamId, visited *[]sema.TypeParamId) bool {
	if len(*visited) > 0 && current == target {
		return true
	}
	for _, v := range *visited {
		if v == current {
			return false
		}
	}
	*visited = append(*visited, current)
	for _, pb := range all {
		if pb.param != current {
			continue
		}
		for _, b := range pb.bounds {
			for _, n := range nextTypeParameters(b) {
				if hasSupertypePathToParameter(all, n, target, visited) {
					return true
				}
			}
		}
		return false
	}
	return false
}

func nextTypeParameters(t sema.TypeId) []sema.TypeParamId {
	switch t.Kind() {
	case sema.KTypeParameter:
		return []sema.TypeParamId{t.Data().Param}
	case sema.KDefinitelyNotNull:
		return nextTypeParameters(t.Data().Original())
	}
	return nil
}

// CreateArrayType is ConeTypeProjection.createArrayType(nullable = false,
// createPrimitiveArrayTypeIfPossible = true).
func CreateArrayType(p sema.Projection) sema.TypeId {
	ids := sema.StandardClassIDs()
	if t, ok := p.TypeOrNone(); ok {
		l := t.LowerBoundIfFlexible()
		if d := l.Data(); d.Kind == sema.KClass && !d.Nullable {
			if arr, ok := ids.PrimitiveArrayTypeByElementType[d.Class]; ok {
				return sema.ClassType(arr, nil, false)
			}
			if arr, ok := ids.UnsignedArrayTypeByElementType[d.Class]; ok {
				return sema.ClassType(arr, nil, false)
			}
		}
	}
	return sema.ClassType(ids.Array, []sema.Projection{p}, false)
}

// UnboundCyclicTypeParameterBounds is unboundCyclesInTypeParametersSupertypes for type parameters
// declared together (local declarations): the bounds of a parameter with a supertype path back to
// itself become an error type, as for non-local declarations. bounds[i] are the declared bounds of
// params[i]; the result has the bounds to publish and whether each was cyclic.
func UnboundCyclicTypeParameterBounds(params []sema.TypeParamId, bounds [][]sema.TypeId) ([][]sema.TypeId, []bool) {
	all := make([]paramBounds, len(params))
	for i, p := range params {
		all[i] = paramBounds{p, bounds[i]}
	}
	out := make([][]sema.TypeId, len(params))
	cyclic := make([]bool, len(params))
	for i, pb := range all {
		var visited []sema.TypeParamId
		out[i] = pb.bounds
		if hasSupertypePathToParameter(all, pb.param, pb.param, &visited) {
			out[i] = []sema.TypeId{errorOther("Type parameter " + pb.param.Name().String() + " has cyclic bounds")}
			cyclic[i] = true
		}
	}
	return out, cyclic
}

// CyclicTypeParameterBounds are the declared bounds of the type parameters of a file whose
// bounds had cycles (before they were unbound), for the cyclic bounds checker.
func (r *Resolver) CyclicTypeParameterBounds(session sema.SessionId, fileIdx uint32) map[sema.TypeParamId][]sema.TypeId {
	m, _ := r.Session(session).cyclicTypeParameterBounds[fileIdx].Get()
	return m
}

// AliasedAnnotationType is the resolved type (with the alias as abbreviation) of an annotation
// of a file whose type ref names a type alias (false: none or not resolved yet).
func (r *Resolver) AliasedAnnotationType(session sema.SessionId, fileIdx uint32, x sema.ExprId) (sema.TypeId, bool) {
	m, ok := r.Session(session).aliasedAnnotationTypes[fileIdx].Get()
	if !ok {
		return 0, false
	}
	t, ok := m[x]
	return t, ok
}

// AnnotationClasses are the classes of the annotation calls of the non-local declarations of a
// file, by annotation call (false: not resolved yet). Shared: never modify.
func (r *Resolver) AnnotationClasses(session sema.SessionId, fileIdx uint32) (map[sema.ExprId]sema.ClassId, bool) {
	return r.Session(session).annotationClasses[fileIdx].Get()
}
