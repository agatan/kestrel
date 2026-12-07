package resolver

// Port of phases/supertypes.rs: the SUPERTYPES phase (FirSupertypeResolverTransformer,
// SupertypeComputationSession with breakLoops, FirApplySupertypesTransformer) for source
// classes and type aliases, computed on demand from any goroutine.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// SupertypeRef is a resolved supertype ref (or the expanded type ref of a type alias).
type SupertypeRef struct {
	Source     sema.Source
	Type       sema.TypeId
	Diagnostic ConeDiag
	// IsImplicitBuiltin: FirImplicitBuiltinTypeRef (implicit Any), never replaced by loop
	// errors.
	IsImplicitBuiltin bool
	// Diagnostics of this ref's error type refs (itself and nested).
	Diagnostics []Diagnostic
	// AnnotationClasses are the classes (unexpanded) of the annotations written on the ref, for
	// the loop check of typealias S = @S SomeAnnotation.
	AnnotationClasses []sema.ClassId
}

// RawSupertypes is SupertypeComputationStatus.Computed.
type RawSupertypes struct {
	IsTypeAlias bool
	Refs        []SupertypeRef
	// TypeAnnotationClasses are the classes of all annotation calls in the refs (nested ones
	// included), for the resolution of their arguments.
	TypeAnnotationClasses []ExprClass
}

var (
	// computing are the classes whose raw supertypes are being computed on a goroutine.
	computing progressSet[sema.ClassSymbol]
	// finalizing are the classes being finalized (re-entrance guard of ensureSupertypes).
	finalizing progressSet[sema.ClassSymbol]
)

// publishedRaw are the published raw supertypes of a source class-like, if computed.
func publishedRaw(r *Resolver, sym sema.ClassSymbol) (*RawSupertypes, bool) {
	_, info, ok := r.SourceClass(sym)
	if !ok {
		return nil, false
	}
	return info.RawSupertypes.Get()
}

// RawSupertypesOf is resolveSpecificClassLikeSupertypes (resolveRecursively = true) for a
// source class or type alias: the raw supertypes, computed and published on first request;
// false while the class is being computed on this goroutine (Computing: upstream returns a
// loop error type ref that callers ignore).
func RawSupertypesOf(r *Resolver, sym sema.ClassSymbol) (*RawSupertypes, bool) {
	return rawSupertypesOn(r, sym, 0)
}

// rawSupertypesOn is RawSupertypesOf for the goroutine g (0: read it when needed).
func rawSupertypesOn(r *Resolver, sym sema.ClassSymbol, g uint64) (*RawSupertypes, bool) {
	s, info, ok := r.SourceClass(sym)
	if !ok {
		panic("resolver: raw supertypes of a non-source class")
	}
	if v, ok := info.RawSupertypes.Get(); ok {
		return v, true
	}
	if g == 0 {
		g = goid()
	}
	if !computing.guardedOn(g, sym, func() {
		info.RawSupertypes.Set(computeRawSupertypes(r, s.Id, info.FileIdx, info.Decl, sym))
	}) {
		return nil, false
	}
	return info.RawSupertypes.Get()
}

