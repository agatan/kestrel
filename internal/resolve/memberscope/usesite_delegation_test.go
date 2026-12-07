package memberscope

import (
	"slices"
	"testing"

	"github.com/agatan/kestrel/internal/sema"
)

// fakeScope is a supertype scope with fixed members by name, in order.
type fakeScope struct {
	baseScope
	funs, props map[sema.Name][]sema.CallableSymbol
	// calls counts ProcessDirectOverridden* calls (the use-site scope must not descend).
	calls int
}

func (f *fakeScope) ProcessFunctionsByName(n sema.Name, p func(sema.CallableSymbol)) {
	for _, m := range f.funs[n] {
		p(m)
	}
}

func (f *fakeScope) ProcessPropertiesByName(n sema.Name, p func(sema.CallableSymbol)) {
	for _, m := range f.props[n] {
		p(m)
	}
}

func (f *fakeScope) CallableNames() NameSet {
	out := NameSet{}
	for n := range f.funs {
		out[n] = struct{}{}
	}
	for n := range f.props {
		out[n] = struct{}{}
	}
	return out
}

func (f *fakeScope) ClassifierNames() NameSet { return NameSet{} }
func (f *fakeScope) Describe() string         { return "fake" }
func (f *fakeScope) ProcessDirectOverriddenFunctionsWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	f.calls++
	return None
}
func (f *fakeScope) ProcessDirectOverriddenPropertiesWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	f.calls++
	return None
}

func callable(kind sema.CallableKind, name string) sema.CallableSymbol {
	return sema.AllocCallable(kind, sema.CallableId{Name: sema.NewName(name)}, sema.Origin{}, nil)
}

// useSite is a class use-site scope over the given supertype scopes, without declared members.
func useSite(supers ...TypeScope) *ClassUseSiteMemberScope {
	declared := &fakeScope{}
	names := unionNames(declared.CallableNames(), supers, NamesAwareScope.CallableNames)
	return &ClassUseSiteMemberScope{ss: &ScopeSession{}, superTypeScopes: supers, declaredMemberScope: declared,
		supertypeScopeContext: &TypeIntersectionScopeContext{Scopes: supers, forClassUseSiteScope: true},
		callableNames:         names, declaredMask: ^uint64(0)}
}

func collect(f func(sema.Name, func(sema.CallableSymbol)), n sema.Name) []sema.CallableSymbol {
	var out []sema.CallableSymbol
	f(n, func(s sema.CallableSymbol) { out = append(out, s) })
	return out
}

// A class with one supertype scope and no declared member of a name passes the supertype's
// members through, as the cached path builds them (constructors out; properties, then fields),
// for ProcessFunctionsByName, ProcessPropertiesByName and ProcessCallablesByNameOnce.
func TestSingleSupertypeDelegationMatchesTheCachedPath(t *testing.T) {
	n := sema.NewName("x")
	f1, f2, ctor := callable(sema.CallableFunction, "x"), callable(sema.CallableFunction, "x"), callable(sema.CallableConstructor, "x")
	field, prop, synth := callable(sema.CallableField, "x"), callable(sema.CallableProperty, "x"), callable(sema.CallableSyntheticProperty, "x")
	super := &fakeScope{funs: map[sema.Name][]sema.CallableSymbol{n: {f1, ctor, f2}}, props: map[sema.Name][]sema.CallableSymbol{n: {field, prop, synth}}}
	delegating := useSite(super)
	// Two supertype scopes (the second empty) take the cached path with the same results.
	cached := useSite(super, &fakeScope{})
	for _, c := range []struct {
		what string
		get  func(*ClassUseSiteMemberScope) func(sema.Name, func(sema.CallableSymbol))
	}{
		{"functions", func(s *ClassUseSiteMemberScope) func(sema.Name, func(sema.CallableSymbol)) {
			return s.ProcessFunctionsByName
		}},
		{"properties", func(s *ClassUseSiteMemberScope) func(sema.Name, func(sema.CallableSymbol)) {
			return s.ProcessPropertiesByName
		}},
		{"callables once", func(s *ClassUseSiteMemberScope) func(sema.Name, func(sema.CallableSymbol)) {
			return func(n sema.Name, p func(sema.CallableSymbol)) { s.ProcessCallablesByNameOnce(n, p) }
		}},
	} {
		got, want := collect(c.get(delegating), n), collect(c.get(cached), n)
		if !slices.Equal(got, want) || len(want) == 0 {
			t.Errorf("%s: delegated %v, cached %v", c.what, got, want)
		}
	}
	if got := collect(delegating.ProcessPropertiesByName, n); !slices.Equal(got, []sema.CallableSymbol{prop, synth, field}) {
		t.Errorf("properties then fields: %v", got)
	}
	if _, ok := delegating.functionsFromSupertypes.get(n); ok {
		t.Error("the delegated name was cached per class")
	}
}

