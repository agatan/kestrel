package body

// Symbols of local declarations (FirLocalPropertySymbol, local FirNamedFunctionSymbol,
// FirValueParameterSymbol, FirAnonymousFunctionSymbol, local FirRegularClassSymbol,
// FirAnonymousObjectSymbol), created when body resolution visits the declaration, and the
// registry of local classes (their ClassIds are unique), via
// crates/kestrel_resolve/src/body/locals.rs.
//
// The header phases of local classes (runAllPhasesForLocalClassLikeDeclarations) are run here
// on demand: members are registered like SourceProvider does, supertypes and member signatures
// are resolved with the body's type resolver, statuses follow the declared modifiers.

import (
	"fmt"
	"sync"

	"github.com/agatan/kestrel/internal/goroutine"
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

func init() { resolver.IsResolvingLocalSupertypesHook = IsResolvingLocalSupertypes }

// LocalStatus is the status of a local declaration from its declared modifiers
// (FirStatusResolver.resolveStatus with isLocal = true); classKind is meaningful when hasKind.
func LocalStatus(m hir.Modifiers, isMemberOfLocalClass bool, classKind sema.ClassKind, hasKind bool) sema.Status {
	var st sema.Status
	switch {
	case m&hir.ModPrivate != 0:
		st.Visibility = sema.Private
	case m&hir.ModProtected != 0:
		st.Visibility = sema.Protected
	case m&hir.ModInternal != 0:
		st.Visibility = sema.Internal
	case isMemberOfLocalClass:
		st.Visibility = sema.Public
	default:
		st.Visibility = sema.LocalVisibility
	}
	switch {
	case m&hir.ModSealed != 0:
		st.Modality = sema.Sealed
	case m&hir.ModAbstract != 0:
		st.Modality = sema.Abstract
	case m&hir.ModOpen != 0:
		st.Modality = sema.Open
	case hasKind && classKind == sema.KindInterface:
		st.Modality = sema.Abstract
	default:
		st.Modality = sema.Final
	}
	for _, x := range [...]struct {
		bit  hir.Modifiers
		flag uint32
	}{
		{hir.ModOverride, sema.StatusOverride}, {hir.ModOperator, sema.StatusOperator}, {hir.ModInfix, sema.StatusInfix},
		{hir.ModInline, sema.StatusInline}, {hir.ModTailrec, sema.StatusTailrec}, {hir.ModExternal, sema.StatusExternal},
		{hir.ModConst, sema.StatusConst}, {hir.ModLateinit, sema.StatusLateinit}, {hir.ModInner, sema.StatusInner},
		{hir.ModCompanion, sema.StatusCompanion}, {hir.ModData, sema.StatusData}, {hir.ModSuspend, sema.StatusSuspend},
		{hir.ModFun, sema.StatusFunInterface}, {hir.ModValue, sema.StatusValueClass}, {hir.ModStatic, sema.StatusStatic},
	} {
		if m&x.bit != 0 {
			st.Flags |= x.flag
		}
	}
	return st
}

// localMemberDefaultModality is FirStatusResolver.resolveModality of a member of a local class
// without a modality modifier (false: the modality of LocalStatus).
func (b *Transformer) localMemberDefaultModality(d *hir.Decl, container sema.ClassSymbol) (sema.Modality, bool) {
	m := d.Modifiers
	switch d.Kind.(type) {
	case *hir.FunctionDecl, *hir.PropertyDecl:
	default:
		return 0, false
	}
	if m&hir.ModStatic != 0 || m&(hir.ModSealed|hir.ModAbstract|hir.ModOpen|hir.ModFinal) != 0 {
		return 0, false
	}
	inInterface := false
	if container != 0 {
		l := container.Data().Like
		inInterface = l.Tag == sema.LikeClass && l.Class == sema.KindInterface
	}
	if inInterface {
		if m&hir.ModPrivate != 0 {
			return sema.Final, true
		}
		hasBody := true
		switch k := d.Kind.(type) {
		case *hir.FunctionDecl:
			hasBody = k.Body != nil
		case *hir.PropertyDecl:
			accessorBody := func(a sema.DeclId) bool {
				if a == 0 {
					return false
				}
				x, ok := b.Arena.Decl(a).Kind.(*hir.AccessorDecl)
				return ok && x.Body != nil
			}
			hasBody = k.Initializer != nil || accessorBody(k.Getter) || accessorBody(k.Setter)
		}
		if hasBody {
			return sema.Open, true
		}
		return sema.Abstract, true
	}
	if m&hir.ModOverride != 0 {
		return sema.Open, true
	}
	return 0, false
}

func (b *Transformer) localOrigin(decl sema.DeclId) sema.Origin {
	if b.BodyId == 0 {
		panic("body: local declaration outside a body")
	}
	return sema.Origin{Kind: sema.OriginLocal, Session: b.Session, File: b.File.Id, Body: b.BodyId, Decl: decl}
}

// createLocalVariableSymbol creates (once) the symbol of a local variable, value parameter or
// anonymous function of the current arena.
func (b *Transformer) createLocalVariableSymbol(decl sema.DeclId, name sema.Name, kind sema.CallableKind) sema.CallableSymbol {
	if s := b.LocalSymbol(decl); s.Kind == LocalCallable {
		return s.Callable
	}
	d := b.Arena.Decl(decl)
	status := LocalStatus(d.Modifiers, false, 0, false)
	if p, ok := d.Kind.(*hir.PropertyDecl); ok && p.IsVar {
		status.Flags |= sema.StatusIsVar
	}
	sym := sema.AllocCallable(kind, sema.TopLevelCallableId(sema.FqRoot, name), b.localOrigin(decl), func(c *sema.CallableData) {
		c.DispatchClass = 0
		c.Status.Set(status)
		c.Annotations.Set(nil)
	})
	b.LocalSymbols[decl.Idx()] = callableLocal(sym)
	return sym
}

// createLocalVariableAccessorSymbols are the accessor and backing field symbols of a delegated
// local variable.
func (b *Transformer) createLocalVariableAccessorSymbols(decl sema.DeclId, sym sema.CallableSymbol) {
	d := b.Arena.Decl(decl)
	p, ok := d.Kind.(*hir.PropertyDecl)
	if !ok {
		return
	}
	status, ok := sym.Data().Status.Get()
	if !ok {
		panic("body: local variable status")
	}
	name := d.Name
	var accessors sema.PropertyAccessors
	for _, x := range [...]struct {
		decl   sema.DeclId
		prefix string
	}{{p.Getter, "get"}, {p.Setter, "set"}} {
		if x.decl == 0 {
			continue
		}
		an := sema.NewName("<" + x.prefix + "-" + name.String() + ">")
		s := sema.AllocCallable(sema.CallablePropertyAccessor, sema.TopLevelCallableId(sema.FqRoot, an), b.localOrigin(x.decl), func(c *sema.CallableData) {
			c.Status.Set(status)
			c.Annotations.Set(nil)
		})
		b.LocalSymbols[x.decl.Idx()] = callableLocal(s)
		if x.prefix == "get" {
			accessors.Getter = s
		} else {
			accessors.Setter = s
		}
	}
	if f := p.BackingField; f != 0 {
		s := sema.AllocCallable(sema.CallableField, sym.Data().Id, b.localOrigin(f), func(c *sema.CallableData) { c.Status.Set(status) })
		b.LocalSymbols[f.Idx()] = callableLocal(s)
		accessors.BackingField = s
	}
	sym.Data().Accessors.Set(accessors)
}

// createLocalTypeParameters creates the type parameter symbols of a local declaration (bounds
// are resolved by resolveLocalTypeParameterBounds).
func (b *Transformer) createLocalTypeParameters(params []sema.DeclId) []sema.TypeParamId {
	out := make([]sema.TypeParamId, len(params))
	for i, p := range params {
		if s := b.LocalSymbol(p); s.Kind == LocalTypeParameter {
			out[i] = s.TypeParam
			continue
		}
		decl := b.Arena.Decl(p)
		tp, ok := decl.Kind.(*hir.TypeParameterDecl)
		if !ok {
			panic(fmt.Sprintf("body: type parameter expected, got %T", decl.Kind))
		}
		id := sema.AllocTypeParam(decl.Name, tp.Variance, tp.IsReified)
		b.LocalSymbols[p.Idx()] = LocalSymbol{Kind: LocalTypeParameter, TypeParam: id}
		out[i] = id
	}
	return out
}

// resolveLocalTypeParameterBounds resolves the bounds of local type parameters (Any? when none
// is declared).
func (b *Transformer) resolveLocalTypeParameterBounds(params []sema.DeclId) {
	// Both rounds of resolveTypeParameterBounds: all declared bounds first, then the cycles
	// (fun <T : U, U : T> f() in a body) unbound, so that nothing walks a bound cycle.
	var ids []sema.TypeParamId
	var declared [][]sema.TypeId
	for _, p := range params {
		s := b.LocalSymbol(p)
		if s.Kind != LocalTypeParameter {
			continue
		}
		if _, ok := s.TypeParam.Data().Bounds.Get(); ok {
			continue
		}
		tp, ok := b.Arena.Decl(p).Kind.(*hir.TypeParameterDecl)
		if !ok {
			continue
		}
		var bounds []sema.TypeId
		for _, bt := range append([]sema.TypeRefId(nil), tp.Bounds...) {
			t, ok := b.ResolveTypeRefInBody(bt)
			if !ok {
				t = b.Builtin().NullableAny
			}
			bounds = append(bounds, t)
		}
		if len(bounds) == 0 {
			bounds = []sema.TypeId{b.Builtin().NullableAny}
		}
		ids = append(ids, s.TypeParam)
		declared = append(declared, bounds)
	}
	bounds, cyclic := resolver.UnboundCyclicTypeParameterBounds(ids, declared)
	for i, id := range ids {
		id.Data().Bounds.Set(bounds[i])
		if cyclic[i] {
			// The declared bounds, for the cyclic bounds checker (like the header phase's
			// CyclicTypeParameterBounds).
			b.Phase.localCyclicBounds.Store(id, declared[i])
		}
	}
}

// createLocalFunctionSymbol creates the symbol of a local function, property or constructor
// (a member of a local class when isMember; dispatchClass 0: none).
func (b *Transformer) createLocalFunctionSymbol(decl sema.DeclId, dispatchClass sema.ClassId, isMember bool) sema.CallableSymbol {
	if s := b.LocalSymbol(decl); s.Kind == LocalCallable {
		return s.Callable
	}
	d := b.Arena.Decl(decl)
	var kind sema.CallableKind
	var tps []sema.DeclId
	switch k := d.Kind.(type) {
	case *hir.FunctionDecl:
		kind, tps = sema.CallableFunction, k.TypeParameters
	case *hir.PropertyDecl:
		kind, tps = sema.CallableProperty, k.TypeParameters
	case *hir.ConstructorDecl:
		kind = sema.CallableConstructor
	default:
		panic(fmt.Sprintf("body: not a local callable: %T", d.Kind))
	}
	name, modifiers := d.Name, d.Modifiers
	id := sema.TopLevelCallableId(b.File.Package, name)
	if dispatchClass != 0 {
		id = sema.CallableId{Package: dispatchClass.Package(), Class: dispatchClass, Name: name}
	}
	typeParameters := b.createLocalTypeParameters(append([]sema.DeclId(nil), tps...))
	d = b.Arena.Decl(decl)
	status := LocalStatus(modifiers, isMember, 0, false)
	var container sema.ClassSymbol
	if isMember && dispatchClass != 0 {
		container, _ = LookupLocalClass(dispatchClass)
	}
	if m, ok := b.localMemberDefaultModality(d, container); ok {
		status.Modality = m
	}
	p, isProperty := d.Kind.(*hir.PropertyDecl)
	if isProperty && p.IsVar {
		status.Flags |= sema.StatusIsVar
	}
	// An overriding member function gets its status with the member headers
	// (resolveLocalOverrideStatus): operator and infix come from the members it overrides.
	statusFromOverridden := isMember && kind == sema.CallableFunction && modifiers&hir.ModOverride != 0 &&
		!(modifiers&hir.ModOperator != 0 && modifiers&hir.ModInfix != 0)
	sym := sema.AllocCallable(kind, id, b.localOrigin(decl), func(c *sema.CallableData) {
		c.DispatchClass = dispatchClass
		c.TypeParameters = typeParameters
		if !statusFromOverridden {
			c.Status.Set(status)
		}
		c.Annotations.Set(nil)
	})
	for _, tp := range typeParameters {
		tp.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: sym})
	}
	if statusFromOverridden {
		memberscope.RegisterLocalRawStatus(sym, memberscope.RawStatus{Visibility: status.Visibility, HasVisibility: true, Modality: status.Modality, HasModality: true})
	}
	if isProperty {
		var accessors sema.PropertyAccessors
		for _, x := range [...]struct {
			decl   sema.DeclId
			prefix string
		}{{p.Getter, "get"}, {p.Setter, "set"}} {
			if x.decl == 0 {
				continue
			}
			aid := id
			aid.Name = sema.NewName("<" + x.prefix + "-" + name.String() + ">")
			s := sema.AllocCallable(sema.CallablePropertyAccessor, aid, b.localOrigin(x.decl), func(c *sema.CallableData) { c.Status.Set(status) })
			b.LocalSymbols[x.decl.Idx()] = callableLocal(s)
			if x.prefix == "get" {
				accessors.Getter = s
			} else {
				accessors.Setter = s
			}
		}
		if f := p.BackingField; f != 0 {
			field := b.Arena.Decl(f)
			bf, ok := field.Kind.(*hir.BackingFieldDecl)
			explicit := ok && !bf.IsDefault
			fieldStatus := status
			if explicit {
				// An explicit field has its own (private by default) status.
				fieldStatus = LocalStatus(field.Modifiers, isMember, 0, false)
			}
			s := sema.AllocCallable(sema.CallableField, id, b.localOrigin(f), func(c *sema.CallableData) { c.Status.Set(fieldStatus) })
			if explicit {
				memberscope.RegisterLocalExplicitBackingField(s)
			}
			b.LocalSymbols[f.Idx()] = callableLocal(s)
			accessors.BackingField = s
		}
		sym.Data().Accessors.Set(accessors)
	}
	b.LocalSymbols[decl.Idx()] = callableLocal(sym)
	return sym
}

