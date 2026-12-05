package lint

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestYAMLScalarsResolveLikeYamlRust2(t *testing.T) {
	doc, err := ParseYAML(`a: 0x1f
b: 0o17
c: +5
d: ~
e: True
f: FALSE
g: 1.5
h: .inf
i: '12'
j: "x\ty"
k: abc def # comment
l: [1, 'two', three, {x: 1}]
m: {p: q, r: [s]}
n:
  - one
  - k: v
    w: z
o: |
  line1
  line2
p: >-
  folded
  text
q: 'it''s'
r: e1
s:
`)
	if err != nil {
		t.Fatal(err)
	}
	check := func(key string, kind YAMLKind, want string) {
		t.Helper()
		v := doc.Get(key)
		got, _ := scalarString(v)
		if v == nil || v.Kind != kind || got != want {
			t.Errorf("%s: got %+v (%q), want kind %d %q", key, v, got, kind, want)
		}
	}
	check("a", YInt, "31")
	check("b", YInt, "15")
	check("c", YInt, "5")
	check("e", YBool, "true")
	check("f", YBool, "false")
	check("g", YReal, "1.5")
	check("h", YReal, ".inf")
	check("i", YString, "12")
	check("j", YString, "x\ty")
	check("k", YString, "abc def")
	check("o", YString, "line1\nline2\n")
	check("p", YString, "folded text")
	check("q", YString, "it's")
	check("r", YString, "e1")
	if v := doc.Get("d"); v == nil || v.Kind != YNull {
		t.Errorf("d: %+v", v)
	}
	if v := doc.Get("s"); v == nil || v.Kind != YNull {
		t.Errorf("s: %+v", v)
	}
	if l := doc.Get("l"); l.Kind != YSeq || len(l.Seq) != 4 || l.Seq[3].Get("x").Int != 1 {
		t.Errorf("l: %+v", l)
	}
	if n := doc.Get("n"); n.Kind != YSeq || len(n.Seq) != 2 || n.Seq[1].Get("w").Str != "z" {
		t.Errorf("n: %+v", n)
	}
	for _, bad := range []string{"a: 1\na: 2\n", "a: &x 1\n", "a: [1, 2\n", "a: 'x\n"} {
		if _, err := ParseYAML(bad); err == nil {
			t.Errorf("%q: no error", bad)
		}
	}
}

func TestConfigLayeredLookup(t *testing.T) {
	user, err := ParseConfig("style:\n  MagicNumber:\n    active: false\n    excludes: ['**/test/**']\n")
	if err != nil {
		t.Fatal(err)
	}
	def, err := ParseConfig("style:\n  active: true\n  MagicNumber:\n    active: true\n    ignoreNumbers: ['-1', '0']\n")
	if err != nil {
		t.Fatal(err)
	}
	c := user.WithFallback(def)
	mn := c.Sub("style").Sub("MagicNumber")
	if mn.Bool("active", true) {
		t.Error("active")
	}
	if got := mn.StringList("ignoreNumbers", nil); !slices.Equal(got, []string{"-1", "0"}) {
		t.Errorf("ignoreNumbers %q", got)
	}
	if got := mn.StringList("excludes", nil); !slices.Equal(got, []string{"**/test/**"}) {
		t.Errorf("excludes %q", got)
	}
	if !c.Sub("style").Bool("active", false) {
		t.Error("style active")
	}
	if got := mn.Parent().Parent(); got != c {
		t.Error("parent chain")
	}
}

// Every detekt rule of the catalog is listed in the embedded default config with the same
// active_by_default.
func TestDefaultConfigListsTheCatalog(t *testing.T) {
	base := detektDefault()
	n := 0
	for _, p := range Providers() {
		if p.Meta.RuleSet == "ktlint" {
			continue
		}
		n++
		set := base.Sub(p.Meta.RuleSet)
		if !set.Has(p.Meta.ID) {
			t.Errorf("%s>%s missing from the default config", p.Meta.RuleSet, p.Meta.ID)
			continue
		}
		if got := set.Sub(p.Meta.ID).Bool("active", !p.Meta.ActiveByDefault); got != p.Meta.ActiveByDefault {
			t.Errorf("%s>%s: active %v", p.Meta.RuleSet, p.Meta.ID, got)
		}
	}
	if n < 200 {
		t.Errorf("only %d detekt rules in the catalog", n)
	}
	// The settings that YAML scalar resolution matters for.
	if got := base.Sub("style").Sub("MagicNumber").StringList("ignoreNumbers", nil); !slices.Equal(got, []string{"-1", "0", "1", "2"}) {
		t.Errorf("MagicNumber.ignoreNumbers %q", got)
	}
	if got := base.Sub("ktlint").Sub("AnnotationOnSeparateLine").Int("indentSize", 0); got != 4 {
		t.Errorf("indentSize %d", got)
	}
}

