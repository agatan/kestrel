package lint

import (
	_ "embed"
	"sync"
)

// The default configuration and the buildUponDefaultConfig layering (default_config.rs).
//
// detekt 2 runs a rule only when its id is a key of the rule set's config with `active: true`;
// rule sets are active unless `active: false`. Effective configuration
// (ProcessingSpecSettingsBridge.workaroundConfiguration):
//   - no user config: the default config;
//   - with buildUponDefaultConfig: CompositeConfig(user, default);
//   - without it: the user config alone, plus a lowest layer with `active: false` for every
//     provider so that unlisted rules stay off (the engine otherwise falls back to
//     RuleMeta.ActiveByDefault).
//
// Providers missing from detekt's default config get a synthesized `{active: <default>}`.

// default-detekt-config.yml of detekt 2.0.0-alpha.6 (a copy of crates/kestrel_lint/src's).
//
//go:embed default_config.yml
var defaultConfigYAML string

// The ktlint wrapper's own config/config.yml.
//
//go:embed ktlint_wrapper_config.yml
var ktlintWrapperConfigYAML string

var detektDefault = sync.OnceValue(func() *Config {
	core, err := ParseConfig(defaultConfigYAML)
	if err != nil {
		panic("embedded default_config.yml: " + err.Error())
	}
	ktlint, err := ParseConfig(ktlintWrapperConfigYAML)
	if err != nil {
		panic("embedded ktlint_wrapper_config.yml: " + err.Error())
	}
	return core.WithFallback(ktlint)
})

// DefaultConfig is detekt's defaults plus `active` entries for providers they do not list.
func DefaultConfig(providers []Provider) *Config {
	return withMissingProviders(detektDefault(), providers)
}

// withMissingProviders is base plus `active` entries for the providers it does not list.
func withMissingProviders(base *Config, providers []Provider) *Config {
	var missing []Provider
	for _, p := range providers {
		if !base.Sub(p.Meta.RuleSet).Has(p.Meta.ID) {
			missing = append(missing, p)
		}
	}
	if len(missing) == 0 {
		return base
	}
	return base.WithFallback(activeLayer(missing, func(p Provider) bool { return p.Meta.ActiveByDefault }))
}

// EffectiveConfig (user nil: no --config).
func EffectiveConfig(user *Config, buildUponDefaultConfig bool, providers []Provider) *Config {
	switch {
	case user == nil:
		return DefaultConfig(providers)
	case buildUponDefaultConfig:
		return user.WithFallback(DefaultConfig(providers))
	}
	return user.WithFallback(activeLayer(providers, func(Provider) bool { return false }))
}

// activeLayer is {rule_set: {RuleId: {active: active(p)}}}.
func activeLayer(providers []Provider, active func(Provider) bool) *Config {
	root := &YAML{Kind: YMap}
	for _, p := range providers {
		set := root.Get(p.Meta.RuleSet)
		if set == nil {
			set = &YAML{Kind: YMap}
			root.Keys, root.Values = append(root.Keys, &YAML{Kind: YString, Str: p.Meta.RuleSet}), append(root.Values, set)
		}
		rule := &YAML{Kind: YMap, Keys: []*YAML{{Kind: YString, Str: "active"}}, Values: []*YAML{{Kind: YBool, Bool: active(p)}}}
		if i := keyIndex(set, p.Meta.ID); i >= 0 {
			set.Values[i] = rule
		} else {
			set.Keys, set.Values = append(set.Keys, &YAML{Kind: YString, Str: p.Meta.ID}), append(set.Values, rule)
		}
	}
	return &Config{layers: []*YAML{root}}
}

func keyIndex(m *YAML, k string) int {
	for i, key := range m.Keys {
		if key.Kind == YString && key.Str == k {
			return i
		}
	}
	return -1
}
