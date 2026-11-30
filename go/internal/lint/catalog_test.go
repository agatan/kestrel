package lint

import "testing"

// Every detekt rule of the catalog that needs no type resolution has a Go implementation, and
// no Go implementation is registered under an id the catalog does not know.
func TestUntypedDetektRulesArePorted(t *testing.T) {
	known := map[string]bool{}
	for _, p := range Providers() {
		known[p.Meta.ID] = true
		if p.Meta.RuleSet != "ktlint" && !p.Meta.RequiresTypes && p.Create == nil {
			t.Errorf("%s>%s is not ported", p.Meta.RuleSet, p.Meta.ID)
		}
	}
	for id := range ported {
		if !known[id] {
			t.Errorf("%s is registered but not in rules.tsv", id)
		}
	}
}
