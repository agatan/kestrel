package syntax

import (
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"
)

// The upstream source of truth: compiler/psi/psi-impl/testData/psi of the Kotlin repository
// (vendored in third_party/kotlin, or KOTLIN_REPO), the PSI dumps kotlinc's own parser produces.
// The Go tree dump is compared with each expected .txt after the one known, documented
// difference (docs/GO_REWRITE.md, "Compatibility baseline"): KDoc is a single token here, so the
// expected KDoc subtrees are collapsed into one KDoc('...') line, as in
// crates/kestrel_syntax/tests/psi_testdata.rs.
//
// KESTREL_PSI_MIN_PASS sets the required pass count (default: the count recorded below), and
// KESTREL_PSI_VERBOSE=1 prints the first difference of each failing file.
const psiMinPass = 680 // all of them (the Rust kestrel: 229, see docs/GO_REWRITE.md)

func kotlinRepo() string {
	if p := os.Getenv("KOTLIN_REPO"); p != "" {
		return p
	}
	return filepath.Join("..", "..", "third_party", "kotlin")
}

// normalizeExpected collapses the KDoc subtrees of an expected dump into single KDoc('text')
// lines.
func normalizeExpected(s string) string {
	lines := strings.Split(s, "\n")
	var out strings.Builder
	for i := 0; i < len(lines); {
		line := lines[i]
		trimmed := strings.TrimLeft(line, " ")
		if trimmed == "KDoc" {
			indent := len(line) - len(trimmed)
			var text strings.Builder
			i++
			for ; i < len(lines); i++ {
				l := lines[i]
				t := strings.TrimLeft(l, " ")
				if len(l)-len(t) <= indent {
					break
				}
				if start := strings.Index(t, ")('"); start >= 0 {
					if strings.HasPrefix(t, "PsiElement(") || strings.HasPrefix(t, "PsiWhiteSpace(") {
						text.WriteString(t[start+3 : len(t)-2])
					}
				} else if rest, ok := strings.CutPrefix(t, "PsiWhiteSpace('"); ok {
					text.WriteString(rest[:len(rest)-2])
				}
			}
			out.WriteString(strings.Repeat(" ", indent))
			out.WriteString("KDoc('")
			out.WriteString(text.String())
			out.WriteString("')\n")
			continue
		}
		out.WriteString(line)
		out.WriteByte('\n')
		i++
	}
	return out.String()
}

func TestPSITestData(t *testing.T) {
	root := filepath.Join(kotlinRepo(), "compiler", "psi", "psi-impl", "testData", "psi")
	if _, err := os.Stat(root); err != nil {
		t.Skipf("no Kotlin PSI test data at %s (set KOTLIN_REPO): %v", root, err)
	}
	var files []string
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if !d.IsDir() && (strings.HasSuffix(p, ".kt") || strings.HasSuffix(p, ".kts")) {
			files = append(files, p)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	sort.Strings(files)
	pass, total := 0, 0
	var failed []string
	var p Parser
	var tr Tree
	for _, f := range files {
		expected, err := os.ReadFile(strings.TrimSuffix(strings.TrimSuffix(f, ".kts"), ".kt") + ".txt")
		if err != nil {
			continue // no expected dump for this input
		}
		total++
		raw, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		// ParsingTestCase.loadFile trims the source text.
		src := []byte(strings.TrimSpace(string(raw)))
		if err := p.ParseInto(&tr, src, EntryFor(f)); err != nil {
			t.Fatalf("%s: %v", f, err)
		}
		actual := strings.TrimSpace(tr.DebugDump(filepath.Base(f)))
		exp := strings.TrimSpace(normalizeExpected(strings.TrimSpace(string(expected))))
		if actual == exp {
			pass++
			continue
		}
		rel, _ := filepath.Rel(root, f)
		failed = append(failed, rel)
		if os.Getenv("KESTREL_PSI_VERBOSE") == "1" {
			a, e := strings.Split(actual, "\n"), strings.Split(exp, "\n")
			for i := 0; i < max(len(a), len(e)); i++ {
				var x, y string
				if i < len(a) {
					x = a[i]
				}
				if i < len(e) {
					y = e[i]
				}
				if x != y {
					t.Logf("%s line %d:\n  exp| %s\n  act| %s", rel, i+1, y, x)
					break
				}
			}
		}
	}
	t.Logf("PSI test data: %d/%d identical to kotlinc's dumps; failing: %s", pass, total, strings.Join(failed, " "))
	min := psiMinPass
	if v := os.Getenv("KESTREL_PSI_MIN_PASS"); v != "" {
		if min, err = strconv.Atoi(v); err != nil {
			t.Fatal(err)
		}
	}
	if pass < min {
		t.Fatalf("PSI test data: %d passed, at least %d required", pass, min)
	}
}
