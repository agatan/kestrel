package oracle

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// Rule sets without a Go implementation yet: the configs below turn them off, so that the
// comparison covers the ported rules (and `ktrs lint` does not exit 2 for unported ones).
const lintUnportedSetsOff = `comments:
  active: false
complexity:
  active: false
coroutines:
  active: false
exceptions:
  active: false
naming:
  active: false
performance:
  active: false
potential-bugs:
  active: false
style:
  active: false
ktlint:
  active: false
`

// `ktrs lint` of the corpus: the reports (text and checkstyle) and exit codes of the Go and
// the Rust CLI are identical, with the default settings and with rule settings, severities,
// path filters and the non-buildUpon mode.
func TestLintMatchesRust(t *testing.T) {
	rust := requireBinary(t, "KTRS_RUST_BIN", "ktrs")
	goBin := buildGoKtrs(t)
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	roots := corpusRoots(t)
	dir := t.TempDir()
	write := func(name, text string) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		return p
	}
	defaults := write("defaults.yml", lintUnportedSetsOff)
	settings := write("settings.yml", lintUnportedSetsOff+`empty-blocks:
  excludes: ['**/kotlin/compiler/**', '**/*.kts']
  EmptyFunctionBlock:
    severity: warning
    ignoreOverridden: true
    aliases: [EmptyFun]
  EmptyCatchBlock:
    allowedExceptionNameRegex: 'e|_'
    includes: ['**/[a-m]*/**']
  EmptyClassBlock:
    active: false
  EmptyKotlinFile:
    severity: info
`)
	only := write("only.yml", `empty-blocks:
  EmptyIfBlock:
    active: true
  EmptyElseBlock:
    active: true
  EmptyWhenBlock:
    active: 'true'
`)
	cases := [][]string{
		{"--config", defaults},
		{"--config", defaults, "--format", "checkstyle"},
		{"--config", settings},
		{"--config", settings, "--format", "checkstyle"},
		{"--config", only, "--build-upon-default-config=false"},
	}
	for _, c := range cases {
		args := append(append([]string{"lint", "--base", repo}, c...), roots...)
		r, g := runCLI(t, rust, repo, args...), runCLI(t, goBin, repo, args...)
		if r.code != g.code {
			t.Errorf("ktrs %q: exit %d (rust) vs %d (go); go stderr: %s", c, r.code, g.code, g.stderr)
		}
		if r.stdout != g.stdout {
			rl, gl := strings.Split(r.stdout, "\n"), strings.Split(g.stdout, "\n")
			for i := 0; i < len(rl) || i < len(gl); i++ {
				var a, b string
				if i < len(rl) {
					a = rl[i]
				}
				if i < len(gl) {
					b = gl[i]
				}
				if a != b {
					t.Errorf("ktrs %q: first difference at line %d:\nrust: %s\ngo:   %s", c, i+1, a, b)
					break
				}
			}
		}
		t.Logf("ktrs %q: %d report lines, exit %d", c, strings.Count(r.stdout, "\n"), r.code)
	}
}
