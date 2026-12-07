package memberscope

// Port of FirKotlinScopeProvider, ScopeUtils.kt (scope(...)),
// FirScopeWithCallableCopyReturnTypeUpdater and the non-deep lookupSuperTypes /
// createSubstitutionForScope of SupertypeUtils.kt via scopes/member/provider.rs.
//
// Entry points for call resolution (tower levels):
//   - TypeScope: ConeKotlinType.scope(useSiteSession, scopeSession, callableCopyTypeCalculator,
//     requiredMembersPhase) for any receiver type;
//   - UnsubstitutedScope: FirClass.unsubstitutedScope (use-site member scope);
//   - ScopeForClass / ScopeForSupertype: substituted class scopes;
//   - DeclaredMemberScope, NestedClassifierScope, StaticCallableMemberScope (declared.go).

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// localClassDelegateFields are the supertype indices of the delegate fields of local classes
// (ClassDecl.DelegateFields of a body arena), registered when body resolution creates the class.
var localClassDelegateFields shardedMap[sema.ClassSymbol, []uint32]

// RegisterLocalClassDelegateFields records the delegate fields of a local class
// (class X : I by d in a body).
func RegisterLocalClassDelegateFields(class sema.ClassSymbol, supertypeIndices []uint32) {
	if len(supertypeIndices) > 0 {
		localClassDelegateFields.insertIfAbsent(class, supertypeIndices)
	}
}

// classFlag: class-level facts with the raw (declared) status as fallback before STATUS.
func classFlag(env Env, c sema.ClassSymbol, flag uint32, modifier hir.Modifiers) bool {
	if st, ok := c.Data().Status.Get(); ok {
		return st.Has(flag)
	}
	d := sourceDecl(env, c.Data().Origin)
	return d != nil && d.Modifiers.Has(modifier)
}

func supertypesOf(c sema.ClassSymbol) []sema.TypeId {
	s, ok := c.Data().Supertypes.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: supertypes of %v are not resolved", c.ClassId()))
	}
	return s
}

// LookupSuperTypes is lookupSuperTypes(klass, lookupInterfaces, deep = false,
// substituteTypes = true): the declared supertypes, fully expanded (type aliases), only
// classes unless lookupInterfaces.
func (ss *ScopeSession) LookupSuperTypes(c sema.ClassSymbol, lookupInterfaces bool) []sema.TypeId {
	ctx := typeContext(ss.Env)
	var out []sema.TypeId
	for _, t := range supertypesOf(c) {
		t = ctx.FullyExpandedType(t)
		if lookupInterfaces || ss.isClassBasedType(t) {
			out = append(out, t)
		}
	}
	return out
}

// isClassBasedType is isClassBasedType.
func (ss *ScopeSession) isClassBasedType(t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	s, ok := ClassSymbolNoAlias(ss.Env, t.ClassId())
	if !ok {
		return false
	}
	switch l := s.Data().Like; l.Tag {
	case sema.LikeAnonymousObject:
		return true
	case sema.LikeClass:
		return l.Class == sema.KindClass
	}
	return false
}

// UnsubstitutedScope is FirClass.unsubstitutedScope (FirKotlinScopeProvider.getUseSiteMemberScope).
func (ss *ScopeSession) UnsubstitutedScope(c sema.ClassSymbol) TypeScope {
	return ss.useSite.getOrInsertWith(c, func() TypeScope { return ss.buildUseSiteMemberScope(c) })
}

