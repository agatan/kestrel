package scan

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/jvm/metadata"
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
