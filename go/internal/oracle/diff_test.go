package oracle

import (
	"bytes"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// requireBinary skips when the Rust binary is not built: the differential tests need the oracle,
// and the skip message says how to build it. KTRS_REQUIRE_ORACLE=1 turns the skip into a failure.
func requireBinary(t *testing.T, env, name string) string {
	t.Helper()
	p, err := Binary(env, name)
	if err != nil {
		if os.Getenv("KTRS_REQUIRE_ORACLE") == "1" {
			t.Fatal(err)
		}
		t.Skip(err)
	}
	return p
}

// corpusRoots: KTRS_DIFF_CORPUS (colon-separated directories), else the vendored corpora.
func corpusRoots(t *testing.T) []string {
	if env := os.Getenv("KTRS_DIFF_CORPUS"); env != "" {
		return strings.Split(env, ":")
	}
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	return DefaultRoots(repo)
}

func TestLexerMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	if len(c.Files) == 0 {
		t.Fatal("empty corpus")
	}
	mismatches, err := CompareTokens(oracle, c.Files)
	if err != nil {
		t.Fatal(err)
	}
	for i, m := range mismatches {
		if i == 20 {
			t.Errorf("... %d more", len(mismatches)-20)
			break
		}
		t.Error(m)
	}
	t.Logf("tokens identical on %d/%d files (%d bytes); %d non-UTF-8 files skipped",
		len(c.Files)-len(mismatches), len(c.Files), c.Bytes, len(c.Skipped))
}

// buildGoKtrs builds cmd/ktrs into a temporary directory.
func buildGoKtrs(t *testing.T) string {
	t.Helper()
	bin := filepath.Join(t.TempDir(), "ktrs")
	cmd := exec.Command("go", "build", "-o", bin, "github.com/agatan/ktrs/go/cmd/ktrs")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("go build: %v\n%s", err, out)
	}
	return bin
}

type result struct {
	code           int
	stdout, stderr string
}

func runCLI(t *testing.T, bin, dir string, args ...string) result {
	t.Helper()
	cmd := exec.Command(bin, args...)
	cmd.Dir = dir
	var out, errOut bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &errOut
	err := cmd.Run()
	code := 0
	if err != nil {
		var ee *exec.ExitError
		if !errors.As(err, &ee) {
			t.Fatalf("%s %v: %v", bin, args, err)
		}
		code = ee.ExitCode()
	}
	return result{code, out.String(), errOut.String()}
}

// The CLI contract shared by both implementations: version, usage, argument errors and the
// `--format json` document of every exit 2 that happens before any checking.
func TestCLIMatchesRust(t *testing.T) {
	rust := requireBinary(t, "KTRS_RUST_BIN", "ktrs")
	goBin := buildGoKtrs(t)
	dir := t.TempDir() // no build/ktrs/model.json
	cases := [][]string{
		{"--version"},
		{"-V"},
		{"version"},
		{"--version", "extra"},
		{},
		{"bogus"},
		{"check"},
		{"check", "--format", "json"},
		{"check", "--format=json", "--types-only"},
		{"check", "--format", "yaml"},
		{"check", "--format"},
		{"check", "--bogus", "--format", "json"},
		{"check", "a", "b", "--format", "json"},
		{"check", "--types-only", "--fix", "--format", "json"},
		{"check", "--types-only", "--checkstyle"},
		{"check", "--no-lint", "--format", "checkstyle"},
		{"check", "missing-dir", "--format", "json"},
	}
	for _, args := range cases {
		r, g := runCLI(t, rust, dir, args...), runCLI(t, goBin, dir, args...)
		if r != g {
			t.Errorf("ktrs %q:\nrust: %+v\ngo:   %+v", args, r, g)
		}
	}
}
