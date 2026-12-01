package body

// Implicit types: ReturnTypeCalculatorWithJump and ImplicitBodyResolveComputationSession. Port of
// FirImplicitBodyResolve.kt, DeclarationApproximationUtils.kt, bareTypes.kt (subset) and
// extractLambdaInfoFromFunctionType of FirCallCompleterUtils.kt of kotlinc 2.4.21 (Kotlin
// project, Apache License 2.0), via crates/ktrs_resolve/src/body/implicit.rs.
//
// The computation status Computing is per goroutine; Computed is the published
// CallableData.ReturnType.

import (
	"fmt"
	"sync"

	"github.com/agatan/ktrs/go/internal/goroutine"
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// implicitState is the state of implicit type computations of a Phase
// (ImplicitBodyResolveComputationSession). The status Computing is per goroutine (a set only its
// goroutine reads and writes, so no lock is held across it); declarations resolved on demand are
// in flight until published, and a goroutine asking for one that another resolves waits for it
// rather than resolving it again, unless the wait would close a cycle of waiting goroutines.
type implicitState struct {
	// computing: goroutine key -> map[sema.CallableSymbol]struct{} (owned by that goroutine).
	computing sync.Map
	mu        sync.Mutex
	inFlight  map[designated]*inFlight
	// waitsFor: goroutine -> the goroutine whose resolution it waits for.
	waitsFor map[uint64]uint64
}

// designated is a declaration resolved along its designation: the member owning a symbol.
type designated struct {
	file sema.FileId
	decl sema.DeclId
}

type inFlight struct {
	owner uint64
	done  chan struct{}
}

func (s *implicitState) set(g uint64) map[sema.CallableSymbol]struct{} {
	if v, ok := s.computing.Load(g); ok {
		return v.(map[sema.CallableSymbol]struct{})
	}
	m := map[sema.CallableSymbol]struct{}{}
	s.computing.Store(g, m)
	return m
}

// withComputing runs f with symbol marked Computing on this goroutine.
func (p *Phase) withComputing(symbol sema.CallableSymbol, f func()) {
	g := goroutine.Key()
	set := p.implicit.set(g)
	if _, already := set[symbol]; !already {
		set[symbol] = struct{}{}
		defer func() {
			delete(set, symbol)
			if len(set) == 0 {
				p.implicit.computing.Delete(g)
			}
		}()
	}
	f()
}

func (p *Phase) isComputing(symbol sema.CallableSymbol) bool {
	v, ok := p.implicit.computing.Load(goroutine.Key())
	if !ok {
		return false
	}
	_, ok = v.(map[sema.CallableSymbol]struct{})[symbol]
	return ok
}

// resolveOnce resolves d with resolve unless another goroutine does: then it waits for that one,
// or resolves d too when waiting would deadlock (the first publication wins).
func (p *Phase) resolveOnce(d designated, resolve func()) {
	g := goroutine.Key()
	s := &p.implicit
	s.mu.Lock()
	if s.inFlight == nil {
		s.inFlight, s.waitsFor = map[designated]*inFlight{}, map[uint64]uint64{}
	}
	if f, ok := s.inFlight[d]; ok && f.owner != g {
		cycle := false
		for o, seen := f.owner, 0; ; seen++ {
			if o == g {
				cycle = true
				break
			}
			next, waits := s.waitsFor[o]
			if !waits || seen > len(s.waitsFor) {
				break
			}
			o = next
		}
		if !cycle {
			s.waitsFor[g] = f.owner
			s.mu.Unlock()
			<-f.done
			s.mu.Lock()
			delete(s.waitsFor, g)
			s.mu.Unlock()
			return
		}
		s.mu.Unlock()
		resolve()
		return
	}
	if _, ok := s.inFlight[d]; ok {
		// Re-entered on the owning goroutine.
		s.mu.Unlock()
		resolve()
		return
	}
	f := &inFlight{owner: g, done: make(chan struct{})}
	s.inFlight[d] = f
	s.mu.Unlock()
	defer func() {
		s.mu.Lock()
		delete(s.inFlight, d)
		s.mu.Unlock()
		close(f.done)
	}()
	resolve()
}

// RecursionErrorType is recursionInImplicitTypeRef.
func RecursionErrorType() sema.TypeId {
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrRecursionInImplicitTypes})
}

