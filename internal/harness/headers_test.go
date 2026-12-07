package harness

import (
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// headerTestFiles are the diagnostics test data of the Kotlin checkout (KOTLIN_REPO, default
// third_party/kotlin): base tests (or their .fir.kt variants), every step-th unless
// KESTREL_HEADER_FULL=1 (KESTREL_HEADER_STEP, default 25); KESTREL_HEADER_FILTER keeps the paths
// containing it.
func headerTestFiles(t *testing.T) []string {
	repo := os.Getenv("KOTLIN_REPO")
	if repo == "" {
		repo = "../../third_party/kotlin"
	}
	root := filepath.Join(repo, "compiler/testData/diagnostics")
	var files []string
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		name := d.Name()
		if d.IsDir() || !strings.HasSuffix(name, ".kt") {
			return nil
		}
		stem := strings.TrimSuffix(name, ".kt")
		if strings.Contains(stem, ".") {
			return nil
		}
		fir := filepath.Join(filepath.Dir(p), stem+".fir.kt")
		if _, err := os.Stat(fir); err == nil {
			p = fir
		}
		files = append(files, p)
		return nil
	})
	if err != nil {
		t.Skipf("no diagnostics test data: %v", err)
	}
	slices.Sort(files)
	if f := os.Getenv("KESTREL_HEADER_FILTER"); f != "" {
		files = slices.DeleteFunc(files, func(p string) bool { return !strings.Contains(p, f) })
	}
	if os.Getenv("KESTREL_HEADER_FULL") != "1" {
		step := 25
		if s, err := strconv.Atoi(os.Getenv("KESTREL_HEADER_STEP")); err == nil && s > 0 {
			step = s
		}
		var sampled []string
		for i := 0; i < len(files); i += step {
			sampled = append(sampled, files[i])
		}
		files = sampled
	}
	return files
}

// BenchmarkHeaderDiagnostics dumps the header diagnostics of every KESTREL_HEADER_STEP-th test
// data file, for profiling.
func BenchmarkHeaderDiagnostics(b *testing.B) {
	t := &testing.T{}
	files := headerTestFiles(t)
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		b.Skip("no kotlin-stdlib jar")
	}
	cp := []string{jars[0], "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home/lib/modules"}
	texts := make([][]byte, len(files))
	for i, f := range files {
		t, err := os.ReadFile(f)
		if err != nil {
			b.Fatal(err)
		}
		texts[i] = t
	}
	b.ResetTimer()
	for range b.N {
		for i, f := range files {
			if _, err := headerDiagnosticsOfText(cp, f, texts[i]); err != nil {
				if _, ok := err.(*HeaderPanic); !ok {
					b.Fatal(err)
				}
			}
		}
	}
}

// BenchmarkStatuses dumps the statuses (header phases and STATUS) of every KESTREL_HEADER_STEP-th
// test data file, for profiling.
func BenchmarkStatuses(b *testing.B) {
	t := &testing.T{}
	files := headerTestFiles(t)
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		b.Skip("no kotlin-stdlib jar")
	}
	cp := []string{jars[0], "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home/lib/modules"}
	texts := make([][]byte, len(files))
	for i, f := range files {
		t, err := os.ReadFile(f)
		if err != nil {
			b.Fatal(err)
		}
		texts[i] = t
	}
	b.ResetTimer()
	for range b.N {
		for i, f := range files {
			if _, err := statusesOfText(cp, f, texts[i]); err != nil {
				if _, ok := err.(*HeaderPanic); !ok {
					b.Fatal(err)
				}
			}
		}
	}
}