func computeRawSupertypes(r *Resolver, session sema.SessionId, fileIdx uint32, decl sema.DeclId, sym sema.ClassSymbol) *RawSupertypes {
	file := r.Session(session).File(fileIdx)
	d := file.Arena.Decl(decl)
	var refs []sema.TypeRefId
	isTypeAlias := false
	switch k := d.Kind.(type) {
	case *hir.ClassDecl:
		refs = k.SuperTypes
	case *hir.TypeAliasDecl:
		refs, isTypeAlias = []sema.TypeRefId{k.Expanded}, true
	default:
		panic("resolver: supertypes of a non-classifier declaration")
	}
	cfg := &TypeResolutionConfiguration{Scopes: prepareScopes(r, session, sym, false), ContainingClasses: containingClasses(r, session, sym)}
	tr := NewTypeResolver(r, session, fileIdx, false)
	out := make([]SupertypeRef, 0, len(refs))
	for _, id := range refs {
		typeRef := file.Arena.TypeRef(id)
		_, isImplicitBuiltin := typeRef.Kind.(*hir.ImplicitBuiltinTypeRef)
		before := len(tr.Diagnostics)
		resolved, ok := tr.ResolveTypeRef(cfg, id)
		if !ok {
			panic("resolver: supertype refs are explicit")
		}
		cone := ts.UnwrapToSimpleTypeUsingLowerBound(resolved.Type)
		if cone.Kind() == sema.KClass {
			if alias, ok := r.ClassLike(session, cone.ClassId()); ok && alias.Data().Like.Tag == sema.LikeTypeAlias {
				if _, _, ok := r.SourceClass(alias); ok {
					RawSupertypesOf(r, alias)
				}
			}
		}
		diagnostics := append([]Diagnostic(nil), tr.Diagnostics[before:]...)
		tr.Diagnostics = tr.Diagnostics[:before]
		ty, diagnostic := resolved.Type, resolved.Diagnostic
		if !isTypeAlias && cone.Kind() == sema.KTypeParameter && resolved.Diagnostic.Kind == ConeNone {
			diagnostic = ConeDiag{Kind: ConeTypeParameterSupertype}
			if x, ok := ConeDiagToDiagnostic(r, session, file.Id, typeRef.Source, &diagnostic); ok {
				diagnostics = append(diagnostics, x)
			}
			ty = errorOther("type parameter supertype")
		}
		var annotationClasses []sema.ClassId
		for _, ac := range tr.TypeAnnotationClasses {
			for _, a := range typeRef.Annotations {
				if a == ac.Expr {
					annotationClasses = append(annotationClasses, ac.Class)
					break
				}
			}
		}
		out = append(out, SupertypeRef{Source: typeRef.Source, Type: ty, Diagnostic: diagnostic, IsImplicitBuiltin: isImplicitBuiltin, Diagnostics: diagnostics,
			AnnotationClasses: annotationClasses})
	}
	if isTypeAlias {
		visitNestedTypeAliases(r, session, out[0].Type)
	}
	return &RawSupertypes{IsTypeAlias: isTypeAlias, Refs: out, TypeAnnotationClasses: tr.TypeAnnotationClasses}
}

func visitNestedTypeAliases(r *Resolver, session sema.SessionId, t sema.TypeId) {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return
	}
	sym, ok := r.ClassLike(session, l.ClassId())
	if !ok {
		return
	}
	if sym.Data().Like.Tag == sema.LikeTypeAlias {
		if _, _, ok := r.SourceClass(sym); ok {
			RawSupertypesOf(r, sym)
		}
		return
	}
	for _, a := range t.TypeArguments() {
		if a.Kind != sema.ProjStar {
			visitNestedTypeAliases(r, session, a.Type)
		}
	}
}

// containingClasses is classDeclarationsStack for the class (its outer classes and itself).
func containingClasses(r *Resolver, session sema.SessionId, sym sema.ClassSymbol) []sema.ClassSymbol {
	var v []sema.ClassSymbol
	for c, ok := sym, true; ok; {
		if c.Data().Like.Tag != sema.LikeTypeAlias {
			v = append(v, c)
		}
		if !c.ClassId().IsNested() {
			break
		}
		c, ok = r.ContainingClass(session, c)
	}
	for i, j := 0, len(v)-1; i < j; i, j = i+1, j-1 {
		v[i], v[j] = v[j], v[i]
	}
	return v
}

// prepareScopes is prepareScopes(classLikeDeclaration, forStaticNestedClass): scopes innermost
// first.
func prepareScopes(r *Resolver, session sema.SessionId, sym sema.ClassSymbol, forStaticNestedClass bool) []Scope {
	s, info, ok := r.SourceClass(sym)
	if !ok {
		panic("resolver: scopes of a non-source class")
	}
	var result []Scope
	switch {
	case r.IsCompanion(sym) && sym.ClassId().IsNested():
		if outer, ok := r.ContainingClass(session, sym); ok {
			result = calculateScopes(r, session, outer, false, true)
		}
	case sym.ClassId().IsNested():
		if outer, ok := r.ContainingClass(session, sym); ok {
			result = calculateScopes(r, session, outer, true, !r.IsInner(sym) || forStaticNestedClass)
		}
	default:
		result = append([]Scope(nil), FileScopesOf(r, s.Id, info.FileIdx).Scopes...)
	}
	if !forStaticNestedClass {
		var own []sema.TypeParamId
		for _, p := range sym.Data().TypeParameters {
			if IsOwnTypeParameter(p, sym) {
				own = append(own, p)
			}
		}
		if tp, ok := TypeParameterScope(own); ok {
			result = append([]Scope{tp}, result...)
		}
	}
	return result
}