var localClasses sync.Map // sema.ClassId -> sema.ClassSymbol

// LookupLocalClass is the symbol of a local class id (ConeClassLookupTagWithFixedSymbol.toSymbol).
func LookupLocalClass(id sema.ClassId) (sema.ClassSymbol, bool) {
	v, ok := localClasses.Load(id)
	if !ok {
		return 0, false
	}
	return v.(sema.ClassSymbol), true
}

// createLocalClassSymbol creates the symbol of a local class or anonymous object and the
// symbols of its members (runAllPhasesForLocalClassLikeDeclarations: registration part; outer
// 0: not nested).
func (b *Transformer) createLocalClassSymbol(decl sema.DeclId, outer sema.ClassId) sema.ClassSymbol {
	if s := b.LocalSymbol(decl); s.Kind == LocalClass {
		return s.Class
	}
	d := b.Arena.Decl(decl)
	c, ok := d.Kind.(*hir.ClassDecl)
	if !ok {
		panic(fmt.Sprintf("body: not a local class: %T", d.Kind))
	}
	like := sema.ClassLikeKind{Tag: sema.LikeClass, Class: c.ClassKind}
	if c.IsAnonymousObject {
		like = sema.ClassLikeKind{Tag: sema.LikeAnonymousObject}
	}
	name := d.Name
	var classId sema.ClassId
	if outer != 0 {
		classId = outer.Nested(name)
	} else {
		n := name
		if n.String() == "" {
			n = sema.NewName("<anonymous>")
		}
		classId = sema.NewLocalUniqueClassId(b.File.Package, sema.FqRoot.Child(n))
	}
	// FIR: own type parameters followed by the FirOuterClassTypeParameterRefs of the enclosing
	// functions and classes (appendOuterTypeParameters).
	ownTypeParameters := b.createLocalTypeParameters(append([]sema.DeclId(nil), c.TypeParameters...))
	typeParameters := append([]sema.TypeParamId(nil), ownTypeParameters...)
	for _, r := range append([]hir.DeclRef(nil), c.OuterTypeParameters...) {
		var p sema.TypeParamId
		if !r.IsFile {
			p = b.createLocalTypeParameters([]sema.DeclId{r.Id})[0]
		} else {
			s := b.FileDeclSymbol(r.Id)
			if s.Kind != resolver.DeclTypeParameter {
				panic(fmt.Sprintf("body: outer type parameter %v resolved to %+v", r.Id, s))
			}
			p = s.Param
		}
		dup := false
		for _, x := range typeParameters {
			if x == p {
				dup = true
				break
			}
		}
		if !dup {
			typeParameters = append(typeParameters, p)
		}
	}
	d = b.Arena.Decl(decl)
	c = d.Kind.(*hir.ClassDecl)
	status := LocalStatus(d.Modifiers, outer != 0, c.ClassKind, true)
	if outer == 0 {
		status.Visibility = sema.LocalVisibility
	}
	var companion sema.Name
	if c.Companion != 0 {
		companion = b.Arena.Decl(c.Companion).Name
	}
	sym := sema.AllocClass(classId, b.localOrigin(decl), like, typeParameters, func(x *sema.ClassData) {
		x.Status.Set(status)
		x.Annotations.Set(nil)
		x.Companion = companion
	})
	for _, p := range ownTypeParameters {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerClass, Class: sym})
	}
	b.LocalSymbols[decl.Idx()] = classLocal(sym)
	localClasses.LoadOrStore(classId, sym)
	resolver.RegisterLocalClass(classId, sym)
	b.LocalClassesByHirId[c.ClassId] = append(b.LocalClassesByHirId[c.ClassId], sym)
	indices := make([]uint32, len(c.DelegateFields))
	for i, f := range c.DelegateFields {
		indices[i] = f.Index
	}
	memberscope.RegisterLocalClassDelegateFields(sym, indices)
	members := &sema.ClassMembers{Callables: map[sema.Name][]sema.CallableSymbol{}, Classifiers: map[sema.Name]sema.ClassId{}}
	for _, m := range append([]sema.DeclId(nil), c.Declarations...) {
		md := b.Arena.Decl(m)
		switch md.Kind.(type) {
		case *hir.ClassDecl:
			n := b.createLocalClassSymbol(m, classId)
			members.Classifiers[b.Arena.Decl(m).Name] = n.ClassId()
		case *hir.ConstructorDecl:
			members.Constructors = append(members.Constructors, b.createLocalFunctionSymbol(m, classId, true))
		case *hir.FunctionDecl, *hir.PropertyDecl:
			n := md.Name
			members.Callables[n] = append(members.Callables[n], b.createLocalFunctionSymbol(m, classId, true))
		case *hir.EnumEntryDecl:
			n, mods := md.Name, md.Modifiers
			s := sema.AllocCallable(sema.CallableEnumEntry, sema.CallableId{Package: classId.Package(), Class: classId, Name: n}, b.localOrigin(m), func(x *sema.CallableData) {
				x.Status.Set(LocalStatus(mods, true, 0, false))
				x.DispatchClass = classId
			})
			b.LocalSymbols[m.Idx()] = callableLocal(s)
			members.EnumEntries = append(members.EnumEntries, s)
			members.Callables[n] = append(members.Callables[n], s)
		}
	}
	sym.Data().Members.Set(members)
	return sym
}

