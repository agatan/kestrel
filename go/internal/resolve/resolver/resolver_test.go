package resolver

import (
	"sync"
	"testing"

	"github.com/agatan/ktrs/go/internal/sema"
)

func project(t *testing.T, files ...MemoryFile) *MemoryProject {
	t.Helper()
	p, err := BuildMemoryProject([]MemoryModule{{Name: "m", Files: files, Language: DefaultLanguageVersionSettings()}}, nil, HarnessOptions{})
	if err != nil {
		t.Fatal(err)
	}
	return p
}

// Concurrent readers of a source alias always see its expansion, also while another goroutine
// publishes its supertypes.
func TestAliasExpansionPublishedWithSupertypes(t *testing.T) {
	for range 50 {
		p := project(t, MemoryFile{"a.kt", "package p\ntypealias A = B\nclass B\n"})
		alias, ok := p.Resolver.ClassLike(0, sema.ParseClassId("p/A"))
		if !ok {
			t.Fatal("no alias")
		}
		var wg sync.WaitGroup
		for range 8 {
			wg.Go(func() {
				if _, ok := p.Resolver.AliasExpansion(alias); !ok {
					t.Error("alias expansion not visible")
				}
				if len(p.Resolver.Supertypes(alias)) != 1 {
					t.Error("alias supertypes")
				}
			})
		}
		wg.Wait()
	}
}

// aliasProvider serves library type aliases.
type aliasProvider struct {
	classes map[sema.ClassId]sema.ClassSymbol
}

func (p aliasProvider) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	c, ok := p.classes[id]
	return c, ok
}
func (p aliasProvider) ClassAnnotations(sema.ClassId) ([]sema.AnnotationValue, bool) {
	return nil, false
}
func (p aliasProvider) TopLevelCallables(dst []sema.CallableSymbol, _ sema.FqName, _ sema.Name) []sema.CallableSymbol {
	return dst
}
func (p aliasProvider) HasPackage(sema.FqName) bool { return false }
func (p aliasProvider) JdkModuleOfPackage(uint32, string) (string, bool, bool) {
	return "", false, false
}

// Library aliases expanding to each other extract no sealed parent.
func TestMutualLibraryAliases(t *testing.T) {
	ids := []sema.ClassId{sema.ParseClassId("l/X"), sema.ParseClassId("l/Y")}
	prov := aliasProvider{classes: map[sema.ClassId]sema.ClassSymbol{}}
	for i, id := range ids {
		other := sema.ClassType(ids[1-i], nil, false)
		prov.classes[id] = sema.AllocClass(id, sema.Origin{Kind: sema.OriginLibrary, Root: 1}, sema.ClassLikeKind{Tag: sema.LikeTypeAlias}, nil, func(d *sema.ClassData) {
			d.AliasExpansion.Set(other)
			d.Supertypes.Set([]sema.TypeId{other})
		})
	}
	p := project(t, MemoryFile{"a.kt", "package p\n"})
	p.Resolver.Session(0).Providers.Library = prov
	if c, ok := extractClass(p.Resolver, 0, sema.ClassType(ids[0], nil, false)); ok {
		t.Fatalf("extracted %v", c.ClassId())
	}
}
