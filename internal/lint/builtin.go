package lint

import (
	"fmt"
	"slices"
	"strings"
)

// BuiltinRules selects the built-in rules (detekt's and the ktlint wrapper's) that run; custom
// rules always run. The zero value selects none: kestrel runs only the custom rules unless the
// project opts in (`builtinRules` of .kestrel/config.yml, --builtin-rules). Each entry is a
// preset (`all`, `detekt`: every rule set but ktlint's, `ktlint`: the ktlint wrapper, detekt
// 1.x's `formatting`), a dialect preset (`detekt-1.x`, `detekt-2.0-alpha.6`,
// `detekt-2.0-alpha.7`: `detekt` with the rule configuration read in that release's dialect), a
// rule set (`potential-bugs`) or one rule (`style:MagicNumber`, as reports print it). The
// selected rules then follow the rule configuration (active, options).
type BuiltinRules struct {
	entries []string
	// detektVersion is the dialect a dialect preset selects ("": none).
	detektVersion string
}

// dialectPresets are the dialect presets and the detekt version whose dialect each selects.
var dialectPresets = map[string]string{
	"detekt-1.x":         "1.x",
	"detekt-2.0-alpha.6": "2.0.0-alpha.6",
	"detekt-2.0-alpha.7": "2.0.0-alpha.7",
}

// DialectPreset is the dialect preset for detekt version v (a valid one, ValidDetektVersion).
func DialectPreset(v string) string {
	switch {
	case IsDetekt1(v):
		return "detekt-1.x"
	case IsDetekt2Alpha7OrLater(v):
		return "detekt-2.0-alpha.7"
	}
	return "detekt-2.0-alpha.6"
}

// isPreset: e selects rule sets by kind, so it may match none of a rule list.
func isPreset(e string) bool {
	_, dialect := dialectPresets[e]
	return dialect || e == "all" || e == "detekt" || e == "ktlint"
}

// AllBuiltinRules selects every built-in rule (detekt parity).
var AllBuiltinRules = BuiltinRules{entries: []string{"all"}}

// ParseBuiltinRules parses a comma-separated selection (--builtin-rules); `none` is the empty
// selection.
func ParseBuiltinRules(list string) (BuiltinRules, error) {
	if list == "none" {
		return BuiltinRules{}, nil
	}
	return NewBuiltinRules(strings.Split(list, ","))
}

// NewBuiltinRules is the selection of entries (presets, rule sets, `ruleSet:RuleId`).
// Two dialect presets of different dialects are an error: the rule configuration has one dialect.
func NewBuiltinRules(entries []string) (BuiltinRules, error) {
	b := BuiltinRules{entries: slices.Clone(entries)}
	preset := ""
	for _, e := range entries {
		set, rule, isRule := strings.Cut(e, ":")
		if strings.TrimSpace(e) != e || set == "" || (isRule && rule == "") || strings.Contains(rule, ":") {
			return BuiltinRules{}, fmt.Errorf("built-in rule selection %q: expected all, detekt, detekt-1.x, detekt-2.0-alpha.6, detekt-2.0-alpha.7, ktlint, a rule set or ruleSet:RuleId", e)
		}
		v, ok := dialectPresets[e]
		if !ok {
			continue
		}
		if preset != "" && preset != e {
			return BuiltinRules{}, fmt.Errorf("built-in rule selection: %s and %s select different detekt dialects; keep one", preset, e)
		}
		preset, b.detektVersion = e, v
	}
	return b, nil
}

// DetektVersion is the detekt version whose dialect a dialect preset selects ("": none).
func (b BuiltinRules) DetektVersion() string { return b.detektVersion }

// None: no built-in rule runs.
func (b BuiltinRules) None() bool { return len(b.entries) == 0 }

// String is the selection as --builtin-rules takes it.
func (b BuiltinRules) String() string {
	if b.None() {
		return "none"
	}
	return strings.Join(b.entries, ",")
}

// isKtlintRuleSet: the ktlint wrapper's rule set (detekt 1.x's detekt-formatting).
func isKtlintRuleSet(set string) bool { return set == "ktlint" || set == "formatting" }

// Filter are the providers the selection selects. An entry that names no rule set or rule of
// providers is an error: a typo would silently check less.
func (b BuiltinRules) Filter(providers []Provider) ([]Provider, error) {
	if b.None() {
		return nil, nil
	}
	used := make([]bool, len(b.entries))
	var out []Provider
	for _, p := range providers {
		selected := false
		for i, e := range b.entries {
			set, rule, isRule := strings.Cut(e, ":")
			var match bool
			switch {
			case isRule:
				match = set == p.Meta.RuleSet && rule == p.Meta.ID
			case e == "all":
				match = true
			case e == "detekt" || dialectPresets[e] != "":
				match = !isKtlintRuleSet(p.Meta.RuleSet)
			case e == "ktlint":
				match = isKtlintRuleSet(p.Meta.RuleSet)
			default:
				match = e == p.Meta.RuleSet
			}
			if match {
				used[i], selected = true, true
			}
		}
		if selected {
			out = append(out, p)
		}
	}
	for i, e := range b.entries {
		if !used[i] && !isPreset(e) {
			return nil, fmt.Errorf("built-in rule selection %q names no built-in rule set or rule", e)
		}
	}
	return out, nil
}

// Validate reports an entry that names no rule set or rule of any of the rule lists (the
// dialects' providers), before anything is linted.
func (b BuiltinRules) Validate(providerSets ...[]Provider) error {
	var all []Provider
	for _, ps := range providerSets {
		all = append(all, ps...)
	}
	_, err := b.Filter(all)
	return err
}
