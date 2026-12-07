package memberscope

// Port of JavaScopeProvider, JavaClassMembersEnhancementScope, JavaClassUseSiteMemberScope,
// JavaOverrideChecker, JavaOverridabilityRules, JavaClassStaticUseSiteScope and
// JavaClassStaticEnhancementScope via crates/kestrel_resolve/src/java/scopes.rs. The function part
// of JavaClassUseSiteMemberScope (collectFunctions, processSpecialFunctions,
// isVisibleInCurrentClass) is in javaspecial.go.

import (
	"fmt"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ----------------------------------------------------------------------------- per-session context

// scopeEnvJavaSession is the use-site session as a firjava.Session (for enhancement in the
// use-site session).
type scopeEnvJavaSession struct {
	env      Env
	settings *firjava.LanguageSettings
	javaCtx  ts.Context // firjava.NewJavaContext(this), built once
}

func (s *scopeEnvJavaSession) ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool) {
	return s.env.ClassSymbol(id)
}

// ClassAnnotations: use-site enhancement runs on published declarations; class defaults are
// always computed in their owning Java facade's session, via its annotations-only providers.
func (s *scopeEnvJavaSession) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	c, ok := s.env.ClassSymbol(id)
	if !ok {
		return nil, false
	}
	as, _ := c.Data().Annotations.Get()
	return as, true
}
func (s *scopeEnvJavaSession) TypeEnv() ts.Env                     { return s.env }
func (s *scopeEnvJavaSession) JavaContext() ts.Context             { return s.javaCtx }
func (s *scopeEnvJavaSession) Settings() *firjava.LanguageSettings { return s.settings }

// javaScopeCaches are the Java scope caches of one scope session (JAVA_USE_SITE,
// JAVA_ENHANCEMENT, JAVA_ENHANCEMENT_FOR_STATIC scope keys, FirEnhancedSymbolsStorage).
type javaScopeCaches struct {
	once    sync.Once
	storage *firjava.EnhancedSymbolsStorage
	useSite shardedMap[sema.ClassSymbol, TypeScope]
	statics shardedMap[sema.ClassSymbol, *JavaClassStaticScope]
}

func (ss *ScopeSession) enhancedStorage() *firjava.EnhancedSymbolsStorage {
	ss.java.once.Do(func() {
		js := &scopeEnvJavaSession{env: ss.Env, settings: firjava.NewLanguageSettings(ss.Env.LanguageVersion())}
		js.javaCtx = firjava.NewJavaContext(js)
		ss.java.storage = firjava.NewEnhancedSymbolsStorage(js)
	})
	return ss.java.storage
}

func javaMembers(c sema.ClassSymbol) *sema.ClassMembers {
	firjava.EnsureMembers(c)
	m, ok := c.Data().Members.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: members of Java class %v were not built", c.ClassId()))
	}
	return m
}

// javaUseSiteMemberScope is JavaScopeProvider.getUseSiteMemberScope: the enhancement scope over
// the Java use-site scope (cached by UnsubstitutedScope).
func (ss *ScopeSession) javaUseSiteMemberScope(c sema.ClassSymbol) TypeScope {
	return ss.java.useSite.getOrInsertWith(c, func() TypeScope {
		useSite := newJavaClassUseSiteMemberScope(ss, c)
		enhancement := &JavaClassMembersEnhancementScope{ss: ss, owner: c, UseSite: useSite}
		if l := c.Data().Like; l.Tag == sema.LikeClass && l.Class == sema.KindAnnotationClass {
			names := map[sema.Name]bool{}
			for n, v := range javaMembers(c).Callables {
				for _, s := range v {
					if s.Kind() == sema.CallableFunction {
						names[n] = true
						break
					}
				}
			}
			return &JavaAnnotationSyntheticPropertiesScope{owner: c, delegate: enhancement, names: names}
		}
		return enhancement
	})
}

// isThereLoopInSupertypes is FirClass.isThereLoopInSupertypes: a supertype cycle reachable from
// the class (erroneous Java sources can declare A extends B, B extends A).
func isThereLoopInSupertypes(env Env, c sema.ClassSymbol) bool {
	visited := map[sema.ClassSymbol]bool{}
	var inProcess []sema.ClassSymbol
	var dfs func(c sema.ClassSymbol) bool
	dfs = func(c sema.ClassSymbol) bool {
		if visited[c] {
			return false
		}
		for _, x := range inProcess {
			if x == c {
				return true
			}
		}
		inProcess = append(inProcess, c)
		for _, s := range supertypeClasses(env, c) {
			if dfs(s) {
				return true
			}
		}
		inProcess = inProcess[:len(inProcess)-1]
		visited[c] = true
		return false
	}
	return dfs(c)
}

func supertypeClasses(env Env, c sema.ClassSymbol) []sema.ClassSymbol {
	sts, _ := c.Data().Supertypes.Get()
	var out []sema.ClassSymbol
	for _, t := range sts {
		if t.Kind() == sema.KClass {
			if s, ok := env.ClassSymbol(t.ClassId()); ok {
				out = append(out, s)
			}
		}
	}
	return out
}

// ----------------------------------------------------------------------------- override checker

// JavaOverrideChecker is JavaOverrideChecker. Types of Java members are already converted, so
// toConeKotlinTypeProbablyFlexible is the identity here.
type JavaOverrideChecker struct {
	env                     Env
	baseScopes              []TypeScope
	hasBaseScopes           bool
	considerReturnTypeKinds bool
}

func NewJavaOverrideChecker(env Env, baseScopes []TypeScope, hasBaseScopes, considerReturnTypeKinds bool) *JavaOverrideChecker {
	return &JavaOverrideChecker{env: env, baseScopes: baseScopes, hasBaseScopes: hasBaseScopes, considerReturnTypeKinds: considerReturnTypeKinds}
}

func (c *JavaOverrideChecker) ctx() ts.Context { return ts.NewContext(c.env) }

