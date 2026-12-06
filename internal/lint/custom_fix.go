package lint

// The `fix:` of a pattern rule (ktrs-rules.yml):
//
//	fix: "LocalDate.now($CLOCK)"            # replace the matched node
//	fix:
//	  replace: "..." | delete: true | insertBefore: "..." / insertAfter: "..."
//	  addImport: java.time.Clock            # or a list
//
// Templates interpolate the metavariables the rule's matcher binds ($X, $$$ARGS).

import (
	"errors"
	"fmt"
	"strings"

	. "github.com/agatan/ktrs/internal/syntax"
)

// fixTemplate is replacement text with metavariable references.
type fixTemplate []fixSegment

type fixSegment struct {
	// text is literal text when ref is empty.
	text, ref string
	// multi: written $$$NAME.
	multi bool
}

// parseFixTemplate parses s: `$NAME` and `$$$NAME` are references (NAME: upper-case letters,
// digits, `_`); any other `$` is literal, so Kotlin string templates (`"$name"`, `"${x}"`) pass
// through.
func parseFixTemplate(s string) (fixTemplate, error) {
	var out fixTemplate
	lit := ""
	for i := 0; i < len(s); {
		if s[i] != '$' {
			lit += s[i : i+1]
			i++
			continue
		}
		multi := strings.HasPrefix(s[i:], "$$$")
		start := i + 1
		if multi {
			start = i + 3
		}
		n := metavarLen(s[start:])
		if n == 0 {
			if multi {
				return nil, errors.New("`$$$` without a name cannot be referenced in `fix`")
			}
			lit += "$"
			i++
			continue
		}
		name := s[start : start+n]
		if name == "_" {
			return nil, errors.New("`$_` matches without binding and cannot be referenced in `fix`")
		}
		if lit != "" {
			out = append(out, fixSegment{text: lit})
			lit = ""
		}
		out = append(out, fixSegment{ref: name, multi: multi})
		i = start + n
	}
	if lit != "" {
		out = append(out, fixSegment{text: lit})
	}
	return out, nil
}

// render is the template's text for a match: a single binding is its node's text, a sequence
// binding the source text from its first to its last node (empty for an empty sequence).
func (tpl fixTemplate) render(t *Tree, env *patternEnv) string {
	var s strings.Builder
	for _, seg := range tpl {
		if seg.ref == "" {
			s.WriteString(seg.text)
			continue
		}
		if n, ok := env.get(seg.ref); ok {
			s.WriteString(t.Str(n))
		} else if ns, ok := env.getMulti(seg.ref); ok && len(ns) > 0 {
			s.Write(t.Text()[t.Start(ns[0]):t.End(ns[len(ns)-1])])
		}
	}
	return s.String()
}

// patternFix is a compiled `fix:`.
type patternFix struct {
	// replace replaces the matched node (hasReplace).
	replace    fixTemplate
	hasReplace bool
	deleteNode bool
	// before/after are inserted around the matched node.
	before, after       fixTemplate
	hasBefore, hasAfter bool
	imports             []string
}

