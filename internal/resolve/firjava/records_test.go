package firjava_test

import (
	"testing"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

func recordConstructors(t *testing.T, src string) []sema.CallableSymbol {
	t.Helper()
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{{Name: "m", Language: resolver.DefaultLanguageVersionSettings(),
		Files: []resolver.MemoryFile{{Name: "r/R.java", Text: src}, {Name: "a.kt", Text: "package a\n"}}}}, nil, resolver.HarnessOptions{})
	if err != nil {
		t.Fatal(err)
	}
	c, ok := p.Resolver.ClassLike(0, sema.ParseClassId("r/R"))
	if !ok {
		t.Fatal("no record")
	}
	m, ok := firjava.ClassMembers(c)
	if !ok {
		t.Fatal("no members")
	}
	return m.Constructors
}

func params(c sema.CallableSymbol) []string {
	sig, _ := c.Data().Signature.Get()
	var out []string
	for _, p := range sig.ValueParameters {
		out = append(out, p.Name.String())
	}
	return out
}

// A compact canonical constructor is the primary constructor with the record components as
// parameters (PSI's LightCompactConstructorParameter), with its declared visibility; no implicit
// canonical constructor is generated.
func TestCompactRecordConstructor(t *testing.T) {
	cs := recordConstructors(t, "package r; public record R(int a, String b) { R { } }")
	if len(cs) != 1 {
		t.Fatalf("%d constructors", len(cs))
	}
	if got := params(cs[0]); len(got) != 2 || got[0] != "a" || got[1] != "b" {
		t.Fatalf("parameters %v", got)
	}
	st, _ := cs[0].Data().Status.Get()
	if mi := firjava.JavaMemberInfo(cs[0]); mi == nil || !mi.IsPrimary || st.Visibility == sema.Public {
		t.Fatalf("primary %v, visibility %v", mi != nil && mi.IsPrimary, st.Visibility)
	}
}

// An explicit canonical constructor is recognized by its parameter types, not its names.
func TestExplicitCanonicalRecordConstructor(t *testing.T) {
	cs := recordConstructors(t, "package r; public record R(int a) { public R(int x) { this.a = x; } }")
	if len(cs) != 1 || firjava.JavaMemberInfo(cs[0]) == nil || !firjava.JavaMemberInfo(cs[0]).IsPrimary {
		t.Fatalf("constructors %v", cs)
	}
}
