package lint

// Helpers shared by the detekt rule ports (rules/detekt/common.rs and the rule sets' util.rs):
// detekt's config delegates (detekt-api ConfigProperty.kt, ValuesWithReason.kt; Copyright detekt
// contributors, Apache License 2.0; modified: translated to Rust, then to Go) and regexes.

import (
	"fmt"
	"regexp"
	"sort"
	"sync"

	. "github.com/agatan/ktrs/internal/syntax"
	"github.com/dlclark/regexp2/v2"
)

// JavaRegex is a kotlin.text.Regex. Patterns RE2 accepts are compiled with RE2 (the syntax
// shared by Java and RE2 behaves the same, in linear time); the others (lookaround,
// backreferences, possessive quantifiers, atomic groups) with the backtracking engine regexp2,
// as Java's matcher does. A pattern neither accepts is an *InvalidRegexError: the engine skips
// the rule with a warning instead of failing the run.
type JavaRegex struct {
	find, full *regexp.Regexp
	// findBT, fullBT are the backtracking fallback (nil when RE2 compiled the pattern).
	findBT, fullBT *regexp2.Regexp
}

// InvalidRegexError is a pattern that neither RE2 nor the backtracking engine compiles.
type InvalidRegexError struct {
	Pattern string
	Err     error
}

func (e *InvalidRegexError) Error() string { return e.Err.Error() }
func (e *InvalidRegexError) Unwrap() error { return e.Err }

var compiledRegexes sync.Map // pattern -> *JavaRegex

func NewJavaRegex(pattern string) (*JavaRegex, error) {
	if r, ok := compiledRegexes.Load(pattern); ok {
		return r.(*JavaRegex), nil
	}
	r, err := compileJavaRegex(pattern)
	if err != nil {
		return nil, err
	}
	compiledRegexes.Store(pattern, r)
	return r, nil
}

func compileJavaRegex(pattern string) (*JavaRegex, error) {
	full := `\A(?:` + pattern + `)\z`
	if find, err := regexp.Compile(pattern); err == nil {
		return &JavaRegex{find: find, full: regexp.MustCompile(full)}, nil
	}
	// Java's matcher has no backtracking limit: neither has the fallback, so a match never fails.
	findBT, err := regexp2.Compile(pattern, regexp2.OptionMaxBacktrackingStackSize(-1))
	if err != nil {
		return nil, &InvalidRegexError{Pattern: pattern, Err: err}
	}
	fullBT, err := regexp2.Compile(full, regexp2.OptionMaxBacktrackingStackSize(-1))
	if err != nil {
		return nil, &InvalidRegexError{Pattern: pattern, Err: err}
	}
	return &JavaRegex{findBT: findBT, fullBT: fullBT}, nil
}

// btMatch is a match of the backtracking engine. Without a backtracking limit or a timeout it
// cannot fail: an error is a broken invariant.
func btMatch(re *regexp2.Regexp, s string) *regexp2.Match {
	m, err := re.FindStringMatch(s)
	if err != nil {
		panic(fmt.Sprintf("lint: regex %q: %v", re.String(), err))
	}
	return m
}

// Matches is Regex.matches: the entire input matches.
func (r *JavaRegex) Matches(s string) bool {
	if r.fullBT != nil {
		return btMatch(r.fullBT, s) != nil
	}
	return r.full.MatchString(s)
}

// ContainsMatchIn is Regex.containsMatchIn.
func (r *JavaRegex) ContainsMatchIn(s string) bool {
	if r.findBT != nil {
		return btMatch(r.findBT, s) != nil
	}
	return r.find.MatchString(s)
}

// Find is Regex.find(input)?.range as byte offsets.
func (r *JavaRegex) Find(s string) (int, int, bool) {
	if r.findBT != nil {
		m := btMatch(r.findBT, s)
		if m == nil {
			return 0, 0, false
		}
		start, n := m.ByteRange()
		return start, start + n, true
	}
	loc := r.find.FindStringIndex(s)
	if loc == nil {
		return 0, 0, false
	}
	return loc[0], loc[1], true
}

func (r *JavaRegex) String() string {
	if r.findBT != nil {
		return r.findBT.String()
	}
	return r.find.String()
}

// invalidRegexConfig is invalidConfig for a pattern NewJavaRegex rejected: the error keeps the
// *InvalidRegexError, so the engine skips the rule with a warning (Engine.Warnings).
func invalidRegexConfig(meta *RuleMeta, key, msg string, err error) error {
	return &ruleConfigError{msg: invalidConfig(meta, key, msg).Error(), err: err}
}

type ruleConfigError struct {
	msg string
	err error
}

func (e *ruleConfigError) Error() string { return e.msg }
func (e *ruleConfigError) Unwrap() error { return e.err }

// configRegex is config(default) { it.toRegex() }.
func configRegex(meta *RuleMeta, cfg *Config, key, def string) (*JavaRegex, error) {
	pattern := cfg.String(key, def)
	r, err := NewJavaRegex(pattern)
	if err != nil {
		return nil, invalidRegexConfig(meta, key, fmt.Sprintf("invalid regex %q: %v", pattern, err), err)
	}
	return r, nil
}

// ValueWithReason is detekt's ValueWithReason (Reason "" with HasReason false: none).
type ValueWithReason struct {
	Value     string
	Reason    string
	HasReason bool
}

// valuesWithReason is config(valuesWithReason(...)): a list of strings and/or {value, reason}.
func valuesWithReason(meta *RuleMeta, cfg *Config, key string, def []ValueWithReason) ([]ValueWithReason, error) {
	raw := cfg.Raw(key)
	if raw == nil {
		return def, nil
	}
	if raw.Kind != YSeq {
		return nil, invalidConfig(meta, key, "only lists of strings and/or maps with keys 'value' and 'reason' are supported")
	}
	var out []ValueWithReason
	for _, it := range raw.Seq {
		switch it.Kind {
		case YString:
			out = append(out, ValueWithReason{Value: it.Str})
		case YMap:
			v := it.Get("value")
			if v == nil || v.Kind != YString {
				return nil, invalidConfig(meta, key, "entry without string 'value'")
			}
			x := ValueWithReason{Value: v.Str}
			switch r := it.Get("reason"); {
			case r == nil || r.Kind == YNull:
			case r.Kind == YString:
				x.Reason, x.HasReason = r.Str, true
			default:
				return nil, invalidConfig(meta, key, "'reason' must be a string")
			}
			out = append(out, x)
		default:
			return nil, invalidConfig(meta, key, "only strings or {value, reason} maps are supported")
		}
	}
	return out, nil
}

// nodesIn are the nodes of kind in the subtree of root, root included (the scope of PSI's
// findDescendantOfType / anyDescendantOfType / forEachDescendantOfType), in preorder.
func (c *FileContext) nodesIn(kind Kind, root NodeID) []NodeID {
	all := c.kinds.Get(kind)
	end := c.Tree.SubtreeEnd(root)
	lo := sort.Search(len(all), func(i int) bool { return all[i] >= root })
	hi := sort.Search(len(all), func(i int) bool { return all[i] >= end })
	return all[lo:hi]
}

// reportAtName is Entity.atName(declaration): the name identifier's range (or the whole
// declaration), with the declaration as the finding's element.
func (c *FileContext) reportAtName(decl NodeID, message string) {
	ident := nameOrSelf(c.Tree, decl)
	c.ReportRange(decl, c.Tree.Start(ident), c.Tree.End(ident), message)
}

func contains(list []string, s string) bool {
	for _, x := range list {
		if x == s {
			return true
		}
	}
	return false
}

func sortNodes(ids []NodeID) { sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] }) }