// ReturnType is ReturnTypeCalculatorWithJump.tryCalculateReturnType(declaration) for any symbol,
// from any goroutine: the published type, a deferred copy type, or the result of resolving the
// declaration along its designation.
func ReturnType(p *Phase, symbol sema.CallableSymbol) sema.TypeId {
	d := symbol.Data()
	if t, ok := d.ReturnType.Get(); ok {
		return t
	}
	if d.Kind == sema.CallableSyntheticProperty {
		if a, ok := d.Accessors.Get(); ok && a.Getter != 0 {
			return ReturnType(p, a.Getter)
		}
	}
	o := d.Origin
	if memberscope.IsFromSupertypes(symbol) || memberscope.IsDelegated(symbol) || memberscope.HasDeferredReturnType(symbol) {
		session, _ := o.HasSession()
		if t, ok := memberscope.CalculateDeferredForceLazyResolution.ComputeReturnType(p.ScopeSession(session).Env, symbol); ok {
			return t
		}
	}
	switch o.Kind {
	case sema.OriginSource:
		if p.isComputing(symbol) {
			return RecursionErrorType()
		}
		ResolveDesignated(p, o.Session, o.File, o.Decl)
		if t, ok := d.ReturnType.Get(); ok {
			return t
		}
		return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Cannot calculate return type of " + symbol.Name().String()})
	case sema.OriginLocal:
		if p.isComputing(symbol) {
			return RecursionErrorType()
		}
		return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Local declaration " + symbol.Name().String() + " is not resolved yet"})
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "No return type for " + symbol.Name().String()})
}

// ResolveDesignated is resolveDeclaration: resolves a non-local declaration (or the property
// owning an accessor, backing field or parameter) with a fresh transformer along the
// designation file -> outer classes -> declaration.
func ResolveDesignated(p *Phase, session sema.SessionId, file sema.FileId, decl sema.DeclId) {
	s, fileIdx := p.R.FileLoc(file)
	if s != session {
		panic(fmt.Sprintf("body: file %v belongs to session %v, not %v", file, s, session))
	}
	rs := p.R.Session(session)
	h := rs.File(fileIdx)
	// Accessors, backing fields and parameters are resolved with their owner.
	target := ownerMember(h, rs.Parent, fileIdx, decl)
	var path []sema.DeclId
	for cur := rs.Parent(fileIdx, target); cur != 0; cur = rs.Parent(fileIdx, cur) {
		path = append(path, cur)
	}
	for i, j := 0, len(path)-1; i < j; i, j = i+1, j-1 {
		path[i], path[j] = path[j], path[i]
	}
	p.resolveOnce(designated{file, target}, func() {
		t := NewTransformer(p, session, fileIdx, true)
		t.enterFile()
		t.ResolveAlongDesignation(path, target)
		t.DFA.GraphBuilder.Release()
	})
}

// ownerMember is the member declaration that owns decl (a property for its accessors, backing
// field and accessor parameters; a function for its parameters).
func ownerMember(h *hir.File, parent func(uint32, sema.DeclId) sema.DeclId, fileIdx uint32, decl sema.DeclId) sema.DeclId {
	if parent(fileIdx, decl) != 0 {
		return decl
	}
	for _, d := range h.Declarations {
		if d == decl {
			return decl
		}
	}
	contains := func(xs []sema.DeclId) bool {
		for _, x := range xs {
			if x == decl {
				return true
			}
		}
		return false
	}
	findIn := func(members []sema.DeclId) (sema.DeclId, bool) {
		for _, m := range members {
			switch k := h.Arena.Decl(m).Kind.(type) {
			case *hir.PropertyDecl:
				if k.Getter == decl || k.Setter == decl || k.BackingField == decl || contains(k.ContextParameters) {
					return m, true
				}
			case *hir.FunctionDecl:
				if contains(k.ValueParameters) || contains(k.ContextParameters) {
					return m, true
				}
			case *hir.ConstructorDecl:
				if contains(k.ValueParameters) {
					return m, true
				}
			}
		}
		return 0, false
	}
	if m, ok := findIn(h.Declarations); ok {
		return m
	}
	for i := range h.Arena.Decls {
		if c, ok := h.Arena.Decls[i].Kind.(*hir.ClassDecl); ok {
			if m, ok := findIn(c.Declarations); ok {
				return m
			}
		}
	}
	return decl
}

