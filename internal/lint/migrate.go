package lint

import (
	"fmt"
	"slices"
	"strings"
)

// detektOnlySections are the top-level sections of a detekt config that configure detekt's run
// (validation, processors, reports), not rules: kestrel has no use for them. detekt 1.x's
// `build` (maxIssues, weights) is kept for the 1.x dialect, which fails the run on it.
var detektOnlySections = []string{"build", "config", "processors", "console-reports", "output-reports"}

// migratedExcludes are in the `excludes` of every migrated config: Gradle build directories, at
// the root and in subprojects, hold generated sources (KSP, kapt) that detekt's source sets
// never saw.
var migratedExcludes = []string{"build/**", "**/build/**"}

// detektDialect is what a detekt release knows: its default configuration's rule sets and
// rules, kestrel's rules for it and its rules kestrel does not implement.
type detektDialect struct {
	version string
	// ruleSets are the rule sets and their rules in the default configuration's order.
	ruleSets  []string
	rules     map[string]map[string]bool
	providers []Provider
	unported  [][2]string
}

func dialectOf(version string) *detektDialect {
	d := &detektDialect{version: version, rules: map[string]map[string]bool{}}
	var defaults *Config
	switch {
	case IsDetekt1(version):
		r := Detekt1RulesOf(Providers(), true)
		defaults, d.providers, d.unported = Detekt1DefaultConfig(true), r.Providers, r.Unported
	case IsDetekt2Alpha7OrLater(version):
		r := Detekt2Alpha7RulesOf(Providers())
		defaults, d.providers, d.unported = detekt2Alpha7Embedded().config, r.Providers, r.Unported
	default:
		defaults, d.providers = detektDefault(), Providers()
	}
	add := func(set, id string) {
		if d.rules[set] == nil {
			d.rules[set] = map[string]bool{}
			d.ruleSets = append(d.ruleSets, set)
		}
		if id != "" {
			d.rules[set][id] = true
		}
	}
	for _, l := range defaults.layers {
		for i, k := range l.Keys {
			if k.Kind != YString || l.Values[i].Kind != YMap || slices.Contains(detektOnlySections, k.Str) {
				continue
			}
			add(k.Str, "")
			for _, id := range l.Values[i].Keys {
				if isRuleKey(id) {
					add(k.Str, id.Str)
				}
			}
		}
	}
	for _, p := range d.providers {
		add(p.Meta.RuleSet, p.Meta.ID)
	}
	for _, u := range d.unported {
		add(u[0], u[1])
	}
	return d
}

// isRuleKey: a rule id (capitalized) among a rule set's keys, which also hold the rule set's
// options (active, excludes, ...).
func isRuleKey(k *YAML) bool {
	return k.Kind == YString && k.Str != "" && k.Str[0] >= 'A' && k.Str[0] <= 'Z'
}

// MigrationReport is what `kestrel migrate-detekt` tells the user about a migrated detekt config.
type MigrationReport struct {
	// BuiltinRules is the generated builtinRules (empty: none).
	BuiltinRules []string
	// Dropped are the detekt-only sections left out (config, processors, reports).
	Dropped []string
	// PluginRuleSets are the rule sets neither detekt nor .kestrel/rules.yml defines (detekt
	// plugins), each with its rules: left out of the generated config.
	PluginRuleSets []PluginRuleSet
	// UnknownRules are ruleSet:Rule entries of known rule sets that name no rule of the
	// dialect or of .kestrel/rules.yml: left out.
	UnknownRules []string
	// UnknownKeys are other top-level keys (not a rule set): left out.
	UnknownKeys []string
	// Unimplemented are active rules of the dialect kestrel has no implementation for (kept in
	// the config; kestrel warns about them and does not check them).
	Unimplemented []string
}

// PluginRuleSet is a rule set of a detekt plugin and the rules the config lists for it.
type PluginRuleSet struct {
	Name  string
	Rules []string
}

// DetektMigration is a detekt config turned into a .kestrel/config.yml.
type DetektMigration struct {
	// Config is the generated document.
	Config *YAML
	// Plugins are the left-out plugin rule sets as written in the detekt config (nil: none).
	Plugins *YAML
	Report  MigrationReport
	dialect *detektDialect
}

