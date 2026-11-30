package scan

import (
	"archive/zip"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/jvm/metadata/proto"
)

const fixtures = "../../../../crates/ktrs_jvm/tests/fixtures"

// The compiled Kotlin and Java fixtures decode completely as directory roots.
func TestFixtureRoots(t *testing.T) {
	for _, dir := range []string{"kotlin", "java"} {
		root, err := classpath.OpenRoot(filepath.Join(fixtures, dir), classpath.DefaultOptions())
		if err != nil {
			t.Fatal(err)
		}
		s, err := Root(root, metadata.Kotlinc2421)
		if err != nil {
			t.Fatal(err)
		}
		if s.ClassFiles == 0 || (dir == "kotlin" && (s.KotlinClasses == 0 || s.KotlinModules != 1)) {
			t.Fatalf("%s: %+v", dir, s)
		}
	}
}

// Arbitrary bytes never panic the class decoder (structure, signatures, Kotlin metadata).
func FuzzClass(f *testing.F) {
	for _, dir := range []string{"kotlin/fx", "kotlin/fx/kt", "java/fx"} {
		paths, err := filepath.Glob(filepath.Join(fixtures, dir, "*.class"))
		if err != nil {
			f.Fatal(err)
		}
		for _, p := range paths {
			data, err := os.ReadFile(p)
			if err != nil {
				f.Fatal(err)
			}
			f.Add(data)
		}
	}
	f.Fuzz(func(t *testing.T, data []byte) {
		var s Stats
		_ = Class(data, &s, metadata.Kotlinc2421) // errors are expected; panics are not
	})
}

// A stored entry is a slice of the read-only mapping: it must never become the inflate buffer
// of the next (deflated) entry. Before the fix, writing into it crashed with SIGBUS.
func TestStoredThenDeflatedEntries(t *testing.T) {
	paths, err := filepath.Glob(filepath.Join(fixtures, "kotlin/fx/kt", "*.class"))
	if err != nil || len(paths) < 4 {
		t.Fatal(paths, err)
	}
	// Largest first, so that every stored entry is bigger than any inflate buffer so far.
	type class struct {
		name string
		data []byte
	}
	var cs []class
	for _, p := range paths {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		cs = append(cs, class{"fx/kt/" + filepath.Base(p), data})
	}
	slices.SortFunc(cs, func(a, b class) int { return len(b.data) - len(a.data) })
	jar := filepath.Join(t.TempDir(), "mixed.jar")
	f, err := os.Create(jar)
	if err != nil {
		t.Fatal(err)
	}
	w := zip.NewWriter(f)
	for i, c := range cs {
		method := zip.Store
		if i%2 == 1 {
			method = zip.Deflate
		}
		fw, err := w.CreateHeader(&zip.FileHeader{Name: c.name, Method: method})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := fw.Write(c.data); err != nil {
			t.Fatal(err)
		}
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	root, err := classpath.OpenRoot(jar, classpath.DefaultOptions())
	if err != nil {
		t.Fatal(err)
	}
	var sc Scanner
	var got Stats
	for _, c := range cs {
		s, err := sc.File(root, c.name, metadata.Kotlinc2421)
		if err != nil {
			t.Fatalf("%s: %v", c.name, err)
		}
		got.Add(s)
	}
	if int(got.ClassFiles) != len(cs) {
		t.Fatalf("%+v", got)
	}
}

// Shared type-table entries: type i takes type i-1 twice as arguments, 2^63 expansions from
// the last one. The walk must stop at its budget instead of running forever.
func TestSharedTypesAreBounded(t *testing.T) {
	var table proto.TypeTable
	for i := range 64 {
		var ty proto.Type
		if i > 0 {
			arg := proto.TypeArgument{TypeId: proto.Opt[int32]{V: int32(i - 1), Set: true}}
			ty.Argument = []proto.TypeArgument{arg, arg}
		}
		table.Type = append(table.Type, ty)
	}
	w := NewWalk(nil, metadata.NewTypeTable(&table), nil)
	done := make(chan error, 1)
	go func() { done <- w.ty(&table.Type[63], 0) }()
	select {
	case err := <-done:
		if err == nil || !strings.Contains(err.Error(), "too many types") {
			t.Fatalf("err = %v", err)
		}
	case <-time.After(30 * time.Second):
		t.Fatal("the walk did not stop")
	}
}
