package oracle

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/lint"
)

// lintUnportedOff is a detekt config that turns off the rules without a Go implementation
// yet, so that the comparison covers every ported rule (and `ktrs lint` does not exit 2).
func lintUnportedOff() string { return lintActivation(false) }

// lintActivation turns off the unported rules; allPorted also turns on every ported rule
// (detekt's inactive-by-default ones too).
func lintActivation(allPorted bool) string {
	type entry struct {
		id     string
		active bool
	}
	bySet := map[string][]entry{}
	var sets []string
	for _, p := range lint.Providers() {
		if p.Meta.RequiresTypes || (p.Create != nil && !allPorted) {
			continue
		}
		if _, ok := bySet[p.Meta.RuleSet]; !ok {
			sets = append(sets, p.Meta.RuleSet)
		}
		bySet[p.Meta.RuleSet] = append(bySet[p.Meta.RuleSet], entry{p.Meta.ID, p.Create != nil})
	}
	var b strings.Builder
	for _, s := range sets {
		b.WriteString(s + ":\n")
		for _, e := range bySet[s] {
			fmt.Fprintf(&b, "  %s:\n    active: %v\n", e.id, e.active)
		}
	}
	return b.String()
}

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
	defaults := write("defaults.yml", lintUnportedOff())
	settings := write("settings.yml", lintUnportedOff()+`empty-blocks:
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
	all := write("all.yml", lintActivation(true))
	only := write("only.yml", `empty-blocks:
  EmptyIfBlock:
    active: true
  EmptyElseBlock:
    active: true
  EmptyWhenBlock:
    active: 'true'
`)
	// detekt 1.x: every untyped 1.x rule on (with 1.x thresholds and formatting settings), and a
	// 1.x config on the 1.23.8 defaults.
	var all1 strings.Builder
	sets1 := map[string][]string{}
	var order1 []string
	for _, p := range lint.Detekt1RulesOf(lint.Providers(), true).Providers {
		if p.Meta.RequiresTypes {
			continue
		}
		if _, ok := sets1[p.Meta.RuleSet]; !ok {
			order1 = append(order1, p.Meta.RuleSet)
		}
		sets1[p.Meta.RuleSet] = append(sets1[p.Meta.RuleSet], p.Meta.ID)
	}
	for _, s := range order1 {
		all1.WriteString(s + ":\n")
		for _, id := range sets1[s] {
			fmt.Fprintf(&all1, "  %s:\n    active: true\n", id)
		}
	}
	detekt1All := write("detekt1_all.yml", all1.String())
	detekt1Settings := write("detekt1_settings.yml", `build:
  maxIssues: 100000
  weights:
    style: 0
complexity:
  ComplexCondition:
    threshold: 3
  LongParameterList:
    functionThreshold: 4
    constructorThreshold: 5
  TooManyFunctions:
    thresholdInFiles: 5
    thresholdInClasses: 5
  StringLiteralDuplication:
    active: true
    threshold: 2
    excludeStringsWithLessThan5Characters: false
style:
  ForbiddenImport:
    active: true
    imports: ['java.util.*']
  MaxLineLength:
    maxLineLength: 100
formatting:
  android: true
  MaximumLineLength:
    active: true
`)
	// Custom rules: untyped pattern rules and scripts (typed ones are skipped by `ktrs lint`).
	rulesDir := filepath.Join(dir, "rules")
	if err := os.Mkdir(rulesDir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, text := range map[string]string{
		"ktrs-rules.yml": `ruleSet: project
scripts: ['*.js', '*.ts']
rules:
  - id: NoThreadSleep
    message: "Thread.sleep($MS) blocks"
    severity: warning
    match: { pattern: Thread.sleep($MS) }
  - id: RequireMessage
    message: "require without message: $C"
    match:
      pattern: require($C)
      not: { inside: { kind: CLASS_INITIALIZER } }
  - id: SuspendSleep
    message: blocking delay
    match:
      any:
        - pattern: Thread.sleep($$$)
        - pattern: runBlocking($$$)
      inside: { kind: FUN, modifier: suspend }
  - id: LoggerSecrets
    message: "logging $MSG"
    match:
      pattern: $L.$M($MSG)
      where:
        $L: { regex: "^(log|logger|LOG)$" }
        $M: { regex: "^(info|warn|error|debug)$" }
        $MSG: { has: { kind: REFERENCE_EXPRESSION, regex: "(?i)password|secret|token" } }
  - id: RepositorySuffix
    message: repository class
    includes: ['**/*.kt']
    match: { kind: CLASS, name: 'Repository$', not: { modifier: abstract } }
  - id: EqualsSame
    message: "$X == $X"
    match: { pattern: $X == $X }
  - id: TodoCall
    message: todo
    active: false
    match: { pattern: TODO($$$) }
`,
		"printlns.js": `export default {
  id: "NoPrintln",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const callee = node.callee;
      if (callee && (callee.text === "println" || callee.text === "print")) {
        ctx.report(node, ` + "`${callee.text}(${node.arguments.map((a) => a.text).join(\", \")}) in ${enclosing(node)}`" + `);
      }
    },
  },
};
function enclosing(node) {
  for (let p = node.parent; p; p = p.parent) if (p.kind === "FUN" || p.kind === "CLASS") return ` + "`${p.kind}:${p.name}`" + `;
  return "file";
}
`,
		"structure.ts": `interface Node { kind: string; text: string; children: Node[]; range: number[]; name: string | null; receiver: Node | null; selector: Node | null }
export default {
  id: "LongChains",
  severity: "info",
  visit: {
    DOT_QUALIFIED_EXPRESSION(node: Node, ctx: any): void {
      let depth = 0;
      for (let n: Node | null = node; n && n.kind === "DOT_QUALIFIED_EXPRESSION"; n = n.receiver) depth++;
      if (depth >= 5) ctx.report(node, ` + "`chain of ${depth} at ${node.range} ${node.selector?.kind} ${node.children.length}`" + `);
    },
    STRING_TEMPLATE(node: Node, ctx: any): void {
      const t = node.text;
      if (t.length > 60 && t.includes("http")) ctx.report(node, ` + "`url ${t.length} ${t.slice(0, 20)}`" + `);
    },
  },
};
`,
	} {
		write(filepath.Join("rules", name), text)
	}
	rules := filepath.Join(rulesDir, "ktrs-rules.yml")
	cases := [][]string{
		{"--config", defaults, "--rules", rules},
		{"--config", only, "--build-upon-default-config=false", "--rules", rules, "--format", "checkstyle"},
		{"--detekt-version", "1.23.8"},
		{"--detekt-version", "1.23.8", "--config", detekt1All},
		{"--detekt-version", "1.23.8", "--config", detekt1Settings},
		{"--detekt-version", "1.23.8", "--config", detekt1Settings, "--build-upon-default-config=false"},
		{"--config", defaults},
		{"--config", defaults, "--format", "checkstyle"},
		{"--config", settings},
		{"--config", settings, "--format", "checkstyle"},
		{"--config", only, "--build-upon-default-config=false"},
		{"--config", all},
	}
	for _, c := range cases {
		args := append(append([]string{"lint", "--base", repo}, c...), roots...)
		r, g := runCLI(t, rust, repo, args...), runLintCLI(t, goBin, repo, args...)
		if r.code != g.code {
			t.Errorf("ktrs %q: exit %d (rust) vs %d (go); go stderr: %s", c, r.code, g.code, g.stderr)
		}
		compareLines(t, fmt.Sprintf("ktrs %q", c), normalizeLintReport(r.stdout), normalizeLintReport(g.stdout))
		t.Logf("ktrs %q: %d report lines, exit %d", c, strings.Count(r.stdout, "\n"), r.code)
	}
}

// writeLintSnippets writes the Kotlin snippets of the Rust rule tests (the raw string literals
// of crates/ktrs_lint/src/rules, trimIndent-ed) as files of dir: the cases detekt's and ktlint's
// own specs chose, far beyond what the corpus exercises.
func writeLintSnippets(t *testing.T, repo, dir string) int {
	t.Helper()
	n := 0
	root := filepath.Join(repo, "crates", "ktrs_lint", "src", "rules")
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(p, ".rs") {
			return err
		}
		src, err := os.ReadFile(p)
		if err != nil {
			return err
		}
		base := strings.TrimSuffix(filepath.Base(p), ".rs")
		for i, s := range rawStrings(string(src)) {
			name := filepath.Join(dir, fmt.Sprintf("%s_%s_%d.kt", filepath.Base(filepath.Dir(p)), base, i))
			if err := os.WriteFile(name, []byte(trimIndent(s)), 0o644); err != nil {
				return err
			}
			n++
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return n
}

// rawStrings are the contents of the raw string literals (r"...", r#"..."#, ...) of Rust source.
func rawStrings(src string) []string {
	var out []string
	for i := 0; i < len(src); i++ {
		if src[i] != 'r' || (i > 0 && (isIdent(src[i-1]) || src[i-1] == '\'')) {
			continue
		}
		j := i + 1
		for j < len(src) && src[j] == '#' {
			j++
		}
		if j >= len(src) || src[j] != '"' {
			continue
		}
		closing := "\"" + strings.Repeat("#", j-i-1)
		end := strings.Index(src[j+1:], closing)
		if end < 0 {
			break
		}
		out = append(out, src[j+1:j+1+end])
		i = j + end + len(closing)
	}
	return out
}

func isIdent(c byte) bool {
	return c == '_' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9'
}

// trimIndent is Kotlin's String.trimIndent.
func trimIndent(s string) string {
	lines := strings.Split(s, "\n")
	if len(lines) > 0 && strings.TrimSpace(lines[0]) == "" {
		lines = lines[1:]
	}
	if len(lines) > 0 && strings.TrimSpace(lines[len(lines)-1]) == "" {
		lines = lines[:len(lines)-1]
	}
	indent := -1
	for _, l := range lines {
		if strings.TrimSpace(l) == "" {
			continue
		}
		n := len(l) - len(strings.TrimLeft(l, " \t"))
		if indent < 0 || n < indent {
			indent = n
		}
	}
	for i, l := range lines {
		if len(l) >= indent && indent > 0 {
			lines[i] = l[indent:]
		} else if strings.TrimSpace(l) == "" {
			lines[i] = ""
		}
	}
	return strings.Join(lines, "\n")
}

// The ported rules on the snippets of the Rust rule tests: identical reports, all ported rules
// active.
func TestLintSnippetsMatchRust(t *testing.T) {
	rust := requireBinary(t, "KTRS_RUST_BIN", "ktrs")
	goBin := buildGoKtrs(t)
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "src")
	if err := os.Mkdir(src, 0o755); err != nil {
		t.Fatal(err)
	}
	n := writeLintSnippets(t, repo, src)
	cfg := filepath.Join(dir, "all.yml")
	if err := os.WriteFile(cfg, []byte(lintActivation(true)), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, format := range []string{"text", "checkstyle"} {
		args := []string{"lint", "--base", dir, "--config", cfg, "--format", format, "src"}
		r, g := runCLI(t, rust, dir, args...), runLintCLI(t, goBin, dir, args...)
		if r.code != g.code {
			t.Errorf("%s: exit %d (rust) vs %d (go); go stderr: %s", format, r.code, g.code, g.stderr)
		}
		compareLines(t, format, normalizeLintReport(r.stdout), normalizeLintReport(g.stdout))
		t.Logf("%s: %d snippets, %d report lines", format, n, strings.Count(r.stdout, "\n"))
	}
}

// compareLines reports the first differences of two reports.
func compareLines(t *testing.T, what, rust, goOut string) {
	t.Helper()
	if rust == goOut {
		return
	}
	rl, gl := strings.Split(rust, "\n"), strings.Split(goOut, "\n")
	rs, gs := map[string]bool{}, map[string]bool{}
	for _, l := range rl {
		rs[l] = true
	}
	for _, l := range gl {
		gs[l] = true
	}
	shown := 0
	for _, l := range rl {
		if !gs[l] && shown < 20 {
			t.Errorf("%s: only rust: %s", what, l)
			shown++
		}
	}
	for _, l := range gl {
		if !rs[l] && shown < 40 {
			t.Errorf("%s: only go:   %s", what, l)
			shown++
		}
	}
	if shown == 0 {
		t.Errorf("%s: same lines in a different order", what)
	}
}

var checkstyleMessage = regexp.MustCompile(` message="[^"]*"`)

// normalizeLintReport sorts the runs of report lines that differ only in their message: the
// Rust ktrs reports the findings of one rule at one element in hash map order where detekt
// (and the Go port) use insertion order (MethodOverloading, deviation L1 of GO_REWRITE.md).
func normalizeLintReport(report string) string {
	// The Rust ktrs names FUN nodes FUNCTION (deviation R1), which ktlint's Kdoc rule prints.
	report = strings.ReplaceAll(report, "of 'function' [ktlint:Kdoc]", "of 'fun' [ktlint:Kdoc]")
	report = strings.ReplaceAll(report, "inside 'function' [ktlint:Kdoc]", "inside 'fun' [ktlint:Kdoc]")
	report = strings.ReplaceAll(report, "of &apos;function&apos;\" source=\"detekt.Kdoc\"", "of &apos;fun&apos;\" source=\"detekt.Kdoc\"")
	report = strings.ReplaceAll(report, "inside &apos;function&apos;\" source=\"detekt.Kdoc\"", "inside &apos;fun&apos;\" source=\"detekt.Kdoc\"")
	lines := strings.Split(report, "\n")
	key := func(l string) string {
		if strings.HasPrefix(l, "\t<error ") {
			return checkstyleMessage.ReplaceAllString(l, "")
		}
		i, j := strings.Index(l, ": "), strings.LastIndex(l, " [")
		if i < 0 || j < i {
			return l
		}
		return l[:i] + l[j:]
	}
	for i := 0; i < len(lines); {
		j := i + 1
		for j < len(lines) && key(lines[j]) == key(lines[i]) {
			j++
		}
		sort.Strings(lines[i:j])
		i = j
	}
	return strings.Join(lines, "\n")
}

// runLintCLI runs the Go ktrs with the Rust ktrs's parser deviations (error recovery), so that
// the lint comparison is not about the parser.
func runLintCLI(t *testing.T, bin, dir string, args ...string) result {
	t.Helper()
	t.Setenv("KTRS_PARSER_RUST_ORACLE_COMPAT", "1")
	return runCLI(t, bin, dir, args...)
}

// --auto-correct on the snippets of the Rust rule tests: the same reports and the same corrected
// files.
func TestLintAutoCorrectMatchesRust(t *testing.T) {
	rust := requireBinary(t, "KTRS_RUST_BIN", "ktrs")
	goBin := buildGoKtrs(t)
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	dirs := map[string]string{}
	for _, side := range []string{"rust", "go"} {
		dir := t.TempDir()
		if err := os.Mkdir(filepath.Join(dir, "src"), 0o755); err != nil {
			t.Fatal(err)
		}
		writeLintSnippets(t, repo, filepath.Join(dir, "src"))
		if err := os.WriteFile(filepath.Join(dir, "all.yml"), []byte(lintActivation(true)), 0o644); err != nil {
			t.Fatal(err)
		}
		dirs[side] = dir
	}
	args := func(dir string) []string {
		return []string{"lint", "--base", dir, "--config", filepath.Join(dir, "all.yml"), "--auto-correct", "src"}
	}
	r := runCLI(t, rust, dirs["rust"], args(dirs["rust"])...)
	g := runLintCLI(t, goBin, dirs["go"], args(dirs["go"])...)
	if r.code != g.code {
		t.Errorf("exit %d (rust) vs %d (go); go stderr: %s", r.code, g.code, g.stderr)
	}
	// R27: a finding whose correction is discarded (it overlaps one applied before it) is not
	// auto-corrected in Go; the Rust ktrs marks it. The corrected files are compared below.
	const marker = " (auto-corrected)"
	t.Logf("auto-corrected findings: rust %d, go %d", strings.Count(r.stdout, marker), strings.Count(g.stdout, marker))
	// Findings at one position are ordered by their text, marker included: compare as sets.
	unmarked := func(report string) string {
		lines := strings.Split(strings.ReplaceAll(normalizeLintReport(report), marker, ""), "\n")
		slices.Sort(lines)
		return strings.Join(lines, "\n")
	}
	compareLines(t, "report", unmarked(r.stdout), unmarked(g.stdout))
	entries, err := os.ReadDir(filepath.Join(dirs["rust"], "src"))
	if err != nil {
		t.Fatal(err)
	}
	fixed, differ := 0, 0
	for _, e := range entries {
		rb, err1 := os.ReadFile(filepath.Join(dirs["rust"], "src", e.Name()))
		gb, err2 := os.ReadFile(filepath.Join(dirs["go"], "src", e.Name()))
		if err1 != nil || err2 != nil {
			t.Fatal(err1, err2)
		}
		orig, _ := os.ReadFile(filepath.Join(dirs["rust"], "src", e.Name()))
		_ = orig
		if string(rb) != string(gb) {
			differ++
			if differ <= 10 {
				t.Errorf("%s corrected differently:\nrust: %q\ngo:   %q", e.Name(), rb, gb)
			}
		}
		fixed++
	}
	t.Logf("%d files compared after --auto-correct, %d differ", fixed, differ)
}