// calculateScopes is calculateScopes(outerClass, withCompanionScopes, forStaticNestedClass).
func calculateScopes(r *Resolver, session sema.SessionId, outer sema.ClassSymbol, withCompanionScopes, forStaticNestedClass bool) []Scope {
	resolveAllSupertypes(r, outer, map[sema.ClassSymbol]bool{})
	var front []Scope
	if sc, ok := NestedClassifierScope(outer); ok {
		front = append(front, sc)
	}
	if withCompanionScopes {
		if n := outer.Data().CompanionName(); n != 0 {
			if companion, ok := r.ClassLike(session, outer.ClassId().Nested(n)); ok {
				if sc, ok := NestedClassifierScope(companion); ok {
					front = append(front, sc)
				}
			}
		}
	}
	for _, st := range LookupSuperClasses(r, session, outer, func(c sema.ClassSymbol) []sema.TypeId { return supertypesForScopes(r, session, c) }) {
		if sc, ok := SupertypeNestedClassifierScope(r, session, st.Type); ok {
			front = append(front, sc)
		}
	}
	if outer.Data().Origin.IsSource() {
		front = append(front, prepareScopes(r, session, outer, forStaticNestedClass)...)
	}
	return front
}

// resolveAllSupertypes is resolveAllSupertypes(classLikeDeclaration, supertypeRefs, visited)
// for source classes.
func resolveAllSupertypes(r *Resolver, sym sema.ClassSymbol, visited map[sema.ClassSymbol]bool) {
	if visited[sym] {
		return
	}
	visited[sym] = true
	if _, _, ok := r.SourceClass(sym); !ok {
		return
	}
	if _, ok := r.PublishedSupertypes(sym); ok {
		return
	}
	raw, ok := RawSupertypesOf(r, sym)
	if !ok {
		return
	}
	session := sym.Data().Origin.Session
	for _, st := range raw.Refs {
		if st.Type.Kind() == sema.KClass {
			if c, ok := r.ClassLike(session, st.Type.ClassId()); ok {
				resolveAllSupertypes(r, c, visited)
			}
		}
	}
}

// supertypesForScopes is SupertypeSupplier.forClass of the computation session with
// computePartialExpansion.
func supertypesForScopes(r *Resolver, session sema.SessionId, c sema.ClassSymbol) []sema.TypeId {
	var types []sema.TypeId
	if p, ok := r.PublishedSupertypes(c); ok {
		types = p
	} else if _, _, ok := r.SourceClass(c); ok {
		if raw, ok := publishedRaw(r, c); ok {
			for _, x := range raw.Refs {
				types = append(types, x.Type)
			}
		} else {
			types = implicitSupertypes(r, c)
		}
	}
	out := make([]sema.TypeId, 0, len(types))
	for _, t := range types {
		if t.Kind() == sema.KClass {
			out = append(out, r.FullyExpandedType(session, t, func(a sema.ClassSymbol) (sema.TypeId, bool) { return aliasExpansionForScopes(r, a) }))
		}
	}
	return out
}

func implicitSupertypes(r *Resolver, c sema.ClassSymbol) []sema.TypeId {
	file, decl, ok := r.SourceClassDecl(c)
	if !ok {
		return nil
	}
	cd, ok := file.Arena.Decl(decl).Kind.(*hir.ClassDecl)
	if !ok {
		return nil
	}
	var out []sema.TypeId
	for _, t := range cd.SuperTypes {
		if b, ok := file.Arena.TypeRef(t).Kind.(*hir.ImplicitBuiltinTypeRef); ok {
			out = append(out, sema.ClassType(b.Class, nil, false))
		}
	}
	return out
}

