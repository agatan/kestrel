package memberscope

// Port of FirSyntheticPropertiesScope (compiler/fir/resolve/.../scopes/impl/
// FirSyntheticPropertiesScope.kt) via crates/kestrel_resolve/src/java/synthetic.rs: the synthetic
// properties of Java getters/setters (`obj.name` for `getName()`/`setName(..)`) over a base
// use-site scope.

import (
	"sync"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type getterCompatibility uint8

const (
	getterIncompatible getterCompatibility = iota
	getterHasKotlinOrigin
	getterHasJavaOrigin
)

// SyntheticPropertiesScope is FirSyntheticPropertiesScope.
type SyntheticPropertiesScope struct {
	baseScope
	env                  Env
	BaseScope            TypeScope
	DispatchReceiverType sema.TypeId
	settings             *firjava.LanguageSettings
	// IsSuperCall: the scope of a `super` receiver.
	IsSuperCall bool
	// callableNames are computed on first use: most scopes are asked for a few names only.
	namesOnce     sync.Once
	callableNames NameSet
}

// NewSyntheticPropertiesScope is FirSyntheticPropertiesScope.createIfSyntheticNamesProviderIsDefined.
func NewSyntheticPropertiesScope(env Env, base TypeScope, dispatchReceiverType sema.TypeId, isSuperCall bool) *SyntheticPropertiesScope {
	return &SyntheticPropertiesScope{env: env, BaseScope: base, DispatchReceiverType: dispatchReceiverType,
		settings: firjava.NewLanguageSettings(env.LanguageVersion()), IsSuperCall: isSuperCall}
}

func (s *SyntheticPropertiesScope) ctx() ts.Context { return ts.NewContext(s.env) }

func (s *SyntheticPropertiesScope) shouldSearchForJavaRecordComponents() bool {
	id := classIdOf(s.DispatchReceiverType.LowerBoundIfFlexible())
	if id == 0 {
		return true
	}
	c, ok := s.env.ClassSymbol(id)
	if !ok {
		return true
	}
	info := firjava.JavaClassInfo(c)
	return info != nil && info.Java.IsRecord
}

// isJavaRecordComponent (fake overrides copy the attribute of their original).
func isJavaRecordComponent(f sema.CallableSymbol) bool {
	f = UnwrapFakeOverrides(f)
	if e := firjava.EnhancedMemberInfoOf(f); e != nil {
		f = e.Unenhanced
	}
	m := firjava.JavaMemberInfo(f)
	return m != nil && m.IsJavaRecordComponent
}

func (s *SyntheticPropertiesScope) checkGetAndCreateSynthetic(property, getterName sema.Name, getter sema.CallableSymbol, needSetter bool, processor func(sema.CallableSymbol)) {
	g := getter.Data()
	if len(g.TypeParameters) != 0 || g.Kind != sema.CallableFunction {
		return
	}
	sig, ok := g.Signature.Get()
	if !ok || sig == nil || len(sig.ValueParameters) != 0 || sig.Receiver != 0 || len(sig.ContextParameters) != 0 {
		return
	}
	if st, ok := g.Status.Get(); ok && st.Has(sema.StatusStatic) {
		return
	}
	compatibility, deprecatedOverrideOfHidden, originalJavaGetter := s.getterCompatibility(getter)
	if compatibility == getterIncompatible {
		return
	}
	// (getter.returnTypeRef as? FirResolvedTypeRef)?.coneType: a Kotlin override with an
	// implicit return type may not be resolved yet; it is computed when a setter is looked for
	// (tryCalculateReturnTypeOrNull, error types ignored).
	getterReturnType, hasReturnType := g.ReturnType.Get()
	if !hasReturnType && needSetter {
		if t, ok := s.env.ResolveImplicitReturnType(getter); ok && !t.IsError() {
			getterReturnType, hasReturnType = t, true
		}
	}
	// void getters (non-enhanced not-null Unit) make no property.
	forUnitCheck, hasForUnitCheck := getterReturnType, hasReturnType
	if originalJavaGetter != 0 {
		if t, ok := originalJavaGetter.Data().ReturnType.Get(); ok {
			forUnitCheck, hasForUnitCheck = t, true
		}
	}
	if hasForUnitCheck && classIdOf(forUnitCheck.LowerBoundIfFlexible()) == sema.StandardClassIDs().Unit && !ts.HasEnhancedNullability(forUnitCheck) {
		return
	}
	var matchingSetter sema.CallableSymbol
	if needSetter && hasReturnType {
		s.BaseScope.ProcessFunctionsByName(SetMethodName(getterName), func(setter sema.CallableSymbol) {
			if matchingSetter != 0 {
				return
			}
			sd := setter.Data()
			if len(sd.TypeParameters) != 0 {
				return
			}
			if st, ok := sd.Status.Get(); ok && st.Has(sema.StatusStatic) {
				return
			}
			ss, ok := sd.Signature.Get()
			if !ok || ss == nil || len(ss.ValueParameters) != 1 || ss.ValueParameters[0].VarargElement != 0 {
				return
			}
			if s.setterTypeIsConsistent(property, getter, getterReturnType, setter, ss.ValueParameters[0].Type) {
				matchingSetter = setter
			}
		})
	}
	// getter.symbol.originalOrSelf().dispatchReceiverClassLookupTagOrNull(): the class of the
	// original getter, not of its substitution override (whose package can differ).
	original := OriginalOrSelf(getter)
	class := original.Data().DispatchClass
	if class == 0 {
		class = ContainingClassLookupTag(original)
	}
	id := g.Id
	id.Name = property
	if class != 0 {
		id = sema.MemberCallableId(class, property)
	}
	symbol := buildSyntheticProperty(s.env.SessionId(), id, property, getter, matchingSetter, nil, deprecatedOverrideOfHidden)
	simpleSynthetic.insertIfAbsent(symbol, struct{}{})
	processor(symbol)
}

// setterTypeIsConsistent is setterTypeIsConsistentWithGetterType: equal types, or a setter
// parameter that is a supertype of the getter's return type when an overridden synthetic
// property of a supertype has that setter (or the one it overrides) as its setter.
func (s *SyntheticPropertiesScope) setterTypeIsConsistent(property sema.Name, getter sema.CallableSymbol, getterReturnType sema.TypeId, setter sema.CallableSymbol, setterParameterType sema.TypeId) bool {
	ctx := s.ctx()
	if ts.EqualTypesCtx(ctx, getterReturnType, setterParameterType, false, false) {
		return true
	}
	if !ts.IsSubtypeOfCtx(ctx, getterReturnType, setterParameterType, false) {
		return false
	}
	processOverrides := func(start, setterToCompare sema.CallableSymbol) bool {
		hasMatchingSetter := false
		ProcessDirectOverriddenWithBaseScope(s.BaseScope, OverriddenFunction, start, func(symbol sema.CallableSymbol, scope TypeScope) ProcessorAction {
			if hasMatchingSetter {
				return Stop
			}
			// symbol.dispatchReceiverType (implicit as the dispatch class of source members).
			base := symbol.Data().DispatchReceiverType
			if base == 0 {
				if dc := symbol.Data().DispatchClass; dc != 0 {
					if c, ok := s.env.ClassSymbol(dc); ok {
						base = firjava.DefaultType(c)
					}
				}
			}
			if base == 0 {
				return Next
			}
			target := setterToCompare
			if target == 0 {
				target = symbol
			}
			found := false
			NewSyntheticPropertiesScope(s.env, scope, base, s.IsSuperCall).ProcessPropertiesByName(property, func(p sema.CallableSymbol) {
				if a, ok := p.Data().Accessors.Get(); ok && a.Setter == target {
					found = true
				}
			})
			if found {
				hasMatchingSetter = true
				return Stop
			}
			return Next
		})
		return hasMatchingSetter
	}
	return processOverrides(setter, 0) || processOverrides(getter, setter)
}

// getterCompatibility is computeGetterCompatibility (requires the base scope prewarmed for the
// getter's name): the compatibility, deprecatedOverrideOfHidden and the original Java getter.
func (s *SyntheticPropertiesScope) getterCompatibility(getter sema.CallableSymbol) (getterCompatibility, bool, sema.CallableSymbol) {
	kotlinBaseAllowed := !s.settings.Supports(firjava.DontCreateSyntheticPropertiesWithoutBaseJavaGetter)
	result := getterIncompatible
	var originalJavaGetter sema.CallableSymbol
	hiddenEverywhereBesideSuperCalls, deprecatedOverrideOfHidden := false, false
	type entry struct {
		symbol       sema.CallableSymbol
		scope        TypeScope
		isOverridden bool
	}
	visited := map[MemberWithBaseScope]struct{}{}
	stack := []entry{{getter, s.BaseScope, false}}
	for len(stack) > 0 {
		e := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		switch HiddenStatusOfCall(e.symbol, s.IsSuperCall, e.isOverridden) {
		case CallHidden:
			hiddenEverywhereBesideSuperCalls = true
		case CallVisibleWithDeprecation:
			deprecatedOverrideOfHidden = true
		}
		overridden := GetDirectOverriddenMembersWithBaseScope(e.scope, e.symbol)
		// Members of mapped built-ins (JvmMappedScope) are copies of the JDK methods with their
		// (Enhancement) origin.
		d := e.symbol.Data()
		isMappedJdkCopy := d.Origin.IsJava() && d.Original != 0 && firjava.EnhancedMemberInfoOf(d.Original) != nil
		if firjava.EnhancedMemberInfoOf(e.symbol) != nil || isMappedJdkCopy {
			potential := getterIncompatible
			switch {
			case len(overridden) == 0:
				originalJavaGetter = e.symbol
				potential = getterHasJavaOrigin
			case kotlinBaseAllowed:
				potential = getterHasKotlinOrigin
			}
			result = max(result, potential)
		}
		for _, m := range overridden {
			if _, ok := visited[m]; !ok {
				visited[m] = struct{}{}
				stack = append(stack, entry{m.Member, m.BaseScope, true})
			}
		}
	}
	if hiddenEverywhereBesideSuperCalls {
		result = getterIncompatible
	}
	return result, deprecatedOverrideOfHidden, originalJavaGetter
}

func (s *SyntheticPropertiesScope) ProcessPropertiesByName(name sema.Name, processor func(sema.CallableSymbol)) {
	getterFound := false
	var getters []sema.CallableSymbol
	for _, getterName := range PossibleGetMethodNames(name) {
		getters = getters[:0]
		s.BaseScope.ProcessFunctionsByName(getterName, func(g sema.CallableSymbol) { getters = append(getters, g) })
		for _, g := range getters {
			getterFound = true
			s.checkGetAndCreateSynthetic(name, getterName, g, true, processor)
		}
	}
	if !getterFound && s.shouldSearchForJavaRecordComponents() {
		var candidates []sema.CallableSymbol
		s.BaseScope.ProcessFunctionsByName(name, func(g sema.CallableSymbol) { candidates = append(candidates, g) })
		for _, g := range candidates {
			if isJavaRecordComponent(g) {
				s.checkGetAndCreateSynthetic(name, name, g, false, processor)
			}
		}
	}
}

func (s *SyntheticPropertiesScope) CallableNames() NameSet {
	s.namesOnce.Do(func() {
		names := NameSet{}
		for n := range s.BaseScope.CallableNames() {
			for _, c := range PropertyNamesCandidatesByAccessorName(n) {
				names[c] = struct{}{}
			}
		}
		s.callableNames = names
	})
	return s.callableNames
}

func (s *SyntheticPropertiesScope) ClassifierNames() NameSet { return emptyNames }