// ReturnTypeOf is returnTypeCalculator.tryCalculateReturnType(symbol).
func (b *Transformer) ReturnTypeOf(symbol sema.CallableSymbol) sema.TypeId {
	if t, ok := b.contractPhaseReturnType(symbol); ok {
		return t
	}
	if t, ok := symbol.Data().ReturnType.Get(); ok {
		return t
	}
	b.jumpToLocalClassMember(symbol)
	return ReturnType(b.Phase, symbol)
}

// ResolveAlongDesignation resolves the classes of path (outermost first) and then target in the
// innermost one.
func (b *Transformer) ResolveAlongDesignation(path []sema.DeclId, target sema.DeclId) {
	if len(path) == 0 {
		b.transformDeclaration(hir.FileRef(target))
		return
	}
	class, rest := path[0], path[1:]
	sym := b.FileClass(class)
	label := b.File.Arena.Decl(class).Name
	// forRegularClassBody: members see the primary constructor parameters.
	r := hir.FileRef(class)
	c := b.Decl(r).Kind.(*hir.ClassDecl)
	pure, all := b.primaryConstructorParameterScopes(r, c.Declarations)
	key := b.dkeyIn(0, class)
	b.WithContainingClass(sym, func() {
		b.WithSwitchedTowerDataModeForStaticNestedClass(sym, func() {
			b.WithScopesForClass(sym, label, pure, all, func() {
				b.WithContainer(Container{Kind: ContainerClass, Class: sym, Decl: key}, func() {
					b.ResolveAlongDesignation(rest, target)
				})
			})
		})
	})
}

// ------------------------------------------------------------------ local classes

// localClassBodyContext is the context of a local class body (outerTowerDataContexts and the
// designation through the enclosing local classes of ReturnTypeCalculatorWithJump), saved when
// the class body is entered: a member resolved on demand is transformed in it.
type localClassBodyContext struct {
	regular                     RegularTowerDataContexts
	containers                  []Container
	containingClassDeclarations []sema.ClassSymbol
	typeParameterScopes         [][]sema.TypeParamId
	containingDeclarations      []calls.ContainingDeclaration
	publicApiInlineFunction     sema.CallableSymbol
	isInsideAssignmentRhs       bool
	isInsideAnnotationContext   bool
}

// LocalClassMember is an entry of designationMapForLocalClasses: a member declaration of a
// local class whose body is being transformed.
type LocalClassMember struct {
	body   sema.BodyId
	member sema.DeclId
	class  *localClassBodyContext
}

// enterLocalClassBody makes the functions and properties of the local class whose body is the
// current context resolvable on demand; returns the registered keys for exitLocalClassBody.
func (b *Transformer) enterLocalClassBody(members []sema.DeclId) []sema.DeclId {
	class := &localClassBodyContext{
		regular:                     b.Ctx.Regular,
		containers:                  append([]Container(nil), b.Ctx.Containers...),
		containingClassDeclarations: append([]sema.ClassSymbol(nil), b.Ctx.ContainingClassDeclarations...),
		typeParameterScopes:         append([][]sema.TypeParamId(nil), b.Ctx.TypeParameterScopes...),
		containingDeclarations:      append([]calls.ContainingDeclaration(nil), b.Calls.ContainingDeclarations...),
		publicApiInlineFunction:     b.Ctx.PublicApiInlineFunction,
		isInsideAssignmentRhs:       b.Ctx.IsInsideAssignmentRhs,
		isInsideAnnotationContext:   b.Ctx.IsInsideAnnotationContext,
	}
	type pair struct{ key, member sema.DeclId }
	var keys []pair
	for _, m := range members {
		switch k := b.Arena.Decl(m).Kind.(type) {
		case *hir.FunctionDecl:
			keys = append(keys, pair{m, m})
		case *hir.PropertyDecl:
			// Accessors are resolved with their property.
			for _, d := range []sema.DeclId{m, k.Getter, k.Setter} {
				if d != 0 {
					keys = append(keys, pair{d, m})
				}
			}
		}
	}
	out := make([]sema.DeclId, len(keys))
	for i, k := range keys {
		b.LocalClassMembers[k.key] = &LocalClassMember{body: b.BodyId, member: k.member, class: class}
		out[i] = k.key
	}
	return out
}

