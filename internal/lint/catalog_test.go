package lint

import "testing"

// Every rule of the catalog (the detekt rule sets, typed rules included, and the ktlint
// wrapper) has a Go implementation, and no Go implementation is registered under an id the
// catalog does not know.
func TestAllRulesArePorted(t *testing.T) {
	known := map[string]bool{}
	for _, p := range Providers() {
		known[p.Meta.ID] = true
		if p.Create == nil {
			t.Errorf("%s>%s is not ported", p.Meta.RuleSet, p.Meta.ID)
		}
	}
	for id := range ported {
		if !known[id] {
			t.Errorf("%s is registered but not in rules.tsv", id)
		}
	}
}
