package lint

import (
	"slices"
	"strings"
	"testing"
)

func TestBuiltinRulesSelection(t *testing.T) {
	providers := Providers()
	count := func(spec string) (int, []string) {
		t.Helper()
		sel, err := ParseBuiltinRules(spec)
		if err != nil {
			t.Fatalf("%s: %v", spec, err)
		}
		got, err := sel.Filter(providers)
		if err != nil {
			t.Fatalf("%s: %v", spec, err)
		}
		var sets []string
		for _, p := range got {
			if !slices.Contains(sets, p.Meta.RuleSet) {
				sets = append(sets, p.Meta.RuleSet)
			}
		}
		slices.Sort(sets)
		return len(got), sets
	}
	if n, _ := count("none"); n != 0 {
		t.Errorf("none selects %d rules", n)
	}
	if got, err := (BuiltinRules{}).Filter(providers); err != nil || got != nil {
		t.Errorf("zero value: %d rules, %v", len(got), err)
	}
	all, _ := count("all")
	detekt, detektSets := count("detekt")
	ktlint, ktlintSets := count("ktlint")
	if all != len(providers) || detekt+ktlint != all || detekt == 0 || ktlint == 0 {
		t.Errorf("all %d of %d, detekt %d, ktlint %d", all, len(providers), detekt, ktlint)
	}
	if slices.Contains(detektSets, "ktlint") || !slices.Equal(ktlintSets, []string{"ktlint"}) {
		t.Errorf("detekt sets %v, ktlint sets %v", detektSets, ktlintSets)
	}
	if n, sets := count("potential-bugs"); n == 0 || !slices.Equal(sets, []string{"potential-bugs"}) {
		t.Errorf("potential-bugs: %d rules in %v", n, sets)
	}
	if n, sets := count("style:MagicNumber,potential-bugs"); n < 2 || !slices.Equal(sets, []string{"potential-bugs", "style"}) {
		t.Errorf("style:MagicNumber,potential-bugs: %d rules in %v", n, sets)
	}
	// A typo is an error, never a narrower selection.
	for _, bad := range []string{"potential-bug", "style:NoSuchRule", "style:", ":MagicNumber", "a:b:c", " style", ""} {
		sel, err := ParseBuiltinRules(bad)
		if err == nil {
			_, err = sel.Filter(providers)
		}
		if err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestProjectSettings(t *testing.T) {
	parse := func(text string) (ProjectSettings, error) {
		t.Helper()
		cfg, err := ParseConfig(text)
		if err != nil {
			t.Fatal(err)
		}
		return ProjectSettingsOf(cfg)
	}
	if s, err := parse(""); err != nil || !s.BuiltinRules.None() || s.FailOnStaleBaseline {
		t.Errorf("defaults: %+v %v", s, err)
	}
	for text, want := range map[string]string{
		"builtinRules: true":                        "all",
		"builtinRules: false":                       "none",
		"builtinRules: []":                          "none",
		"builtinRules: detekt":                      "detekt",
		"builtinRules: [ktlint, style:MagicNumber]": "ktlint,style:MagicNumber",
	} {
		if s, err := parse(text); err != nil || s.BuiltinRules.String() != want {
			t.Errorf("%s: %s %v", text, s.BuiltinRules, err)
		}
	}
	if s, err := parse("failOnStaleBaseline: true"); err != nil || !s.FailOnStaleBaseline {
		t.Errorf("failOnStaleBaseline: %+v %v", s, err)
	}
	for _, bad := range []string{"builtinRules: 1", "builtinRules: {style: true}", "builtinRules: [[style]]", "failOnStaleBaseline: yes please"} {
		if _, err := parse(bad); err == nil || !strings.Contains(err.Error(), strings.Split(bad, ":")[0]) {
			t.Errorf("%s: %v", bad, err)
		}
	}
}

// Validate accepts names of any dialect (detekt 1.x's formatting) and rejects typos.
func TestBuiltinRulesValidate(t *testing.T) {
	all := Providers()
	formatting, err := ParseBuiltinRules("formatting,potential-bugs")
	if err != nil {
		t.Fatal(err)
	}
	if err := formatting.Validate(all, Detekt1RulesOf(all, true).Providers); err != nil {
		t.Errorf("formatting: %v", err)
	}
	if err := formatting.Validate(all); err == nil {
		t.Error("formatting accepted without detekt 1.x's rules")
	}
	typo, _ := ParseBuiltinRules("potential-bug")
	if err := typo.Validate(all, Detekt1RulesOf(all, true).Providers); err == nil || !strings.Contains(err.Error(), "potential-bug") {
		t.Errorf("typo: %v", err)
	}
}

func TestProjectSettingsDetektVersion(t *testing.T) {
	for text, want := range map[string]string{"detektVersion: 2.0.0-alpha.7": "2.0.0-alpha.7", "detektVersion: '1.23.8'": "1.23.8", "detektVersion: 1.23": "1.23", "": ""} {
		cfg, err := ParseConfig(text)
		if err != nil {
			t.Fatal(err)
		}
		if s, err := ProjectSettingsOf(cfg); err != nil || s.DetektVersion != want {
			t.Errorf("%q: %q %v", text, s.DetektVersion, err)
		}
	}
	for _, bad := range []string{"detektVersion: true", "detektVersion: 3.0.0", "detektVersion: [1.23.8]", "detektVersion: latest"} {
		cfg, err := ParseConfig(bad)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := ProjectSettingsOf(cfg); err == nil || !strings.Contains(err.Error(), "detektVersion") {
			t.Errorf("%s: %v", bad, err)
		}
	}
}

// A dialect preset selects what `detekt` selects, and the dialect; presets of two dialects are
// an error, the same one twice is not.
func TestBuiltinRulesDialectPresets(t *testing.T) {
	providers := Providers()
	detekt, _ := ParseBuiltinRules("detekt")
	want, err := detekt.Filter(providers)
	if err != nil || detekt.DetektVersion() != "" {
		t.Fatalf("detekt: %v %q", err, detekt.DetektVersion())
	}
	for preset, version := range map[string]string{"detekt-1.x": "1.x", "detekt-2.0-alpha.6": "2.0.0-alpha.6", "detekt-2.0-alpha.7": "2.0.0-alpha.7"} {
		sel, err := ParseBuiltinRules(preset + ",ktlint," + preset)
		if err != nil || sel.DetektVersion() != version || DialectPreset(version) != preset {
			t.Errorf("%s: %q %v", preset, sel.DetektVersion(), err)
			continue
		}
		only, _ := ParseBuiltinRules(preset)
		if got, err := only.Filter(providers); err != nil || len(got) != len(want) {
			t.Errorf("%s selects %d rules, detekt %d: %v", preset, len(got), len(want), err)
		}
		if err := only.Validate(Detekt1RulesOf(providers, true).Providers); err != nil {
			t.Errorf("%s against 1.x rules: %v", preset, err)
		}
	}
	for v, preset := range map[string]string{"1.23.8": "detekt-1.x", "2.0.0-alpha.5": "detekt-2.0-alpha.6", "2.0.0-alpha.6": "detekt-2.0-alpha.6", "2.0.0-alpha.7": "detekt-2.0-alpha.7", "2.0.0": "detekt-2.0-alpha.7"} {
		if got := DialectPreset(v); got != preset {
			t.Errorf("DialectPreset(%s) = %s", v, got)
		}
	}
	if _, err := ParseBuiltinRules("detekt-1.x,potential-bugs,detekt-2.0-alpha.7"); err == nil || !strings.Contains(err.Error(), "different detekt dialects") {
		t.Errorf("conflicting presets: %v", err)
	}
	if sel, err := ParseBuiltinRules("detekt-2.0"); err == nil {
		if _, err = sel.Filter(providers); err == nil {
			t.Error("detekt-2.0 accepted")
		}
	}
}

// builtinRules' dialect preset is the dialect; the legacy detektVersion key still selects one
// alone and must agree with a preset.
func TestProjectSettingsDialectPreset(t *testing.T) {
	for text, want := range map[string]string{
		"builtinRules: [detekt-2.0-alpha.7, ktlint]":                       "2.0.0-alpha.7",
		"builtinRules: [detekt-1.x]":                                       "1.x",
		"builtinRules: detekt-2.0-alpha.6":                                 "2.0.0-alpha.6",
		"builtinRules: [detekt]":                                           "",
		"detektVersion: 2.0.0-alpha.7\nbuiltinRules: [style]":              "2.0.0-alpha.7",
		"detektVersion: 1.23.8\nbuiltinRules: [detekt-1.x]":                "1.x",
		"detektVersion: 2.0.0-alpha.8\nbuiltinRules: [detekt-2.0-alpha.7]": "2.0.0-alpha.7",
	} {
		cfg, err := ParseConfig(text)
		if err != nil {
			t.Fatal(err)
		}
		if s, err := ProjectSettingsOf(cfg); err != nil || s.DetektVersion != want {
			t.Errorf("%q: %q %v", text, s.DetektVersion, err)
		}
	}
	for _, bad := range []string{"detektVersion: 1.23.8\nbuiltinRules: [detekt-2.0-alpha.7]", "detektVersion: 2.0.0-alpha.7\nbuiltinRules: [detekt-2.0-alpha.6]", "builtinRules: [detekt-1.x, detekt-2.0-alpha.6]"} {
		cfg, err := ParseConfig(bad)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := ProjectSettingsOf(cfg); err == nil || !strings.Contains(err.Error(), "dialect") {
			t.Errorf("%q: %v", bad, err)
		}
	}
}