// resolveLocalClassSupertypes resolves the supertypes of a local class
// (FirSupertypeResolverTransformer for local classes): declared supertype refs, Any when none.
func (b *Transformer) resolveLocalClassSupertypes(decl sema.DeclId) {
	s := b.LocalSymbol(decl)
	if s.Kind != LocalClass {
		return
	}
	sym := s.Class
	if _, ok := sym.Data().Supertypes.Get(); ok {
		return
	}
	c, ok := b.Arena.Decl(decl).Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	superTypeRefs := append([]sema.TypeRefId(nil), c.SuperTypes...)
	typeParameterDecls := append([]sema.DeclId(nil), c.TypeParameters...)
	// The class's type parameters are in scope of their bounds and of the supertypes.
	tps := append([]sema.TypeParamId(nil), sym.Data().TypeParameters...)
	var supertypes []sema.TypeId
	enterResolvingLocalSupertypes(sym, func() {
		deferred := b.DeferTypeAnnotations
		b.DeferTypeAnnotations = true
		b.WithTypeParametersOf(tps, func() {
			b.resolveLocalTypeParameterBounds(typeParameterDecls)
			for _, t := range superTypeRefs {
				if rt, ok := b.ResolveTypeRefInBody(t); ok {
					supertypes = append(supertypes, b.FullyExpandedType(rt))
				} else {
					supertypes = append(supertypes, b.Builtin().Any)
				}
			}
		})
		b.DeferTypeAnnotations = deferred
		// breakLoopFor: a local class is in scope in its own supertype list (class A : A()); the
		// refs of a class on a loop become loop errors.
		var visited []sema.ClassSymbol
		reaches := false
		for _, t := range supertypes {
			if b.supertypeReaches(t, sym, &visited) {
				reaches = true
				break
			}
		}
		if takeLooped(sym) || reaches {
			for i, t := range superTypeRefs {
				source := b.Arena.TypeRef(t).Source
				if source.IsReal() {
					if d, ok := resolver.ConeDiagToDiagnostic(b.R, b.Session, b.File.Id, source, &resolver.ConeDiag{Kind: resolver.ConeLoopInSupertype}); ok {
						b.Diagnostics = append(b.Diagnostics, d)
					}
				}
				supertypes[i] = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "loop in supertypes"})
			}
		}
	})
	if len(supertypes) == 0 {
		supertypes = append(supertypes, b.Builtin().Any)
	}
	sym.Data().Supertypes.Set(supertypes)
	sym.Data().SealedInheritors.Set(nil)
}