func (ss *ScopeSession) buildUseSiteMemberScope(c sema.ClassSymbol) TypeScope {
	// FirJavaClass.scopeProvider is JavaScopeProvider.
	if c.Data().Origin.IsJava() {
		return ss.javaUseSiteMemberScope(c)
	}
	env := ss.Env
	var declared NamesAwareScope = ss.DeclaredMemberScope(c)
	// JVM source sessions decorate with wrapScopeWithJvmMapped (FirJvmSessionFactory), which
	// replaces PlatformDependentFilteringScope: JDK members of mapped built-ins, platform
	// dependent declarations filtered against the JDK class.
	filtered := ss.wrapScopeWithJvmMapped(c, declared, true)
	possiblyDelegated := filtered
	if fields := ss.delegateFields(c); len(fields) > 0 {
		possiblyDelegated = NewDelegatedMemberScope(ss, c, filtered, fields)
	}
	d := c.Data()
	isRegular := d.Like.Tag == sema.LikeClass
	isLibrary := d.Origin.Kind == sema.OriginLibrary || d.Origin.Kind == sema.OriginBuiltIns || d.Origin.Kind == sema.OriginJava
	withSynthesized := possiblyDelegated
	if isRegular && !classIsExpect(env, c) && !isLibrary {
		switch {
		case classFlag(env, c, sema.StatusData, hir.ModData):
			withSynthesized = NewClassAnySynthesizedMemberScope(ss, possiblyDelegated, c, sema.SynDataClassMember)
		case classFlag(env, c, sema.StatusValueClass, hir.ModValue) || classFlag(env, c, sema.StatusInline, hir.ModInline):
			// isFullValueClass needs FullValueClasses (disabled); rich errors are not ported.
			withSynthesized = NewClassAnySynthesizedMemberScope(ss, possiblyDelegated, c, sema.SynInlineClassMember)
		}
	}
	superTypes := ss.LookupSuperTypes(c, true)
	// Binaries can declare supertype cycles (A : B, B : A in malformed or mismatched jars);
	// SUPERTYPES breaks the cycles of sources. Such a class sees Any only, as
	// JavaClassUseSiteMemberScope does (isThereLoopInSupertypes), instead of building its
	// scopes recursively without end.
	if isLibrary && isThereLoopInSupertypes(env, c) {
		superTypes = []sema.TypeId{anyType(env)}
	}
	var scopes []TypeScope
	for _, t := range superTypes {
		if s := ss.ScopeForSupertype(t, c); s != nil {
			scopes = append(scopes, s)
		}
	}
	return NewClassUseSiteMemberScope(ss, c, scopes, withSynthesized)
}

// delegateFields is klass.delegateFields of a source class: (supertype index, delegated type).
func (ss *ScopeSession) delegateFields(c sema.ClassSymbol) []DelegateField {
	var indices []uint32
	switch o := c.Data().Origin; o.Kind {
	case sema.OriginLocal:
		// Local classes live in body arenas, which scopes cannot see.
		indices, _ = localClassDelegateFields.get(c)
	default:
		if d := sourceDecl(ss.Env, o); d != nil {
			if cd, ok := d.Kind.(*hir.ClassDecl); ok {
				for _, f := range cd.DelegateFields {
					indices = append(indices, f.Index)
				}
			}
		}
	}
	if len(indices) == 0 {
		return nil
	}
	sts := supertypesOf(c)
	out := make([]DelegateField, len(indices))
	for i, index := range indices {
		if int(index) >= len(sts) {
			panic(fmt.Sprintf("memberscope: delegate field #%d of %v has no supertype", index, c.ClassId()))
		}
		out[i] = DelegateField{Index: index, DelegatedType: sts[index]}
	}
	return out
}

// isRawClassType: attributes.contains(CompilerConeAttributes.RawType) (the lower bound of a raw
// type).
func isRawClassType(t sema.TypeId) bool { return t.Attrs().Flags&sema.AttrRaw != 0 }

func isRegular(c sema.ClassSymbol) bool { return c.Data().Like.Tag == sema.LikeClass }

