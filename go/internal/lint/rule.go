package lint

import (
	_ "embed"
	"fmt"
	"strings"
	"sync"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// RuleMeta is the static description of a rule (rule.rs).
type RuleMeta struct {
	// ID as used in config and @Suppress (e.g. MagicNumber); RuleSet e.g. style or ktlint.
	ID, RuleSet     string
	ActiveByDefault bool
	// RequiresTypes: detekt @RequiresAnalysisApi; such rules do not run in `ktrs lint`.
	RequiresTypes bool
	Autocorrect   bool
}

// Rule checks files; one instance per configuration, used by concurrent files.
type Rule interface {
	Check(ctx *FileContext)
}

// Provider creates configured rule instances. Create is nil for a rule of the Rust port that
// has no Go implementation yet.
type Provider struct {
	Meta   RuleMeta
	Create func(meta *RuleMeta, cfg *Config) (Rule, error)
}

// rules.tsv is the rule catalog of the Rust port (ktrs_lint::rules::all(), in its order),
// generated and checked by the ktrs_lint test go_rule_catalog_is_current.
//
//go:embed rules.tsv
var rulesTSV string

// ported are the Go implementations by rule id.
var ported = map[string]func(meta *RuleMeta, cfg *Config) (Rule, error){}

func register(id string, create func(meta *RuleMeta, cfg *Config) (Rule, error)) {
	if _, dup := ported[id]; dup {
		panic("rule registered twice: " + id)
	}
	ported[id] = create
}

var providers = sync.OnceValue(func() []Provider {
	var out []Provider
	for n, line := range strings.Split(strings.TrimRight(rulesTSV, "\n"), "\n") {
		if strings.HasPrefix(line, "#") {
			continue
		}
		f := strings.Split(line, "\t")
		if len(f) != 5 {
			panic(fmt.Sprintf("rules.tsv:%d: %d fields", n+1, len(f)))
		}
		m := RuleMeta{RuleSet: f[0], ID: f[1], ActiveByDefault: f[2] == "true", RequiresTypes: f[3] == "true", Autocorrect: f[4] == "true"}
		out = append(out, Provider{Meta: m, Create: ported[m.ID]})
	}
	return out
})

// Providers are all built-in rules of the Rust port (detekt rule sets and the ktlint wrapper).
func Providers() []Provider { return providers() }

// Edit is a text edit for autocorrection.
type Edit struct {
	Start, End  uint32
	Replacement string
}

// Finding is a raw report of a rule.
type Finding struct {
	Meta *RuleMeta
	// Element the finding is attached to (Entity.ktElement), for the @Suppress lookup.
	Element    syntax.NodeID
	Start, End uint32
	Message    string
	Edits      []Edit
	// Correctable: the rule can autocorrect this finding (ktlint canBeAutoCorrected).
	Correctable bool
}

// FileContext is given to rules for one file.
type FileContext struct {
	Path string
	// RelPath is the path relative to the project base, "./"-prefixed (detekt filters).
	RelPath     string
	Tree        *syntax.Tree
	kinds       *KindIndex
	findings    []Finding
	current     *RuleMeta
	Autocorrect bool
}

// Nodes are all nodes of kind in preorder.
func (c *FileContext) Nodes(kind syntax.Kind) []syntax.NodeID { return c.kinds.Get(kind) }

// Report reports a finding on element covering its text.
func (c *FileContext) Report(element syntax.NodeID, message string) {
	c.ReportRange(element, c.Tree.Start(element), c.Tree.End(element), message)
}

// ReportRange reports a finding on element at a custom range.
func (c *FileContext) ReportRange(element syntax.NodeID, start, end uint32, message string) {
	c.findings = append(c.findings, Finding{Meta: c.current, Element: element, Start: start, End: end, Message: message})
}

// ReportWithFix reports a correctable finding; edits are kept when autocorrecting.
func (c *FileContext) ReportWithFix(element syntax.NodeID, start, end uint32, message string, edits []Edit) {
	c.ReportRange(element, start, end, message)
	f := &c.findings[len(c.findings)-1]
	f.Correctable = true
	if c.Autocorrect {
		f.Edits = edits
	}
}

// KindIndex groups node ids by kind (a counting sort over the preorder array).
type KindIndex struct {
	offsets []uint32
	ids     []syntax.NodeID
}

func BuildKindIndex(t *syntax.Tree) *KindIndex {
	counts := make([]uint32, int(syntax.LAST)+1)
	n := t.Len()
	for i := 0; i < n; i++ {
		counts[t.Kind(syntax.NodeID(i))+1]++
	}
	for i := 1; i < len(counts); i++ {
		counts[i] += counts[i-1]
	}
	fill := append([]uint32(nil), counts...)
	ids := make([]syntax.NodeID, n)
	for i := 0; i < n; i++ {
		k := t.Kind(syntax.NodeID(i))
		ids[fill[k]] = syntax.NodeID(i)
		fill[k]++
	}
	return &KindIndex{offsets: counts, ids: ids}
}

func (x *KindIndex) Get(kind syntax.Kind) []syntax.NodeID {
	return x.ids[x.offsets[kind]:x.offsets[kind+1]]
}

// invalidConfig is common::invalid_config of the Rust port (which panics there).
func invalidConfig(meta *RuleMeta, key string, msg string) error {
	return fmt.Errorf("invalid configuration for %s>%s>%s: %s", meta.RuleSet, meta.ID, key, msg)
}