// processDirectOverridden of a delegated name is one hop: the symbol itself with the supertype
// scope as its base scope, when the supertype scope has it among the members of that kind;
// Stop propagates, nothing is called otherwise, and nothing before the name was processed
// (as FIR's caches, filled by processing).
func TestDelegatedDirectOverriddenIsOneHop(t *testing.T) {
	n := sema.NewName("y")
	fun, other, prop := callable(sema.CallableFunction, "y"), callable(sema.CallableFunction, "y"), callable(sema.CallableProperty, "y")
	super := &fakeScope{funs: map[sema.Name][]sema.CallableSymbol{n: {fun}}, props: map[sema.Name][]sema.CallableSymbol{n: {prop}}}
	for _, s := range []*ClassUseSiteMemberScope{useSite(super), useSite(super, &fakeScope{})} {
		var seen []MemberWithBaseScope
		record := func(action ProcessorAction) func(sema.CallableSymbol, TypeScope) ProcessorAction {
			return func(m sema.CallableSymbol, base TypeScope) ProcessorAction {
				seen = append(seen, MemberWithBaseScope{m, base})
				return action
			}
		}
		// Not processed yet: nothing.
		if a := s.ProcessDirectOverriddenFunctionsWithBaseScope(fun, record(Next)); a != None || len(seen) != 0 {
			t.Fatalf("before processing: %v %v", a, seen)
		}
		collect(s.ProcessFunctionsByName, n)
		collect(s.ProcessPropertiesByName, n)
		if a := s.ProcessDirectOverriddenFunctionsWithBaseScope(fun, record(Next)); a != None ||
			!slices.Equal(seen, []MemberWithBaseScope{{fun, super}}) {
			t.Fatalf("one hop: %v %v", a, seen)
		}
		seen = nil
		if a := s.ProcessDirectOverriddenFunctionsWithBaseScope(fun, record(Stop)); a != Stop || len(seen) != 1 {
			t.Fatalf("Stop: %v %v", a, seen)
		}
		seen = nil
		if a := s.ProcessDirectOverriddenFunctionsWithBaseScope(other, record(Next)); a != None || len(seen) != 0 {
			t.Fatalf("a symbol the supertype does not have: %v %v", a, seen)
		}
		if a := s.ProcessDirectOverriddenPropertiesWithBaseScope(fun, record(Next)); a != None || len(seen) != 0 {
			t.Fatalf("a function asked as a property: %v %v", a, seen)
		}
		if a := s.ProcessDirectOverriddenPropertiesWithBaseScope(prop, record(Next)); a != None ||
			!slices.Equal(seen, []MemberWithBaseScope{{prop, super}}) {
			t.Fatalf("property one hop: %v %v", a, seen)
		}
	}
	if super.calls != 0 {
		t.Errorf("descended into the supertype scope's overridden members %d times", super.calls)
	}
}

// A declared member of the name keeps the cached path; the declared-name mask proves absent
// names without asking the declared scope.
func TestDeclaredNamesAreNotDelegated(t *testing.T) {
	n, m := sema.NewName("z"), sema.NewName("w")
	super := &fakeScope{funs: map[sema.Name][]sema.CallableSymbol{n: {callable(sema.CallableFunction, "z")}, m: {callable(sema.CallableFunction, "w")}}}
	s := useSite(super)
	s.declaredMemberScope = &fakeScope{funs: map[sema.Name][]sema.CallableSymbol{n: {callable(sema.CallableFunction, "z")}}}
	if !s.delegates(m, OverriddenFunction) || s.delegates(n, OverriddenFunction) {
		t.Fatal("a declared name was delegated, or an undeclared one was not")
	}
	s.declaredMask = nameBit(n)
	if !s.delegates(m, OverriddenFunction) && nameBit(m) != nameBit(n) {
		t.Fatal("the mask did not prove an absent name")
	}
}
