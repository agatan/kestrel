package oracle

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

// typedClasspath is the classpath of the typed rule tests (detekt's KotlinEnvironmentContainer):
// kotlin-stdlib, kotlinx-coroutines core and test, the JDK image.
func typedClasspath(t *testing.T) []string {
	cp := callClasspath(t)
	out := []string{cp[0]}
	for _, j := range cp {
		if strings.Contains(filepath.Base(j), "kotlinx-coroutines-core-jvm") {
			out = append(out, j)
		}
	}
	home, _ := os.UserHomeDir()
	if found, _ := filepath.Glob(filepath.Join(home, ".gradle/caches/modules-2/files-2.1/org.jetbrains.kotlinx/kotlinx-coroutines-test-jvm/*/*/kotlinx-coroutines-test-jvm-*.jar")); len(found) > 0 {
		out = append(out, found[len(found)-1])
	}
	return append(out, cp[len(cp)-1])
}

// writeTypedSnippets writes the snippets of the typed rules' tests (the raw strings of the
// rule files that require types) and returns their paths.
func writeTypedSnippets(t *testing.T, repo, dir string) []string {
	t.Helper()
	var out []string
	root := filepath.Join(repo, "crates", "ktrs_lint", "src", "rules", "detekt")
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(p, ".rs") {
			return err
		}
		src, err := os.ReadFile(p)
		if err != nil {
			return err
		}
		if !strings.Contains(string(src), "requires_types: true") && !strings.Contains(string(src), "simple_typed_rule!") {
			return nil
		}
		base := strings.TrimSuffix(filepath.Base(p), ".rs")
		snippets := rawStrings(string(src))
		if i := strings.Index(string(src), "#[cfg(test)]"); i >= 0 {
			snippets = append(snippets, escapedCodeStrings(string(src[i:]))...)
		}
		for i, s := range snippets {
			name := filepath.Join(dir, fmt.Sprintf("%s_%s_%d.kt", filepath.Base(filepath.Dir(p)), base, i))
			if err := os.WriteFile(name, []byte(trimIndent(s)), 0o644); err != nil {
				return err
			}
			out = append(out, name)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return out
}

// The typed rules on the snippets of the Rust typed rule tests, every rule active, each snippet
// resolved against the typed test classpath: identical reports (KTRS_TYPED_FILTER: a substring
// of the snippet names to compare; KTRS_TYPED_STEP: sample every n-th snippet).
func TestTypedLintSnippetsMatchRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "src")
	if err := os.Mkdir(src, 0o755); err != nil {
		t.Fatal(err)
	}
	all := writeTypedSnippets(t, repo, src)
	var files []string
	filter := os.Getenv("KTRS_TYPED_FILTER")
	for _, f := range all {
		if filter == "" || strings.Contains(filepath.Base(f), filter) {
			files = append(files, f)
		}
	}
	compareTypedLint(t, oracle, dir, sampleBodies(files, 1), lintActivation(true), "")
}

// The typed rules (and all others) on the everyday corpus and the compiler test data, each file
// resolved on its own: identical reports (sampled; KTRS_BODIES_FULL=1 for all).
func TestTypedLintCorpusMatchRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	compareTypedLint(t, oracle, t.TempDir(), sampleBodies(c.Files, 50), lintActivation(true), "")
}

// withoutFileReports drops the reports of findings on a whole file (at 1:1, with the
// continuation lines of multi-line messages).
func withoutFileReports(block string) string {
	var out []string
	skip := false
	for _, l := range strings.Split(block, "\n") {
		if strings.HasPrefix(l, "/") {
			skip = strings.Contains(l, ":1:1: ")
		}
		if !skip {
			out = append(out, l)
		}
	}
	return strings.Join(out, "\n")
}

// escapedOtherErrorTexts are otherErrorTexts inside JSON strings (script rule reports).
var escapedOtherErrorTexts = regexp.MustCompile(`Other\(\\".*?\\"\)`)

func normalizeTypedLint(s string) string {
	return escapedOtherErrorTexts.ReplaceAllString(normalizeBodies(normalizeLintReport(s)), "Other(_)")
}

