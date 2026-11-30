package oracle

// Member scope dumps: the Go form of `ktrs-oracle member-scopes` (crates/ktrs_oracle/src/scope_dump.rs).

import (
	"fmt"
	"slices"
	"strings"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/resolve/library"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// libScopeEnv is the library session as a scope environment.
type libScopeEnv struct {
	*firjava.LibrarySession
}

func (libScopeEnv) SessionId() sema.SessionId                             { return 1 }
func (libScopeEnv) HirFile(sema.SessionId, sema.FileId) (*hir.File, bool) { return nil, false }
func (libScopeEnv) LanguageVersion() ts.LanguageVersion                   { return ts.LatestStable }
func (libScopeEnv) PlatformOverridabilityRules() memberscope.PlatformSpecificOverridabilityRules {
	return nil
}
func (libScopeEnv) IsFriendModule(memberscope.ModuleKey) bool { return false }
func (libScopeEnv) ResolveImplicitReturnType(sema.CallableSymbol) (sema.TypeId, bool) {
	return 0, false
}

// MemberScopes are the scopes of a library session.
type MemberScopes struct {
	Providers *firjava.LibraryProviders
	env       libScopeEnv
	SS        *memberscope.ScopeSession
}

func NewMemberScopes(roots []string) *MemberScopes {
	cp := classpath.New(roots, classpath.DefaultOptions())
	p := firjava.NewLibraryProviders(cp, nil, library.RustOracleOptions(), firjava.NewLanguageSettings(ts.LatestStable))
	env := libScopeEnv{p.Session}
	return &MemberScopes{Providers: p, env: env, SS: memberscope.NewScopeSession(env)}
}

var syntheticKindNames = [...]string{"DataClassMember", "EnumMember", "SamConstructor", "JavaSyntheticProperty", "FakeOverride",
	"SubstitutionOverrideCallSite", "IntersectionOverride", "InlineClassMember", "Delegated", "FakeFunction", "TypeAliasConstructor", "Other"}

var jdkStatusNames = [...]string{memberscope.JdkHidden: "Hidden", memberscope.JdkVisible: "Visible", memberscope.JdkDrop: "Drop",
	memberscope.JdkHiddenInDeclaringClassOnly: "HiddenInDeclaringClassOnly", memberscope.JdkHiddenFake: "HiddenFake"}

func originTag(o sema.Origin) string {
	switch o.Kind {
	case sema.OriginSource:
		return "source"
	case sema.OriginLocal:
		return "local"
	case sema.OriginLibrary:
		return "library"
	case sema.OriginJava:
		return "java"
	case sema.OriginJavaSource:
		return "java-source"
	case sema.OriginBuiltIns:
		return "builtins"
	case sema.OriginSynthetic:
		return "synthetic:" + syntheticKindNames[o.Synthetic]
	}
	return "plugin"
}

func scopeTag(s sema.CallableSymbol) string {
	d := s.Data()
	var b strings.Builder
	b.WriteString(originTag(d.Origin) + " ")
	if d.Id.Class != 0 {
		b.WriteString(d.Id.Class.String() + "." + d.Id.Name.String())
	} else {
		b.WriteString(d.Id.Package.SlashString() + "/" + d.Id.Name.String())
	}
	if d.DispatchReceiverType != 0 {
		b.WriteString(" dispatch=" + library.RenderType(d.DispatchReceiverType))
	}
	if memberscope.IsHiddenToOvercomeSignatureClash(s) {
		b.WriteString(" hidden")
	}
	if st, ok := memberscope.HiddenEverywhereBesideSuperCallsStatus(s); ok {
		b.WriteString(" jdk=" + jdkStatusNames[st])
	}
	return b.String()
}

func sortedNames(ns memberscope.NameSet) []sema.Name {
	out := make([]sema.Name, 0, len(ns))
	for n := range ns {
		out = append(out, n)
	}
	slices.SortFunc(out, func(a, b sema.Name) int { return strings.Compare(a.String(), b.String()) })
	return out
}

func memberInto(b *strings.Builder, scope memberscope.TypeScope, kind string, s sema.CallableSymbol) {
	b.WriteString(kind + " " + scopeTag(s) + "\n")
	b.WriteString(library.RenderCallable(s))
	for _, o := range memberscope.GetDirectOverriddenMembersWithBaseScope(scope, s) {
		b.WriteString("  overrides " + scopeTag(o.Member) + " in " + o.BaseScope.Describe() + "\n")
	}
}

// MemberScopeDump is the Go form of `ktrs-oracle member-scopes`.
func MemberScopeDump(p *MemberScopes, queries []string) string {
	var b strings.Builder
	for _, q := range queries {
		id, ok := strings.CutPrefix(q, "class ")
		if !ok {
			b.WriteString("== bad query " + q + "\n")
			continue
		}
		b.WriteString("== class " + id + "\n")
		c, ok := p.env.ClassSymbol(sema.ParseClassId(id))
		if !ok {
			b.WriteString("absent\n")
			continue
		}
		scope := p.SS.UnsubstitutedScope(c)
		b.WriteString("scope " + scope.Describe() + "\n")
		for _, n := range sortedNames(scope.CallableNames()) {
			var fs, ps []sema.CallableSymbol
			scope.ProcessFunctionsByName(n, func(s sema.CallableSymbol) { fs = append(fs, s) })
			scope.ProcessPropertiesByName(n, func(s sema.CallableSymbol) { ps = append(ps, s) })
			for _, s := range fs {
				memberInto(&b, scope, "fun", s)
			}
			for _, s := range ps {
				memberInto(&b, scope, "prop", s)
			}
		}
		scope.ProcessDeclaredConstructors(func(s sema.CallableSymbol) {
			b.WriteString("ctor " + scopeTag(s) + "\n" + library.RenderCallable(s))
		})
		if info, ok := p.SS.ResolveFunctionTypeIfSamInterface(c); ok {
			b.WriteString("sam " + scopeTag(info.Symbol) + " " + library.RenderType(info.FunctionType) + "\n")
		}
		synthetic := memberscope.NewSyntheticPropertiesScope(p.env, scope, firjava.DefaultType(c), false)
		for _, n := range sortedNames(synthetic.CallableNames()) {
			synthetic.ProcessPropertiesByName(n, func(s sema.CallableSymbol) {
				b.WriteString("synthetic " + scopeTag(s) + "\n" + library.RenderCallable(s))
				if a, ok := s.Data().Accessors.Get(); ok {
					accessor := func(x sema.CallableSymbol) string {
						if x == 0 {
							return "-"
						}
						return scopeTag(x)
					}
					b.WriteString("  getter " + accessor(a.Getter) + "\n  setter " + accessor(a.Setter) + "\n")
				}
			})
		}
		if st := p.SS.JavaStaticCallableMemberScope(c); st != nil {
			for _, n := range sortedNames(st.CallableNames()) {
				st.ProcessFunctionsByName(n, func(s sema.CallableSymbol) {
					b.WriteString("static fun " + scopeTag(s) + "\n" + library.RenderCallable(s))
				})
				st.ProcessPropertiesByName(n, func(s sema.CallableSymbol) {
					b.WriteString("static prop " + scopeTag(s) + "\n" + library.RenderCallable(s))
				})
			}
		}
	}
	return b.String()
}

// MemberScopeLoadAll builds the scopes of every queried class and processes every name; the
// number of members (the Go form of `ktrs-oracle bench member-scopes`).
func MemberScopeLoadAll(roots, queries []string) int {
	p := NewMemberScopes(roots)
	n := 0
	for _, q := range queries {
		id, ok := strings.CutPrefix(q, "class ")
		if !ok {
			continue
		}
		c, ok := p.env.ClassSymbol(sema.ParseClassId(id))
		if !ok {
			continue
		}
		scope := p.SS.UnsubstitutedScope(c)
		for name := range scope.CallableNames() {
			scope.ProcessFunctionsByName(name, func(sema.CallableSymbol) { n++ })
			scope.ProcessPropertiesByName(name, func(sema.CallableSymbol) { n++ })
		}
	}
	return n
}

// CompareMemberScopes dumps the queries in Go and in the Rust oracle: the number of blocks and
// the mismatching blocks (Go, Rust) by header.
func CompareMemberScopes(oracle, dir string, roots, queries []string) (int, map[string][2]string, error) {
	goDump := MemberScopeDump(NewMemberScopes(roots), queries)
	cp, err := writeLines(dir, "member-scopes-classpath.txt", roots)
	if err != nil {
		return 0, nil, err
	}
	qf, err := writeLines(dir, "member-scopes-queries.txt", queries)
	if err != nil {
		return 0, nil, err
	}
	out, err := run(oracle, "member-scopes", cp, qf)
	if err != nil {
		return 0, nil, fmt.Errorf("member-scopes: %w", err)
	}
	goBlocks, rust := splitLibraryDump(goDump), splitLibraryDump(string(out))
	bad := map[string][2]string{}
	for k, g := range goBlocks {
		if rust[k] != g {
			bad[k] = [2]string{g, rust[k]}
		}
	}
	for k, r := range rust {
		if _, ok := goBlocks[k]; !ok {
			bad[k] = [2]string{"", r}
		}
	}
	return len(goBlocks), bad, nil
}