// aliasExpansionForScopes is SupertypeSupplier.expansionForTypeAlias of the computation session.
func aliasExpansionForScopes(r *Resolver, alias sema.ClassSymbol) (sema.TypeId, bool) {
	if t, ok := alias.Data().AliasExpansion.Get(); ok {
		return t, true
	}
	if _, _, ok := r.SourceClass(alias); !ok {
		return 0, false
	}
	raw, ok := publishedRaw(r, alias)
	if !ok || raw.Refs[0].Type.Kind() != sema.KClass {
		return 0, false
	}
	return raw.Refs[0].Type, true
}

// node is the graph node data for breakLoopFor.
type node struct {
	isTypeAlias bool
	supertypes  []sema.TypeId
	// annotations are the annotation classes of the expanded type ref of a source type alias.
	annotations []sema.ClassId
}

func nodeOf(r *Resolver, sym sema.ClassSymbol) node {
	isTypeAlias := sym.Data().Like.Tag == sema.LikeTypeAlias
	if sym.Data().Origin.Kind == sema.OriginJavaSource {
		t, _ := firjava.UnenhancedJavaSupertypes(sym)
		return node{supertypes: t}
	}
	if _, _, ok := r.SourceClass(sym); ok {
		n := node{isTypeAlias: isTypeAlias}
		if raw, ok := RawSupertypesOf(r, sym); ok {
			for _, x := range raw.Refs {
				n.supertypes = append(n.supertypes, x.Type)
				if isTypeAlias {
					n.annotations = append(n.annotations, x.AnnotationClasses...)
				}
			}
		}
		return n
	}
	n := node{isTypeAlias: isTypeAlias}
	if isTypeAlias {
		if t, ok := sym.Data().AliasExpansion.Get(); ok {
			n.supertypes = []sema.TypeId{t}
		}
	} else if s, ok := sym.Data().Supertypes.Get(); ok {
		n.supertypes = s
	}
	return n
}

type loopState struct {
	visited map[sema.ClassSymbol]bool
	looped  map[sema.ClassSymbol]bool
	path    []sema.ClassSymbol
	// onPath are the positions of the classes on path.
	onPath       map[sema.ClassSymbol]int
	root         sema.ClassSymbol
	rootLoopedAt int
	hasRootLoop  bool
}

func (st *loopState) markRootLooped(i int) {
	if !st.hasRootLoop {
		st.rootLoopedAt, st.hasRootLoop = i, true
	}
}