// exitLocalClassBody: the class body of enterLocalClassBody is complete.
func (b *Transformer) exitLocalClassBody(keys []sema.DeclId) {
	for _, k := range keys {
		delete(b.LocalClassMembers, k)
	}
}

// isJumpedLocalMember: the class body loop must skip member m (transformed by a jump).
func (b *Transformer) isJumpedLocalMember(m sema.DeclId) bool {
	_, ok := b.JumpedLocalMembers[declInBody{b.BodyId, m}]
	return ok
}

// jumpToLocalClassMember is ReturnTypeCalculatorWithJump.resolveDeclaration for a member of a
// local class whose body is being transformed: the member is transformed now, in the context of
// its class body, unless its type is known or being computed. The member is transformed
// completely once and skipped by its class body.
func (b *Transformer) jumpToLocalClassMember(symbol sema.CallableSymbol) {
	b.jumpToLocalClassMemberOwning(symbol, symbol)
}

// jumpToLocalClassMemberOwning is jumpToLocalClassMember for symbol declared by the local class
// member member (an explicit backing field is resolved with its property).
func (b *Transformer) jumpToLocalClassMemberOwning(symbol, member sema.CallableSymbol) {
	if _, ok := symbol.Data().ReturnType.Get(); ok || b.Phase.isComputing(symbol) {
		return
	}
	o := member.Data().Origin
	if o.Kind != sema.OriginLocal || b.BodyId != o.Body {
		return
	}
	entry := b.LocalClassMembers[o.Decl]
	if entry == nil || entry.body != b.BodyId {
		return
	}
	m, class := entry.member, entry.class
	if s := b.LocalSymbol(m); s.Kind == LocalCallable && b.Phase.isComputing(s.Callable) {
		return
	}
	key := declInBody{b.BodyId, m}
	if _, ok := b.JumpedLocalMembers[key]; ok {
		return
	}
	b.JumpedLocalMembers[key] = struct{}{}
	saved := *class
	b.swapLocalClassBodyContext(&saved)
	safeCall := b.ContainingSafeCallExpression
	b.ContainingSafeCallExpression = 0
	contract := b.InsideContractDescription
	b.InsideContractDescription = false
	deferGetter := b.DeferGetterReturnType
	b.DeferGetterReturnType = false
	implicitTypeOnly := b.ImplicitTypeOnly
	b.ImplicitTypeOnly = false
	b.transformDeclaration(hir.LocalRef(m))
	b.ImplicitTypeOnly = implicitTypeOnly
	b.DeferGetterReturnType = deferGetter
	b.InsideContractDescription = contract
	b.ContainingSafeCallExpression = safeCall
	b.swapLocalClassBodyContext(&saved)
}

func (b *Transformer) swapLocalClassBodyContext(c *localClassBodyContext) {
	b.Ctx.Regular, c.regular = c.regular, b.Ctx.Regular
	b.Ctx.Containers, c.containers = c.containers, b.Ctx.Containers
	b.Ctx.ContainingClassDeclarations, c.containingClassDeclarations = c.containingClassDeclarations, b.Ctx.ContainingClassDeclarations
	b.Ctx.TypeParameterScopes, c.typeParameterScopes = c.typeParameterScopes, b.Ctx.TypeParameterScopes
	b.Calls.ContainingDeclarations, c.containingDeclarations = c.containingDeclarations, b.Calls.ContainingDeclarations
	b.Ctx.PublicApiInlineFunction, c.publicApiInlineFunction = c.publicApiInlineFunction, b.Ctx.PublicApiInlineFunction
	b.Ctx.IsInsideAssignmentRhs, c.isInsideAssignmentRhs = c.isInsideAssignmentRhs, b.Ctx.IsInsideAssignmentRhs
	b.Ctx.IsInsideAnnotationContext, c.isInsideAnnotationContext = c.isInsideAnnotationContext, b.Ctx.IsInsideAnnotationContext
}

// ------------------------------------------------------------------ approximation