// isEqualTypes is isEqualTypes(candidateType, baseType, substitutor).
func (c *JavaOverrideChecker) isEqualTypes(candidate, base sema.TypeId, sub *Substitutor) bool {
	if ts.IsRawFlexible(candidate) {
		return firjava.JvmDescriptorRepresentation(c.env, candidate) == firjava.JvmDescriptorRepresentation(c.env, base)
	}
	if candidate.Kind() == sema.KFlexible {
		return c.isEqualTypes(candidate.Value().Lower, base, sub)
	}
	if base.Kind() == sema.KFlexible {
		return c.isEqualTypes(candidate, base.Value().Lower, sub)
	}
	ctx := c.ctx()
	if candidate.Kind() == sema.KClass && base.Kind() == sema.KClass {
		m := firjava.JavaToKotlin()
		id := func(t sema.TypeId) sema.ClassId {
			x := ctx.FullyExpandedType(t).ClassId()
			if r, ok := m.ReadOnlyToMutable(x); ok {
				return r
			}
			return x
		}
		ci, bi := id(candidate), id(base)
		if ci != bi {
			return false
		}
		if ci == sema.StandardClassIDs().Array {
			ca, ba := candidate.TypeArguments(), base.TypeArguments()
			if len(ca) == 0 || len(ba) == 0 {
				return false
			}
			x, xok := ca[0].TypeOrNone()
			y, yok := ba[0].TypeOrNone()
			switch {
			case xok && yok:
				return c.isEqualTypes(x, y, sub)
			case !xok && !yok:
				return true
			}
			return false
		}
		return true
	}
	a, b := sub.SubstituteOrSelf(ctx, candidate), sub.SubstituteOrSelf(ctx, base)
	return ctx.AreEqualTypeConstructors(ctx.TypeConstructor(a), ctx.TypeConstructor(b))
}

func (c *JavaOverrideChecker) isEqualTypesFull(candidate, base sema.TypeId, sub *Substitutor, forceBoxCandidate, forceBoxBase, dontComparePrimitivity bool) bool {
	cp := !forceBoxCandidate && c.isPrimitiveInJava(candidate, false)
	bp := !forceBoxBase && c.isPrimitiveInJava(base, false)
	return (dontComparePrimitivity || cp == bp) && c.isEqualTypes(candidate, base, sub)
}

// isPrimitiveInJava is ConeKotlinType.isPrimitiveInJava.
func (c *JavaOverrideChecker) isPrimitiveInJava(t sema.TypeId, isReturnType bool) bool {
	if c.ctx().IsNullableType(t) || ts.HasEnhancedNullability(t) {
		return false
	}
	lower := t.LowerBoundIfFlexible()
	if lower.Kind() != sema.KClass {
		return false
	}
	ids := sema.StandardClassIDs()
	id := lower.ClassId()
	if isReturnType && id == ids.Unit {
		return true
	}
	for _, p := range ids.PrimitiveTypes {
		if p == id {
			return true
		}
	}
	return false
}

// doesReturnTypesHaveSameKind is doesReturnTypesHaveSameKind.
func (c *JavaOverrideChecker) doesReturnTypesHaveSameKind(candidate, base sema.CallableSymbol) bool {
	ct, ok1 := candidate.Data().ReturnType.Get()
	bt, ok2 := base.Data().ReturnType.Get()
	if !ok1 || !ok2 {
		return true
	}
	cp := c.hasPrimitiveReturnTypeInJvm(candidate, ct)
	if cp != c.hasPrimitiveReturnTypeInJvm(base, bt) {
		return false
	}
	if !cp {
		return true
	}
	return classIdOf(ct.LowerBoundIfFlexible()) == classIdOf(bt.LowerBoundIfFlexible())
}

func classIdOf(t sema.TypeId) sema.ClassId {
	if k := t.Kind(); k == sema.KClass {
		return t.ClassId()
	}
	return 0
}

func (c *JavaOverrideChecker) hasPrimitiveReturnTypeInJvm(f sema.CallableSymbol, t sema.TypeId) bool {
	if !c.isPrimitiveInJava(t, true) {
		return false
	}
	found := false
	if c.hasBaseScopes {
		ProcessAllOverriddenInScopes(c.baseScopes, OverriddenFunction, f, func(o sema.CallableSymbol) ProcessorAction {
			if rt, ok := o.Data().ReturnType.Get(); ok && !c.isPrimitiveInJava(rt, true) {
				found = true
				return Stop
			}
			return Next
		})
	}
	return !found
}

// buildTypeParametersSubstitutor is buildTypeParametersSubstitutorIfCompatible: erases type
// parameters to their first bound.
func (c *JavaOverrideChecker) buildTypeParametersSubstitutor(candidate, base sema.CallableSymbol) *Substitutor {
	if !isTypeParameterDependentCallable(candidate) && !isTypeParameterDependentCallable(base) {
		return EmptySubstitutor
	}
	var params []sema.TypeParamId
	params = extractTypeParameters(candidate, params)
	params = extractTypeParameters(base, params)
	m := make([]ts.ParamSubstitution, len(params))
	for i, p := range params {
		m[i] = ts.ParamSubstitution{Param: p, Type: findFirstBoundForErasure(c.env, p, map[sema.TypeParamId]bool{})}
	}
	return SubstitutorByMap(m, false)
}

func valueParameterTypes(s sema.CallableSymbol) []sema.TypeId {
	sig, ok := s.Data().Signature.Get()
	if !ok || sig == nil {
		return nil
	}
	out := make([]sema.TypeId, 0, len(sig.ContextParameters)+1+len(sig.ValueParameters))
	for _, p := range sig.ContextParameters {
		out = append(out, p.Type)
	}
	if sig.Receiver != 0 {
		out = append(out, sig.Receiver)
	}
	for _, p := range sig.ValueParameters {
		out = append(out, p.Type)
	}
	return out
}

// hasSameValueParameterTypes is hasSameValueParameterTypes (the candidate is a Java method: no
// receiver).
func (c *JavaOverrideChecker) hasSameValueParameterTypes(candidate, base sema.CallableSymbol) bool {
	other := valueParameterTypes(base)
	var own []sema.TypeId
	if sig, ok := candidate.Data().Signature.Get(); ok && sig != nil {
		for _, p := range sig.ValueParameters {
			own = append(own, p.Type)
		}
	}
	if len(own) != len(other) {
		return false
	}
	sub := c.buildTypeParametersSubstitutor(candidate, base)
	boxOwn, boxOther := c.forceSingleValueParameterBoxing(candidate), c.forceSingleValueParameterBoxing(base)
	otherUnwrapped := valueParameterTypes(UnwrapFakeOverrides(base))
	ownUnwrapped := valueParameterTypes(UnwrapFakeOverrides(candidate))
	for i := range own {
		dontCompare := i < len(otherUnwrapped) && isTypeParameterDependent(otherUnwrapped[i]) && i < len(ownUnwrapped) && isTypeParameterDependent(ownUnwrapped[i])
		if !c.isEqualTypesFull(own[i], other[i], sub, boxOwn, boxOther, dontCompare) {
			return false
		}
	}
	return true
}

