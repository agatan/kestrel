package lint

import (
	"fmt"
	"slices"
	"strings"
)

// BuiltinRules selects the built-in rules (detekt's and the ktlint wrapper's) that run; custom
// rules always run. The zero value selects none: kestrel runs only the custom rules unless the
// project opts in (`builtinRules` of kestrel.yml, --builtin-rules). Each entry is a preset (`all`,
// `detekt`: every rule set but ktlint's, `ktlint`: the ktlint wrapper, detekt 1.x's
// `formatting`), a rule set (`potential-bugs`) or one rule (`style:MagicNumber`, as reports
// print it). The selected rules then follow the detekt configuration (active, options).
type BuiltinRules struct {
	entries []string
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
func NewBuiltinRules(entries []string) (BuiltinRules, error) {
	for _, e := range entries {
		set, rule, isRule := strings.Cut(e, ":")
		if strings.TrimSpace(e) != e || set == "" || (isRule && rule == "") || strings.Contains(rule, ":") {
			return BuiltinRules{}, fmt.Errorf("built-in rule selection %q: expected all, detekt, ktlint, a rule set or ruleSet:RuleId", e)
		}
	}
	return BuiltinRules{entries: slices.Clone(entries)}, nil
}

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
			case e == "detekt":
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
		if !used[i] && e != "all" && e != "detekt" && e != "ktlint" {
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
