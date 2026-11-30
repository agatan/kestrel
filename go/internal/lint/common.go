package lint

// Helpers shared by the detekt rule ports (rules/detekt/common.rs and the rule sets' util.rs):
// detekt's config delegates (detekt-api ConfigProperty.kt, ValuesWithReason.kt; Copyright detekt
// contributors, Apache License 2.0; modified: translated to Rust, then to Go) and regexes.

import (
	"fmt"
	"regexp"
	"sort"
	"sync"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// JavaRegex is a kotlin.text.Regex. The Go port compiles it with RE2: the syntax shared by Java
// and RE2 behaves the same; Java-only syntax (lookaround, backreferences, possessive
// quantifiers) is a configuration error instead of a different match.
type JavaRegex struct {
	find, full *regexp.Regexp
}

var compiledRegexes sync.Map // pattern -> *JavaRegex

func NewJavaRegex(pattern string) (*JavaRegex, error) {
	if r, ok := compiledRegexes.Load(pattern); ok {
		return r.(*JavaRegex), nil
	}
	find, err := regexp.Compile(pattern)
	if err != nil {
		return nil, err
	}
	full, err := regexp.Compile(`\A(?:` + pattern + `)\z`)
	if err != nil {
		return nil, err
	}
	r := &JavaRegex{find: find, full: full}
	compiledRegexes.Store(pattern, r)
	return r, nil
}

// Matches is Regex.matches: the entire input matches.
func (r *JavaRegex) Matches(s string) bool { return r.full.MatchString(s) }

// ContainsMatchIn is Regex.containsMatchIn.
func (r *JavaRegex) ContainsMatchIn(s string) bool { return r.find.MatchString(s) }

// Find is Regex.find(input)?.range as byte offsets.
func (r *JavaRegex) Find(s string) (int, int, bool) {
	loc := r.find.FindStringIndex(s)
	if loc == nil {
		return 0, 0, false
	}
	return loc[0], loc[1], true
}

func (r *JavaRegex) String() string { return r.find.String() }

// configRegex is config(default) { it.toRegex() }.
func configRegex(meta *RuleMeta, cfg *Config, key, def string) (*JavaRegex, error) {
	pattern := cfg.String(key, def)
	r, err := NewJavaRegex(pattern)
	if err != nil {
		return nil, invalidConfig(meta, key, fmt.Sprintf("invalid regex %q: %v", pattern, err))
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