func compareTypedLint(t *testing.T, oracle, dir string, files []string, config, rules string) {
	t.Helper()
	cfgPath := filepath.Join(dir, "all.yml")
	if err := os.WriteFile(cfgPath, []byte(config), 0o644); err != nil {
		t.Fatal(err)
	}
	cp := typedClasspath(t)
	t0 := time.Now()
	goOut, err := TypedLintOf(config, cp, files, rules)
	if err != nil {
		t.Fatal(err)
	}
	goTime := time.Since(t0)
	cpl, err := writeLines(dir, "cp.txt", cp)
	if err != nil {
		t.Fatal(err)
	}
	fl, err := writeLines(dir, "files.txt", files)
	if err != nil {
		t.Fatal(err)
	}
	t1 := time.Now()
	args := []string{"typed-lint", cfgPath, cpl, fl}
	if rules != "" {
		args = append(args, rules)
	}
	out, err := run(oracle, args...)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("%d snippets; go %v, rust %v", len(files), goTime, time.Since(t1))
	// Rendered error types carry arena ids (normalizeBodies).
	goBlocks, rust := splitLibraryDump(normalizeTypedLint(goOut)), splitLibraryDump(normalizeTypedLint(string(out)))
	bad := map[string][2]string{}
	lines := 0
	pinned := loadPinnedDiffs(t, "pinned_check_diffs.txt")
	for k, g := range goBlocks {
		lines += strings.Count(rust[k], "\n") - 1
		r := rust[k]
		if r == g {
			continue
		}
		// The compiler diagnostics of files with pinned `checks` deviations (Go follows kotlinc
		// there, docs/GO_REWRITE.md) differ as pinned: script rules report them as text.
		if i := slices.IndexFunc(pinned, func(p pinnedDiff) bool { return strings.HasSuffix(k, p.suffix) }); i >= 0 && withoutFileReports(g) == withoutFileReports(r) {
			t.Logf("difference from Rust %s: %s (compiler diagnostics, pinned in pinned_check_diffs.txt)", k, pinned[i].deviation)
			continue
		}
		bad[k] = [2]string{g, r}
	}
	t.Logf("%d/%d snippets identical, %d report lines", len(goBlocks)-len(bad), len(goBlocks), lines)
	reportBlocks(t, bad, "KTRS_TYPED_DIFF")
}

// escapedCodeStrings are the ordinary string literals of Rust source that span lines (`\n`
// escapes), decoded: the code snippets of tests that do not use raw strings.
func escapedCodeStrings(src string) []string {
	var out []string
	for i := 0; i < len(src); i++ {
		if src[i] != '"' || (i > 0 && (src[i-1] == '\\' || src[i-1] == '\'' || src[i-1] == '#' || src[i-1] == 'r')) {
			continue
		}
		var b strings.Builder
		j := i + 1
		ok := false
		for ; j < len(src); j++ {
			c := src[j]
			if c == '"' {
				ok = true
				break
			}
			if c != '\\' || j+1 >= len(src) {
				b.WriteByte(c)
				continue
			}
			j++
			switch src[j] {
			case 'n':
				b.WriteByte('\n')
			case 't':
				b.WriteByte('\t')
			case 'r':
				b.WriteByte('\r')
			case '0':
				b.WriteByte(0)
			case 'u':
				end := strings.IndexByte(src[j:], '}')
				if end < 0 || j+1 >= len(src) || src[j+1] != '{' {
					b.WriteByte(src[j])
					continue
				}
				if v, err := strconv.ParseUint(src[j+2:j+end], 16, 32); err == nil {
					b.WriteRune(rune(v))
				}
				j += end
			case '\n':
				for j+1 < len(src) && (src[j+1] == ' ' || src[j+1] == '\t' || src[j+1] == '\n' || src[j+1] == '\r') {
					j++
				}
			default:
				b.WriteByte(src[j])
			}
		}
		if !ok {
			break
		}
		if text := b.String(); strings.Contains(text, "\n") && len(text) > 15 {
			out = append(out, text)
		}
		i = j
	}
	return out
}