func (st *loopState) check(r *Resolver, session sema.SessionId, decl sema.ClassSymbol, ok, wasSubtypingInvolved, wereTypeArgumentsInvolved bool) {
	// Java sources are followed from the root and from Java classes: a Kotlin class extending a
	// Java class of the module that extends it back is in a loop (cyclicHierarchy/
	// kotlinJavaCycle.kt, javaKotlinJavaCycle.kt), but a loop entered through another Kotlin
	// class is reported on that class only (kotlinJavaKotlinCycle.kt reports K, not I).
	if !ok {
		return
	}
	// A class of another session (a binary dependency) is followed through its resolved
	// supertypes (getResolvedSuperTypeRefsForOutOfSessionDeclaration), looked up in the use-site
	// session: a library class whose supertype resolves to a source class can close a loop
	// (classpathSubstitution/cyclicSupertype.kt).
	if decl.Data().Origin.Kind == sema.OriginJavaSource {
		if n := len(st.path); n > 0 && st.path[n-1] != st.root && st.path[n-1].Data().Origin.Kind != sema.OriginJavaSource {
			return
		}
	}
	if st.visited[decl] {
		if pos, ok := st.onPath[decl]; ok {
			for _, x := range st.path[pos:] {
				st.looped[x] = true
			}
		}
		return
	}
	st.onPath[decl] = len(st.path)
	st.path = append(st.path, decl)
	st.visited[decl] = true
	declSession := session
	if s, ok := decl.Data().Origin.HasSession(); ok {
		declSession = s
	}
	// The containing class of a Java class is not followed (kotlinJavaNestedCycle.kt: a Kotlin
	// interface extending a nested Java interface of a class in the loop is not in it).
	if decl.ClassId().IsNested() && decl.Data().Origin.Kind != sema.OriginJavaSource {
		parent, ok := r.ContainingClass(declSession, decl)
		st.check(r, session, parent, ok, wasSubtypingInvolved, wereTypeArgumentsInvolved)
	}
	n := nodeOf(r, decl)
	isSubtypingCurrentlyInvolved := !n.isTypeAlias
	if wereTypeArgumentsInvolved && isSubtypingCurrentlyInvolved {
		st.path = st.path[:len(st.path)-1]
		delete(st.onPath, decl)
		delete(st.visited, decl)
		return
	}
	isSubtypingInvolved := wasSubtypingInvolved || isSubtypingCurrentlyInvolved
	for _, a := range n.annotations {
		c, ok := r.ClassLike(session, a)
		st.check(r, session, c, ok, wasSubtypingInvolved, wereTypeArgumentsInvolved)
	}
	isRoot := len(st.path) == 1 && decl == st.root
	if isRoot && st.looped[decl] {
		st.markRootLooped(0)
	}
	for i, t := range n.supertypes {
		var superDecl sema.ClassSymbol
		found := false
		if t.Kind() == sema.KClass {
			superDecl, found = r.ClassLike(session, t.ClassId())
			if !found {
				superDecl, found = r.ClassLike(declSession, t.ClassId())
			}
		}
		st.check(r, session, superDecl, found, isSubtypingInvolved, wereTypeArgumentsInvolved)
		if !isSubtypingInvolved {
			st.checkTypeArguments(r, session, t, wasSubtypingInvolved, map[sema.TypeId]bool{})
		}
		if isRoot && st.looped[decl] {
			st.markRootLooped(i)
		}
	}
	st.path = st.path[:len(st.path)-1]
	delete(st.onPath, decl)
}

func (st *loopState) checkTypeArguments(r *Resolver, session sema.SessionId, t sema.TypeId, wasSubtypingInvolved bool, visitedTypes map[sema.TypeId]bool) {
	if visitedTypes[t] {
		return
	}
	visitedTypes[t] = true
	for _, a := range t.TypeArguments() {
		if a.Kind == sema.ProjStar {
			continue
		}
		at := a.Type.LowerBoundIfFlexible()
		if at.Kind() != sema.KClass {
			continue
		}
		sym, ok := r.ClassLike(session, at.ClassId())
		st.check(r, session, sym, ok, wasSubtypingInvolved, true)
		st.checkTypeArguments(r, session, at, wasSubtypingInvolved, visitedTypes)
	}
}

// firstLoopedSupertype is SupertypeComputationSession.breakLoopFor from root: the index of the
// first supertype ref of root replaced by a loop error, false when root is in no loop. The refs
// are replaced while they are iterated: those checked before the loop through root was found
// are kept.
func firstLoopedSupertype(r *Resolver, root sema.ClassSymbol) (int, bool) {
	st := &loopState{visited: map[sema.ClassSymbol]bool{}, looped: map[sema.ClassSymbol]bool{}, onPath: map[sema.ClassSymbol]int{}, root: root}
	st.check(r, root.Data().Origin.Session, root, true, false, false)
	return st.rootLoopedAt, st.hasRootLoop
}

