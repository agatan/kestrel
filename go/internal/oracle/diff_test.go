package oracle

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"unicode/utf8"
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

func testMatchesRust(t *testing.T, what string, compare func(string, []string) ([]Mismatch, error)) {
	testMatchesRustEvery(t, what, compare, 1)
}

// testMatchesRustEvery compares every step-th corpus file (all with KTRS_ORACLE_FULL=1).
func testMatchesRustEvery(t *testing.T, what string, compare func(string, []string) ([]Mismatch, error), step int) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	if step > 1 && os.Getenv("KTRS_ORACLE_FULL") != "1" {
		var sub []string
		for i := 0; i < len(c.Files); i += step {
			sub = append(sub, c.Files[i])
		}
		c.Files = sub
	}
	if len(c.Files) == 0 {
		t.Fatal("empty corpus")
	}
	mismatches, err := compare(oracle, c.Files)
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
	t.Logf("%s identical on %d/%d files (%d bytes); %d non-UTF-8 files skipped",
		what, len(c.Files)-len(mismatches), len(c.Files), c.Bytes, len(c.Skipped))
}

func TestLexerMatchesRust(t *testing.T) { testMatchesRust(t, "tokens", CompareTokens) }

func TestParserMatchesRust(t *testing.T) { testMatchesRust(t, "trees", CompareTrees) }

// Every no-argument AST accessor of every node (go/internal/syntax/ast) agrees with the Rust
// accessors.
func TestASTMatchesRust(t *testing.T) { testMatchesRust(t, "AST accessors", CompareAST) }

// The navigation helpers (syntax/nav.go, nav_ktlint.go) agree with nav.rs / nav_ktlint.rs.
// The dump is quadratic in line length (columns, lines of every node), so by default every 8th
// file is compared; KTRS_ORACLE_FULL=1 compares all.
func TestNavMatchesRust(t *testing.T) { testMatchesRustEvery(t, "navigation", CompareNav, 8) }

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
		{"check", "/dev/null", "--format", "json"},
		{"check", "/dev/null/x"},
		{"lint", "--rules"},
		{"lint", "--detekt-version"},
	}
	for _, args := range cases {
		r, g := runCLI(t, rust, dir, args...), runCLI(t, goBin, dir, args...)
		if r != g {
			t.Errorf("ktrs %q:\nrust: %+v\ngo:   %+v", args, r, g)
		}
	}
}

// Error recovery: token-level mutants of the corpus parse to the same trees as in Rust.
// KTRS_MUTANTS sets the count (default 3000), KTRS_MUTANT_SEED the seed (default 1).
func TestParserMatchesRustOnMutants(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	n, seed := 3000, uint64(1)
	if v := os.Getenv("KTRS_MUTANTS"); v != "" {
		if n, err = strconv.Atoi(v); err != nil {
			t.Fatal(err)
		}
	}
	if v := os.Getenv("KTRS_MUTANT_SEED"); v != "" {
		if seed, err = strconv.ParseUint(v, 10, 64); err != nil {
			t.Fatal(err)
		}
	}
	files, err := WriteMutants(t.TempDir(), c.Files, n, seed)
	if err != nil {
		t.Fatal(err)
	}
	for _, cmp := range []struct {
		what string
		f    func(string, []string) ([]Mismatch, error)
	}{{"tokens", CompareTokens}, {"trees", CompareTrees}, {"AST accessors", CompareAST}, {"navigation", CompareNav}, {"raw HIR", CompareHIR}} {
		ms, err := cmp.f(oracle, files)
		if err != nil {
			t.Fatal(err)
		}
		for i, m := range ms {
			if i == 10 {
				t.Errorf("... %d more", len(ms)-10)
				break
			}
			src, _ := os.ReadFile(m.File)
			t.Errorf("%v\nsource: %q", m, src)
		}
		t.Logf("%s identical on %d/%d mutants (seed %d)", cmp.what, len(files)-len(ms), len(files), seed)
	}
}

// The inputs `go test -fuzz FuzzParse` / FuzzTokenize found (Go's fuzz cache), as files, parse
// to the same tokens and trees as in Rust. Skipped when there is no fuzz cache yet.
func TestParserMatchesRustOnFuzzCorpus(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	out, err := exec.Command("go", "env", "GOCACHE").Output()
	if err != nil {
		t.Fatal(err)
	}
	var files []string
	dir := t.TempDir()
	for _, target := range []string{"FuzzParse", "FuzzTokenize"} {
		src := filepath.Join(strings.TrimSpace(string(out)), "fuzz", "github.com", "agatan", "ktrs", "go", "internal", "syntax", target)
		entries, err := os.ReadDir(src)
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			t.Fatal(err)
		}
		for _, e := range entries {
			b, err := os.ReadFile(filepath.Join(src, e.Name()))
			if err != nil {
				t.Fatal(err)
			}
			input, err := decodeFuzzInput(b)
			if err != nil {
				t.Fatalf("%s: %v", e.Name(), err)
			}
			if !utf8.Valid(input) {
				continue // the Rust ktrs reads sources as UTF-8 strings
			}
			p := filepath.Join(dir, fmt.Sprintf("%s-%s.kt", target, e.Name()))
			if err := os.WriteFile(p, input, 0o644); err != nil {
				t.Fatal(err)
			}
			files = append(files, p)
		}
	}
	if len(files) == 0 {
		t.Skip("no fuzz cache: run go test ./internal/syntax -fuzz FuzzParse first")
	}
	for _, cmp := range []struct {
		what string
		f    func(string, []string) ([]Mismatch, error)
	}{{"tokens", CompareTokens}, {"trees", CompareTrees}} {
		ms, err := cmp.f(oracle, files)
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range ms {
			src, _ := os.ReadFile(m.File)
			t.Errorf("%v\nsource: %q", m, src)
		}
		t.Logf("%s identical on %d/%d fuzz inputs", cmp.what, len(files)-len(ms), len(files))
	}
}

