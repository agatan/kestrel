package java

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/sema"
)

// javaHome is the JDK the javac of javacBinary belongs to (through symlinks).
func javaHome(javac string) string {
	if p, err := filepath.EvalSymlinks(javac); err == nil {
		javac = p
	}
	return filepath.Dir(filepath.Dir(javac))
}

// checkParity compiles files with javac (-parameters) and compares, class by class, the model
// of the class files with the model of the sources (CompareParity), as the Rust parity tests.
func checkParity(t *testing.T, files [][2]string, ids []string) {
	t.Helper()
	bin := javacBinary()
	if bin == "" {
		t.Skip("no working javac")
	}
	modules := filepath.Join(javaHome(bin), "lib/modules")
	if _, err := os.Stat(modules); err != nil {
		t.Skipf("no JDK image next to %s", bin)
	}
	dir := t.TempDir()
	out := filepath.Join(dir, "out")
	args := []string{"-parameters", "-d", out}
	var sources []SourceFile
	for _, f := range files {
		p := filepath.Join(dir, "src", f[0])
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(f[1]), 0o644); err != nil {
			t.Fatal(err)
		}
		text := f[1]
		sources = append(sources, SourceFile{Path: p, Text: &text})
		args = append(args, p)
	}
	if b, err := exec.Command(bin, args...).CombinedOutput(); err != nil {
		t.Fatalf("javac: %v\n%s", err, b)
	}
	opts := classpath.DefaultOptions()
	binary := NewSession(classpath.New([]string{modules, out}, opts), nil, nil)
	source := NewSession(classpath.New([]string{modules}, opts), sources, nil)
	var failures []string
	for _, id := range ids {
		cid := sema.ParseClassId(id)
		b, err := binary.FindClass(cid)
		if err != nil || b == nil {
			t.Fatalf("binary %s: %v %v", id, b, err)
		}
		s, err := source.FindClass(cid)
		if err != nil || s == nil {
			t.Fatalf("source %s: %v %v", id, s, err)
		}
		if d := CompareParity(source, b, s); d != "" {
			failures = append(failures, "=== "+id+"\n"+d)
		}
	}
	if len(failures) > 0 {
		t.Errorf("%d of %d classes differ:\n%s", len(failures), len(ids), strings.Join(failures, "\n"))
	}
}