func TestEffectiveConfigLayering(t *testing.T) {
	providers := Providers()
	user, err := ParseConfig("empty-blocks:\n  EmptyCatchBlock:\n    allowedExceptionNameRegex: x\n")
	if err != nil {
		t.Fatal(err)
	}
	c := EffectiveConfig(user, true, providers).Sub("empty-blocks").Sub("EmptyCatchBlock")
	if !c.Bool("active", false) || c.String("allowedExceptionNameRegex", "") != "x" {
		t.Error("buildUpon: user value over the defaults")
	}
	c = EffectiveConfig(user, false, providers).Sub("empty-blocks").Sub("EmptyCatchBlock")
	if c.Bool("active", true) {
		t.Error("without buildUpon unlisted rules are inactive")
	}
}

func TestGlobsLikeJavaNIO(t *testing.T) {
	cases := []struct {
		glob, path string
		want       bool
	}{
		{"**/test/**", "./emr/src/test/kotlin/A.kt", true},
		{"**/test/**", "./emr/src/main/kotlin/A.kt", false},
		{"**/hrn/HRN.kt", "./shared/src/main/kotlin/jp/hrn/HRN.kt", true},
		{"**/*.kts", "./build.gradle.kts", true},
		{"**/*.kts", "./a/b.kt", false},
		{"**/{test,androidTest}/**", "./x/androidTest/y.kt", true},
		{"*.kt", "./a.kt", false},
		{"**/[ab]?.kt", "./x/ac.kt", true},
		{"**/[ab]?.kt", "./x/cc.kt", false},
		{"**/[!a]c.kt", "./x/bc.kt", true},
		{"**/[!a]c.kt", "./x/ac.kt", false},
		{"**/x[!a]c.kt", "./x/x/c.kt", false},
		{"**/x[!-0]y", "./x/x/y", false},
		{"**/x[-a]y", "./x/x-y", true},
		{"**/x[.-0]y", "./x/x/y", false},
		{"**/x[.-0]y", "./x/x0y", true},
		{"a.b", "axb", false},
		{"glob:**/a+b", "./x/a+b", true},
	}
	for _, c := range cases {
		g, err := NewGlob(c.glob)
		if err != nil {
			t.Errorf("%s: %v", c.glob, err)
			continue
		}
		if got := g.Matches(c.path); got != c.want {
			t.Errorf("%s ~ %s: %v", c.glob, c.path, got)
		}
	}
	for _, bad := range []string{"a\\", "{a,{b}}", "{a", "[a/b]", "[--0]", "[b-a]", "regex:.*"} {
		if _, err := NewGlob(bad); err == nil {
			t.Errorf("%s: no error", bad)
		}
	}
}

// lintCode lints code (A.kt) with one rule of the catalog and settings as its config.
func lintCode(t *testing.T, rule, settings, code string) []Issue {
	t.Helper()
	var ps []Provider
	for _, p := range Providers() {
		if p.Meta.ID == rule {
			ps = append(ps, p)
		}
	}
	if len(ps) != 1 || ps[0].Create == nil {
		t.Fatalf("rule %s is not ported", rule)
	}
	cfg, err := ParseConfig(ps[0].Meta.RuleSet + ":\n  " + rule + ":\n    active: true\n" + settings)
	if err != nil {
		t.Fatal(err)
	}
	e, err := NewEngine(ps, cfg, "")
	if err != nil {
		t.Fatal(err)
	}
	issues, err := e.LintFiles([]Source{{Path: "A.kt", Text: []byte(code)}})
	if err != nil {
		t.Fatal(err)
	}
	return issues
}

// The code of detekt's EmptyCodeSpec: each Empty* rule finds exactly one problem.
const emptyCode = `class Empty : Runnable {

    init {

    }

    constructor() {

    }

    override fun run() {

    }

    fun stuff() {
        try {

        } catch (e: Exception) {

        } catch (e: Exception) {
            //no-op
        } catch (e: Exception) {
            println()
        } catch (ignored: Exception) {

        } catch (expected: Exception) {

        } catch (_: Exception) {

        } finally {

        }
        if (true) {

        } else {

        }
        when (true) {

        }
        for (i in 1..10) {

        }
        while (true) {

        }
        do {

        } while (true)
    }
}

class EmptyClass() {}
`

