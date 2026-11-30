package resolver

import (
	"fmt"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/sema"
)

var statusFiles = []MemoryFile{
	{"i.kt", "package p\ninterface I {\n fun f()\n fun g() {}\n val v: Int\n private fun h() {}\n}\n"},
	{"a.kt", "package p\nopen class A : I {\n protected open fun m() {}\n override fun f() {}\n override val v: Int get() = 1\n}\n"},
	{"b.kt", "package p\nclass B : A() {\n override fun m() {}\n}\n"},
	{"c.kt", "package p\nclass C : B()\nobject O : I {\n override fun f() {}\n override val v = 2\n}\n"},
}

// statusesByName renders the status of every named non-local declaration as `name vis mod flags`.
func statusesByName(p *MemoryProject) map[string]string {
	out := map[string]string{}
	for _, s := range p.Resolver.Sessions {
		for fi, syms := range s.Sources.FileSymbols {
			file := s.File(uint32(fi))
			for i, d := range syms.DeclSymbols {
				var cell *sema.Once[sema.Status]
				switch d.Kind {
				case DeclClass:
					cell = &d.Class.Data().Status
				case DeclCallable:
					cell = &d.Callable.Data().Status
				default:
					continue
				}
				st, ok := cell.Get()
				key := fmt.Sprintf("%s#%s#%d", p.FileNames[fi], file.Arena.Decl(sema.DeclIdOf(i)).Name, i)
				if !ok {
					out[key] = "-"
					continue
				}
				out[key] = fmt.Sprintf("%d %d %x", st.Visibility, st.Modality, st.Flags)
			}
		}
	}
	return out
}

func statusOfDecl(t *testing.T, got map[string]string, file, name string) string {
	t.Helper()
	for k, v := range got {
		if strings.HasPrefix(k, file+"#"+name+"#") {
			return v
		}
	}
	t.Fatalf("no declaration %s in %s", name, file)
	return ""
}

// STATUS resolves interface members' modality, inherits the overridden visibility, and the
// parallel phase computes the same statuses as the sequential one.
func TestStatusPhase(t *testing.T) {
	seq := project(t, statusFiles...)
	RunHeaderPhasesSequential(seq.Resolver)
	RunStatusPhaseSequential(seq.Resolver)
	want := statusesByName(seq)
	stable := fmt.Sprintf("%x", sema.StatusHasStableParameterNames)
	for _, c := range []struct{ file, name, status string }{
		{"i.kt", "I", "0 3 " + stable},
		{"i.kt", "f", "0 3 " + stable},
		{"i.kt", "g", "0 2 " + stable},
		{"i.kt", "v", "0 3 " + stable},
		{"i.kt", "h", "3 0 " + stable},
		{"a.kt", "A", "0 2 " + stable},
		{"b.kt", "m", fmt.Sprintf("1 2 %x", sema.StatusHasStableParameterNames|sema.StatusOverride)},
		{"c.kt", "C", "0 0 " + stable},
	} {
		if got := statusOfDecl(t, want, c.file, c.name); got != c.status {
			t.Errorf("%s %s: status %s, want %s", c.file, c.name, got, c.status)
		}
	}
	for range 20 {
		p := project(t, statusFiles...)
		RunHeaderPhases(p.Resolver)
		RunStatusPhase(p.Resolver)
		got := statusesByName(p)
		for k, w := range want {
			if got[k] != w {
				t.Fatalf("parallel %s: %s, sequential %s", k, got[k], w)
			}
		}
	}
}