// forceSingleValueParameterBoxing: remove(E) of a MutableCollection<Int> implementation.
func (c *JavaOverrideChecker) forceSingleValueParameterBoxing(f sema.CallableSymbol) bool {
	if f.Name().String() != "remove" {
		return false
	}
	sig, ok := f.Data().Signature.Get()
	if !ok || sig == nil || sig.Receiver != 0 || len(sig.ContextParameters) != 0 || len(sig.ValueParameters) != 1 {
		return false
	}
	t := c.ctx().FullyExpandedType(sig.ValueParameters[0].Type).LowerBoundIfFlexible()
	ids := sema.StandardClassIDs()
	if classIdOf(t) != ids.Int {
		return false
	}
	overrides := false
	if c.hasBaseScopes {
		ProcessAllOverriddenInScopes(c.baseScopes, OverriddenFunction, f, func(o sema.CallableSymbol) ProcessorAction {
			if ContainingClassLookupTag(o) == ids.MutableCollection {
				overrides = true
				return Stop
			}
			return Next
		})
	}
	return overrides
}

func (c *JavaOverrideChecker) IsOverriddenFunction(candidate, base sema.CallableSymbol) bool {
	if isStaticRaw(c.env, candidate) != isStaticRaw(c.env, base) {
		return false
	}
	if r := rawStatus(c.env, base); r.HasVisibility && r.Visibility == sema.Private {
		return false
	}
	if !c.hasSameValueParameterTypes(candidate, base) {
		return false
	}
	if candidate.Data().Origin.Kind == sema.OriginJavaSource && base.Data().Origin.Kind == sema.OriginSource {
		return true
	}
	return !c.considerReturnTypeKinds || c.doesReturnTypesHaveSameKind(candidate, base)
}

func (c *JavaOverrideChecker) IsOverriddenProperty(candidate, base sema.CallableSymbol) bool {
	st := rawStatus(c.env, base)
	if (st.HasModality && st.Modality == sema.Final) || (st.HasVisibility && st.Visibility == sema.Private) {
		return false
	}
	var receiver sema.TypeId
	if s, ok := base.Data().Signature.Get(); ok && s != nil {
		receiver = s.Receiver
	}
	cs, _ := candidate.Data().Signature.Get()
	switch candidate.Kind() {
	case sema.CallableFunction:
		if receiver == 0 {
			return cs != nil && len(cs.ValueParameters) == 0
		}
		return cs != nil && len(cs.ValueParameters) == 1 && c.isEqualTypesFull(receiver, cs.ValueParameters[0].Type, EmptySubstitutor, false, false, false)
	case sema.CallableProperty:
		var o sema.TypeId
		if cs != nil {
			o = cs.Receiver
		}
		switch {
		case receiver == 0:
			return o == 0
		case o == 0:
			return false
		}
		return c.isEqualTypesFull(receiver, o, EmptySubstitutor, false, false, false)
	}
	return false
}

func (c *JavaOverrideChecker) ChooseIntersectionVisibility(overrides []sema.CallableSymbol, dispatchClass sema.ClassSymbol) sema.Visibility {
	// Java may inherit several implementations as long as one comes from a class.
	if dispatchClass != 0 && dispatchClass.Data().Origin.IsJava() {
		for _, o := range overrides {
			if isAbstractAccordingToRawStatus(o) {
				continue
			}
			cls, ok := c.env.ClassSymbol(ContainingClassLookupTag(o))
			if l := cls.Data().Like; !ok || l.Tag != sema.LikeClass || l.Class != sema.KindClass {
				continue
			}
			if r := rawStatus(c.env, o); r.HasVisibility {
				return r.Visibility
			}
			break
		}
	}
	if v, ok := chooseIntersectionVisibilityOrNull(overrides); ok {
		return v
	}
	return sema.UnknownVisibility
}

func isTypeParameterDependent(t sema.TypeId) bool {
	d := t.Value()
	switch d.Kind {
	case sema.KFlexible:
		return isTypeParameterDependent(d.Lower)
	case sema.KDefinitelyNotNull:
		return isTypeParameterDependent(d.Original())
	case sema.KTypeParameter:
		return true
	case sema.KClass:
		for _, a := range d.Args() {
			if a.Kind != sema.ProjStar && isTypeParameterDependent(a.Type) {
				return true
			}
		}
	}
	return false
}

func isTypeParameterDependentCallable(s sema.CallableSymbol) bool {
	d := s.Data()
	if len(d.TypeParameters) > 0 {
		return true
	}
	if t, ok := d.ReturnType.Get(); ok && isTypeParameterDependent(t) {
		return true
	}
	sig, ok := d.Signature.Get()
	if !ok || sig == nil {
		return false
	}
	if sig.Receiver != 0 && isTypeParameterDependent(sig.Receiver) {
		return true
	}
	if d.Kind == sema.CallableFunction {
		for _, p := range sig.ValueParameters {
			if isTypeParameterDependent(p.Type) {
				return true
			}
		}
	}
	return false
}

func addParam(out []sema.TypeParamId, p sema.TypeParamId) []sema.TypeParamId {
	for _, x := range out {
		if x == p {
			return out
		}
	}
	return append(out, p)
}

func extractFromType(t sema.TypeId, out []sema.TypeParamId) []sema.TypeParamId {
	d := t.Value()
	switch d.Kind {
	case sema.KFlexible:
		return extractFromType(d.Lower, out)
	case sema.KDefinitelyNotNull:
		return extractFromType(d.Original(), out)
	case sema.KTypeParameter:
		return addParam(out, d.Param)
	case sema.KClass:
		for _, a := range d.Args() {
			if a.Kind != sema.ProjStar {
				out = extractFromType(a.Type, out)
			}
		}
	case sema.KIntersection:
		for _, x := range d.Types() {
			out = extractFromType(x, out)
		}
	}
	return out
}

