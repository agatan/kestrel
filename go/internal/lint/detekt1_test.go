package lint

import (
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

// detekt1Lint is the untyped findings of a detekt 1.x task with user config (buildUpon:
// buildUponDefaultConfig, formatting: detekt-formatting on the plugin classpath) on code (as
// A.kt), as line:rule_set:Rule.
func detekt1Lint(t *testing.T, user string, buildUpon, formatting bool, code string) []string {
	t.Helper()
	r := Detekt1RulesOf(Providers(), formatting)
	u, err := ParseConfig(user)
	if err != nil {
		t.Fatal(err)
	}
	e, err := NewEngine(r.Providers, Detekt1EffectiveConfig(u, buildUpon, r.Providers, formatting), "")
	if err != nil {
		t.Fatal(err)
	}
	issues, err := e.LintFiles([]Source{{Path: "A.kt", Text: []byte(code)}})
	if err != nil {
		t.Fatal(err)
	}
	out := []string{}
	for _, i := range issues {
		out = append(out, fmt.Sprintf("%d:%s:%s", i.Line, i.RuleSet, i.Rule))
	}
	return out
}

func eq(t *testing.T, got []string, want ...string) {
	t.Helper()
	if len(got) != len(want) || (len(got) > 0 && !reflect.DeepEqual(got, want)) {
		t.Errorf("got %q, want %q", got, want)
	}
}

func TestDetekt1EmbeddedConfigsMatchRustPort(t *testing.T) {
	for mine, theirs := range map[string]string{"detekt1_default_config.yml": "default_config.yml", "detekt1_formatting_config.yml": "formatting_config.yml"} {
		a, err := os.ReadFile(mine)
		if err != nil {
			t.Fatal(err)
		}
		b, err := os.ReadFile(filepath.Join("../../../crates/ktrs_lint/src/detekt1", theirs))
		if err != nil {
			t.Fatal(err)
		}
		if string(a) != string(b) {
			t.Errorf("%s differs from crates/ktrs_lint/src/detekt1/%s", mine, theirs)
		}
	}
}

// Every rule of the 1.23.8 default configs is ported, except the ones 2.0 removed.
func TestDetekt1UnportedRulesAreTheOnesDetekt2Removed(t *testing.T) {
	var got []string
	for _, u := range Detekt1RulesOf(Providers(), true).Unported {
		got = append(got, u[0]+":"+u[1])
	}
	eq(t, got, "style:PreferToOverPairSyntax", "style:UnnecessaryAnnotationUseSiteTarget", "formatting:DiscouragedCommentLocation")
}

func TestDetekt1RulesRunUnderTheir1xNames(t *testing.T) {
	eq(t, detekt1Lint(t, "", true, false, "private val x = 1\nfun y() = x\n"), "1:style:MayBeConst")
	eq(t, detekt1Lint(t, "style:\n  MayBeConst:\n    active: false\n", true, false, "private val x = 1\nfun y() = x\n"))
	eq(t, detekt1Lint(t, "", true, false, "\n"), "1:empty-blocks:EmptyKtFile")
}

func TestDetekt1FormattingRulesFollowThe1xConfig(t *testing.T) {
	code := "fun f() = g(\n    1,\n    2\n)\n\nfun g(a: Int, b: Int) = a  +  b\n"
	eq(t, detekt1Lint(t, "", true, true, code), "6:formatting:NoMultipleSpaces", "6:formatting:NoMultipleSpaces")
	eq(t, detekt1Lint(t, "formatting:\n  NoMultipleSpaces:\n    active: false\n", true, true, code))
	eq(t, detekt1Lint(t, "", true, false, code))
}

func TestDetekt1ThresholdsAreTranslated(t *testing.T) {
	four := "fun f(a: Boolean, b: Boolean, c: Boolean, d: Boolean) = if (a && b && c && d) 1 else 0\n"
	eq(t, detekt1Lint(t, "", true, false, four), "1:complexity:ComplexCondition")
	eq(t, detekt1Lint(t, "complexity:\n  ComplexCondition:\n    threshold: 5\n", true, false, four))
	eq(t, detekt1Lint(t, "complexity:\n  ComplexCondition:\n    active: true\n    threshold: 4\n", false, false, four), "1:complexity:ComplexCondition")
	r := Detekt1RulesOf(Providers(), false)
	user, err := ParseConfig("complexity:\n  LongParameterList:\n    threshold: 5\n  TooManyFunctions:\n    thresholdInFiles: 3\n")
	if err != nil {
		t.Fatal(err)
	}
	c := Detekt1EffectiveConfig(user, true, r.Providers, false).Sub("complexity")
	for _, x := range []struct {
		rule, key string
		want      int64
	}{{"LongParameterList", "allowedFunctionParameters", 5}, {"LongParameterList", "allowedConstructorParameters", 6}, {"TooManyFunctions", "allowedFunctionsPerFile", 2}, {"TooManyFunctions", "allowedFunctionsPerClass", 10}} {
		if got := c.Sub(x.rule).Int(x.key, 0); got != x.want {
			t.Errorf("%s.%s = %d, want %d", x.rule, x.key, got, x.want)
		}
	}
}

func TestDetekt1WithoutBuildUponDefaultConfigOnlyListedRulesRun(t *testing.T) {
	code := "private val x = 1\nfun y() = x\nfun f(a: Boolean, b: Boolean, c: Boolean, d: Boolean) = if (a && b && c && d) 1 else 0\n"
	eq(t, detekt1Lint(t, "", true, true, code), "1:style:MayBeConst", "3:complexity:ComplexCondition")
	eq(t, detekt1Lint(t, "style:\n  MayBeConst:\n    active: true\n", false, true, code), "1:style:MayBeConst")
}

func TestDetekt1DefaultAliasesSuppress(t *testing.T) {
	eq(t, detekt1Lint(t, "", true, false, "fun F() = Unit\n"), "1:naming:FunctionNaming")
	eq(t, detekt1Lint(t, "", true, false, "@Suppress(\"FunctionName\")\nfun F() = Unit\n"))
	eq(t, detekt1Lint(t, "", true, false, "@Suppress(\"MayBeConstant\")\nprivate val x = 1\nfun y() = x\n"))
}

func TestDetekt1UntypedRulesRunWithoutTypeResolution(t *testing.T) {
	eq(t, detekt1Lint(t, "", true, false, "fun f() {\n    val unused = 1\n}\n"), "2:style:UnusedPrivateProperty")
}

func TestDetekt1UnportedActiveRulesAreListed(t *testing.T) {
	r := Detekt1RulesOf(Providers(), true)
	user, err := ParseConfig("style:\n  PreferToOverPairSyntax:\n    active: true\n")
	if err != nil {
		t.Fatal(err)
	}
	eq(t, UnportedActiveRules(Detekt1EffectiveConfig(user, true, r.Providers, true), r.Unported), "style:PreferToOverPairSyntax")
	eq(t, UnportedActiveRules(Detekt1EffectiveConfig(nil, true, r.Providers, true), r.Unported))
}

func TestDetekt1MaxIssuesAndWeights(t *testing.T) {
	policy := func(yaml string) FailurePolicy {
		c, err := ParseConfig(yaml)
		if err != nil {
			t.Fatal(err)
		}
		return FailurePolicyOf(c.WithFallback(Detekt1DefaultConfig(false)))
	}
	if !policy("").Fails(1) || policy("").Fails(0) {
		t.Error("default maxIssues 0")
	}
	if policy("build:\n  maxIssues: 3\n").Fails(3) || !policy("build:\n  maxIssues: 3\n").Fails(4) {
		t.Error("maxIssues 3")
	}
	if policy("build:\n  maxIssues: -1\n").Fails(1000) {
		t.Error("maxIssues -1")
	}
	p := policy("build:\n  weights:\n    style: 0\n    MagicNumber: 2\n")
	r := Detekt1RulesOf(Providers(), false)
	e, err := NewEngine(r.Providers, Detekt1EffectiveConfig(nil, true, r.Providers, false), "")
	if err != nil {
		t.Fatal(err)
	}
	issues, err := e.LintFiles([]Source{{Path: "A.kt", Text: []byte("fun f(x: Int) = x * 42\n")}})
	if err != nil {
		t.Fatal(err)
	}
	var rules []string
	for _, i := range issues {
		rules = append(rules, i.Rule)
	}
	eq(t, rules, "MagicNumber")
	if got := p.WeightedCount(issues); got != 2 {
		t.Errorf("weighted count %d", got)
	}
}

// An issue whose correction overlaps an earlier one is not applied, so it is not counted as
// auto-corrected.
func TestDiscardedCorrectionsAreNotAutoCorrected(t *testing.T) {
	a := &Issue{Rule: "A", Start: 0, AutoCorrected: true, Edits: []Edit{{Start: 0, End: 4, Replacement: "x"}}}
	b := &Issue{Rule: "B", Start: 2, AutoCorrected: true, Edits: []Edit{{Start: 2, End: 6, Replacement: "y"}}}
	c := &Issue{Rule: "C", Start: 7, AutoCorrected: true, Edits: []Edit{{Start: 7, End: 8, Replacement: "z"}}}
	unmarkDiscardedCorrections([]*Issue{a, b, c})
	if !a.AutoCorrected || b.AutoCorrected || !c.AutoCorrected {
		t.Errorf("%v %v %v", a.AutoCorrected, b.AutoCorrected, c.AutoCorrected)
	}
	if got := string(ApplyEdits([]byte("0123456789"), []*Issue{a, b, c})); got != "x456z89" {
		t.Errorf("applied %q", got)
	}
}