// ScopeForSupertype is ConeKotlinType.scopeForSupertype(useSiteSession, scopeSession,
// derivedClass) (nil: none).
func (ss *ScopeSession) ScopeForSupertype(supertype sema.TypeId, derived sema.ClassSymbol) TypeScope {
	if supertype.Kind() != sema.KClass {
		return nil
	}
	symbol, ok := RegularClassSymbol(ss.Env, supertype.ClassId())
	if !ok {
		return nil
	}
	// substitutorForSuperType (raw supertypes: ConeRawScopeSubstitutor, Java facade).
	var sub *Substitutor
	switch {
	case isRawClassType(supertype):
		sub = RawSubstitutor()
	case len(supertype.TypeArguments()) == 0:
		sub = EmptySubstitutor
	default:
		sub = ss.SubstitutorForScope(symbol.Data().TypeParameters, supertype)
	}
	return ss.scopeForClassImpl(symbol, sub, true, derived, classIsExpect(ss.Env, derived) && isRegular(derived), derived.ClassId())
}

// ScopeForClass is FirClass.scopeForClass(substitutor, useSiteSession, scopeSession,
// memberOwnerClass, memberOwnerLookupTag).
func (ss *ScopeSession) ScopeForClass(c sema.ClassSymbol, sub *Substitutor, memberOwner sema.ClassId) TypeScope {
	return ss.scopeForClassImpl(c, sub, false, c, false, memberOwner)
}

// scopeForClassImpl is scopeForClassImpl.
func (ss *ScopeSession) scopeForClassImpl(c sema.ClassSymbol, sub *Substitutor, skipPrivateMembers bool, classFirDispatchReceiver sema.ClassSymbol,
	isFromExpectClass bool, memberOwner sema.ClassId) TypeScope {
	basic := ss.UnsubstitutedScope(c)
	if sub.IsEmpty() {
		return basic
	}
	// Substitutors with captured types are cached too: a capture is fresh, but the dispatch
	// receiver type of a member of such a scope (B<Captured(*)>) is scoped again with the same
	// captured types, and gets the same scope with the same member copies
	// (ConeSubstitutionScopeKey).
	key := SubstitutionScopeKey{Class: c, DispatchReceiverClass: classFirDispatchReceiver.ClassId(), IsFromExpectClass: isFromExpectClass, Substitutor: sub, DerivedClass: memberOwner}
	return ss.substitution.getOrInsertWith(key, func() TypeScope {
		dispatch := sub.SubstituteOrSelf(typeContext(ss.Env), DefaultType(classFirDispatchReceiver)).LowerBoundIfFlexible()
		origin := sema.SynSubstitutionOverrideCallSite
		if classFirDispatchReceiver != c {
			origin = sema.SynFakeOverride
		}
		return NewClassSubstitutionScope(ss, basic, sub, dispatch, skipPrivateMembers, isFromExpectClass, memberOwner, origin)
	})
}

// SubstitutorForScope is substitutorByMap(createSubstitutionForScope(typeParameters, type,
// session)).
func (ss *ScopeSession) SubstitutorForScope(typeParameters []sema.TypeParamId, t sema.TypeId) *Substitutor {
	return SubstitutorByMap(ss.CreateSubstitutionForScope(typeParameters, t), false)
}

// CreateSubstitutionForScope is createSubstitutionForScope: the type arguments, captured
// (FROM_EXPRESSION), except for out parameters where Out<out T> is Out<T> and Out<*> is
// Out<SubstitutedUpperBounds>.
func (ss *ScopeSession) CreateSubstitutionForScope(typeParameters []sema.TypeParamId, t sema.TypeId) []ts.ParamSubstitution {
	ctx := typeContext(ss.Env)
	capturedType := ctx.CaptureFromArgumentsOrSelf(t, sema.CaptureFromExpression)
	captured := capturedType.TypeArguments()
	original := t.TypeArguments()
	result := make([]ts.ParamSubstitution, 0, len(typeParameters))
	for i, p := range typeParameters {
		if i >= len(captured) || i >= len(original) {
			continue
		}
		c, ok := captured[i].TypeOrNone()
		if !ok {
			panic(fmt.Sprintf("memberscope: there should left no projections after capture conversion, but %v found at %d", captured[i], i))
		}
		resulting := c
		if r, ok := ss.computeNonTrivialTypeArgumentForScopeSubstitutor(p, original[i], c); ok {
			resulting = r
		}
		result = append(result, ts.ParamSubstitution{Param: p, Type: resulting})
	}
	return result
}