// decodeFuzzInput reads a `go test fuzz v1` file with one []byte argument.
func decodeFuzzInput(b []byte) ([]byte, error) {
	s := strings.TrimSpace(string(b))
	s, ok := strings.CutPrefix(s, "go test fuzz v1\n[]byte(")
	if !ok || !strings.HasSuffix(s, ")") {
		return nil, fmt.Errorf("not a go test fuzz v1 []byte input")
	}
	v, err := strconv.Unquote(s[:len(s)-1])
	return []byte(v), err
}

// Pathological shapes (deep nesting, unclosed blocks, long `$` runs) parse as in Rust. Depths
// stay within what ktrs-oracle's 8 MiB main-thread stack holds (about 2,000 levels per 4 MiB).
func TestParserMatchesRustOnPathologicalInputs(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	const n = 1500
	inputs := []string{
		"fun f() = " + strings.Repeat("foo(a, { x -> if (x) {\n", n) + "1" + strings.Repeat("} })\n", n),
		"fun f() {\n" + strings.Repeat("foo({ x ->\n", n),
		"fun f() {\n" + strings.Repeat("foo({ x -> {", n) + strings.Repeat("}", n/2),
		"val x = " + strings.Repeat("(", n) + "1" + strings.Repeat(")", n),
		"val s = " + strings.Repeat("\"${", n) + "1" + strings.Repeat("}\"", n),
		"val s = " + strings.Repeat("\"${", n),
		"val x: " + strings.Repeat("A<", n) + "B" + strings.Repeat(">", n) + " = 1",
		strings.Repeat("class A {\n", n),
		strings.Repeat("$", 20_000),
		"val s = \"" + strings.Repeat("$", 20_000) + "\"",
		"val s = $$\"" + strings.Repeat("$", 20_000) + "{x}\"",
		strings.Repeat("- ", 20_000) + "1",
		strings.Repeat("@A\n", 20_000) + "fun f() = 1",
		strings.Repeat("a.", 20_000) + "b",
	}
	dir := t.TempDir()
	var files []string
	for i, src := range inputs {
		p := filepath.Join(dir, fmt.Sprintf("p%02d.kt", i))
		if err := os.WriteFile(p, []byte(src), 0o644); err != nil {
			t.Fatal(err)
		}
		files = append(files, p)
	}
	for _, cmp := range []struct {
		what string
		f    func(string, []string) ([]Mismatch, error)
	}{{"tokens", CompareTokens}, {"trees", CompareTrees}} {
		ms, err := cmp.f(oracle, files)
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range ms {
			t.Error(m)
		}
	}
}

// jvmRoots: KTRS_JVM_ROOTS (colon-separated jars, class directories or lib/modules), else the
// Kotlin stdlib jars of the local Gradle distributions and the JDK image of JAVA_HOME (or the
// Homebrew JDK 21). Missing ones are skipped.
func jvmRoots(t testing.TB) []string {
	if env := os.Getenv("KTRS_JVM_ROOTS"); env != "" {
		return strings.Split(env, ":")
	}
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	// The compiled fixtures of crates/ktrs_jvm (directory roots), then a stdlib jar and the JDK.
	roots := []string{filepath.Join(repo, "crates/ktrs_jvm/tests/fixtures/kotlin"), filepath.Join(repo, "crates/ktrs_jvm/tests/fixtures/java")}
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	jars, err := filepath.Glob(filepath.Join(home, ".gradle/wrapper/dists/*/*/*/lib/kotlin-stdlib-2.4.21.jar"))
	if err != nil {
		t.Fatal(err)
	}
	if len(jars) > 0 {
		roots = append(roots, jars[0])
	}
	for _, c := range []string{os.Getenv("JAVA_HOME"), "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"} {
		if c == "" {
			continue
		}
		if p := filepath.Join(c, "lib/modules"); fileExists(p) {
			roots = append(roots, p)
			break
		}
	}
	return roots
}

// Everything the JVM layer decodes from real jars and the JDK image agrees with the Rust ktrs.
func TestJVMMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	for _, root := range jvmRoots(t) {
		n, ms, err := CompareJVM(oracle, root)
		if err != nil {
			t.Fatal(err)
		}
		for i, m := range ms {
			if i == 10 {
				t.Errorf("... %d more", len(ms)-10)
				break
			}
			t.Error(m)
		}
		t.Logf("%s: %d/%d files identical", root, n-len(ms), n)
	}
}

// The raw HIR (with the source of every node) is the Rust raw builder's on the corpus.
func TestHIRMatchesRust(t *testing.T) { testMatchesRust(t, "raw HIR", CompareHIR) }
