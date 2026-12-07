package harness

// The lint of the corpora (testdata/everyday and the compiler test data of third_party/kotlin)
// under twelve configurations: detekt 2 and 1.x, rule settings, severities, path filters, the
// non-buildUpon mode, custom pattern and script rules. The reports are too large to commit
// (about 40 MB each), so testdata/lint/corpus.txt pins per configuration the exit code, the
// number of report lines, their SHA-256 and the findings per rule; until the cutover
// (2026-12-02) the same reports were compared with the Rust kestrel. KESTREL_LINT_BLESS=1 rewrites
// the file after a deliberate change; KESTREL_LINT_CORPUS_OUT=<dir> writes the full reports there
// to diff them across commits.

import (
	"crypto/sha256"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
)

// lintCorpusRoots are the corpora, relative to the repository root.
var lintCorpusRoots = []string{"third_party/kotlin", "testdata/everyday"}

func TestLintCorpus(t *testing.T) {
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	write := func(name, text string) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		return p
	}
	defaults := write("defaults.yml", lintActivation(false))
	settings := write("settings.yml", lintActivation(false)+`empty-blocks:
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
	// Custom rules: untyped pattern rules and scripts (typed ones are skipped by `kestrel lint`).
	rulesDir := filepath.Join(dir, "rules")
	if err := os.Mkdir(rulesDir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, text := range map[string]string{
		"kestrel-rules.yml": `ruleSet: project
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
	rules := filepath.Join(rulesDir, "kestrel-rules.yml")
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
	golden := lintTestdata(t)
	t.Chdir(repo)
	var b strings.Builder
	for _, c := range cases {
		code, out := runLint(t, append(append([]string{"--base", repo}, c...), lintCorpusRoots...)...)
		out = strings.ReplaceAll(out, dir, "$CONFIG")
		args := strings.ReplaceAll(strings.Join(c, " "), dir, "$CONFIG")
		if d := os.Getenv("KESTREL_LINT_CORPUS_OUT"); d != "" {
			name := strings.NewReplacer("$CONFIG/", "", "/", "_", " ", "_", "-", "").Replace(args)
			if err := os.WriteFile(filepath.Join(d, name+".txt"), []byte(out), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		b.WriteString(corpusDigest(args, code, out))
	}
	got := b.String()
	path := filepath.Join(golden, "corpus.txt")
	if os.Getenv("KESTREL_LINT_BLESS") == "1" {
		if err := os.WriteFile(path, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	want := readText(t, path)
	if got != want {
		wl := strings.Split(want, "\n")
		gs := map[string]bool{}
		for _, l := range strings.Split(got, "\n") {
			gs[l] = true
		}
		ws := map[string]bool{}
		for _, l := range wl {
			ws[l] = true
		}
		for _, l := range wl {
			if !gs[l] {
				t.Errorf("corpus.txt: missing: %s", l)
			}
		}
		for _, l := range strings.Split(got, "\n") {
			if !ws[l] {
				t.Errorf("corpus.txt: new:     %s", l)
			}
		}
		t.Errorf("corpus.txt differs from the digests of this run (lines above; none listed: same lines in another order or count)")
		t.Log("KESTREL_LINT_BLESS=1 rewrites testdata/lint/corpus.txt after a deliberate change")
	}
}

// corpusDigest pins one report: exit code, line count, SHA-256 and findings per rule (text
// reports end their lines with [ruleSet:Rule], checkstyle ones carry source="detekt.Rule").
func corpusDigest(args string, code int, report string) string {
	counts := map[string]int{}
	for _, l := range strings.Split(report, "\n") {
		if i := strings.LastIndex(l, " ["); i >= 0 && strings.HasSuffix(strings.TrimSuffix(l, " (auto-corrected)"), "]") {
			counts[strings.TrimSuffix(strings.TrimSuffix(l, " (auto-corrected)")[i+2:], "]")]++
		} else if i := strings.Index(l, ` source="`); i >= 0 {
			rest := l[i+len(` source="`):]
			counts[rest[:strings.IndexByte(rest, '"')]]++
		}
	}
	rules := make([]string, 0, len(counts))
	for r := range counts {
		rules = append(rules, r)
	}
	sort.Strings(rules)
	var b strings.Builder
	fmt.Fprintf(&b, "== %s\nexit %d, %d lines, sha256 %x\n", args, code, strings.Count(report, "\n"), sha256.Sum256([]byte(report)))
	for _, r := range rules {
		fmt.Fprintf(&b, "  %s %d\n", r, counts[r])
	}
	return b.String()
}

// Every rule, type resolution on, on a sample of the corpora (every 50th file; each file
// resolved as a module of its own): the full report is pinned in typed_corpus.report.gz.
func TestTypedLintCorpus(t *testing.T) {
	classpath := typedClasspath(t)
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	var roots []string
	for _, r := range lintCorpusRoots {
		roots = append(roots, filepath.Join(repo, r))
	}
	c, err := Collect(roots...)
	if err != nil {
		t.Fatal(err)
	}
	user, err := lint.ParseConfig(typedLintActivation())
	if err != nil {
		t.Fatal(err)
	}
	providers := lint.Providers()
	engine, err := lint.NewEngineWithTypes(providers, lint.EffectiveConfig(user, true, providers), "/")
	if err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	for i := 0; i < len(c.Files); i += 50 {
		f := c.Files[i]
		rel, err := filepath.Rel(repo, f)
		if err != nil {
			t.Fatal(err)
		}
		text, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		b.WriteString("== " + rel + "\n")
		b.WriteString(typedLintFile(engine, classpath, "/"+filepath.ToSlash(rel), string(text)))
	}
	checkGolden(t, "typed_corpus.report", b.String())
}