// ApproximateToSuperTypeIntermediate is approximateToSuperType(t,
// IntermediateApproximationToSupertypeAfterCompletionInK2).
func (b *Transformer) ApproximateToSuperTypeIntermediate(t sema.TypeId) (sema.TypeId, bool) {
	return b.CallSession.Approximator.ApproximateToSuperType(t, ts.Conf{Kind: ts.ConfIntermediateApproximationToSupertypeAfterCompletionInK2})
}

// ApproximateToSubTypeFinal is approximateToSubType(t, FinalApproximationAfterResolutionAndInference).
func (b *Transformer) ApproximateToSubTypeFinal(t sema.TypeId) (sema.TypeId, bool) {
	return b.CallSession.Approximator.ApproximateToSubType(t, ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference})
}

// ApproximateToSuperTypeFinalForExhaustiveness is approximateToSuperType(t,
// FinalApproximationAfterResolutionAndInference) (exhaustiveness).
func (b *Transformer) ApproximateToSuperTypeFinalForExhaustiveness(t sema.TypeId) sema.TypeId {
	if a, ok := b.CallSession.Approximator.ApproximateToSuperType(t, ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference}); ok {
		return a
	}
	return t
}

// shouldApproximateLocalTypesOfNonLocalDeclaration is shouldApproximateLocalTypesOfNonLocalDeclaration.
func shouldApproximateLocalTypesOfNonLocalDeclaration(v sema.Visibility, hasVisibility, isInlineFunction bool) bool {
	if !hasVisibility {
		return false
	}
	switch v {
	case sema.Public, sema.Protected, sema.Internal:
		return true
	case sema.Private:
		return isInlineFunction
	}
	return false
}

// ApproximateDeclarationType is ConeKotlinType.approximateDeclarationType of the type of
// declaration (visibilityForApproximation).
func (b *Transformer) ApproximateDeclarationType(declaration sema.CallableSymbol, t sema.TypeId, isLocal bool) sema.TypeId {
	visibility, hasVisibility, isInline := b.visibilityForApproximation(declaration)
	var conf ts.Conf
	switch {
	case isLocal:
		conf = ts.Conf{Kind: ts.ConfLocalDeclaration}
	case shouldApproximateLocalTypesOfNonLocalDeclaration(visibility, hasVisibility, isInline):
		if b.Supports(ts.ApproximateLocalTypesInPublicDeclarations) {
			conf = ts.ApproximateLocalAndAnonymousTypes
		} else {
			conf = ts.ApproximateAnonymousTypes
		}
	default:
		conf = ts.SaveAnonymousTypes
	}
	approximated, ok := b.CallSession.Approximator.ApproximateToSuperType(t, conf)
	if !ok {
		approximated = t
	}
	// withoutEnhancedNullability
	if a := approximated.Attrs(); a != nil && a.Flags&sema.AttrEnhancedNullability != 0 {
		c := *a
		c.Flags &^= sema.AttrEnhancedNullability
		return approximated.WithAttrs(&c)
	}
	return approximated
}

// visibilityForApproximation is FirDeclaration.visibilityForApproximation(container) of
// declaration (its container is the innermost container other than the declaration itself) and
// whether it is an inline function.
func (b *Transformer) visibilityForApproximation(declaration sema.CallableSymbol) (sema.Visibility, bool, bool) {
	status, hasStatus := declaration.Data().Status.Get()
	isInline := hasStatus && status.Has(sema.StatusInline)
	var container *Container
	for i := len(b.Ctx.Containers) - 1; i >= 0; i-- {
		c := &b.Ctx.Containers[i]
		if c.Kind == ContainerCallable && c.Callable == declaration {
			continue
		}
		container = c
		break
	}
	containerVisibility, hasContainerVisibility := sema.Public, true
	if container != nil && container.Kind != ContainerFile {
		if container.Kind == ContainerClass && !container.IsAnonymousObject && !container.Class.ClassId().IsLocal() {
			st, ok := container.Class.Data().Status.Get()
			containerVisibility, hasContainerVisibility = st.Visibility, ok
		} else {
			containerVisibility = sema.LocalVisibility
		}
	}
	if hasContainerVisibility && containerVisibility == sema.LocalVisibility {
		return sema.LocalVisibility, true, isInline
	}
	return status.Visibility, hasStatus, isInline
}

// ------------------------------------------------------------------ helpers of the transformers

