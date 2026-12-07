package memberscope

// Port of FirUnstableSmartcastTypeScope.kt via
// crates/kestrel_resolve/src/scopes/member/unstable_smartcast.rs.
//
// The member scope of an unstable smart cast receiver: the members of the original type, then the
// members only the smart cast type has. Resolution rejects the latter with UnstableSmartCast
// (SMARTCAST_IMPOSSIBLE instead of UNRESOLVED_REFERENCE). Upstream records the members from the
// smart cast scope in a mutable set of the scope instance; here a scope is shared per (smart cast
// scope, original scope) pair and IsSymbolFromUnstableSmartcast asks whether the original scope
// returns the symbol for its name (the scopes cache their results, so the answer is stable).

import (
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

// UnstableSmartcastTypeScope is FirUnstableSmartcastTypeScope.
type UnstableSmartcastTypeScope struct {
	baseScope
	smartcast, original TypeScope
	callableOnce        sync.Once
	callableNames       NameSet
	classifierOnce      sync.Once
	classifierNames     NameSet
}

type scopePair struct{ smartcast, original TypeScope }

var unstableSmartcastScopes sync.Map // scopePair → *UnstableSmartcastTypeScope

// UnstableSmartcastScope is FirSmartCastExpression.smartcastScope of an unstable smart cast.
func UnstableSmartcastScope(smartcast, original TypeScope) TypeScope {
	key := scopePair{smartcast, original}
	if s, ok := unstableSmartcastScopes.Load(key); ok {
		return s.(*UnstableSmartcastTypeScope)
	}
	s, _ := unstableSmartcastScopes.LoadOrStore(key, &UnstableSmartcastTypeScope{smartcast: smartcast, original: original})
	return s.(*UnstableSmartcastTypeScope)
}

// IsSymbolFromUnstableSmartcast is (originScope as? FirUnstableSmartcastTypeScope)?.
// isSymbolFromUnstableSmartcast(symbol). A synthetic property is from the unstable smart cast
// when its getter is (Synthetics.kt).
func IsSymbolFromUnstableSmartcast(scope TypeScope, s sema.CallableSymbol) bool {
	u, ok := scope.(*UnstableSmartcastTypeScope)
	if !ok {
		return false
	}
	functions := false
	switch s.Kind() {
	case sema.CallableSyntheticProperty:
		a, ok := s.Data().Accessors.Get()
		if !ok || a.Getter == 0 {
			return false
		}
		s, functions = a.Getter, true
	case sema.CallableFunction:
		functions = true
	}
	inOriginal := false
	find := func(x sema.CallableSymbol) { inOriginal = inOriginal || x == s }
	if functions {
		u.original.ProcessFunctionsByName(s.Name(), find)
	} else {
		u.original.ProcessPropertiesByName(s.Name(), find)
	}
	return !inOriginal
}

func (u *UnstableSmartcastTypeScope) processComposite(name sema.Name, functions bool, processor func(sema.CallableSymbol)) {
	process := func(scope TypeScope, p func(sema.CallableSymbol)) {
		if functions {
			scope.ProcessFunctionsByName(name, p)
		} else {
			scope.ProcessPropertiesByName(name, p)
		}
	}
	var unique []sema.CallableSymbol
	process(u.original, func(s sema.CallableSymbol) {
		unique = append(unique, s)
		processor(s)
	})
	process(u.smartcast, func(s sema.CallableSymbol) {
		for _, x := range unique {
			if x == s {
				return
			}
		}
		processor(s)
	})
}

func (u *UnstableSmartcastTypeScope) processDirectOverridden(original sema.CallableSymbol, functions bool, processor func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	process := func(scope TypeScope, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
		if functions {
			return scope.ProcessDirectOverriddenFunctionsWithBaseScope(original, p)
		}
		return scope.ProcessDirectOverriddenPropertiesWithBaseScope(original, p)
	}
	var unique []sema.CallableSymbol
	if process(u.original, func(s sema.CallableSymbol, base TypeScope) ProcessorAction {
		unique = append(unique, s)
		return processor(s, base)
	}).stop() {
		return Stop
	}
	if process(u.smartcast, func(s sema.CallableSymbol, base TypeScope) ProcessorAction {
		// Underlying scopes may return the symbol itself until the real overridden one.
		if s == original {
			return Next
		}
		for _, x := range unique {
			if x == s {
				return Next
			}
		}
		return processor(s, base)
	}).stop() {
		return Stop
	}
	return Next
}

func (u *UnstableSmartcastTypeScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, processor func(ClassifierSymbol, *Substitutor)) {
	u.original.ProcessClassifiersByNameWithSubstitution(name, processor)
	u.smartcast.ProcessClassifiersByNameWithSubstitution(name, processor)
}

func (u *UnstableSmartcastTypeScope) ProcessFunctionsByName(name sema.Name, processor func(sema.CallableSymbol)) {
	u.processComposite(name, true, processor)
}

func (u *UnstableSmartcastTypeScope) ProcessPropertiesByName(name sema.Name, processor func(sema.CallableSymbol)) {
	u.processComposite(name, false, processor)
}

func unionNameSets(a, b NameSet) NameSet {
	out := make(NameSet, len(a)+len(b))
	for n := range a {
		out[n] = struct{}{}
	}
	for n := range b {
		out[n] = struct{}{}
	}
	return out
}

func (u *UnstableSmartcastTypeScope) CallableNames() NameSet {
	u.callableOnce.Do(func() { u.callableNames = unionNameSets(u.original.CallableNames(), u.smartcast.CallableNames()) })
	return u.callableNames
}

func (u *UnstableSmartcastTypeScope) ClassifierNames() NameSet {
	u.classifierOnce.Do(func() { u.classifierNames = unionNameSets(u.original.ClassifierNames(), u.smartcast.ClassifierNames()) })
	return u.classifierNames
}

func (u *UnstableSmartcastTypeScope) MayContainName(name sema.Name) bool {
	return u.original.MayContainName(name) || u.smartcast.MayContainName(name)
}

func (u *UnstableSmartcastTypeScope) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, processor func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return u.processDirectOverridden(f, true, processor)
}

func (u *UnstableSmartcastTypeScope) ProcessDirectOverriddenPropertiesWithBaseScope(p sema.CallableSymbol, processor func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return u.processDirectOverridden(p, false, processor)
}

func (u *UnstableSmartcastTypeScope) Describe() string {
	return "UnstableSmartcastTypeScope(" + u.smartcast.Describe() + ", " + u.original.Describe() + ")"
}