func extractTypeParameters(s sema.CallableSymbol, out []sema.TypeParamId) []sema.TypeParamId {
	d := s.Data()
	for _, p := range d.TypeParameters {
		out = addParam(out, p)
	}
	if t, ok := d.ReturnType.Get(); ok {
		out = extractFromType(t, out)
	}
	if sig, ok := d.Signature.Get(); ok && sig != nil {
		if sig.Receiver != 0 {
			out = extractFromType(sig.Receiver, out)
		}
		if d.Kind == sema.CallableFunction {
			for _, p := range sig.ValueParameters {
				out = extractFromType(p.Type, out)
			}
		}
	}
	return out
}

// findFirstBoundForErasure is findFirstBoundForErasure.
func findFirstBoundForErasure(env Env, p sema.TypeParamId, visited map[sema.TypeParamId]bool) sema.TypeId {
	already := visited[p]
	visited[p] = true
	bounds := env.TypeParameterBounds(p)
	if len(bounds) == 0 {
		panic(fmt.Sprintf("memberscope: type parameter %v has no bound", p.Name()))
	}
	first := bounds[0]
	if l := ts.UnwrapLowerBound(first); l.Kind() == sema.KTypeParameter && !already {
		return findFirstBoundForErasure(env, l.Value().Param, visited)
	}
	return first
}

// JavaOverridabilityRules is JavaOverridabilityRules (FirSession.platformSpecificOverridabilityRules
// on the JVM).
type JavaOverridabilityRules struct {
	java     *JavaOverrideChecker
	standard *StandardOverrideChecker
}

func NewJavaOverridabilityRules(env Env) *JavaOverridabilityRules {
	return &JavaOverridabilityRules{java: NewJavaOverrideChecker(env, nil, false, false), standard: &StandardOverrideChecker{env: env}}
}

// isOriginallyFromJava: the unwrapped declaration is an enhanced Java member (every Java member
// seen in a scope is one upstream, FirDeclarationOrigin.Enhancement; here the members of JDK
// classes reached through mapped Kotlin classes have the Java origin only).
func isOriginallyFromJava(s sema.CallableSymbol) bool {
	u := UnwrapFakeOverrides(s)
	return firjava.EnhancedMemberInfoOf(u) != nil || u.Data().Origin.IsJava()
}

func (r *JavaOverridabilityRules) IsOverriddenFunction(candidate, base sema.CallableSymbol) Decision {
	if !isOriginallyFromJava(candidate) && !isOriginallyFromJava(base) {
		return DecisionNone
	}
	return decision(r.java.IsOverriddenFunction(candidate, base) && r.standard.IsOverriddenFunction(candidate, base))
}

func (r *JavaOverridabilityRules) IsOverriddenProperty(candidate, base sema.CallableSymbol) Decision {
	if !isOriginallyFromJava(candidate) && !isOriginallyFromJava(base) {
		return DecisionNone
	}
	return decision(r.java.IsOverriddenProperty(candidate, base))
}

func (r *JavaOverridabilityRules) ChooseIntersectionVisibility(overrides []sema.CallableSymbol, dispatchClass sema.ClassSymbol) (sema.Visibility, bool) {
	return r.java.ChooseIntersectionVisibility(overrides, dispatchClass), true
}

// ----------------------------------------------------------------------------- use-site scope

type javaMembersEntry struct {
	members          []sema.CallableSymbol
	directOverridden []declaredOverridden
	// fromSupertypes is functionsFromSupertypes[name] / propertiesFromSupertypes[name].
	fromSupertypes results
}

// accessorScope is the scope findGetterOverride / findSetterOverride read the accessor
// candidates from: declaredMemberScope (nil scope, useSite false), one of superTypeScopes, or
// the use-site scope itself.
type accessorScope struct {
	super   TypeScope
	useSite bool
}

// JavaClassUseSiteMemberScope is JavaClassUseSiteMemberScope.
type JavaClassUseSiteMemberScope struct {
	baseScope
	Class           sema.ClassSymbol
	ss              *ScopeSession
	overrideChecker *JavaOverrideChecker
	superTypeScopes []TypeScope
	context         *TypeIntersectionScopeContext
	members         *sema.ClassMembers
	callableNames   NameSet
	classifierNames NameSet
	functions       smallMap[sema.Name, *javaMembersEntry]
	properties      smallMap[sema.Name, *javaMembersEntry]
}

func newJavaClassUseSiteMemberScope(ss *ScopeSession, c sema.ClassSymbol) *JavaClassUseSiteMemberScope {
	members := javaMembers(c)
	var superTypes []sema.TypeId
	if isThereLoopInSupertypes(ss.Env, c) {
		superTypes = []sema.TypeId{anyType(ss.Env)}
	} else {
		superTypes = ss.LookupSuperTypes(c, true)
	}
	var scopes []TypeScope
	for _, t := range superTypes {
		if s := ss.ScopeForSupertype(t, c); s != nil {
			scopes = append(scopes, s)
		}
	}
	checker := NewJavaOverrideChecker(ss.Env, scopes, true, true)
	s := &JavaClassUseSiteMemberScope{Class: c, ss: ss, overrideChecker: checker, superTypeScopes: scopes, members: members,
		// overrideCheckerForIntersection = null: the members of the supertypes are grouped by the
		// class's own JavaOverrideChecker (erased signatures), so Dictionary.get(Object) and
		// Map.get(K) are one group in Hashtable.
		context:         NewTypeIntersectionScopeContext(ss, checker, scopes, DefaultType(c), true),
		callableNames:   NameSet{},
		classifierNames: NameSet{},
	}
	for n := range members.Callables {
		s.callableNames[n] = struct{}{}
	}
	for n := range members.Classifiers {
		s.classifierNames[n] = struct{}{}
	}
	for _, x := range scopes {
		for n := range x.CallableNames() {
			s.callableNames[n] = struct{}{}
		}
		for n := range x.ClassifierNames() {
			s.classifierNames[n] = struct{}{}
		}
	}
	return s
}

func (s *JavaClassUseSiteMemberScope) declared(name sema.Name) []sema.CallableSymbol {
	return s.members.Callables[name]
}