// supertypeReaches: target is t's class or one of its superclasses, superinterfaces or (for
// local nested classes) containing classes (breakLoopFor). A local class of this body whose
// supertypes are not resolved yet is resolved first; one whose resolution is in progress on
// this goroutine was reached from its own supertypes: a loop.
func (b *Transformer) supertypeReaches(t sema.TypeId, target sema.ClassSymbol, visited *[]sema.ClassSymbol) bool {
	id := t.ClassId()
	if id == 0 {
		return false
	}
	class, ok := b.R.ClassLike(b.Session, id)
	if !ok {
		return false
	}
	return b.classReaches(class, target, visited)
}

func (b *Transformer) classReaches(class, target sema.ClassSymbol, visited *[]sema.ClassSymbol) bool {
	if class == target {
		return true
	}
	for _, v := range *visited {
		if v == class {
			return false
		}
	}
	if class.Data().Like.Tag != sema.LikeClass {
		return false
	}
	*visited = append(*visited, class)
	o := class.Data().Origin
	isLocal := o.Kind == sema.OriginLocal
	if _, done := class.Data().Supertypes.Get(); isLocal && !done {
		if IsResolvingLocalSupertypes(class) {
			markLoopFrom(class)
			return true
		}
		if o.File == b.File.Id && o.Body == b.BodyId {
			if s := b.LocalSymbol(o.Decl); s.Kind == LocalClass && s.Class == class {
				b.resolveLocalClassSupertypes(o.Decl)
			}
		}
	}
	if isLocal {
		if outerId, ok := class.ClassId().Outer(); ok {
			if outer, ok := b.R.ClassLike(b.Session, outerId); ok && b.classReaches(outer, target, visited) {
				return true
			}
		}
	}
	for _, st := range b.R.Supertypes(class) {
		if b.supertypeReaches(b.FullyExpandedType(st), target, visited) {
			return true
		}
	}
	return false
}