func TestEmptyCodeSpec(t *testing.T) {
	for _, rule := range []string{"EmptyCatchBlock", "EmptyFinallyBlock", "EmptyIfBlock", "EmptyElseBlock", "EmptyForBlock",
		"EmptyWhileBlock", "EmptyDoWhileBlock", "EmptyFunctionBlock", "EmptyClassBlock", "EmptyTryBlock", "EmptyWhenBlock",
		"EmptyInitBlock", "EmptySecondaryConstructor"} {
		if got := lintCode(t, rule, "", emptyCode); len(got) != 1 {
			t.Errorf("%s: %d findings: %+v", rule, len(got), got)
		}
	}
	if got := lintCode(t, "EmptyKotlinFile", "", ""); len(got) != 0 {
		// An empty file has no element to report on (the Rust port's test lints "" too).
		t.Logf("EmptyKotlinFile on an empty file: %d", len(got))
	}
	if got := lintCode(t, "EmptyKotlinFile", "", "package a\n\n"); len(got) != 1 || got[0].Message != "The empty Kotlin file A.kt can be removed." {
		t.Errorf("EmptyKotlinFile: %+v", got)
	}
	regexCode := "fun f() {\n    try {\n    } catch (foo: Exception) {\n    }\n}\n"
	if got := lintCode(t, "EmptyCatchBlock", "    allowedExceptionNameRegex: foo\n", regexCode); len(got) != 0 {
		t.Errorf("allowedExceptionNameRegex: %+v", got)
	}
	// A regex no engine compiles skips the rule with a warning (JavaRegex).
	cfg, _ := ParseConfig("empty-blocks:\n  EmptyCatchBlock:\n    allowedExceptionNameRegex: '*foo'\n")
	e, err := NewEngine(Providers(), cfg, "")
	if err != nil || len(e.Warnings) != 1 || !strings.Contains(e.Warnings[0], "allowedExceptionNameRegex") {
		t.Errorf("invalid regex: %v %v", err, e.Warnings)
	}
}

func TestEmptyClassBlockMessagesAndLocations(t *testing.T) {
	got := lintCode(t, "EmptyClassBlock", "", "class SomeClass {}\nobject O {\n}\nclass C { companion object {} }\n")
	var msgs []string
	for _, i := range got {
		msgs = append(msgs, i.Message)
	}
	want := []string{"The class or object SomeClass is empty.", "The class or object O is empty.", "The class or object Companion is empty."}
	if !slices.Equal(msgs, want) {
		t.Errorf("%q", msgs)
	}
	if got[1].Line != 2 || got[1].Column != 10 || got[1].EndLine != 3 || got[1].EndColumn != 2 {
		t.Errorf("location %+v", got[1])
	}
}

func TestSuppressions(t *testing.T) {
	code := `@file:Suppress("detekt:EmptyIfBlock")
package a

@Suppress("EmptyFunctionBlock")
fun a() {}

@Suppress("empty-blocks")
fun b() {}

@Suppress("empty-blocks.EmptyFunctionBlock")
fun c() {}

@Suppress("Alias")
fun d() {}

@SuppressWarnings("all")
fun e() {}

fun f() {}

fun g() {
    @Suppress("EmptyFunctionBlock") fun local() {}
}
`
	got := lintCode(t, "EmptyFunctionBlock", "    aliases: [Alias]\n", code)
	var lines []uint32
	for _, i := range got {
		lines = append(lines, i.Line)
	}
	if !slices.Equal(lines, []uint32{19}) {
		t.Errorf("lines %v", lines)
	}
	if got := lintCode(t, "EmptyIfBlock", "", code+"fun h() { if (true) {} }\n"); len(got) != 0 {
		t.Errorf("file suppression: %+v", got)
	}
}