// collect is collectDirectOverriddenForDeclared + collectNonOverriddenDeclarations for one kind.
func (s *JavaClassUseSiteMemberScope) collect(name sema.Name, kind OverriddenKind) *javaMembersEntry {
	if kind == OverriddenFunction {
		return s.collectFunctions(name)
	}
	e := &javaMembersEntry{fromSupertypes: s.context.collectIntersectionResultsForCallables(name, kind)}
	var fieldsFromSupertypes, fromSupertypes results
	for _, r := range e.fromSupertypes {
		if !r.IsIntersectionOverride() && r.rawChosen().Kind() == sema.CallableField {
			fieldsFromSupertypes = append(fieldsFromSupertypes, r)
		} else {
			fromSupertypes = append(fromSupertypes, r)
		}
	}
	var declared []sema.CallableSymbol
	for _, d := range s.declared(name) {
		if k := d.Kind(); k == sema.CallableField || k == sema.CallableProperty {
			declared = append(declared, d)
		}
	}
	e.members = append(e.members, declared...)
	// collectProperties: a field from a Java superclass (unless shadowed), then the properties
	// from supertypes, overridden by synthetic properties of getters.
	if len(fieldsFromSupertypes) > 0 {
		field := fieldsFromSupertypes[0].ChosenSymbol()
		shadowed := false
		for _, d := range declared {
			if d.Name() == field.Name() {
				shadowed = true
			}
		}
		if !shadowed {
			e.members = append(e.members, field)
		}
	}
	for _, r := range fromSupertypes {
		x := r.ChosenSymbol()
		if o, ok := s.syntheticPropertyFromOverride(r); ok {
			x = o
		}
		e.directOverridden = append(e.directOverridden, declaredOverridden{x, results{r}})
		e.members = append(e.members, x)
	}
	return e
}

// syntheticPropertyFromOverride: a Kotlin property implemented by a Java getter (and setter) in
// this class or another supertype becomes a synthetic property of the class.
func (s *JavaClassUseSiteMemberScope) syntheticPropertyFromOverride(r *ResultOfIntersection) (sema.CallableSymbol, bool) {
	for _, m := range r.OverriddenMembers() {
		p := m.Member
		if k := p.Kind(); k != sema.CallableProperty && k != sema.CallableSyntheticProperty {
			continue
		}
		if raw := rawStatus(s.ss.Env, p); raw.HasVisibility && raw.Visibility == sema.Private {
			continue
		}
		if o, ok := s.createOverrideProperty(p, nil); ok {
			return o, true
		}
		for _, scope := range s.superTypeScopes {
			if scope == m.BaseScope {
				continue
			}
			if o, ok := s.createOverrideProperty(p, scope); ok {
				return o, true
			}
		}
	}
	return 0, false
}

func (s *JavaClassUseSiteMemberScope) canUseSpecialGetters() bool {
	env := s.ss.Env
	visited := map[sema.ClassSymbol]bool{}
	var hasKotlinSuper func(c sema.ClassSymbol) bool
	hasKotlinSuper = func(c sema.ClassSymbol) bool {
		if visited[c] {
			return false
		}
		visited[c] = true
		d := c.Data()
		if d.Origin.IsJava() {
			for _, x := range supertypeClasses(env, c) {
				if hasKotlinSuper(x) {
					return true
				}
			}
			return false
		}
		return !(d.Like.Tag == sema.LikeClass && d.Like.Class == sema.KindInterface) && d.Origin.Kind != sema.OriginBuiltIns &&
			!(c.ClassId().Package().StartsWith(kotlinFq) && firjava.JavaToKotlin().IsMappedKotlinClass(c.ClassId()))
	}
	return !hasKotlinSuper(s.Class)
}

var kotlinFq = sema.ParseFqName("kotlin")

// findGetterOverride is FirPropertySymbol.findGetterOverride(scope).
func (s *JavaClassUseSiteMemberScope) findGetterOverride(property sema.CallableSymbol, scope accessorScope) (sema.CallableSymbol, bool) {
	name := ""
	if s.canUseSpecialGetters() {
		if n, ok := s.builtinSpecialPropertyGetterName(property); ok {
			name = n.String()
		}
	}
	if name == "" {
		name = GetterName(property.Name())
	}
	return s.findAccessorOverride(property, name, 0, scope)
}

// findSetterOverride is FirPropertySymbol.findSetterOverride(scope).
func (s *JavaClassUseSiteMemberScope) findSetterOverride(property sema.CallableSymbol, scope accessorScope) (sema.CallableSymbol, bool) {
	return s.findAccessorOverride(property, SetterName(property.Name()), 1, scope)
}

func (s *JavaClassUseSiteMemberScope) createOverrideProperty(property sema.CallableSymbol, scope TypeScope) (sema.CallableSymbol, bool) {
	as := accessorScope{super: scope}
	getter, ok := s.findGetterOverride(property, as)
	if !ok {
		return 0, false
	}
	var setter sema.CallableSymbol
	if st, ok := property.Data().Status.Get(); ok && st.Has(sema.StatusIsVar) {
		setter, ok = s.findSetterOverride(property, as)
		if !ok || Status(setter).Modality != Status(getter).Modality {
			return 0, false
		}
	}
	var modality *sema.Modality
	if scope != nil {
		pm, gm := Status(property).Modality, Status(getter).Modality
		m := gm
		if ModalityOrder(pm) < ModalityOrder(gm) {
			m = pm
		}
		modality = &m
	}
	return JavaOverriddenSyntheticProperty(s.Class, property.Name(), getter, setter, modality), true
}

