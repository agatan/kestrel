package resolver

// Port of scopes/member/resolver_env.rs: the member scope Env over a resolve session, and
// one scope session per resolve session.

import (
	"sync"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// ScopeEnv is the use-site session s of a resolver as member scopes see it.
type ScopeEnv struct {
	SessionEnv
}

func (e ScopeEnv) SessionId() sema.SessionId { return e.S }
func (e ScopeEnv) ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool) {
	return e.R.ClassLike(e.S, id)
}
func (e ScopeEnv) HirFile(_ sema.SessionId, file sema.FileId) (*hir.File, bool) {
	return e.R.HirFile(file), true
}
func (e ScopeEnv) LanguageVersion() ts.LanguageVersion { return e.R.Language(e.S).LanguageVersion }
func (e ScopeEnv) PlatformOverridabilityRules() memberscope.PlatformSpecificOverridabilityRules {
	return nil
}

func (e ScopeEnv) IsFriendModule(other memberscope.ModuleKey) bool {
	s := e.R.Session(e.S)
	switch other.Kind {
	case memberscope.ModuleSession:
		for _, f := range s.Friends {
			if f == other.Session {
				return true
			}
		}
	case memberscope.ModuleLibrary:
		for _, r := range s.Providers.FriendRoots {
			if r == other.Root {
				return true
			}
		}
	}
	return false
}

// ResolveImplicitReturnType: implicit return types are computed by body resolution (not ported
// yet); none before.
func (e ScopeEnv) ResolveImplicitReturnType(sema.CallableSymbol) (sema.TypeId, bool) { return 0, false }

type scopeSessions struct {
	once     sync.Once
	sessions []*memberscope.ScopeSession
}

// ScopeSession is the scope session of a resolve session (scope_sessions of the Rust port,
// created once per resolver).
func (r *Resolver) ScopeSession(s sema.SessionId) *memberscope.ScopeSession {
	r.scopes.once.Do(func() {
		r.scopes.sessions = make([]*memberscope.ScopeSession, len(r.Sessions))
		for i, x := range r.Sessions {
			r.scopes.sessions[i] = memberscope.NewScopeSession(ScopeEnv{r.Env(x.Id)})
		}
	})
	return r.scopes.sessions[s]
}