// wrappedIntegerOperator is isWrappedIntegerOperator (FirIntegerConstantOperatorScope): integer
// literal operators are produced by call resolution; (isUnsigned, true) when symbol is one.
func wrappedIntegerOperator(symbol sema.CallableSymbol) (bool, bool) {
	if !calls.IsWrappedIntegerOperator(symbol) {
		return false, false
	}
	return calls.IsWrappedIntegerOperatorForUnsignedType(symbol), true
}

// hasContract is FirContractDescriptionOwner.contractDescription != null for a resolved callee.
func hasContract(b *Transformer, symbol sema.CallableSymbol) bool {
	return HasContractDescription(b.Phase, symbol)
}

// computeRepresentativeTypeForBareType is computeRepresentativeTypeForBareType(type,
// originalType) (bareTypes.kt): the type arguments of a bare type in is/as taken from the
// checked expression's type (false: none).
func (b *Transformer) computeRepresentativeTypeForBareType(t, original sema.TypeId) (sema.TypeId, bool) {
	expanded := b.FullyExpandedType(original.LowerBoundIfFlexible())
	if expanded != original {
		return b.computeRepresentativeTypeForBareType(t, expanded)
	}
	if original.Kind() == sema.KIntersection {
		var candidates []sema.TypeId
		for _, x := range original.Data().Types() {
			if c, ok := b.computeRepresentativeTypeForBareType(t, x); ok {
				candidates = append(candidates, c)
			}
		}
		for _, c := range candidates {
			if len(c.TypeArguments()) > 0 {
				return c, true
			}
		}
		if len(candidates) > 0 {
			return candidates[0], true
		}
		return 0, false
	}
	if a, ok := b.CallSession.Approximator.ApproximateToSuperType(original, ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference}); ok {
		return b.computeRepresentativeTypeForBareType(t, a)
	}
	// classLikeLookupTagIfAny (not of a definitely-not-null type, a type parameter or an error).
	originalClass := original.ClassId()
	if originalClass == 0 || t.ClassId() == 0 {
		return 0, false
	}
	castClass, ok := b.R.ClassLike(b.Session, t.ClassId())
	if !ok {
		return 0, false
	}
	params := castClass.Data().TypeParameters
	state := ts.NewTypeCheckerState(b.TC, true, false, false, ts.NoHooks{})
	supertypes := ts.FindCorrespondingSupertypes(state, memberscope.DefaultType(castClass), ts.TypeConstructor{Kind: ts.TCClass, Class: originalClass})
	if len(supertypes) == 0 || supertypes[0].Kind() != sema.KClass {
		return 0, false
	}
	superType := supertypes[0]
	if ts.IsMarkedNullable(original) {
		superType = b.TC.WithNullability(superType, true)
	}
	substitution := map[sema.TypeParamId]sema.Projection{}
	if !DoUnify(b.TC, sema.InvariantOf(original), sema.InvariantOf(superType), params, substitution) {
		return 0, false
	}
	args := make([]sema.Projection, len(params))
	for i, p := range params {
		a, ok := substitution[p]
		if !ok {
			return 0, false
		}
		args[i] = a
	}
	return sema.ClassType(castClass.ClassId(), args, ts.IsMarkedNullable(t)), true
}

// arrayElementType is arrayElementType(): Array<T> -> T, primitive arrays -> the primitive type.
func (b *Transformer) arrayElementType(t sema.TypeId) (sema.TypeId, bool) {
	t = b.FullyExpandedType(t).LowerBoundIfFlexible()
	class := t.ClassId()
	if class == 0 {
		return 0, false
	}
	ids := sema.StandardClassIDs()
	if class == ids.Array {
		args := t.TypeArguments()
		if len(args) == 0 || args[0].Kind == sema.ProjStar {
			return 0, false
		}
		return args[0].Type, true
	}
	// elementTypeByPrimitiveArrayType, then elementTypeByUnsignedArrayType.
	for e, a := range ids.PrimitiveArrayTypeByElementType {
		if a == class {
			return sema.ClassType(e, nil, false), true
		}
	}
	for e, a := range ids.UnsignedArrayTypeByElementType {
		if a == class {
			return sema.ClassType(e, nil, false), true
		}
	}
	return 0, false
}