// findAccessorOverride is findGetterOverride (extraParams 0) / findSetterOverride (extraParams
// 1): the receiver and the context parameters of the property are leading value parameters of
// the Java accessor (checkValueParameters, compared by their JVM descriptors).
func (s *JavaClassUseSiteMemberScope) findAccessorOverride(property sema.CallableSymbol, name string, extraParams int, scope accessorScope) (sema.CallableSymbol, bool) {
	env := s.ss.Env
	sig, ok := property.Data().Signature.Get()
	if !ok || sig == nil {
		return 0, false
	}
	var receivers []sema.TypeId
	for _, p := range sig.ContextParameters {
		receivers = append(receivers, p.Type)
	}
	if sig.Receiver != 0 {
		receivers = append(receivers, sig.Receiver)
	}
	pt, hasPT := property.Data().ReturnType.Get()
	ctx := ts.NewContext(env)
	n := sema.NewName(name)
	var candidates []sema.CallableSymbol
	switch {
	case scope.super != nil:
		scope.super.ProcessFunctionsByName(n, func(c sema.CallableSymbol) { candidates = append(candidates, c) })
	case scope.useSite:
		candidates = s.entry(n, OverriddenFunction).members
	default:
		candidates = s.declared(n)
	}
	for _, c := range candidates {
		cs, ok := c.Data().Signature.Get()
		if !ok || cs == nil || c.Kind() != sema.CallableFunction || len(cs.ValueParameters) != len(receivers)+extraParams {
			continue
		}
		match := true
		for i, r := range receivers {
			if firjava.JvmDescriptorRepresentation(env, r) != firjava.JvmDescriptorRepresentation(env, cs.ValueParameters[i].Type) {
				match = false
				break
			}
		}
		if !match {
			continue
		}
		// isAcceptableAsAccessorOverride: no accessors with type parameters from Kotlin (KT-59038).
		if !(c.Data().Origin.IsJava() || firjava.JavaMemberInfo(c) != nil || firjava.EnhancedMemberInfoOf(c) != nil || len(c.Data().TypeParameters) == 0) {
			continue
		}
		rt, ok := c.Data().ReturnType.Get()
		if !ok {
			panic(fmt.Sprintf("memberscope: Java member %v has no return type", c.Data().Id))
		}
		switch {
		case extraParams == 0 && !hasPT:
			return c, true
		case extraParams == 0:
			if ts.IsSubtypeOfCtx(ctx, rt, pt, false) {
				return c, true
			}
		case hasPT:
			if classIdOf(rt.LowerBoundIfFlexible()) == sema.StandardClassIDs().Unit && ts.EqualTypesCtx(ctx, cs.ValueParameters[len(receivers)].Type, pt, false, false) {
				return c, true
			}
		}
	}
	return 0, false
}

func (s *JavaClassUseSiteMemberScope) entry(name sema.Name, kind OverriddenKind) *javaMembersEntry {
	if kind == OverriddenFunction {
		return s.functions.getOrInsertWith(name, func() *javaMembersEntry { return s.collect(name, kind) })
	}
	return s.properties.getOrInsertWith(name, func() *javaMembersEntry { return s.collect(name, kind) })
}

func (s *JavaClassUseSiteMemberScope) processDirectOverridden(symbol sema.CallableSymbol, kind OverriddenKind, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	var e *javaMembersEntry
	var ok bool
	if kind == OverriddenFunction {
		e, ok = s.functions.get(symbol.Name())
	} else {
		e, ok = s.properties.get(symbol.Name())
	}
	if !ok {
		return None
	}
	// Declared members (and synthetic property overrides) know their direct overridden;
	// members inherited from supertypes are the chosen symbols of intersection results.
	var rs results
	found := false
	for _, d := range e.directOverridden {
		if d.symbol == symbol {
			rs, found = d.results, true
			break
		}
	}
	if !found {
		for _, r := range e.fromSupertypes {
			if r.ChosenSymbol() == symbol {
				rs, found = results{r}, true
				break
			}
		}
		if !found {
			return None
		}
	}
	for _, r := range rs {
		for _, m := range r.OverriddenMembers() {
			if p(m.Member, m.BaseScope).stop() {
				return Stop
			}
		}
	}
	return None
}

// directOverriddenMembers is getDirectOverriddenMembers (requires prewarm).
func (s *JavaClassUseSiteMemberScope) directOverriddenMembers(symbol sema.CallableSymbol, kind OverriddenKind) []sema.CallableSymbol {
	var out []sema.CallableSymbol
	s.processDirectOverridden(symbol, kind, func(x sema.CallableSymbol, _ TypeScope) ProcessorAction {
		for _, y := range out {
			if y == x {
				return Next
			}
		}
		out = append(out, x)
		return Next
	})
	return out
}

func (s *JavaClassUseSiteMemberScope) SuperTypeScopes() []TypeScope { return s.superTypeScopes }

func isLowerASCII(b byte) bool { return 'a' <= b && b <= 'z' }

func capitalizeASCII(s string) string {
	if s == "" {
		return s
	}
	b := s[0]
	if isLowerASCII(b) {
		b -= 'a' - 'A'
	}
	return string(b) + s[1:]
}

func startsWithIsPrefixed(s string) bool {
	return strings.HasPrefix(s, "is") && len(s) > 2 && !isLowerASCII(s[2])
}

// GetterName is JvmAbi.getterName.
func GetterName(property sema.Name) string {
	s := property.String()
	if startsWithIsPrefixed(s) {
		return s
	}
	return "get" + capitalizeASCII(s)
}

// SetterName is JvmAbi.setterName.
func SetterName(property sema.Name) string {
	s := property.String()
	if startsWithIsPrefixed(s) {
		return "set" + s[2:]
	}
	return "set" + capitalizeASCII(s)
}

func (s *JavaClassUseSiteMemberScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	for _, x := range s.entry(name, OverriddenFunction).members {
		p(x)
	}
}
func (s *JavaClassUseSiteMemberScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	for _, x := range s.entry(name, OverriddenProperty).members {
		p(x)
	}
}
func (s *JavaClassUseSiteMemberScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	if _, ok := s.classifierNames[name]; !ok {
		return
	}
	if id, ok := s.members.Classifiers[name]; ok {
		if c, ok := s.ss.Env.ClassSymbol(id); ok {
			p(ClassifierSymbol{Class: c}, EmptySubstitutor)
			return
		}
	}
	s.context.processClassifiersByNameWithSubstitution(name, p)
}
func (s *JavaClassUseSiteMemberScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	for _, c := range s.members.Constructors {
		p(c)
	}
}
func (s *JavaClassUseSiteMemberScope) CallableNames() NameSet   { return s.callableNames }
func (s *JavaClassUseSiteMemberScope) ClassifierNames() NameSet { return s.classifierNames }
func (s *JavaClassUseSiteMemberScope) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenFunction, p)
}
func (s *JavaClassUseSiteMemberScope) ProcessDirectOverriddenPropertiesWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenProperty, p)
}
func (s *JavaClassUseSiteMemberScope) Describe() string {
	return "Java use site scope of " + FirClassIdString(s.Class.ClassId())
}