// compileFix compiles a rule's `fix:` whose templates may reference the metavariables bound.
func compileFix(y *YAML, bound map[string]bool) (*patternFix, error) {
	f := &patternFix{}
	template := func(v *YAML, key string) (fixTemplate, error) {
		if v.Kind != YString {
			return nil, fmt.Errorf("`fix.%s` must be a string", key)
		}
		tpl, err := parseFixTemplate(v.Str)
		if err != nil {
			return nil, err
		}
		for _, seg := range tpl {
			if seg.ref != "" && !bound[seg.ref] {
				return nil, fmt.Errorf("`fix` references `$%s`, which the rule's `match` does not bind (a metavariable of a `pattern`, outside `not`, `inside` and `has`, and bound by every `any` alternative)", seg.ref)
			}
		}
		return tpl, nil
	}
	var err error
	if y.Kind == YString {
		f.replace, err = template(y, "replace")
		f.hasReplace = true
		return f, err
	}
	if y.Kind != YMap {
		return nil, errors.New("`fix` must be a replacement string or a mapping")
	}
	for i, k := range y.Keys {
		v := y.Values[i]
		switch key := yamlKey(k); key {
		case "replace":
			f.replace, err = template(v, key)
			f.hasReplace = true
		case "insertBefore":
			f.before, err = template(v, key)
			f.hasBefore = true
		case "insertAfter":
			f.after, err = template(v, key)
			f.hasAfter = true
		case "delete":
			if v.Kind != YBool || !v.Bool {
				return nil, errors.New("`fix.delete` must be `true`")
			}
			f.deleteNode = true
		case "addImport":
			if f.imports, err = yamlStringList(v, "fix.addImport"); err != nil {
				return nil, err
			}
			for _, fq := range f.imports {
				if !validImportName(fq) {
					return nil, fmt.Errorf("`fix.addImport`: `%s` is not a fully qualified name", fq)
				}
			}
		default:
			return nil, fmt.Errorf("unknown key `fix.%s` (expected `replace`, `delete`, `insertBefore`, `insertAfter`, `addImport`)", key)
		}
		if err != nil {
			return nil, err
		}
	}
	switch {
	case f.hasReplace && f.deleteNode:
		return nil, errors.New("`fix` cannot both `replace` and `delete` the matched node")
	case (f.hasReplace || f.deleteNode) && (f.hasBefore || f.hasAfter):
		return nil, errors.New("`fix.insertBefore`/`insertAfter` cannot be combined with `replace` or `delete` (write the inserted text into `replace`)")
	case !f.hasReplace && !f.deleteNode && !f.hasBefore && !f.hasAfter && len(f.imports) == 0:
		return nil, errors.New("`fix` needs `replace`, `delete`, `insertBefore`, `insertAfter` or `addImport`")
	}
	return f, nil
}

// edits are the edits of the fix for a match of n.
func (f *patternFix) edits(t *Tree, n NodeID, env *patternEnv) []Edit {
	start, end := t.Start(n), t.End(n)
	var out []Edit
	switch {
	case f.deleteNode:
		start, end = wholeLine(t.Text(), start, end)
		out = append(out, Edit{Start: start, End: end})
	case f.hasReplace:
		out = append(out, Edit{Start: start, End: end, Replacement: f.replace.render(t, env)})
	}
	if f.hasBefore {
		out = append(out, Edit{Start: start, End: start, Replacement: f.before.render(t, env)})
	}
	if f.hasAfter {
		out = append(out, Edit{Start: end, End: end, Replacement: f.after.render(t, env)})
	}
	return out
}

// wholeLine widens [start, end) to its lines, line break included, when nothing but blanks
// shares them (a deleted statement leaves no empty line behind).
func wholeLine(text []byte, start, end uint32) (uint32, uint32) {
	s := start
	for s > 0 && (text[s-1] == ' ' || text[s-1] == '\t') {
		s--
	}
	e := end
	for int(e) < len(text) && (text[e] == ' ' || text[e] == '\t') {
		e++
	}
	if (s > 0 && text[s-1] != '\n') || (int(e) < len(text) && text[e] != '\n') {
		return start, end
	}
	if int(e) < len(text) {
		return s, e + 1
	}
	if s > 0 {
		return s - 1, e
	}
	return s, e
}

// boundMetavars are the metavariables every match of m binds: those of its patterns, the
// metavariables of `call.arguments` matchers, all of an `all`, the common ones of the `any`
// alternatives; `not`, `inside`, `has` and `where` bind nothing outside.
func (m *customMatcher) boundMetavars() map[string]bool {
	out := map[string]bool{}
	switch m.kind {
	case mPattern:
		p := m.pattern
		for n := NodeID(0); int(n) < p.tree.Len(); n++ {
			if name, _, ok := p.wildcard(n); ok && name != "_" {
				out[name] = true
			}
		}
	case mCall:
		for _, a := range m.call.argMatchers {
			for k := range a.boundMetavars() {
				out[k] = true
			}
		}
	case mAll:
		for _, s := range m.subs {
			for k := range s.boundMetavars() {
				out[k] = true
			}
		}
	case mAny:
		for i, s := range m.subs {
			b := s.boundMetavars()
			if i == 0 {
				out = b
				continue
			}
			for k := range out {
				if !b[k] {
					delete(out, k)
				}
			}
		}
	}
	return out
}