// MigrateDetekt turns detekt configs (later ones override earlier ones, as detekt layers
// `config.setFrom(...)`) into a .kestrel/config.yml for the dialect of detektVersion ("": detekt
// 2.0.0-alpha.6, the default dialect; else written as its dialect preset). custom are the
// [rule set, rule] of the project's custom rules, whose configuration is carried over too.
func MigrateDetekt(configs []*YAML, detektVersion string, custom [][2]string) (*DetektMigration, error) {
	var merged *YAML
	for _, c := range configs {
		if c.Kind != YMap && c.Kind != YNull {
			return nil, fmt.Errorf("config root must be a mapping")
		}
		merged = mergeYAML(merged, c)
	}
	if merged == nil || merged.Kind != YMap {
		merged = &YAML{Kind: YMap}
	}
	d := dialectOf(detektVersion)
	customRules := map[string]map[string]bool{}
	for _, c := range custom {
		if customRules[c[0]] == nil {
			customRules[c[0]] = map[string]bool{}
		}
		customRules[c[0]][c[1]] = true
	}
	m := &DetektMigration{dialect: d}
	sections := &YAML{Kind: YMap}
	plugins := &YAML{Kind: YMap}
	for i, k := range merged.Keys {
		v := merged.Values[i]
		name := k.Str
		_, builtin := d.rules[name]
		_, own := customRules[name]
		switch {
		case k.Kind != YString:
			m.Report.UnknownKeys = append(m.Report.UnknownKeys, yamlScalar(k))
		case name == "excludes" && (v.Kind == YSeq || v.Kind == YString):
			// Carried over below, with migratedExcludes.
		case name == "build" && IsDetekt1(detektVersion):
			putYAML(sections, name, v)
		case slices.Contains(detektOnlySections, name):
			m.Report.Dropped = append(m.Report.Dropped, name)
		case builtin || own:
			putYAML(sections, name, m.ruleSet(name, v, customRules[name]))
		case v.Kind == YMap:
			putYAML(plugins, name, v)
			set := PluginRuleSet{Name: name}
			for _, id := range v.Keys {
				if isRuleKey(id) {
					set.Rules = append(set.Rules, id.Str)
				}
			}
			m.Report.PluginRuleSets = append(m.Report.PluginRuleSets, set)
		default:
			m.Report.UnknownKeys = append(m.Report.UnknownKeys, name)
		}
	}
	m.Report.BuiltinRules = builtinRulesOf(d, merged)
	if detektVersion != "" {
		m.Report.BuiltinRules = dialectBuiltinRules(detektVersion, m.Report.BuiltinRules)
	}
	doc := &YAML{Kind: YMap}
	if len(m.Report.BuiltinRules) == 0 {
		putYAML(doc, "builtinRules", &YAML{Kind: YBool, Bool: false})
	} else {
		list := &YAML{Kind: YSeq}
		for _, r := range m.Report.BuiltinRules {
			list.Seq = append(list.Seq, &YAML{Kind: YString, Str: r})
		}
		putYAML(doc, "builtinRules", list)
	}
	excludes := &YAML{Kind: YSeq}
	globs := (&Config{layers: []*YAML{merged}}).StringList("excludes", nil)
	for _, g := range migratedExcludes {
		if !slices.Contains(globs, g) {
			globs = append(globs, g)
		}
	}
	for _, g := range globs {
		excludes.Seq = append(excludes.Seq, &YAML{Kind: YString, Str: g})
	}
	putYAML(doc, "excludes", excludes)
	doc.Keys, doc.Values = append(doc.Keys, sections.Keys...), append(doc.Values, sections.Values...)
	m.Config = doc
	if len(plugins.Keys) > 0 {
		m.Plugins = plugins
	}
	enabled := map[string]bool{}
	for _, set := range enabledRuleSets(d, merged) {
		enabled[set] = true
	}
	for _, u := range UnportedActiveRules(m.effectiveConfig(), d.unported) {
		set, _, _ := strings.Cut(u, ":")
		if enabled[set] {
			m.Report.Unimplemented = append(m.Report.Unimplemented, u)
		}
	}
	return m, nil
}

// ruleSet is the rule set section v without the rules neither the dialect nor the custom rules
// (own) define; those are reported.
func (m *DetektMigration) ruleSet(name string, v *YAML, own map[string]bool) *YAML {
	if v.Kind != YMap {
		return v
	}
	out := &YAML{Kind: YMap}
	for i, k := range v.Keys {
		if isRuleKey(k) && !m.dialect.rules[name][k.Str] && !own[k.Str] {
			m.Report.UnknownRules = append(m.Report.UnknownRules, name+":"+k.Str)
			continue
		}
		out.Keys, out.Values = append(out.Keys, k), append(out.Values, v.Values[i])
	}
	return out
}

// effectiveConfig is the generated config over the dialect's defaults.
func (m *DetektMigration) effectiveConfig() *Config {
	user := &Config{layers: []*YAML{m.Config}}
	switch v := m.dialect.version; {
	case IsDetekt1(v):
		return Detekt1EffectiveConfig(user, true, m.dialect.providers, true)
	case IsDetekt2Alpha7OrLater(v):
		return Detekt2Alpha7EffectiveConfig(user, true, m.dialect.providers)
	}
	return EffectiveConfig(user, true, m.dialect.providers)
}