// ----------------------------------------------------------------------------- enhancement scope

// JavaClassMembersEnhancementScope is JavaClassMembersEnhancementScope.
type JavaClassMembersEnhancementScope struct {
	baseScope
	ss                 *ScopeSession
	owner              sema.ClassSymbol
	UseSite            *JavaClassUseSiteMemberScope
	enhancedToOriginal shardedMap[sema.CallableSymbol, sema.CallableSymbol]
}

func (s *JavaClassMembersEnhancementScope) enhance(original sema.CallableSymbol, kind OverriddenKind, hasKind bool) sema.CallableSymbol {
	storage := s.ss.enhancedStorage()
	var enhanced sema.CallableSymbol
	if info := firjava.JavaMemberInfo(original); info != nil && info.Class == s.owner {
		var overridden []sema.CallableSymbol
		if hasKind {
			overridden = s.UseSite.directOverriddenMembers(original, kind)
		}
		enhanced = storage.Enhanced(original, overridden)
	} else if a, ok := s.ownSyntheticPropertyAccessors(original); ok {
		// FirSyntheticProperty: its Java accessors are enhanced against the properties it
		// overrides.
		overridden := s.UseSite.directOverriddenMembers(original, OverriddenProperty)
		if a.Getter == 0 {
			panic(fmt.Sprintf("memberscope: synthetic property %v without a getter", original.Data().Id))
		}
		g := storage.Enhanced(a.Getter, overridden)
		var st sema.CallableSymbol
		if a.Setter != 0 {
			st = storage.Enhanced(a.Setter, overridden)
		}
		if g == a.Getter && st == a.Setter {
			return original
		}
		enhanced = JavaOverriddenSyntheticPropertyWithAccessors(original, g, st)
	} else if hasKind && kind == OverriddenFunction && s.isEnhanceableIntersection(original) {
		enhanced = storage.EnhancedIntersectionOverride(original, s.UseSite.directOverriddenMembers(original, OverriddenFunction))
	} else {
		return original
	}
	if enhanced != original {
		s.enhancedToOriginal.insertIfAbsent(enhanced, original)
		registerJavaDeferredReturnType(enhanced)
	}
	return enhanced
}

// registerJavaDeferredReturnType: an enhanced Java member (or the getter of an enhanced
// synthetic property) whose return type waits for implicit types of overridden members gets its
// deferredCallableCopyReturnType.
func registerJavaDeferredReturnType(s sema.CallableSymbol) {
	if f := firjava.DeferredReturnTypeOf(s); f != nil {
		registerExtras(s, &DeferredReturnType{JavaEnhancement: f}, &CopySpec{})
	}
	if a, ok := SyntheticPropertyAccessors(s); ok && a.Getter != 0 {
		if f := firjava.DeferredReturnTypeOf(a.Getter); f != nil {
			registerExtras(a.Getter, &DeferredReturnType{JavaEnhancement: f}, &CopySpec{})
			// The synthetic property's type is its getter's.
			registerExtras(s, &DeferredReturnType{JavaEnhancement: f}, &CopySpec{})
		}
	}
}

// ownSyntheticPropertyAccessors are the accessors of a FirJavaOverriddenSyntheticPropertySymbol
// of this class.
func (s *JavaClassMembersEnhancementScope) ownSyntheticPropertyAccessors(x sema.CallableSymbol) (sema.PropertyAccessors, bool) {
	if x.Kind() != sema.CallableSyntheticProperty || x.Data().Id.Class != s.owner.ClassId() {
		return sema.PropertyAccessors{}, false
	}
	return SyntheticPropertyAccessors(x)
}

// isEnhanceableIntersection: an intersection override of this class (not an inherited one)
// whose key is an enhanced Java member.
func (s *JavaClassMembersEnhancementScope) isEnhanceableIntersection(x sema.CallableSymbol) bool {
	t := x.Data().DispatchReceiverType
	return IsIntersectionOverride(x) && t != 0 && classIdOf(t) == s.owner.ClassId() && firjava.EnhancedMemberInfoOf(UnwrapFakeOverrides(x)) != nil
}

func (s *JavaClassMembersEnhancementScope) original(x sema.CallableSymbol) sema.CallableSymbol {
	if o, ok := s.enhancedToOriginal.get(x); ok {
		return o
	}
	return x
}

func (s *JavaClassMembersEnhancementScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.UseSite.ProcessFunctionsByName(name, func(o sema.CallableSymbol) { p(s.enhance(o, OverriddenFunction, true)) })
}
func (s *JavaClassMembersEnhancementScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.UseSite.ProcessPropertiesByName(name, func(o sema.CallableSymbol) { p(s.enhance(o, 0, false)) })
}
func (s *JavaClassMembersEnhancementScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.UseSite.ProcessClassifiersByNameWithSubstitution(name, p)
}
func (s *JavaClassMembersEnhancementScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.UseSite.ProcessDeclaredConstructors(func(o sema.CallableSymbol) { p(s.enhance(o, 0, false)) })
}
func (s *JavaClassMembersEnhancementScope) CallableNames() NameSet { return s.UseSite.CallableNames() }
func (s *JavaClassMembersEnhancementScope) ClassifierNames() NameSet {
	return s.UseSite.ClassifierNames()
}
func (s *JavaClassMembersEnhancementScope) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.UseSite.processDirectOverridden(s.original(f), OverriddenFunction, p)
}
func (s *JavaClassMembersEnhancementScope) ProcessDirectOverriddenPropertiesWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.UseSite.processDirectOverridden(s.original(f), OverriddenProperty, p)
}
func (s *JavaClassMembersEnhancementScope) Describe() string {
	return "Java enhancement scope for " + FirClassIdString(s.owner.ClassId())
}

// ----------------------------------------------------------------------------- annotations

// JavaAnnotationSyntheticPropertiesScope is JavaAnnotationSyntheticPropertiesScope: the methods
// of a Java annotation class are its properties (annotation.value).
type JavaAnnotationSyntheticPropertiesScope struct {
	baseScope
	owner    sema.ClassSymbol
	delegate *JavaClassMembersEnhancementScope
	names    map[sema.Name]bool
}

