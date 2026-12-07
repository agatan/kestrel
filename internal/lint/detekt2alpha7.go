package lint

// detekt 2.0.0-alpha.7 and later. The ported rules are those of 2.0.0-alpha.6; alpha.7 changed
// around them (diff of the two releases' default configurations and rule jars):
//   - its default configuration: rules switched on (ErrorUsageWithThrowable,
//     ObjectExtendsThrowable, MissingSuperCall, ExplicitCollectionElementAccessMethod,
//     RedundantConstructorKeyword, StringShouldBeRawString, UnusedImport), off
//     (ktlint NoUnusedImports), and new parameter defaults (DestructuringDeclarationWithTooMany-
//     Entries maxDestructuringEntries 3 -> 5);
//   - the new rule set `standard-library`, which took over rules of style, performance and
//     potential-bugs (their config section and reported rule set move with them);
//   - UnusedParameter requires the Analysis API: plain `detekt` (no classpath) skips it;
//   - ktlint ContextReceiverListWrapping is reported as ContextParameterListWrapping (the same
//     ktlint rule), ConditionWrapping is gone;
//   - the per-rule `autoCorrect` setting is gone: every ktlint wrapper rule (AutoCorrectable)
//     corrects when auto-correction is on. The shaded ktlint rules themselves are unchanged
//     (PropertyWrapping and the others are byte-identical).
// New alpha.7 rules have no port: they are warned about when active, like detekt 1.x's.

import (
	_ "embed"
	"strconv"
	"strings"
	"sync"
)

// default-detekt-config.yml of detekt 2.0.0-alpha.7.
//
//go:embed detekt2_alpha7_default_config.yml
var detekt2Alpha7DefaultConfigYAML string

// config/config.yml of detekt-rules-ktlint-wrapper 2.0.0-alpha.7.
//
//go:embed detekt2_alpha7_ktlint_wrapper_config.yml
var detekt2Alpha7KtlintConfigYAML string

// IsDetekt2Alpha7OrLater is whether a detekt version (detekt-cli on the task's detekt classpath,
// or --detekt-version) has the 2.0.0-alpha.7 defaults: a 2.x version other than
// 2.0.0-alpha.1..6 (later versions get the newest defaults kestrel knows).
func IsDetekt2Alpha7OrLater(version string) bool {
	if !strings.HasPrefix(version, "2.") {
		return false
	}
	n, ok := strings.CutPrefix(version, "2.0.0-alpha.")
	if !ok {
		return true
	}
	i, err := strconv.Atoi(n)
	return err != nil || i >= 7
}

// detekt2Alpha7Renamed maps alpha.7 rule ids to the ported alpha.6 rule of another id.
var detekt2Alpha7Renamed = map[string]string{"ContextParameterListWrapping": "ContextReceiverListWrapping"}

// detekt2Alpha7Typed are ported rules that require type resolution from alpha.7 on.
var detekt2Alpha7Typed = map[string]bool{"UnusedParameter": true}

type detekt2Alpha7Defaults struct {
	rules  []detekt1Rule
	config *Config
	// alpha6 are the rules of the alpha.6 default configuration (by rule set and id).
	alpha6 map[[2]string]bool
}

var detekt2Alpha7Embedded = sync.OnceValue(func() *detekt2Alpha7Defaults {
	core := mustParseConfig("detekt2_alpha7_default_config.yml", detekt2Alpha7DefaultConfigYAML)
	ktlint := mustParseConfig("detekt2_alpha7_ktlint_wrapper_config.yml", detekt2Alpha7KtlintConfigYAML)
	d := &detekt2Alpha7Defaults{
		rules:  append(detekt1RulesOf(core), detekt1RulesOf(ktlint)...),
		config: core.WithFallback(ktlint),
		alpha6: map[[2]string]bool{},
	}
	for _, c := range []*Config{mustParseConfig("default_config.yml", defaultConfigYAML), mustParseConfig("ktlint_wrapper_config.yml", ktlintWrapperConfigYAML)} {
		for _, r := range detekt1RulesOf(c) {
			d.alpha6[[2]string{r.ruleSet, r.id}] = true
		}
	}
	return d
})

// Detekt2Alpha7RulesOf maps the rules of detekt 2.0.0-alpha.7 to ported (the alpha.6 rule
// providers): moved rules under their new rule set, UnusedParameter requiring types, the
// alpha.6 rules alpha.7 removed left out. Unported are the alpha.7 rules without a port.
func Detekt2Alpha7RulesOf(ported []Provider) Detekt1Rules {
	d := detekt2Alpha7Embedded()
	var out Detekt1Rules
	taken := map[*Provider]bool{}
	for _, r := range d.rules {
		id := r.id
		if old, ok := detekt2Alpha7Renamed[id]; ok {
			id = old
		}
		// A rule keeps its id; only a move into standard-library changes its rule set.
		var p *Provider
		for i := range ported {
			q := &ported[i]
			if q.Meta.ID == id && (q.Meta.RuleSet == r.ruleSet || r.ruleSet == "standard-library" && q.Meta.RuleSet != ktlintRuleSet) {
				p = q
				break
			}
		}
		if p == nil {
			out.Unported = append(out.Unported, [2]string{r.ruleSet, r.id})
			continue
		}
		taken[p] = true
		m := p.Meta
		m.ID, m.RuleSet, m.ActiveByDefault = r.id, r.ruleSet, r.active
		m.RequiresTypes = m.RequiresTypes || detekt2Alpha7Typed[r.id]
		out.Providers = append(out.Providers, Provider{Meta: m, Create: p.Create})
	}
	// Ported rules outside the alpha.6 default configuration (not listed there, not removed
	// by alpha.7) stay as they are.
	for i := range ported {
		p := &ported[i]
		if !taken[p] && !d.alpha6[[2]string{p.Meta.RuleSet, p.Meta.ID}] {
			out.Providers = append(out.Providers, *p)
		}
	}
	return out
}

// Detekt2Alpha7EffectiveConfig is EffectiveConfig with the alpha.7 defaults (providers from
// Detekt2Alpha7RulesOf).
func Detekt2Alpha7EffectiveConfig(user *Config, buildUponDefaultConfig bool, providers []Provider) *Config {
	base := withMissingProviders(detekt2Alpha7Embedded().config, providers)
	var config *Config
	switch {
	case user == nil:
		config = base
	case buildUponDefaultConfig:
		config = user.WithFallback(base)
	default:
		config = user.WithFallback(activeLayer(providers, func(Provider) bool { return false }))
	}
	return detekt2Alpha7AutoCorrect(providers).WithFallback(config)
}

// detekt2Alpha7AutoCorrect is the top layer {ktlint: {autoCorrect: true, Rule: {autoCorrect:
// true}}}: alpha.7 ignores the setting, its ktlint rules always correct under auto-correction.
func detekt2Alpha7AutoCorrect(providers []Provider) *Config {
	root := &YAML{Kind: YMap}
	on := &YAML{Kind: YBool, Bool: true}
	for _, p := range providers {
		if p.Meta.RuleSet != ktlintRuleSet || !p.Meta.Autocorrect {
			continue
		}
		set := yamlChildMap(root, ktlintRuleSet)
		yamlPut(set, "autoCorrect", on)
		yamlPut(yamlChildMap(set, p.Meta.ID), "autoCorrect", on)
	}
	return &Config{layers: []*YAML{root}}
}
