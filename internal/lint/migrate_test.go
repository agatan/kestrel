package lint

import (
	"slices"
	"strings"
	"testing"
)

// Every scalar FormatYAML writes reads back as itself: regexes, quotes, comment and mapping
// indicators, strings that look like numbers or booleans, line breaks.
func TestFormatYAMLRoundTrip(t *testing.T) {
	str := func(s string) *YAML { return &YAML{Kind: YString, Str: s} }
	strings_ := []string{
		`(?i)^\s*(?!TODO\(#\d+\))TODO:`, `it's "quoted"`, `a: b`, `a #b`, `#x`, `- x`, `[x`, `{x}`, `&a`, `*a`, `!t`, `%p`, `@x`, "`x`",
		"", " lead", "trail ", "~", "null", "true", "False", "1", "-1", "1.0", "0x1F", ".inf", "2.0.0-alpha.7",
		"line1\nline2\n", "tab\there", `back\slash`, `"`, `'`, "ünïcødé", "**/test/**", "a,b", "?x", "x:", "\x01",
	}
	doc := &YAML{Kind: YMap}
	seq := &YAML{Kind: YSeq}
	for i, s := range strings_ {
		putYAML(doc, "k"+string(rune('a'+i%26))+strings.Repeat("x", i/26), str(s))
		seq.Seq = append(seq.Seq, str(s))
	}
	putYAML(doc, "a key: with # indicators", str("v"))
	putYAML(doc, "seq", seq)
	item := &YAML{Kind: YMap}
	putYAML(item, "reason", str("no FIXME: here"))
	putYAML(item, "value", str("FIXME:"))
	putYAML(doc, "maps", &YAML{Kind: YSeq, Seq: []*YAML{item, item, {Kind: YSeq, Seq: []*YAML{str("nested")}}}})
	putYAML(doc, "empty", &YAML{Kind: YMap})
	putYAML(doc, "none", &YAML{Kind: YSeq})
	putYAML(doc, "scalars", &YAML{Kind: YSeq, Seq: []*YAML{{Kind: YInt, Int: -3}, {Kind: YBool}, {Kind: YReal, Str: "1.5"}, {Kind: YNull}}})
	text := FormatYAML(doc)
	back, err := ParseYAML(text)
	if err != nil {
		t.Fatalf("%v\n%s", err, text)
	}
	if !YAMLEqual(back, doc) {
		t.Fatalf("reads back differently:\n%s", text)
	}
}

func migrate(t *testing.T, version string, custom [][2]string, configs ...string) *DetektMigration {
	t.Helper()
	var docs []*YAML
	for _, c := range configs {
		doc, err := ParseYAML(c)
		if err != nil {
			t.Fatal(err)
		}
		docs = append(docs, doc)
	}
	m, err := MigrateDetekt(docs, version, custom)
	if err != nil {
		t.Fatal(err)
	}
	return m
}

func renderMigration(t *testing.T, m *DetektMigration) (string, *Config) {
	t.Helper()
	text, err := m.Render([]string{"generated"})
	if err != nil {
		t.Fatal(err)
	}
	cfg, err := ParseConfig(text)
	if err != nil {
		t.Fatal(err)
	}
	return text, cfg
}

const alpha7DetektYAML = `build:
  maxIssues: 0
config:
  validation: true
processors:
  active: true
console-reports:
  active: true
output-reports:
  active: true
comments:
  active: false
style:
  active: true
  MaxLineLength:
    maxLineLength: 140
    excludes: ['**/generated/**']
  ForbiddenComment:
    comments:
      - reason: 'no FIXME: fix it'
        value: 'FIXME:'
    allowedPatterns: '(?i)^\s*(?!TODO\(#\d+\))TODO: "x"'
  NoSuchRule:
    active: true
standard-library:
  ForEachOnRange:
    active: false
ktlint:
  Indentation:
    indentSize: 2
example-plugin:
  active: true
  NoFoo:
    pattern: 'foo\d+'
  NoBar:
    active: false
`

