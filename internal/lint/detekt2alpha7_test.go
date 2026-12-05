package lint

import (
	"slices"
	"testing"
)

func TestIsDetekt2Alpha7OrLater(t *testing.T) {
	for v, want := range map[string]bool{
		"2.0.0-alpha.6": false, "2.0.0-alpha.1": false, "1.23.8": false,
		"2.0.0-alpha.7": true, "2.0.0-alpha.10": true, "2.0.0-beta.1": true, "2.0.0": true, "2.1.0": true,
	} {
		if got := IsDetekt2Alpha7OrLater(v); got != want {
			t.Errorf("%s: %v", v, got)
		}
	}
}

// lintDefaults lints code with the default configuration of a detekt version (alpha7: the
// 2.0.0-alpha.7 profile, else alpha.6), with or without type resolution, and returns
// "ruleSet:Rule" of the findings.
func lintDefaults(t *testing.T, alpha7, typed bool, user string, code string) []string {
	t.Helper()
	var cfg *Config
	if user != "" {
		var err error
		if cfg, err = ParseConfig(user); err != nil {
			t.Fatal(err)
		}
	}
	providers := Providers()
	var config *Config
	if alpha7 {
		providers = Detekt2Alpha7RulesOf(providers).Providers
		config = Detekt2Alpha7EffectiveConfig(cfg, true, providers)
	} else {
		config = EffectiveConfig(cfg, true, providers)
	}
	newEngine := NewEngine
	if typed {
		newEngine = NewEngineWithTypes
	}
	e, err := newEngine(providers, config, "")
	if err != nil {
		t.Fatal(err)
	}
	issues, err := e.LintFiles([]Source{{Path: "A.kt", Text: []byte(code)}})
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, i := range issues {
		out = append(out, i.RuleSet+":"+i.Rule)
	}
	return out
}

func TestDetekt2Alpha7Defaults(t *testing.T) {
	unusedImport := "package a\n\nimport java.util.UUID\n\nfun f() = 1\n"
	if got := lintDefaults(t, false, false, "", unusedImport); !slices.Contains(got, "ktlint:NoUnusedImports") {
		t.Errorf("alpha.6: NoUnusedImports should be active: %v", got)
	}
	got := lintDefaults(t, true, false, "", unusedImport)
	if slices.Contains(got, "ktlint:NoUnusedImports") {
		t.Errorf("alpha.7: NoUnusedImports should be inactive: %v", got)
	}
	// alpha.7 switched style's UnusedImport (a type-resolution rule) on instead.
	a7 := Detekt2Alpha7RulesOf(Providers()).Providers
	if !Detekt2Alpha7EffectiveConfig(nil, true, a7).Sub("style").Sub("UnusedImport").Bool("active", false) ||
		EffectiveConfig(nil, true, Providers()).Sub("style").Sub("UnusedImport").Bool("active", false) {
		t.Error("UnusedImport: active in alpha.7 only")
	}

	four := "package a\n\ndata class D(val a: Int, val b: Int, val c: Int, val d: Int)\n\nfun f(x: D): Int {\n    val (a, b, c, d) = x\n    return a + b + c + d\n}\n"
	const destructuring = "style:DestructuringDeclarationWithTooManyEntries"
	if got := lintDefaults(t, false, false, "", four); !slices.Contains(got, destructuring) {
		t.Errorf("alpha.6: 4 entries exceed 3: %v", got)
	}
	if got := lintDefaults(t, true, false, "", four); slices.Contains(got, destructuring) {
		t.Errorf("alpha.7: 4 entries are within 5: %v", got)
	}
	six := "package a\n\ndata class D(val a: Int, val b: Int, val c: Int, val d: Int, val e: Int, val f: Int)\n\nfun f(x: D): Int {\n    val (a, b, c, d, e, f) = x\n    return a + b + c + d + e + f\n}\n"
	if got := lintDefaults(t, true, false, "", six); !slices.Contains(got, destructuring) {
		t.Errorf("alpha.7: 6 entries exceed 5: %v", got)
	}

	unusedParam := "package a\n\nfun f(unused: Int) = 1\n"
	if got := lintDefaults(t, false, false, "", unusedParam); !slices.Contains(got, "style:UnusedParameter") {
		t.Errorf("alpha.6: UnusedParameter runs without types: %v", got)
	}
	if got := lintDefaults(t, true, false, "", unusedParam); slices.Contains(got, "style:UnusedParameter") {
		t.Errorf("alpha.7: UnusedParameter requires types: %v", got)
	}
}