// localSupertypeState are the goroutine-local stacks of the Rust port's thread locals: the
// local classes whose supertypes a goroutine is resolving, and those found on a loop.
var localSupertypeState struct {
	mu        sync.Mutex
	resolving map[uint64][]sema.ClassSymbol
	looped    map[uint64][]sema.ClassSymbol
}

func enterResolvingLocalSupertypes(sym sema.ClassSymbol, f func()) {
	g := goroutine.Key()
	s := &localSupertypeState
	s.mu.Lock()
	if s.resolving == nil {
		s.resolving, s.looped = map[uint64][]sema.ClassSymbol{}, map[uint64][]sema.ClassSymbol{}
	}
	s.resolving[g] = append(s.resolving[g], sym)
	s.mu.Unlock()
	defer func() {
		s.mu.Lock()
		st := s.resolving[g]
		if len(st) == 0 || st[len(st)-1] != sym {
			s.mu.Unlock()
			panic("body: unbalanced local supertype resolution")
		}
		if st = st[:len(st)-1]; len(st) == 0 {
			delete(s.resolving, g)
		} else {
			s.resolving[g] = st
		}
		s.mu.Unlock()
	}()
	f()
}

// markLoopFrom: sym, whose supertypes are being resolved on this goroutine, was reached again:
// it and every class resolved on demand since (the path of breakLoopFor) are on a loop.
func markLoopFrom(sym sema.ClassSymbol) {
	g := goroutine.Key()
	s := &localSupertypeState
	s.mu.Lock()
	defer s.mu.Unlock()
	st := s.resolving[g]
	for i, c := range st {
		if c == sym {
			s.looped[g] = append(s.looped[g], st[i:]...)
			return
		}
	}
	panic("body: a class being resolved")
}

// takeLooped reports whether sym was marked by markLoopFrom (and clears the mark).
func takeLooped(sym sema.ClassSymbol) bool {
	g := goroutine.Key()
	s := &localSupertypeState
	s.mu.Lock()
	defer s.mu.Unlock()
	l := s.looped[g]
	out := l[:0]
	for _, c := range l {
		if c != sym {
			out = append(out, c)
		}
	}
	found := len(out) != len(l)
	if len(out) == 0 {
		delete(s.looped, g)
	} else {
		s.looped[g] = out
	}
	return found
}

// IsResolvingLocalSupertypes: the supertypes of sym are being resolved on this goroutine.
func IsResolvingLocalSupertypes(sym sema.ClassSymbol) bool {
	g := goroutine.Key()
	s := &localSupertypeState
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, c := range s.resolving[g] {
		if c == sym {
			return true
		}
	}
	return false
}