func TestMigrateDetektAlpha7(t *testing.T) {
	m := migrate(t, "2.0.0-alpha.7", nil, alpha7DetektYAML)
	r := m.Report
	// The dialect preset selects detekt's rule sets; those detekt does not run keep active: false.
	wantSets := []string{"detekt-2.0-alpha.7", "ktlint"}
	if !slices.Equal(r.BuiltinRules, wantSets) {
		t.Errorf("builtinRules: %v", r.BuiltinRules)
	}
	if !slices.Equal(r.Dropped, []string{"build", "config", "processors", "console-reports", "output-reports"}) {
		t.Errorf("dropped: %v", r.Dropped)
	}
	if len(r.PluginRuleSets) != 1 || r.PluginRuleSets[0].Name != "example-plugin" || !slices.Equal(r.PluginRuleSets[0].Rules, []string{"NoFoo", "NoBar"}) {
		t.Errorf("plugins: %v", r.PluginRuleSets)
	}
	if !slices.Equal(r.UnknownRules, []string{"style:NoSuchRule"}) {
		t.Errorf("unknown rules: %v", r.UnknownRules)
	}
	text, cfg := renderMigration(t, m)
	s, err := ProjectSettingsOf(cfg)
	if err != nil || s.DetektVersion != "2.0.0-alpha.7" || s.BuiltinRules.String() != strings.Join(wantSets, ",") {
		t.Fatalf("settings %+v %v\n%s", s, err, text)
	}
	if cfg.Has("detektVersion") || cfg.Sub("comments").Bool("active", true) {
		t.Errorf("detektVersion written, or comments not off:\n%s", text)
	}
	if got := cfg.Sub("style").Sub("ForbiddenComment").String("allowedPatterns", ""); got != `(?i)^\s*(?!TODO\(#\d+\))TODO: "x"` {
		t.Errorf("regex: %q", got)
	}
	if got := cfg.Sub("style").Sub("MaxLineLength").Int("maxLineLength", 0); got != 140 {
		t.Errorf("maxLineLength: %d", got)
	}
	for _, gone := range []string{"NoSuchRule", "console-reports", "maxIssues"} {
		if strings.Contains(text, gone) {
			t.Errorf("%s carried over:\n%s", gone, text)
		}
	}
	// The plugin rule set is a comment: kestrel does not read it, the user can port it.
	if cfg.Has("example-plugin") || !strings.Contains(text, "# example-plugin:\n#   active: true\n#   NoFoo:\n#     pattern: 'foo\\d+'\n") {
		t.Errorf("plugin section:\n%s", text)
	}
}

// All of detekt's rule sets active: the `detekt` preset; ktlint only when configured.
func TestMigrateDetektBuiltinRules(t *testing.T) {
	if got := migrate(t, "", nil, "style:\n  MagicNumber:\n    active: true\n").Report.BuiltinRules; !slices.Equal(got, []string{"detekt"}) {
		t.Errorf("default: %v", got)
	}
	if got := migrate(t, "", nil, "ktlint:\n  active: true\n").Report.BuiltinRules; !slices.Equal(got, []string{"detekt", "ktlint"}) {
		t.Errorf("ktlint: %v", got)
	}
	if got := migrate(t, "", nil, "ktlint:\n  active: false\n").Report.BuiltinRules; !slices.Equal(got, []string{"detekt"}) {
		t.Errorf("ktlint off: %v", got)
	}
	if got := migrate(t, "", nil, "comments:\n  active: false\nnaming:\n  active: 'false'\n").Report.BuiltinRules; slices.Contains(got, "comments") || slices.Contains(got, "naming") || !slices.Contains(got, "style") {
		t.Errorf("rule sets off: %v", got)
	}
}

// detekt 1.x: its rule set names (formatting), and build (maxIssues) stays: kestrel fails the
// 1.x run on it.
func TestMigrateDetekt1(t *testing.T) {
	m := migrate(t, "1.23.8", nil, "build:\n  maxIssues: 5\nformatting:\n  android: true\nstyle:\n  UnusedPrivateMember:\n    active: true\n")
	if !slices.Equal(m.Report.BuiltinRules, []string{"detekt-1.x", "ktlint"}) || len(m.Report.UnknownRules) > 0 || slices.Contains(m.Report.Dropped, "build") {
		t.Errorf("report: %+v", m.Report)
	}
	_, cfg := renderMigration(t, m)
	if cfg.Sub("build").Int("maxIssues", 0) != 5 || !cfg.Sub("style").Has("UnusedPrivateMember") {
		t.Errorf("1.x config not carried over")
	}
	// detekt 2 has no `build`, and UnusedPrivateMember is not a 2.0 rule.
	if m := migrate(t, "", nil, "build:\n  maxIssues: 5\nstyle:\n  UnusedPrivateMember:\n    active: true\n"); !slices.Contains(m.Report.Dropped, "build") {
		t.Errorf("detekt 2 kept build: %+v", m.Report)
	}
}