// LambdaInfo is what a lambda's signature is from its expected function type (ResolvedLambdaAtom
// parts of extractLambdaInfoFromFunctionType).
type LambdaInfo struct {
	Receiver sema.TypeId // 0: none
	// Parameters are the types of the declared value parameters (the coerced first one
	// excluded), or the expected parameter types when the lambda declares none (it).
	Parameters []sema.TypeId
	ReturnType sema.TypeId
	Kind       sema.FunctionTypeKind
	// CoerceFirstParameterToExtensionReceiver: { x: T -> } is the T.() -> V expected.
	CoerceFirstParameterToExtensionReceiver bool
}

// extractLambdaInfoFromFunctionType is extractLambdaInfoFromFunctionType without a call position
// (allowCoercionToExtensionReceiver = true, returnTypeVariable = null).
func (b *Transformer) extractLambdaInfoFromFunctionType(expected sema.TypeId, f *hir.AnonymousFunctionDecl) (LambdaInfo, bool) {
	x := b.TC
	t := b.FullyExpandedType(expected).LowerBoundIfFlexible()
	class := t.ClassId()
	if class == 0 {
		return LambdaInfo{}, false
	}
	kind, ok := sema.FunctionTypeKindOf(class)
	if !ok {
		return LambdaInfo{}, false
	}
	if kind.IsReflectType() {
		kind = kind.NonReflectKind()
	}
	var receiver sema.TypeId
	if f.IsLambda {
		receiver, _ = calls.FunctionReceiverType(x, t)
	} else if f.Receiver != nil {
		receiver = b.Arena.TypeRef(f.Receiver.TypeRef).Ty
	}
	contextCount := len(f.ContextParameters)
	if f.IsLambda {
		contextCount = calls.ContextParameterNumber(t)
	}
	includingReceiver := calls.ValueParameterTypesIncludingReceiver(x, t)
	isExtension := x.IsExtensionFunctionType(t)
	toDrop := contextCount
	if receiver != 0 && isExtension {
		toDrop++
	}
	var expectedParameters []sema.TypeId
	for i, p := range includingReceiver {
		if i >= toDrop {
			expectedParameters = append(expectedParameters, calls.RemoveParameterNameAnnotation(p))
		}
	}
	type declared struct {
		name sema.Name
		ty   sema.TypeId
	}
	ds := make([]declared, len(f.ValueParameters))
	for i, p := range f.ValueParameters {
		d := b.Arena.Decl(p)
		ds[i].name = d.Name
		if vp, ok := d.Kind.(*hir.ValueParameterDecl); ok {
			ds[i].ty = b.Arena.TypeRef(vp.TypeRef).Ty
		}
	}
	coerce := false
	var parameters []sema.TypeId
	if f.IsLambda && !f.HasExplicitParameterList && len(expectedParameters) < 2 {
		parameters = expectedParameters
	} else {
		if f.IsLambda && isExtension && len(includingReceiver) == len(ds) {
			// Before 2.4 only when the first declared parameter type is the extension receiver
			// type.
			if b.Supports(ts.LexicographicVariableReadinessCalculation) || (len(ds) > 0 && ds[0].ty != 0 && len(includingReceiver) > 0 && ds[0].ty == includingReceiver[0]) {
				coerce = true
			}
		}
		start := 0
		if coerce {
			start = 1
		}
		for i, d := range ds[start:] {
			switch {
			case d.ty != 0:
				parameters = append(parameters, d.ty)
			case i < len(expectedParameters):
				parameters = append(parameters, expectedParameters[i])
			default:
				parameters = append(parameters, sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferValueParameterType, Name: d.name}))
			}
		}
	}
	return LambdaInfo{Receiver: receiver, Parameters: parameters, ReturnType: calls.FunctionReturnType(x, t), Kind: kind, CoerceFirstParameterToExtensionReceiver: coerce}, true
}

// recursionDiagnostic is the cone diagnostic of an error type created by recursion detection.
func recursionDiagnostic() ConeDiagnostic {
	return simpleCone("Recursive implicit type", DkRecursionInImplicitTypes)
}

func (b *Transformer) dkeyIn(body sema.BodyId, d sema.DeclId) dfa.DeclKey {
	return dfa.DeclKey{Body: body, Decl: d}
}
