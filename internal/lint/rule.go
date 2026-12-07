package lint

import (
	_ "embed"
	"fmt"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/semantic"
	"github.com/agatan/kestrel/internal/syntax"
)

// RuleMeta is the static description of a rule (rule.rs).
type RuleMeta struct {
	// ID as used in config and @Suppress (e.g. MagicNumber); RuleSet e.g. style or ktlint.
	ID, RuleSet     string
	ActiveByDefault bool
	// RequiresTypes: detekt @RequiresAnalysisApi; such rules do not run in `kestrel lint`.
	RequiresTypes bool
	// UsesTypes: the rule also runs without types but is more precise with them (custom
	// rules with insideLoop): type resolution runs for it when the task has a classpath.
	UsesTypes   bool
	Autocorrect bool
}

// Rule checks files; one instance per configuration, used by concurrent files.
type Rule interface {
	Check(ctx *FileContext)
}

// Provider creates configured rule instances. Create is nil for a cataloged rule without an
// implementation (it is reported as unsupported when active).
type Provider struct {
	Meta   RuleMeta
	Create func(meta *RuleMeta, cfg *Config) (Rule, error)
}

// rules.tsv is the rule catalog (rule set, id, default activation, types, autocorrect), in
// report order; it was generated from the former Rust implementation and is maintained here.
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

// Providers are all built-in rules (detekt rule sets and the ktlint wrapper).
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
	// Atomic: Edits apply all together or not at all (Issue.AtomicFix).
	Atomic bool
	// AddsImports, RemovesImports: Issue.AddsImports, Issue.RemovesImports.
	AddsImports, RemovesImports []string
}

// FileContext is given to rules for one file.
type FileContext struct {
	Path string
	// RelPath is the path relative to the project base, "./"-prefixed (detekt filters).
	RelPath  string
	Tree     *syntax.Tree
	kinds    *KindIndex
	findings []Finding
	// emits are the facts the current two-phase rule emitted on this file.
	emits       []emittedFact
	current     *RuleMeta
	Autocorrect bool
	// kdocs memoizes the parsed KDoc of DOC_COMMENT nodes for the rules of a file.
	kdocs map[syntax.NodeID]*KDoc
	// lineOfNode is nodeLines() of the file (nil: not built); lineBuf keeps its capacity.
	lineOfNode, lineBuf []uint32
	// kdocArena holds the tokens of the file's parsed KDocs.
	kdocArena []kdocToken
	// leafBuf is the scratch slice of lineLeaves.
	leafBuf []syntax.NodeID
	// longestLine is the UTF-16 length of the longest line of the file, -1 until computed.
	longestLine int
	// semantic is the file's semantic model (hasSemantic false without type resolution).
	semantic    semantic.Semantic
	hasSemantic bool
	// serial identifies the linted file.
	serial uint64
	// scriptEngines are the script engines of this file, by script set (fresh per file).
	scriptEngines map[*scriptSet]*scriptEngine
	// err is the first failure of a rule on this file (a script error): the run fails.
	err error
	// baseRev is the base revision (--base-ref; nil: none). base is the file's base version
	// (nil: the base has no such file) and baseErr the failure to load it, once baseDone.
	baseRev  BaseRevision
	baseDone bool
	base     *baseFile
	baseErr  error
	// headKeys index the file's declarations (nil until a base comparison needs them).
	headKeys *declarationIndex
}

// Fail records that a rule could not check the file: the lint of the file fails with err
// (never a silent pass).
func (c *FileContext) Fail(err error) {
	if c.err == nil {
		c.err = err
	}
}

// Semantic is the file's semantic model (false: no type resolution).
func (c *FileContext) Semantic() (semantic.Semantic, bool) { return c.semantic, c.hasSemantic }

// lineLeaves is leavesOnLine20.dropTrailingEolComment() of n, valid until the next call.
func (c *FileContext) lineLeaves(n syntax.NodeID) []syntax.NodeID {
	c.leafBuf = c.Tree.LeavesOnLine(n, c.leafBuf[:0])
	return c.Tree.DropTrailingEolComment(c.leafBuf)
}

// hasLineLongerThan: some line of the file is longer than max UTF-16 code units.
func (c *FileContext) hasLineLongerThan(limit int) bool {
	if c.longestLine < 0 {
		longest := 0
		text := c.Tree.Str(syntax.RootNode)
		for len(text) > 0 {
			line := text
			if i := strings.IndexByte(text, '\n'); i >= 0 {
				line, text = text[:i], text[i+1:]
			} else {
				text = ""
			}
			// A UTF-8 line has at least as many bytes as UTF-16 code units.
			if len(line) > longest {
				longest = max(longest, syntax.UTF16Len(line))
			}
		}
		c.longestLine = longest
	}
	return c.longestLine > limit
}

// kdoc is the parsed KDoc of the DOC_COMMENT doc (parsed once per file).
func (c *FileContext) kdoc(doc syntax.NodeID) *KDoc {
	if d, ok := c.kdocs[doc]; ok {
		return d
	}
	if c.kdocs == nil {
		c.kdocs = map[syntax.NodeID]*KDoc{}
	}
	d := parseKDocInto(c.Tree.Str(doc), c.Tree.Start(doc), &c.kdocArena)
	c.kdocs[doc] = d
	return d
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

// emitFact records a fact of the current two-phase rule anchored at anchor.
func (c *FileContext) emitFact(anchor syntax.NodeID, key, data string) {
	c.emits = append(c.emits, emittedFact{anchor: anchor, key: key, data: data})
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
	offsets, fill []uint32
	ids           []syntax.NodeID
}

func BuildKindIndex(t *syntax.Tree) *KindIndex {
	x := &KindIndex{}
	x.build(t)
	return x
}

// build indexes t, reusing x's buffers.
func (x *KindIndex) build(t *syntax.Tree) {
	if x.offsets == nil {
		x.offsets = make([]uint32, int(syntax.LAST)+1)
		x.fill = make([]uint32, int(syntax.LAST)+1)
	}
	counts := x.offsets
	clear(counts)
	n := t.Len()
	for i := 0; i < n; i++ {
		counts[t.Kind(syntax.NodeID(i))+1]++
	}
	for i := 1; i < len(counts); i++ {
		counts[i] += counts[i-1]
	}
	fill := x.fill
	copy(fill, counts)
	if cap(x.ids) < n {
		x.ids = make([]syntax.NodeID, n, n+n/4)
	}
	ids := x.ids[:n]
	for i := 0; i < n; i++ {
		k := t.Kind(syntax.NodeID(i))
		ids[fill[k]] = syntax.NodeID(i)
		fill[k]++
	}
	x.ids = ids
}

func (x *KindIndex) Get(kind syntax.Kind) []syntax.NodeID {
	return x.ids[x.offsets[kind]:x.offsets[kind+1]]
}

// invalidConfig is common::invalid_config of the Rust port (which panics there).
func invalidConfig(meta *RuleMeta, key string, msg string) error {
	return fmt.Errorf("invalid configuration for %s>%s>%s: %s", meta.RuleSet, meta.ID, key, msg)
}