func TestDetekt2Alpha7RuleSets(t *testing.T) {
	r := Detekt2Alpha7RulesOf(Providers())
	find := func(id string) *RuleMeta {
		for i := range r.Providers {
			if r.Providers[i].Meta.ID == id {
				return &r.Providers[i].Meta
			}
		}
		return nil
	}
	for id, set := range map[string]string{"UseLet": "standard-library", "ForEachOnRange": "standard-library", "UnnecessaryApply": "standard-library",
		"MagicNumber": "style", "ContextParameterListWrapping": "ktlint", "PropertyWrapping": "ktlint"} {
		if m := find(id); m == nil || m.RuleSet != set {
			t.Errorf("%s: %+v", id, m)
		}
	}
	if m := find("UnusedParameter"); m == nil || !m.RequiresTypes {
		t.Errorf("UnusedParameter: %+v", m)
	}
	for _, gone := range []string{"ContextReceiverListWrapping", "ConditionWrapping"} {
		if m := find(gone); m != nil {
			t.Errorf("%s is not an alpha.7 rule: %+v", gone, m)
		}
	}
	if !slices.Contains(r.Unported, [2]string{"coroutines", "MissingStackTraceRecoverable"}) {
		t.Errorf("unported: %v", r.Unported)
	}
	// A moved rule reads its new config section.
	code := "package a\n\nfun f() {\n    for (i in 1..3) {}\n    (1..3).forEach { println(it) }\n}\n"
	if got := lintDefaults(t, true, false, "standard-library:\n  ForEachOnRange:\n    active: false\n", code); slices.Contains(got, "standard-library:ForEachOnRange") {
		t.Errorf("standard-library>ForEachOnRange>active: false ignored: %v", got)
	}
	if got := lintDefaults(t, true, false, "", code); !slices.Contains(got, "standard-library:ForEachOnRange") {
		t.Errorf("ForEachOnRange under standard-library: %v", got)
	}
	// Active unported alpha.7 rules are listed.
	cfg, err := ParseConfig("coroutines:\n  MissingStackTraceRecoverable:\n    active: true\n")
	if err != nil {
		t.Fatal(err)
	}
	if u := UnportedActiveRules(Detekt2Alpha7EffectiveConfig(cfg, true, r.Providers), r.Unported); !slices.Equal(u, []string{"coroutines:MissingStackTraceRecoverable"}) {
		t.Errorf("unported active: %v", u)
	}
}

// alpha.7 has no per-rule autoCorrect setting: ktlint rules correct whenever auto-correction is
// on, even when the user config says otherwise or does not build upon the defaults.
func TestDetekt2Alpha7KtlintAutoCorrect(t *testing.T) {
	providers := Detekt2Alpha7RulesOf(Providers()).Providers
	user, err := ParseConfig("ktlint:\n  NoSemicolons:\n    active: true\n    autoCorrect: false\n")
	if err != nil {
		t.Fatal(err)
	}
	for _, buildUpon := range []bool{true, false} {
		e, err := NewEngine(providers, Detekt2Alpha7EffectiveConfig(user, buildUpon, providers), "")
		if err != nil {
			t.Fatal(err)
		}
		e.Autocorrect = true
		issues, err := e.LintFiles([]Source{{Path: "A.kt", Text: []byte("fun f() = 1;\n")}})
		if err != nil {
			t.Fatal(err)
		}
		i := slices.IndexFunc(issues, func(i Issue) bool { return i.Rule == "NoSemicolons" })
		if i < 0 || !issues[i].AutoCorrected {
			t.Errorf("buildUpon %v: %+v", buildUpon, issues)
		}
	}
}