func (s *JavaAnnotationSyntheticPropertiesScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	if s.names[name] {
		return
	}
	s.delegate.ProcessFunctionsByName(name, p)
}
func (s *JavaAnnotationSyntheticPropertiesScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	if !s.names[name] {
		return
	}
	s.delegate.ProcessFunctionsByName(name, func(f sema.CallableSymbol) { p(JavaAnnotationSyntheticProperty(s.owner, f)) })
}
func (s *JavaAnnotationSyntheticPropertiesScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.delegate.ProcessClassifiersByNameWithSubstitution(name, p)
}
func (s *JavaAnnotationSyntheticPropertiesScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.delegate.ProcessDeclaredConstructors(p)
}
func (s *JavaAnnotationSyntheticPropertiesScope) CallableNames() NameSet {
	return s.delegate.CallableNames()
}
func (s *JavaAnnotationSyntheticPropertiesScope) ClassifierNames() NameSet {
	return s.delegate.ClassifierNames()
}
func (s *JavaAnnotationSyntheticPropertiesScope) ProcessDirectOverriddenFunctionsWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return None
}
func (s *JavaAnnotationSyntheticPropertiesScope) ProcessDirectOverriddenPropertiesWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return None
}
func (s *JavaAnnotationSyntheticPropertiesScope) Describe() string {
	return "Java annotation synthetic properties scope for " + FirClassIdString(s.owner.ClassId())
}

// ----------------------------------------------------------------------------- static scope

// JavaClassStaticScope is JavaClassStaticEnhancementScope over JavaClassStaticUseSiteScope.
type JavaClassStaticScope struct {
	baseScope
	ss               *ScopeSession
	class            sema.ClassSymbol
	members          *sema.ClassMembers
	superClassScope  *JavaClassStaticScope
	superTypesScopes []*JavaClassStaticScope
	overrideChecker  *JavaOverrideChecker
	callableNames    NameSet
	classifierNames  NameSet
}

// JavaStaticCallableMemberScope is JavaScopeProvider.getStaticCallableMemberScope (nil: none).
func (ss *ScopeSession) JavaStaticCallableMemberScope(c sema.ClassSymbol) NamesAwareScope {
	if s := ss.javaStaticScope(c, nil); s != nil {
		return s
	}
	return nil
}

func (ss *ScopeSession) javaStaticScope(c sema.ClassSymbol, visited []sema.ClassSymbol) *JavaClassStaticScope {
	if firjava.JavaClassInfo(c) == nil {
		return nil
	}
	for _, v := range visited {
		if v == c {
			return nil
		}
	}
	if s, ok := ss.java.statics.get(c); ok {
		return s
	}
	visited = append(visited, c)
	env := ss.Env
	ids := sema.StandardClassIDs()
	// findJavaSuperClass.
	var superClass sema.ClassSymbol
	for current := c; ; {
		var next sema.ClassSymbol
		for _, x := range supertypeClasses(env, current) {
			if l := x.Data().Like; x.ClassId() != ids.Any && l.Tag == sema.LikeClass && l.Class == sema.KindClass {
				next = x
				break
			}
		}
		if next == 0 {
			break
		}
		if next.Data().Origin.IsJava() {
			superClass = next
			break
		}
		current = next
	}
	var superClassScope *JavaClassStaticScope
	if superClass != 0 {
		superClassScope = ss.javaStaticScope(superClass, visited)
	}
	// findClosestJavaSuperTypes.
	var closest []sema.ClassSymbol
	stack := supertypeClasses(env, c)
	seen := map[sema.ClassSymbol]bool{}
	for len(stack) > 0 {
		x := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if seen[x] {
			continue
		}
		seen[x] = true
		if x.Data().Origin.IsJava() {
			closest = append(closest, x)
		} else {
			stack = append(stack, supertypeClasses(env, x)...)
		}
	}
	var superTypesScopes []*JavaClassStaticScope
	for _, x := range closest {
		if s := ss.javaStaticScope(x, visited); s != nil {
			superTypesScopes = append(superTypesScopes, s)
		}
	}
	members := javaMembers(c)
	s := &JavaClassStaticScope{ss: ss, class: c, members: members, superClassScope: superClassScope, superTypesScopes: superTypesScopes,
		overrideChecker: NewJavaOverrideChecker(env, nil, false, false), callableNames: NameSet{}, classifierNames: NameSet{}}
	for n := range members.StaticCallables {
		s.callableNames[n] = struct{}{}
	}
	for n := range members.Classifiers {
		s.classifierNames[n] = struct{}{}
	}
	for _, x := range superTypesScopes {
		for n := range x.callableNames {
			s.callableNames[n] = struct{}{}
		}
		for n := range x.classifierNames {
			s.classifierNames[n] = struct{}{}
		}
	}
	return ss.java.statics.insertIfAbsent(c, s)
}

func (s *JavaClassStaticScope) enhance(x sema.CallableSymbol) sema.CallableSymbol {
	if info := firjava.JavaMemberInfo(x); info != nil && info.Class == s.class {
		return s.ss.enhancedStorage().Enhanced(x, nil)
	}
	return x
}

func (s *JavaClassStaticScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	var superClass []sema.CallableSymbol
	if s.superClassScope != nil {
		s.superClassScope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) { superClass = append(superClass, f) })
	}
	var result []sema.CallableSymbol
	for _, f := range s.members.StaticCallables[name] {
		if f.Kind() != sema.CallableFunction {
			continue
		}
		result = append(result, f)
		kept := superClass[:0]
		for _, b := range superClass {
			if !s.overrideChecker.IsOverriddenFunction(f, b) {
				kept = append(kept, b)
			}
		}
		superClass = kept
	}
	for _, f := range result {
		p(s.enhance(f))
	}
	for _, f := range superClass {
		p(f)
	}
}

func (s *JavaClassStaticScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	found := false
	for _, x := range s.members.StaticCallables[name] {
		switch x.Kind() {
		case sema.CallableField, sema.CallableEnumEntry, sema.CallableProperty:
			found = true
			p(s.enhance(x))
		}
	}
	if found {
		return
	}
	for _, x := range s.superTypesScopes {
		x.ProcessPropertiesByName(name, p)
	}
}

func (s *JavaClassStaticScope) CallableNames() NameSet   { return s.callableNames }
func (s *JavaClassStaticScope) ClassifierNames() NameSet { return s.classifierNames }
