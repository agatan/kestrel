package memberscope

import (
	"testing"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// classesEnv is an Env over a fixed set of fully built classes.
type classesEnv struct {
	classes map[sema.ClassId]sema.ClassSymbol
	cache   *ts.CorrespondingSupertypesCache
}

func (e *classesEnv) ClassInfo(c sema.ClassId) (ts.ClassInfo, bool) {
	s, ok := e.classes[c]
	if !ok {
		return ts.ClassInfo{}, false
	}
	st, _ := s.Data().Status.Get()
	return ts.ClassInfo{Like: s.Data().Like, Status: st}, true
}
func (e *classesEnv) ClassTypeParameters(c sema.ClassId) []sema.TypeParamId {
	if s, ok := e.classes[c]; ok {
		return s.Data().TypeParameters
	}
	return nil
}
func (e *classesEnv) ClassSupertypes(c sema.ClassId) ([]sema.TypeId, bool) {
	if s, ok := e.classes[c]; ok {
		return s.Data().Supertypes.Get()
	}
	return nil, false
}
func (e *classesEnv) ExpandTypeAlias(sema.TypeId) (sema.TypeId, bool) { return 0, false }
func (e *classesEnv) TypeParameterBounds(p sema.TypeParamId) []sema.TypeId {
	b, _ := p.Data().Bounds.Get()
	return b
}
func (e *classesEnv) SupportsFeature(f ts.LanguageFeature) bool {
	return f.IsEnabledByDefault(ts.LatestStable)
}
func (e *classesEnv) CorrespondingSupertypesCache() *ts.CorrespondingSupertypesCache {
	return e.cache
}
func (e *classesEnv) SessionId() sema.SessionId { return 1 }
func (e *classesEnv) ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool) {
	s, ok := e.classes[id]
	return s, ok
}
func (e *classesEnv) HirFile(sema.SessionId, sema.FileId) (*hir.File, bool)            { return nil, false }
func (e *classesEnv) LanguageVersion() ts.LanguageVersion                              { return ts.LatestStable }
func (e *classesEnv) PlatformOverridabilityRules() PlatformSpecificOverridabilityRules { return nil }
func (e *classesEnv) IsFriendModule(ModuleKey) bool                                    { return false }
func (e *classesEnv) ResolveImplicitReturnType(sema.CallableSymbol) (sema.TypeId, bool) {
	return 0, false
}

func libraryClass(e *classesEnv, id string, supertypes ...string) sema.ClassSymbol {
	cid := sema.ParseClassId(id)
	var sts []sema.TypeId
	for _, s := range supertypes {
		sts = append(sts, sema.ClassType(sema.ParseClassId(s), nil, false))
	}
	c := sema.AllocClass(cid, sema.Origin{Kind: sema.OriginLibrary, Root: 1}, sema.ClassLikeKind{Tag: sema.LikeClass, Class: sema.KindInterface}, nil, func(d *sema.ClassData) {
		d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Abstract})
		d.Supertypes.Set(sts)
		d.Annotations.Set(nil)
		d.Members.Set(&sema.ClassMembers{Callables: map[sema.Name][]sema.CallableSymbol{}, Classifiers: map[sema.Name]sema.ClassId{}})
	})
	e.classes[cid] = c
	return c
}

// Library classes with a supertype cycle get scopes over Any instead of recursing.
func TestCyclicLibrarySupertypes(t *testing.T) {
	e := &classesEnv{classes: map[sema.ClassId]sema.ClassSymbol{}, cache: ts.NewCorrespondingSupertypesCache()}
	libraryClass(e, "kotlin/Any")
	a := libraryClass(e, "p/A", "p/B")
	libraryClass(e, "p/B", "p/A")
	c := libraryClass(e, "p/C", "p/A")
	ss := NewScopeSession(e)
	for _, x := range []sema.ClassSymbol{a, c} {
		scope := ss.UnsubstitutedScope(x)
		if u, ok := scope.(*ClassUseSiteMemberScope); !ok || len(u.SuperTypeScopes()) != 1 {
			t.Errorf("%v: scope %s", x.ClassId(), scope.Describe())
		}
	}
}