// computeNonTrivialTypeArgumentForScopeSubstitutor (false: use the captured argument).
func (ss *ScopeSession) computeNonTrivialTypeArgumentForScopeSubstitutor(p sema.TypeParamId, original sema.Projection, captured sema.TypeId) (sema.TypeId, bool) {
	// Contravariant parameters keep captured types (mostly in return types, approximated).
	if p.Variance() != sema.Out {
		return 0, false
	}
	switch original.Kind {
	case sema.ProjOut:
		return original.Type, true
	case sema.ProjStar:
		return ts.NewApproximator(typeContext(ss.Env)).ApproximateToSuperType(captured, ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference})
	}
	return 0, false
}

// TypeScope is ConeKotlinType.scope(useSiteSession, scopeSession, callableCopyTypeCalculator,
// requiredMembersPhase) (nil: no scope).
func (ss *ScopeSession) TypeScope(t sema.TypeId, calc CallableCopyTypeCalculator) TypeScope {
	scope := ss.typeScopeImpl(t)
	if scope == nil || calc == CalculatorDoNothing {
		return scope
	}
	return ss.updaters.getOrInsertWith(scopeAndCalculator{scope, calc}, func() TypeScope {
		return &ScopeWithCallableCopyReturnTypeUpdater{ss: ss, delegate: scope, calculator: calc}
	})
}

func (ss *ScopeSession) typeScopeImpl(t sema.TypeId) TypeScope {
	d := t.Value()
	switch d.Kind {
	case sema.KClass:
		return ss.classScope(t)
	case sema.KTypeParameter:
		return ss.TypeParameterScope(d.Param)
	case sema.KFlexible:
		// Raw types: the lower bound (its ConeRawScopeSubstitutor belongs to the Java facade).
		return ss.typeScopeImpl(d.Lower)
	case sema.KIntersection:
		return ss.intersectionTypeScope(t, d.Types())
	case sema.KDefinitelyNotNull:
		return ss.typeScopeImpl(d.Original())
	case sema.KIntegerLiteral:
		if !d.Lit.IsOperatorResult {
			panic("memberscope: ILT should not be in receiver position")
		}
		// FirIntegerConstantOperatorScope is not ported yet.
		return nil
	case sema.KDynamic:
		return ss.dynamicScope()
	case sema.KCaptured:
		sts := d.Constructor.Supertypes()
		if len(sts) == 0 {
			sts = []sema.TypeId{ts.Standard().Any}
		}
		return ss.typeScopeImpl(typeContext(ss.Env).IntersectTypes(sts))
	}
	// Error, type variables and stub types.
	return nil
}

// TypeParameterScope is TYPE_PARAMETER_SCOPE_KEY: the scope of the intersection of the bounds.
func (ss *ScopeSession) TypeParameterScope(p sema.TypeParamId) TypeScope {
	return ss.typeParameter.getOrInsertWith(p, func() TypeScope {
		if s := ss.typeScopeImpl(typeContext(ss.Env).IntersectTypes(p.Bounds())); s != nil {
			return s
		}
		return EmptyTypeScope
	})
}

func (ss *ScopeSession) intersectionTypeScope(t sema.TypeId, types []sema.TypeId) TypeScope {
	return ss.intersectionType.getOrInsertWith(t, func() TypeScope {
		var scopes []TypeScope
		for _, x := range types {
			if s := ss.typeScopeImpl(x); s != nil {
				scopes = append(scopes, s)
			}
		}
		return PrepareIntersectionScope(ss, ss.IntersectionOverrideChecker, scopes, t)
	})
}