// ensureSupertypes publishes the final supertypes (or type alias expansion) of a source
// class-like: breakLoops + FirApplySupertypesTransformer for one declaration. Idempotent and
// safe to call from any goroutine.
func ensureSupertypes(r *Resolver, sym sema.ClassSymbol) {
	d := sym.Data()
	if _, ok := d.Supertypes.Get(); ok {
		return
	}
	isAlias := d.Like.Tag == sema.LikeTypeAlias
	var types []sema.TypeId
	var diagnostics []Diagnostic
	var done bool
	g := goid()
	if !finalizing.guardedOn(g, sym, func() { types, diagnostics, done = finalize(r, sym, isAlias, g) }) || !done {
		return
	}
	if isAlias {
		// The expansion is published first: a reader that sees the supertypes of an alias also
		// sees its expansion (AliasExpansion reads the expansion after ensureSupertypes). A
		// goroutine that lost the race publishes the winner's expansion as the supertypes.
		won := d.AliasExpansion.Set(types[0])
		if !won {
			e, _ := d.AliasExpansion.Get()
			types = []sema.TypeId{e}
		}
		if d.Supertypes.Set(types) && won {
			r.Sink.ReportAll(diagnostics)
		}
		return
	}
	if d.Supertypes.Set(types) {
		r.Sink.ReportAll(diagnostics)
	}
}

// EnsureSupertypes is ensureSupertypes for callers outside the phase.
func EnsureSupertypes(r *Resolver, sym sema.ClassSymbol) { ensureSupertypes(r, sym) }

func finalize(r *Resolver, sym sema.ClassSymbol, isAlias bool, g uint64) ([]sema.TypeId, []Diagnostic, bool) {
	raw, ok := rawSupertypesOn(r, sym, g)
	if !ok {
		return nil, nil, false
	}
	session := sym.Data().Origin.Session
	file, _, _ := r.SourceClassDecl(sym)
	loopedFrom, looped := firstLoopedSupertype(r, sym)
	types := make([]sema.TypeId, 0, len(raw.Refs))
	var diagnostics []Diagnostic
	for i := range raw.Refs {
		x := &raw.Refs[i]
		if looped && i >= loopedFrom && !x.IsImplicitBuiltin {
			d := ConeDiag{Kind: ConeLoopInSupertype}
			if isAlias {
				d.Kind = ConeRecursiveTypealiasExpansion
			}
			if diag, ok := ConeDiagToDiagnostic(r, session, file.Id, x.Source, &d); ok {
				diagnostics = append(diagnostics, diag)
			}
			types = append(types, errorOther("loop in supertypes"))
			continue
		}
		diagnostics = append(diagnostics, x.Diagnostics...)
		t := x.Type
		if !x.IsImplicitBuiltin && x.Diagnostic.Kind == ConeNone && !x.Type.IsError() {
			t = r.FullyExpandedType(session, x.Type, func(a sema.ClassSymbol) (sema.TypeId, bool) { return finalAliasExpansion(r, a) })
		}
		types = append(types, t)
	}
	return types, diagnostics, true
}

// finalAliasExpansion is getResolvedExpandedType while applying supertypes: the published
// expansion, publishing it first for source aliases.
func finalAliasExpansion(r *Resolver, alias sema.ClassSymbol) (sema.TypeId, bool) {
	if t, ok := alias.Data().AliasExpansion.Get(); ok {
		return t, true
	}
	if _, _, ok := r.SourceClass(alias); !ok {
		return 0, false
	}
	ensureSupertypes(r, alias)
	if t, ok := alias.Data().AliasExpansion.Get(); ok {
		return t, true
	}
	if raw, ok := publishedRaw(r, alias); ok {
		return raw.Refs[0].Type, true
	}
	return 0, false
}

// ResolveSupertypesOfFile runs the SUPERTYPES phase for all class-likes of a file
// (FirSupertypeResolverTransformer).
func ResolveSupertypesOfFile(r *Resolver, session sema.SessionId, fileIdx uint32) {
	for _, s := range r.Session(session).Sources.FileSymbols[fileIdx].DeclSymbols {
		if s.Kind == DeclClass {
			ensureSupertypes(r, s.Class)
		}
	}
}

// unpublishedSupertypes are the raw supertypes of a source class whose publication is in
// progress on this goroutine (only reachable through loops of type aliases).
func unpublishedSupertypes(r *Resolver, sym sema.ClassSymbol) []sema.TypeId {
	raw, ok := publishedRaw(r, sym)
	if !ok {
		return nil
	}
	out := make([]sema.TypeId, len(raw.Refs))
	for i, x := range raw.Refs {
		out[i] = x.Type
	}
	return out
}