// enabledRuleSets are the dialect's rule sets detekt runs under config: every detekt rule set,
// and the ktlint wrapper's (a detekt plugin) when config configures it, but those with
// `active: false`.
func enabledRuleSets(d *detektDialect, config *YAML) []string {
	var out []string
	for _, set := range d.ruleSets {
		section := config.Get(set)
		if isKtlintRuleSet(set) && !present(section) {
			continue
		}
		if present(section) && !(&Config{layers: []*YAML{section}}).Bool("active", true) {
			continue
		}
		out = append(out, set)
	}
	return out
}

// builtinRulesOf is the builtinRules selection of the rule sets detekt runs under config:
// `detekt` for all of detekt's own, else each of them, and `ktlint` for the ktlint wrapper.
func builtinRulesOf(d *detektDialect, config *YAML) []string {
	enabled := enabledRuleSets(d, config)
	var core, all []string
	ktlint := false
	for _, set := range d.ruleSets {
		if isKtlintRuleSet(set) {
			ktlint = ktlint || slices.Contains(enabled, set)
			continue
		}
		all = append(all, set)
		if slices.Contains(enabled, set) {
			core = append(core, set)
		}
	}
	var out []string
	if len(core) == len(all) {
		out = append(out, "detekt")
	} else {
		// A rule set without a kestrel rule is no valid selection (all its rules are unported).
		for _, set := range core {
			if slices.ContainsFunc(d.providers, func(p Provider) bool { return p.Meta.RuleSet == set }) {
				out = append(out, set)
			}
		}
	}
	if ktlint {
		out = append(out, "ktlint")
	}
	return out
}

// dialectBuiltinRules is selection (builtinRulesOf) with detekt's rule sets selected by the
// dialect preset of detektVersion. The rule sets selection leaves out are those with
// `active: false`, which the generated config keeps, so the preset runs the same rules.
func dialectBuiltinRules(detektVersion string, selection []string) []string {
	out := []string{DialectPreset(detektVersion)}
	if slices.Contains(selection, "ktlint") {
		out = append(out, "ktlint")
	}
	return out
}

// Render is the generated .kestrel/config.yml: header comment lines, the config, and the
// left-out plugin rule sets as comments. It verifies that kestrel reads the file back as the
// generated config, with valid kestrel options.
func (m *DetektMigration) Render(header []string) (string, error) {
	var b strings.Builder
	for _, h := range header {
		b.WriteString(strings.TrimRight("# "+h, " ") + "\n")
	}
	b.WriteString(FormatYAML(m.Config))
	if m.Plugins != nil {
		b.WriteString("\n# Rule sets of detekt plugins kestrel does not run, as the detekt config had them.\n")
		b.WriteString("# Port their rules to .kestrel/rules.yml (docs/CUSTOM_RULES.md); a custom rule's\n")
		b.WriteString("# configuration goes under its rule set here.\n")
		for _, line := range strings.SplitAfter(strings.TrimSuffix(FormatYAML(m.Plugins), "\n"), "\n") {
			b.WriteString("# " + line)
		}
		b.WriteByte('\n')
	}
	text := b.String()
	back, err := ParseYAML(text)
	if err != nil {
		return "", fmt.Errorf("the generated config does not parse: %w", err)
	}
	if !YAMLEqual(back, m.Config) {
		return "", fmt.Errorf("the generated config reads back differently from the detekt config")
	}
	cfg := &Config{layers: []*YAML{back}}
	s, err := ProjectSettingsOf(cfg)
	if err != nil {
		return "", fmt.Errorf("the generated config: %w", err)
	}
	if err := s.BuiltinRules.Validate(m.dialect.providers); err != nil {
		return "", fmt.Errorf("the generated config: %w", err)
	}
	return text, nil
}

// mergeYAML is over on top of base: mappings merge key by key, any other value of over (but
// null, which detekt reads as absent) replaces base's.
func mergeYAML(base, over *YAML) *YAML {
	switch {
	case base == nil || !present(over):
		if base == nil {
			return over
		}
		return base
	case base.Kind != YMap || over.Kind != YMap:
		return over
	}
	out := &YAML{Kind: YMap, Keys: slices.Clone(base.Keys), Values: slices.Clone(base.Values)}
	for i, k := range over.Keys {
		if j := slices.IndexFunc(out.Keys, func(x *YAML) bool { return YAMLEqual(x, k) }); j >= 0 {
			out.Values[j] = mergeYAML(out.Values[j], over.Values[i])
			continue
		}
		out.Keys, out.Values = append(out.Keys, k), append(out.Values, over.Values[i])
	}
	return out
}

func putYAML(m *YAML, key string, v *YAML) {
	m.Keys, m.Values = append(m.Keys, &YAML{Kind: YString, Str: key}), append(m.Values, v)
}