// classScope is ConeClassLikeType.classScope.
func (ss *ScopeSession) classScope(t sema.TypeId) TypeScope {
	if s, ok := ss.classType.get(t); ok {
		return s
	}
	expanded := typeContext(ss.Env).FullyExpandedType(t)
	var class sema.ClassSymbol
	ok := false
	if expanded.Kind() == sema.KClass {
		class, ok = ClassSymbolNoAlias(ss.Env, expanded.ClassId())
	}
	if !ok {
		return ss.classType.insertIfAbsent(t, nil)
	}
	var sub *Substitutor
	if isRawClassType(t) {
		sub = RawSubstitutor()
	} else {
		sub = ss.SubstitutorForScope(class.Data().TypeParameters, expanded)
	}
	// memberOwnerLookupTag = lookupTag of the (unexpanded) type.
	scope := ss.ScopeForClass(class, sub, t.ClassId())
	if sub.HasCapturedTypes() {
		return scope
	}
	return ss.classType.insertIfAbsent(t, scope)
}

// PlatformDependentFilteringScope is FirKotlinScopeProvider.PlatformDependentFilteringScope:
// hides @PlatformDependent functions (only getOrDefault, remove, first, last of List/Map are
// annotated).
type PlatformDependentFilteringScope struct {
	NamesAwareScope
}

func isNotPlatformDependent(f sema.CallableSymbol) bool {
	switch f.Name().String() {
	case "getOrDefault", "remove", "first", "last":
		return !hasAnnotation(f, platformDependentId)
	}
	return true
}

func (s *PlatformDependentFilteringScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.NamesAwareScope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) {
		if isNotPlatformDependent(f) {
			p(f)
		}
	})
}

// HasDefinitelyNoStaticMembers keeps the default of FirContainingNamesAwareScope.
func (s *PlatformDependentFilteringScope) HasDefinitelyNoStaticMembers() bool { return false }

// ScopeWithCallableCopyReturnTypeUpdater is FirScopeWithCallableCopyReturnTypeUpdater: computes
// deferred return types of the callable copies it hands out.
type ScopeWithCallableCopyReturnTypeUpdater struct {
	ss         *ScopeSession
	delegate   TypeScope
	calculator CallableCopyTypeCalculator
}

func (s *ScopeWithCallableCopyReturnTypeUpdater) update(c sema.CallableSymbol) {
	if canHaveDeferredReturnTypeCalculation(c) {
		s.calculator.ComputeReturnType(s.ss.Env, c)
	}
}

func (s *ScopeWithCallableCopyReturnTypeUpdater) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.delegate.ProcessFunctionsByName(name, func(c sema.CallableSymbol) { s.update(c); p(c) })
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.delegate.ProcessPropertiesByName(name, func(c sema.CallableSymbol) { s.update(c); p(c) })
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.delegate.ProcessClassifiersByNameWithSubstitution(name, p)
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.delegate.ProcessDeclaredConstructors(p)
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) MayContainName(name sema.Name) bool {
	return s.delegate.MayContainName(name)
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) CallableNames() NameSet {
	return s.delegate.CallableNames()
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) ClassifierNames() NameSet {
	return s.delegate.ClassifierNames()
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) HasDefinitelyNoStaticMembers() bool {
	return s.delegate.HasDefinitelyNoStaticMembers()
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.delegate.ProcessDirectOverriddenFunctionsWithBaseScope(f, func(c sema.CallableSymbol, sc TypeScope) ProcessorAction { s.update(c); return p(c, sc) })
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) ProcessDirectOverriddenPropertiesWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.delegate.ProcessDirectOverriddenPropertiesWithBaseScope(f, func(c sema.CallableSymbol, sc TypeScope) ProcessorAction { s.update(c); return p(c, sc) })
}
func (s *ScopeWithCallableCopyReturnTypeUpdater) Describe() string { return s.delegate.Describe() }

// anyType is the default type of kotlin.Any.
func anyType(env Env) sema.TypeId {
	any := sema.StandardClassIDs().Any
	if a, ok := env.ClassSymbol(any); ok {
		return DefaultType(a)
	}
	return sema.ClassType(any, nil, false)
}