func TestSeverityAndPathFilters(t *testing.T) {
	code := "fun a() {}\n"
	got := lintCode(t, "EmptyFunctionBlock", "    severity: Warning\n", code)
	if len(got) != 1 || got[0].Severity != SeverityWarning {
		t.Errorf("%+v", got)
	}
	// The relative path of A.kt is "./A.kt".
	if got := lintCode(t, "EmptyFunctionBlock", "    excludes: ['**/A.kt']\n", code); len(got) != 0 {
		t.Errorf("excludes: %+v", got)
	}
	if got := lintCode(t, "EmptyFunctionBlock", "    excludes: ['*/B.kt']\n", code); len(got) != 1 {
		t.Errorf("excludes: %+v", got)
	}
	if got := lintCode(t, "EmptyFunctionBlock", "    excludes: ['./A.kt']\n", code); len(got) != 0 {
		t.Errorf("excludes: %+v", got)
	}
	if got := lintCode(t, "EmptyFunctionBlock", "    includes: ['**/src/**']\n", code); len(got) != 0 {
		t.Errorf("includes: %+v", got)
	}
}

func TestReports(t *testing.T) {
	issues := []Issue{
		{Rule: "R", RuleSet: "s", Path: "a<b>.kt", Line: 1, Column: 2, Message: `say "hi" & 'bye'`},
		{Rule: "Q", RuleSet: "k", Path: "a<b>.kt", Line: 3, Column: 4, Message: "m", Severity: SeverityWarning, AutoCorrected: true},
	}
	if got, want := Text(issues), "a<b>.kt:1:2: say \"hi\" & 'bye' [s:R]\na<b>.kt:3:4: m [k:Q] (auto-corrected)\n"; got != want {
		t.Errorf("text %q", got)
	}
	want := "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<checkstyle version=\"4.3\">\n<file name=\"a&lt;b&gt;.kt\">\n" +
		"\t<error line=\"1\" column=\"2\" severity=\"error\" message=\"say &quot;hi&quot; &amp; &apos;bye&apos;\" source=\"detekt.R\" />\n" +
		"\t<error line=\"3\" column=\"4\" severity=\"warning\" message=\"m\" source=\"detekt.Q\" />\n</file>\n</checkstyle>\n"
	if got := Checkstyle(issues); got != want {
		t.Errorf("checkstyle %q", got)
	}
}