// A rule set of .kestrel/rules.yml is configuration of custom rules: carried over.
func TestMigrateDetektCustomRuleSets(t *testing.T) {
	m := migrate(t, "", [][2]string{{"project", "NoFoo"}}, "project:\n  NoFoo:\n    excludes: ['**/test/**']\n  NoBar:\n    active: true\n")
	_, cfg := renderMigration(t, m)
	if len(m.Report.PluginRuleSets) > 0 || !slices.Equal(m.Report.UnknownRules, []string{"project:NoBar"}) || !cfg.Sub("project").Has("NoFoo") {
		t.Errorf("report: %+v", m.Report)
	}
}

// Later configs override earlier ones key by key, as detekt layers them.
func TestMigrateDetektMergesConfigs(t *testing.T) {
	m := migrate(t, "", nil, "style:\n  MaxLineLength:\n    maxLineLength: 100\n    excludes: ['a']\n", "style:\n  MaxLineLength:\n    maxLineLength: 140\n")
	_, cfg := renderMigration(t, m)
	rule := cfg.Sub("style").Sub("MaxLineLength")
	if rule.Int("maxLineLength", 0) != 140 || !slices.Equal(rule.StringList("excludes", nil), []string{"a"}) {
		t.Errorf("merged: %d %v", rule.Int("maxLineLength", 0), rule.StringList("excludes", nil))
	}
}

// Folded scalars (`>`) read as YAML folds them, and a migrated config keeps their value.
func TestFoldedScalars(t *testing.T) {
	for text, want := range map[string]string{
		"k: >\n  a\n  b\n":                           "a b\n",
		"k: >\n  a\n\n  b\n":                         "a\nb\n",
		"k: >\n  a\n\n\n  b\n":                       "a\n\nb\n",
		"k: >-\n  a\n  b\n    more\n  c\n":           "a b\n  more\nc",
		"k: >\n  a\n    more\n\n  b\n":               "a\n  more\n\nb\n",
		"k: >\n\n  a\n  b\n":                         "\na b\n",
		"k: >\n  (?i)^\\s*TODO\n  # not a comment\n": "(?i)^\\s*TODO # not a comment\n",
	} {
		doc, err := ParseYAML(text)
		if err != nil {
			t.Fatalf("%q: %v", text, err)
		}
		if got := doc.Get("k").Str; got != want {
			t.Errorf("%q: %q, want %q", text, got, want)
		}
	}
	m := migrate(t, "", nil, "naming:\n  FunctionNaming:\n    functionPattern: >-\n      [a-z]\n      [a-zA-Z0-9]*\n\n      x\n")
	_, cfg := renderMigration(t, m)
	if got := cfg.Sub("naming").Sub("FunctionNaming").String("functionPattern", ""); got != "[a-z] [a-zA-Z0-9]*\nx" {
		t.Errorf("migrated folded scalar: %q", got)
	}
}

// Every migrated config excludes the Gradle build directories (generated sources); a top-level
// excludes list is carried over, without duplicating them.
func TestMigrateDetektExcludesBuildDirectories(t *testing.T) {
	for _, c := range []struct {
		yaml string
		want []string
	}{
		{"style:\n  active: true\n", []string{"build/**", "**/build/**"}},
		{"excludes: ['**/generated/**', '**/build/**']\n", []string{"**/generated/**", "**/build/**", "build/**"}},
		{"excludes: '**/build/**, build/**'\n", []string{"**/build/**", "build/**"}},
	} {
		m := migrate(t, "", nil, c.yaml)
		cfg := &Config{layers: []*YAML{m.Config}}
		if got := cfg.StringList("excludes", nil); !slices.Equal(got, c.want) {
			t.Errorf("%q: excludes %q, want %q", c.yaml, got, c.want)
		}
		if slices.Contains(m.Report.UnknownKeys, "excludes") {
			t.Errorf("%q: excludes reported as unknown", c.yaml)
		}
	}
}
