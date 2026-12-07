package lint

// Kotlin code patterns with metavariables (ast-grep style): the port of custom/pattern.rs.
//
// A pattern is Kotlin source where $NAME stands for any single node and $$$NAME for any sequence
// of nodes (e.g. arguments). $_ matches without binding. The pattern is parsed once with the
// kestrel parser into a PSI-shaped tree and matched structurally against file trees: node kinds and
// token texts must be equal; whitespace and comments are ignored, and so are commas in
// argument/parameter lists. A metavariable used twice must match equal text.

import (
	"fmt"
	"slices"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

const (
	mvSingle = "__kestrel_mv_"
	mvMulti  = "__kestrel_mvs_"
)

// pattern is a compiled pattern.
type pattern struct {
	tree *Tree
	root NodeID
	// required are identifiers and keywords the matched text must contain: a cheap pre-filter
	// that rejects most candidate nodes before the structural comparison.
	required []string
}

type singleBinding struct {
	name string
	node NodeID
}

type multiBinding struct {
	name  string
	nodes []NodeID
}

// patternEnv are the metavariable bindings of one match attempt.
type patternEnv struct {
	single []singleBinding
	multi  []multiBinding
}

func (e *patternEnv) clear() { e.single, e.multi = e.single[:0], e.multi[:0] }

func (e *patternEnv) get(name string) (NodeID, bool) {
	for _, b := range e.single {
		if b.name == name {
			return b.node, true
		}
	}
	return 0, false
}

func (e *patternEnv) getMulti(name string) ([]NodeID, bool) {
	for _, b := range e.multi {
		if b.name == name {
			return b.nodes, true
		}
	}
	return nil, false
}

func (e *patternEnv) clone() *patternEnv {
	return &patternEnv{single: slices.Clone(e.single), multi: slices.Clone(e.multi)}
}

func (e *patternEnv) mark() [2]int { return [2]int{len(e.single), len(e.multi)} }

func (e *patternEnv) reset(m [2]int) { e.single, e.multi = e.single[:m[0]], e.multi[:m[1]] }

func isMetavarByte(c byte) bool { return (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' }

func metavarLen(s string) int {
	n := 0
	for n < len(s) && isMetavarByte(s[n]) {
		n++
	}
	return n
}

// substituteMetavariables replaces $$$NAME / $NAME with parseable placeholder identifiers.
func substituteMetavariables(src string) (string, error) {
	var out strings.Builder
	for i := 0; i < len(src); {
		if src[i] != '$' {
			out.WriteByte(src[i])
			i++
			continue
		}
		multi := strings.HasPrefix(src[i:], "$$$")
		start := i + 1
		if multi {
			start = i + 3
		}
		end := start + metavarLen(src[start:])
		if end == start && !multi {
			return "", fmt.Errorf("`$` must start a metavariable (`$NAME`, `$$$NAME`, `$_`, `$$$`) at offset %d", i)
		}
		if multi {
			out.WriteString(mvMulti)
		} else {
			out.WriteString(mvSingle)
		}
		if end == start {
			out.WriteString("_")
		} else {
			out.WriteString(src[start:end])
		}
		i = end
	}
	return out.String(), nil
}

func firstSyntaxError(t *Tree) (string, bool) {
	msg, found := "", false
	t.Errors(func(_ NodeID, m string) {
		if !found {
			msg, found = m, true
		}
	})
	return msg, found
}

// parsePattern parses src as an expression/statement, or else as a declaration.
func parsePattern(src string) (*pattern, error) {
	text, err := substituteMetavariables(strings.TrimSpace(src))
	if err != nil {
		return nil, err
	}
	// As a statement inside a function body.
	tree, err := ParseFile([]byte("fun __kestrel_pattern() {\n" + text + "\n}\n"))
	if err != nil {
		return nil, err
	}
	if _, bad := firstSyntaxError(tree); !bad {
		for n := NodeID(1); int(n) < tree.Len(); n++ {
			if tree.Kind(n) != BLOCK {
				continue
			}
			var statements []NodeID
			for c := range children(tree, n) {
				if !tree.Kind(c).IsToken() {
					statements = append(statements, c)
				}
			}
			if len(statements) == 1 {
				return newPattern(tree, statements[0]), nil
			}
			break
		}
	}
	// As a declaration.
	tree, err = ParseFile([]byte(text))
	if err != nil {
		return nil, err
	}
	if msg, bad := firstSyntaxError(tree); bad {
		return nil, fmt.Errorf("pattern `%s` does not parse: %s", src, msg)
	}
	var decls []NodeID
	for c := range children(tree, RootNode) {
		k := tree.Kind(c)
		if !k.IsToken() && k != PACKAGE_DIRECTIVE && (k != IMPORT_LIST || child(tree, c, IMPORT_DIRECTIVE) != none) {
			decls = append(decls, c)
		}
	}
	if len(decls) != 1 {
		return nil, fmt.Errorf("pattern `%s` must be a single expression, statement or declaration", src)
	}
	root := decls[0]
	if tree.Kind(root) == IMPORT_LIST {
		if d := child(tree, root, IMPORT_DIRECTIVE); d != none {
			root = d
		}
	}
	return newPattern(tree, root), nil
}

func newPattern(t *Tree, root NodeID) *pattern {
	var required []string
	for n, e := root, t.SubtreeEnd(root); n < e; n++ {
		k := t.Kind(n)
		if (k == IDENTIFIER || k.IsKeyword()) && !strings.HasPrefix(t.Str(n), "__kestrel_mv") {
			required = append(required, t.Str(n))
		}
	}
	slices.Sort(required)
	return &pattern{tree: t, root: root, required: slices.Compact(required)}
}

// rootKind is the kind of the nodes the pattern can match (false: a bare metavariable matches
// anything).
func (p *pattern) rootKind() (Kind, bool) {
	if _, _, ok := p.wildcard(p.root); ok {
		return 0, false
	}
	return p.tree.Kind(p.root), true
}

// wildcard is (name, isMulti) if n is a metavariable placeholder: a name reference or
// identifier whose text is the placeholder, or a value argument consisting of one.
func (p *pattern) wildcard(n NodeID) (string, bool, bool) {
	t := p.tree
	switch k := t.Kind(n); k {
	case REFERENCE_EXPRESSION, IDENTIFIER, VALUE_ARGUMENT, USER_TYPE, TYPE_REFERENCE, VALUE_PARAMETER, TYPE_PROJECTION:
		text := strings.TrimSpace(t.Str(n))
		if name, ok := strings.CutPrefix(text, mvMulti); ok && metavarLen(name) == len(name) {
			return name, true, true
		}
		if name, ok := strings.CutPrefix(text, mvSingle); ok && metavarLen(name) == len(name) && k != VALUE_ARGUMENT && k != VALUE_PARAMETER && k != TYPE_PROJECTION {
			return name, false, true
		}
	}
	return "", false, false
}

// matches matches the pattern against node of target, extending env on success.
func (p *pattern) matches(target *Tree, node NodeID, env *patternEnv) bool {
	text := target.Str(node)
	for _, w := range p.required {
		if !strings.Contains(text, w) {
			return false
		}
	}
	m := env.mark()
	if !p.matchNode(p.root, target, node, env) {
		env.reset(m)
		return false
	}
	return true
}

func (p *pattern) matchNode(pn NodeID, target *Tree, n NodeID, env *patternEnv) bool {
	if name, multi, ok := p.wildcard(pn); ok && !multi {
		// An identifier placeholder only stands for an identifier.
		if p.tree.Kind(pn) == IDENTIFIER && target.Kind(n) != IDENTIFIER {
			return false
		}
		return bindSingle(name, target, n, env)
	}
	pt := p.tree
	if pt.Kind(pn) != target.Kind(n) {
		return false
	}
	if pt.Kind(pn).IsToken() {
		return pt.Str(pn) == target.Str(n)
	}
	skipCommas := false
	switch pt.Kind(pn) {
	case VALUE_ARGUMENT_LIST, VALUE_PARAMETER_LIST, TYPE_ARGUMENT_LIST, TYPE_PARAMETER_LIST:
		skipCommas = true
	}
	significant := func(t *Tree, x NodeID) []NodeID {
		var out []NodeID
		for c := range children(t, x) {
			if k := t.Kind(c); !k.IsTrivia() && !(skipCommas && k == COMMA) {
				out = append(out, c)
			}
		}
		return out
	}
	return p.matchSeq(significant(pt, pn), target, significant(target, n), env)
}

func (p *pattern) matchSeq(pc []NodeID, target *Tree, tc []NodeID, env *patternEnv) bool {
	if len(pc) == 0 {
		return len(tc) == 0
	}
	first, rest := pc[0], pc[1:]
	if name, multi, ok := p.wildcard(first); ok && multi {
		// Shortest first, backtracking.
		for take := 0; take <= len(tc); take++ {
			m := env.mark()
			if bindMulti(name, target, tc[:take], env) && p.matchSeq(rest, target, tc[take:], env) {
				return true
			}
			env.reset(m)
		}
		return false
	}
	if len(tc) == 0 {
		return false
	}
	m := env.mark()
	if p.matchNode(first, target, tc[0], env) && p.matchSeq(rest, target, tc[1:], env) {
		return true
	}
	env.reset(m)
	return false
}

func bindSingle(name string, target *Tree, n NodeID, env *patternEnv) bool {
	if name == "_" {
		return true
	}
	if prev, ok := env.get(name); ok {
		return target.Str(prev) == target.Str(n)
	}
	env.single = append(env.single, singleBinding{name, n})
	return true
}

func bindMulti(name string, target *Tree, nodes []NodeID, env *patternEnv) bool {
	if name == "_" {
		return true
	}
	if prev, ok := env.getMulti(name); ok {
		if len(prev) != len(nodes) {
			return false
		}
		for i := range prev {
			if target.Str(prev[i]) != target.Str(nodes[i]) {
				return false
			}
		}
		return true
	}
	env.multi = append(env.multi, multiBinding{name, slices.Clone(nodes)})
	return true
}