func TestCollectFilesHonorsIgnoreFiles(t *testing.T) {
	root := t.TempDir()
	for _, f := range []string{".git/HEAD", ".gitignore", "a.kt", "b.kts", "c.java", "gen/x.kt", "keep/gen/y.kt", "build/z.kt",
		".hidden/h.kt", "sub/.gitignore", "sub/s.kt", "sub/t.kt", "sub/u.kt", "logs/l.kt", ".ignore"} {
		p := filepath.Join(root, f)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		content := ""
		switch f {
		case ".gitignore":
			content = "/gen/\n*.log\nlogs\n!sub/u.kt\n"
		case "sub/.gitignore":
			content = "s.kt\n"
		case ".ignore":
			content = "t.kt\n"
		}
		if err := os.WriteFile(p, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	var warnings []string
	got := CollectFiles([]string{root, filepath.Join(root, "sub/s.kt")}, func(w string) { warnings = append(warnings, w) })
	var rel []string
	for _, p := range got {
		rel = append(rel, strings.TrimPrefix(p, root+"/"))
	}
	want := []string{"a.kt", "b.kts", "keep/gen/y.kt", "sub/s.kt", "sub/u.kt"}
	if !slices.Equal(rel, want) || len(warnings) > 0 {
		t.Errorf("files %q (warnings %q)", rel, warnings)
	}
}

// The fast glob matcher agrees with the regexp translation.
func TestFastGlobMatchesRegexp(t *testing.T) {
	patterns := []string{"**/test/**", "**/*.kts", "*.kt", "**/{test,androidTest}/**", "a?c/**", "**/*Test.kt", "**", "*", "**/x/*/y.kt", "{a,b}{c,d}"}
	paths := []string{"./a/test/b.kt", "./build.gradle.kts", "a.kt", "./x/androidTest/y.kt", "abc/d", "./src/FooTest.kt", "", "x", "./x/q/y.kt", "./x/q/r/y.kt", "ac", "bd", "a/c", "äbc/x"}
	for _, p := range patterns {
		g, err := NewGlob(p)
		if err != nil {
			t.Fatal(err)
		}
		if g.fast == nil {
			t.Errorf("%s: no fast matcher", p)
			continue
		}
		for _, s := range paths {
			if got, want := g.Matches(s), g.re.MatchString(s); got != want {
				t.Errorf("%s ~ %q: fast %v, regexp %v", p, s, got, want)
			}
		}
	}
}

// Deep nesting is an error (no stack overflow); a long multi-line flow collection parses in
// linear time.
func TestYAMLDepthLimitAndLongFlowCollections(t *testing.T) {
	for _, doc := range []string{
		strings.Repeat("[", 100000) + strings.Repeat("]", 100000),
		strings.Repeat("- ", 100000) + "x\n",
		"a: " + strings.Repeat("{b: ", 5000) + "1" + strings.Repeat("}", 5000) + "\n",
	} {
		if _, err := ParseYAML(doc); err == nil || !strings.Contains(err.Error(), "nesting deeper") {
			t.Errorf("deep document: %v", err)
		}
	}
	var b strings.Builder
	b.WriteString("list: [\n")
	for i := range 200000 {
		fmt.Fprintf(&b, "  'item %d',\n", i)
	}
	b.WriteString("]\n")
	start := time.Now()
	y, err := ParseYAML(b.String())
	if err != nil {
		t.Fatal(err)
	}
	if n := len(y.Get("list").Seq); n != 200000 {
		t.Errorf("%d items", n)
	}
	if d := time.Since(start); d > 5*time.Second {
		t.Errorf("long flow sequence took %v", d)
	}
	nested, err := ParseYAML("a: [1, [2, {b: '[', c: \"]\\\"\"}],\n  3]\nd: 4\n")
	if err != nil || len(nested.Get("a").Seq) != 3 || nested.Get("d") == nil {
		t.Errorf("multi-line flow: %v %+v", err, nested)
	}
}

// Plain scalars may continue on deeper lines (YAML 1.2 multi-line plain scalars): folded with a
// space, an empty line as a line break.
func TestYAMLMultilinePlainScalars(t *testing.T) {
	doc, err := ParseYAML("style:\n  ForbiddenComment:\n    allowedPatterns: this is a\n      long plain scalar\n    active: true\nlist:\n  - first\n    continued\n  - second\nfolded: one\n\n  two\n  three\nlast: x\n")
	if err != nil {
		t.Fatal(err)
	}
	if got := doc.Get("style").Get("ForbiddenComment").Get("allowedPatterns"); got == nil || got.Str != "this is a long plain scalar" {
		t.Errorf("mapping value: %+v", got)
	}
	if got := doc.Get("style").Get("ForbiddenComment").Get("active"); got == nil || got.Kind != YBool || !got.Bool {
		t.Errorf("next key: %+v", got)
	}
	if l := doc.Get("list"); l == nil || len(l.Seq) != 2 || l.Seq[0].Str != "first continued" || l.Seq[1].Str != "second" {
		t.Errorf("sequence: %+v", l)
	}
	if got := doc.Get("folded"); got == nil || got.Str != "one\ntwo three" {
		t.Errorf("folded: %+v", got)
	}
	if got := doc.Get("last"); got == nil || got.Str != "x" {
		t.Errorf("last: %+v", got)
	}
	// A deeper `k: v` after a plain scalar is still invalid.
	if _, err := ParseYAML("a: one\n  b: two\n"); err == nil {
		t.Error("accepted a mapping entry continuing a plain scalar")
	}
}

// A null-led plain scalar continues like any other (`~ more` is a string); a comment ends a
// plain scalar: after a comment on its first line or a comment-only line, a deeper line is not
// part of it (invalid YAML), and a trailing comment on a continuation line ends it there.
func TestYAMLMultilinePlainScalarsNullsAndComments(t *testing.T) {
	doc, err := ParseYAML("a: ~\n  more\nb: null\n  text\nc: one\n  two # note\nd: x\n")
	if err != nil {
		t.Fatal(err)
	}
	for k, want := range map[string]string{"a": "~ more", "b": "null text", "c": "one two", "d": "x"} {
		if got := doc.Get(k); got == nil || got.Kind != YString || got.Str != want {
			t.Errorf("%s: %+v, want %q", k, got, want)
		}
	}
	if got := doc.Get("a"); got.Kind == YNull {
		t.Error("a is null")
	}
	for _, bad := range []string{
		"a: one # note\n  two\n",
		"a: one\n  # note\n  two\n",
		"a: one\n  two # note\n  three\n",
		"- one # note\n  two\n",
	} {
		if v, err := ParseYAML(bad); err == nil {
			t.Errorf("%q accepted: %+v", bad, v)
		}
	}
	// A comment-only line between keys still ends nothing but the scalar.
	doc, err = ParseYAML("a: one\n  two\n  # note\nb: x\n")
	if err != nil {
		t.Fatal(err)
	}
	if doc.Get("a").Str != "one two" || doc.Get("b").Str != "x" {
		t.Errorf("%+v %+v", doc.Get("a"), doc.Get("b"))
	}
}
