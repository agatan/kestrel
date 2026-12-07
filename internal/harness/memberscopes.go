package harness

// Member scope dumps: the Go form of `kestrel-oracle member-scopes` (crates/kestrel_oracle/src/scope_dump.rs).

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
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

// MemberScopeLoadAll builds the scopes of every queried class and processes every name; the
// number of members (the Go form of `kestrel-oracle bench member-scopes`).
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
