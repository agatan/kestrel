package ast

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"testing"
)

// The generated files are what astgen makes of the current crates/ktrs_syntax/src/ast/*.rs and
// of the hand-written Go accessors: an accessor added on the Rust side fails here until
// `go generate ./internal/syntax/ast` runs (and, without a pattern, until it is written by hand).
func TestGeneratedFilesAreUpToDate(t *testing.T) {
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("python3 not found: astgen cannot run")
	}
	root, err := filepath.Abs("../../../..")
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(python, "-I", "go/internal/syntax/ast/astgen/astgen.py")
	cmd.Dir = root
	// gofmt from the toolchain running this test.
	cmd.Env = append(os.Environ(), "ASTGEN_CHECK=1", "PATH="+filepath.Join(runtime.GOROOT(), "bin")+string(os.PathListSeparator)+os.Getenv("PATH"))
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("astgen: %v\n%s", err, out)
	}
}
