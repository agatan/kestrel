package oracle

import (
	"fmt"
	"io/fs"
	"math/rand/v2"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/java/syntax"
)

// The binary Java model (class files of the JVM fixtures, the stdlib jar and the JDK image, one
// session over all of them) renders like the Rust ktrs_java, class by class.
func TestJavaBinaryMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	roots := jvmRoots(t)
	ids, err := JavaClassIds(roots)
	if err != nil {
		t.Fatal(err)
	}
	order, bad, err := CompareJava(oracle, t.TempDir(), roots, nil, ids)
	if err != nil {
		t.Fatal(err)
	}
	reportJavaMismatches(t, order, bad)
}

func reportJavaMismatches(t *testing.T, order []string, bad map[string][2]string) {
	t.Helper()
	n := 0
	for _, id := range order {
		m, ok := bad[id]
		if !ok {
			continue
		}
		if n++; n > 5 {
			continue
		}
		t.Errorf("%s:\n%s", id, lineDiff(m[0], m[1]))
	}
	if n > 5 {
		t.Errorf("... %d more", n-5)
	}
	t.Logf("%d/%d classes identical", len(order)-len(bad), len(order))
}

// lineDiff lists the lines that differ (by position) between a Go and a Rust block.
func lineDiff(goText, rustText string) string {
	g, r := strings.Split(goText, "\n"), strings.Split(rustText, "\n")
	var b strings.Builder
	n := 0
	for i := 0; i < max(len(g), len(r)) && n < 6; i++ {
		var gl, rl string
		if i < len(g) {
			gl = g[i]
		}
		if i < len(r) {
			rl = r[i]
		}
		if gl != rl {
			n++
			fmt.Fprintf(&b, "  go:   %s\n  rust: %s\n", gl, rl)
		}
	}
	return b.String()
}

// javaSourceSets are the Java source sets compared with the Rust model: the repository's Java
// files (fixtures), and with KTRS_JAVA_SOURCE_ROOTS (colon-separated directories, e.g. an
// extracted JDK src.zip's module directories) one session per root.
func javaSourceSets(t *testing.T) [][]string {
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	var sets [][]string
	collect := func(root string, skipTarget bool) []string {
		var files []string
		err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if d.IsDir() && skipTarget && (d.Name() == "target" || d.Name() == ".git" || d.Name() == "node_modules") {
				return filepath.SkipDir
			}
			if !d.IsDir() && strings.HasSuffix(p, ".java") {
				files = append(files, p)
			}
			return nil
		})
		if err != nil {
			t.Fatal(err)
		}
		return files
	}
	sets = append(sets, collect(filepath.Join(repo, "crates"), true))
	if env := os.Getenv("KTRS_JAVA_SOURCE_ROOTS"); env != "" {
		for _, r := range strings.Split(env, ":") {
			sets = append(sets, collect(r, false))
		}
	}
	return sets
}

// The source Java model (the repository's Java files; KTRS_JAVA_SOURCE_ROOTS adds more, e.g.
// the JDK's sources) over the JDK image renders like the Rust ktrs_java, class by class.
func TestJavaSourceMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	var modules []string
	for _, r := range jvmRoots(t) {
		if strings.HasSuffix(r, "modules") {
			modules = append(modules, r)
		}
	}
	for _, sources := range javaSourceSets(t) {
		ids, err := JavaSourceClassIds(sources)
		if err != nil {
			t.Fatal(err)
		}
		order, bad, err := CompareJava(oracle, t.TempDir(), modules, sources, ids)
		if err != nil {
			t.Fatal(err)
		}
		t.Logf("%d source files", len(sources))
		reportJavaMismatches(t, order, bad)
	}
}

// javaMutant edits one random token of a Java source (delete, duplicate, swap with the next,
// insert a bracket or separator before it, or truncate the file there).
func javaMutant(r *rand.Rand, text string) string {
	toks := syntax.Lex(text).Tokens
	if len(toks) < 2 {
		return text
	}
	t := toks[r.IntN(len(toks)-1)]
	next := toks[min(slices.Index(toks, t)+1, len(toks)-1)]
	switch r.IntN(5) {
	case 0:
		return text[:t.Start] + text[t.End:]
	case 1:
		return text[:t.End] + " " + text[t.Start:]
	case 2:
		return text[:t.Start] + text[next.Start:next.End] + text[t.End:next.Start] + text[t.Start:t.End] + text[next.End:]
	case 3:
		ins := []string{"{", "}", "(", ")", "<", ">", ";", ",", ".", "@", "=", "[", "]", "\"", "'", "/*"}
		return text[:t.Start] + ins[r.IntN(len(ins))] + text[t.Start:]
	}
	return text[:t.Start]
}

// Error recovery: token-level mutants of the repository's Java files parse to the same errors
// and recovered declarations as in the Rust ktrs_java.
func TestJavaMutantsMatchRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	bases := javaSourceSets(t)[0]
	r := rand.New(rand.NewPCG(7, 11))
	dir := t.TempDir()
	n := 300
	if os.Getenv("KTRS_ORACLE_FULL") == "1" {
		n = 3000
	}
	total, mismatched, withErrors := 0, 0, 0
	for i := range n {
		b, err := os.ReadFile(bases[r.IntN(len(bases))])
		if err != nil {
			t.Fatal(err)
		}
		m := javaMutant(r, string(b))
		if len(syntax.ParseCompilationUnit(m).Errors) > 0 {
			withErrors++
		}
		p := filepath.Join(dir, fmt.Sprintf("M%d.java", i))
		if err := os.WriteFile(p, []byte(m), 0o644); err != nil {
			t.Fatal(err)
		}
		ids, err := JavaSourceClassIds([]string{p})
		if err != nil {
			t.Fatal(err)
		}
		order, bad, err := CompareJava(oracle, t.TempDir(), nil, []string{p}, ids)
		if err != nil {
			t.Fatalf("mutant %d: %v", i, err)
		}
		total += len(order)
		if len(bad) > 0 {
			if mismatched++; mismatched <= 3 {
				t.Errorf("mutant %s:", p)
				reportJavaMismatches(t, order, bad)
			}
		}
	}
	t.Logf("%d mutants (%d with parse errors), %d blocks, %d mutants differ", n, withErrors, total, mismatched)
}
