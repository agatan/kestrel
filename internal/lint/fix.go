package lint

// Autocorrection of custom rules (kestrel-rules.yml `fix:`, script `ctx.report(node, message,
// fix)`). A custom fix is a set of text edits plus imports to add; it goes through the same
// pipeline as the fixes of built-in rules (Finding.Edits, ApplyEdits), marked atomic: its edits
// apply all together or not at all.

import (
	"bytes"
	"errors"
	"fmt"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	. "github.com/agatan/kestrel/internal/syntax"
)

// validateFixEdits checks the edits of one fix against the file text: offsets within the text
// and on UTF-8 character boundaries, start <= end, no two edits overlapping. It returns the
// edits sorted by offset (stable: insertions at one offset keep their order).
func validateFixEdits(text []byte, edits []Edit) ([]Edit, error) {
	n := uint32(len(text))
	for _, e := range edits {
		switch {
		case e.Start > e.End:
			return nil, fmt.Errorf("invalid fix range [%d, %d]: start is after end", e.Start, e.End)
		case e.End > n:
			return nil, fmt.Errorf("invalid fix range [%d, %d]: the file has %d bytes", e.Start, e.End, n)
		case !charBoundary(text, e.Start) || !charBoundary(text, e.End):
			return nil, fmt.Errorf("invalid fix range [%d, %d]: not on a character boundary", e.Start, e.End)
		}
	}
	sorted := slices.Clone(edits)
	slices.SortStableFunc(sorted, func(a, b Edit) int {
		if a.Start != b.Start {
			return int(a.Start) - int(b.Start)
		}
		return int(a.End) - int(b.End)
	})
	for i := 1; i < len(sorted); i++ {
		if a, b := sorted[i-1], sorted[i]; b.Start < a.End {
			return nil, fmt.Errorf("the edits [%d, %d] and [%d, %d] of one fix overlap", a.Start, a.End, b.Start, b.End)
		}
	}
	return sorted, nil
}

func charBoundary(text []byte, off uint32) bool {
	return int(off) == len(text) || utf8.RuneStart(text[off])
}

// validImportName: a dotted name of plain Kotlin identifiers (`java.time.Clock`).
func validImportName(fq string) bool {
	segments := strings.Split(fq, ".")
	if len(segments) < 2 {
		return false
	}
	for _, s := range segments {
		if s == "" {
			return false
		}
		for i, r := range s {
			if !(r == '_' || unicode.IsLetter(r) || (i > 0 && unicode.IsDigit(r))) {
				return false
			}
		}
	}
	return true
}

type importState uint8

const (
	importMissing importState = iota
	importPresent
	// importConflict: another declaration with the same simple name is imported explicitly.
	importConflict
)

// defaultImports are the packages Kotlin/JVM imports into every file.
var defaultImports = []string{"kotlin", "kotlin.annotation", "kotlin.collections", "kotlin.comparisons", "kotlin.io",
	"kotlin.ranges", "kotlin.sequences", "kotlin.text", "kotlin.jvm", "java.lang"}

// importOf is whether fq is visible in the file by its simple name: imported explicitly or by a
// star import of its package, declared in the file's package, or in a default import.
func importOf(t *Tree, fq string) importState {
	dot := strings.LastIndexByte(fq, '.')
	pkg, simple := fq[:dot], fq[dot+1:]
	state := importMissing
	if packageName(t) == pkg || slices.Contains(defaultImports, pkg) {
		state = importPresent
	}
	for _, d := range importDirectives(t) {
		p, ok := ktImportPath(t, d)
		if !ok {
			continue
		}
		switch {
		case p.isAllUnder:
			if p.pathStr == pkg+".*" {
				state = importPresent
			}
		case p.pathStr == fq && (!p.hasAlias || p.alias == simple):
			return importPresent
		case p.hasAlias && p.alias == simple, !p.hasAlias && strings.HasSuffix(p.pathStr, "."+simple):
			return importConflict
		}
	}
	return state
}

func importDirectives(t *Tree) []NodeID {
	list := child(t, RootNode, IMPORT_LIST)
	if list == none {
		return nil
	}
	return childrenOfKind(t, list, IMPORT_DIRECTIVE)
}

// importEdits are the edits adding `import fq` for each of fqs (sorted) to the file, one edit
// per import: equal in the fixes of every finding that adds the import, it is made once
// (selectEdits).
//
// With imports, each goes before the first import whose path sorts after it, else after the last
// import (before it when removed is that import's removal). Without imports they go after the
// package directive or the file annotations, else at the start of the file; there the blank line
// between the imports and the code is an edit of its own (made once too), so the imports several
// fixes add form one block. compact false puts that blank line into the import edit at the start
// of the file (when the separate edit overlaps an edit of the fix).
func importEdits(t *Tree, fqs []string, removed []NodeID, compact bool) []Edit {
	fqs = slices.Sorted(slices.Values(fqs))
	text := t.Text()
	var out []Edit
	if ds := importDirectives(t); len(ds) > 0 {
		last := ds[len(ds)-1]
		for _, fq := range fqs {
			at, line := t.End(last), "\nimport "+fq
			if slices.Contains(removed, last) {
				at, line = t.Start(last), "import "+fq+"\n"
			}
			for _, d := range ds {
				if p, ok := ktImportPath(t, d); ok && p.pathStr > fq {
					at, line = t.Start(d), "import "+fq+"\n"
					break
				}
			}
			out = append(out, Edit{Start: at, End: at, Replacement: line})
		}
		return out
	}
	for _, k := range []Kind{PACKAGE_DIRECTIVE, FILE_ANNOTATION_LIST} {
		if n := child(t, RootNode, k); n != none && t.Start(n) < t.End(n) {
			end := t.End(n)
			out = append(out, Edit{Start: end, End: end, Replacement: "\n"})
			for _, fq := range fqs {
				out = append(out, Edit{Start: end, End: end, Replacement: "\nimport " + fq})
			}
			return out
		}
	}
	start := uint32(0)
	if list := child(t, RootNode, IMPORT_LIST); list != none {
		start = t.Start(list)
	}
	if !compact {
		return []Edit{{Start: start, End: start, Replacement: "import " + strings.Join(fqs, "\nimport ") + "\n\n"}}
	}
	for _, fq := range fqs {
		out = append(out, Edit{Start: start, End: start, Replacement: "import " + fq + "\n"})
	}
	if int(start) < len(text) {
		// The separator replaces the first character after the imports by a line break and itself.
		_, size := utf8.DecodeRune(text[start:])
		next := string(text[start : start+uint32(size)])
		out = append(out, Edit{Start: start, End: start + uint32(size), Replacement: "\n" + next})
	}
	return out
}

// customFix is the fix of a custom rule finding: text edits plus imports to add and imports to
// remove when the fixed file no longer uses them.
type customFix struct {
	edits                      []Edit
	addImports, removeIfUnused []string
}

func isIdentByte(c byte) bool {
	return c == '_' || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c >= 0x80
}

// containsWord: name occurs in s as a whole identifier.
func containsWord(s, name string) bool {
	for i := 0; ; {
		k := strings.Index(s[i:], name)
		if k < 0 {
			return false
		}
		k += i
		end := k + len(name)
		if (k == 0 || !isIdentByte(s[k-1])) && (end == len(s) || !isIdentByte(s[end])) {
			return true
		}
		i = k + 1
	}
}

// conventionNames are the names Kotlin calls without the name being written (operators,
// delegates, destructuring, for loops, invoke): their imports are never removed.
var conventionNames = []string{"getValue", "setValue", "provideDelegate", "invoke", "iterator", "next", "hasNext",
	"plus", "minus", "times", "div", "rem", "mod", "rangeTo", "rangeUntil", "contains", "get", "set", "compareTo",
	"equals", "inc", "dec", "unaryPlus", "unaryMinus", "not", "plusAssign", "minusAssign", "timesAssign",
	"divAssign", "remAssign", "modAssign"}

func isConventionName(name string) bool {
	if n, ok := strings.CutPrefix(name, "component"); ok && n != "" && strings.Trim(n, "0123456789") == "" {
		return true
	}
	return slices.Contains(conventionNames, name)
}

// unusedImport is the directive `import fq` (exact, without alias) when the file after edits
// no longer mentions its simple name: not in the text outside the directive and the edited
// spans (code, strings, comments and KDoc all count), and not in a replacement text. Imports of
// convention names (isConventionName) are always in use.
func unusedImport(t *Tree, fq string, edits []Edit) (NodeID, bool) {
	simple := fq[strings.LastIndexByte(fq, '.')+1:]
	if isConventionName(simple) {
		return none, false
	}
	for _, d := range importDirectives(t) {
		p, ok := ktImportPath(t, d)
		if !ok || p.isAllUnder || p.hasAlias || p.pathStr != fq {
			continue
		}
		spans := []Edit{{Start: t.Start(d), End: t.End(d)}}
		for _, e := range edits {
			if containsWord(e.Replacement, simple) {
				return none, false
			}
			spans = append(spans, e)
		}
		slices.SortFunc(spans, func(a, b Edit) int { return int(a.Start) - int(b.Start) })
		text := t.Text()
		pos := uint32(0)
		for _, sp := range spans {
			if sp.Start > pos && containsWord(string(text[pos:sp.Start]), simple) {
				return none, false
			}
			pos = max(pos, sp.End)
		}
		if containsWord(string(text[pos:]), simple) {
			return none, false
		}
		return d, true
	}
	return none, false
}

// reportCustomFix reports a finding of a custom rule on element with its fix (edits validated
// with validateFixEdits, import names with validImportName). The fix is dropped, and the
// finding reported as not correctable, when it changes nothing, when an import would clash
// with an import of another declaration with the same simple name, or when an import edit
// overlaps an edit of the fix.
func (c *FileContext) reportCustomFix(element NodeID, message string, fix customFix) {
	t := c.Tree
	text := t.Text()
	var edits []Edit
	for _, e := range fix.edits {
		if string(text[e.Start:e.End]) != e.Replacement {
			edits = append(edits, e)
		}
	}
	var missing []string
	for i, fq := range fix.addImports {
		if slices.Contains(fix.addImports[:i], fq) {
			continue
		}
		switch importOf(t, fq) {
		case importConflict:
			c.Report(element, message)
			return
		case importMissing:
			missing = append(missing, fq)
		}
	}
	var removed []NodeID
	var removedNames []string
	all := slices.Clone(edits)
	for i, fq := range fix.removeIfUnused {
		if slices.Contains(fix.removeIfUnused[:i], fq) || slices.Contains(fix.addImports, fq) {
			continue
		}
		if d, ok := unusedImport(t, fq, edits); ok {
			removed, removedNames = append(removed, d), append(removedNames, fq)
			// The import's line with its line break; at the end of the file without one, only
			// the line (not the line break before it, which the removal of an import on the
			// line before takes).
			start, end := wholeLine(text, t.Start(d), t.End(d))
			if int(t.End(d)) == len(text) || strings.TrimSpace(string(text[t.End(d):])) == "" && bytes.IndexByte(text[t.End(d):], '\n') < 0 {
				start, end = t.Start(d), uint32(len(text))
			}
			// Between a blank line (or the start of the file) and a blank line, the import's
			// blank line goes too, unless imports are added in its place.
			afterBlank := start == 0 || (start >= 2 && text[start-1] == '\n' && text[start-2] == '\n')
			if afterBlank && len(missing) == 0 && int(end) < len(text) && text[end] == '\n' && end > 0 && text[end-1] == '\n' {
				end++
			}
			all = append(all, Edit{Start: start, End: end})
		}
	}
	var err error
	for _, compact := range []bool{true, false} {
		withImports := all
		if len(missing) > 0 {
			withImports = append(slices.Clone(all), importEdits(t, missing, removed, compact)...)
		}
		if len(withImports) == 0 {
			c.Report(element, message)
			return
		}
		var valid []Edit
		if valid, err = validateFixEdits(text, withImports); err == nil {
			c.ReportWithFix(element, t.Start(element), t.End(element), message, valid)
			f := &c.findings[len(c.findings)-1]
			f.Atomic, f.AddsImports, f.RemovesImports = true, missing, removedNames
			return
		}
	}
	c.Report(element, message)
}

// argumentCall is the call n stands for: a CALL_EXPRESSION, or the call selected by a qualified
// expression (`a.f(x)`).
func argumentCall(t *Tree, n NodeID) (NodeID, error) {
	if k := t.Kind(n); k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION {
		n = selectorExpression(t, n)
	}
	if n == none || t.Kind(n) != CALL_EXPRESSION {
		return none, errors.New("expected a call")
	}
	return n, nil
}

// lineIndent is the leading blanks of the line containing off.
func lineIndent(text []byte, off uint32) string {
	start := bytes.LastIndexByte(text[:off], '\n') + 1
	end := start
	for end < len(text) && (text[end] == ' ' || text[end] == '\t') {
		end++
	}
	return string(text[start:end])
}

// listEdit is the edit replacing the whole argument list with inner applied to it: every
// argument edit of a call replaces the same span, so two of them in one fix overlap (an error)
// instead of making broken syntax such as `f(, x)`.
func listEdit(t *Tree, list NodeID, inner ...Edit) Edit {
	src := t.Text()
	start, end := t.Start(list), t.End(list)
	var b strings.Builder
	pos := start
	for _, e := range inner {
		b.Write(src[pos:e.Start])
		b.WriteString(e.Replacement)
		pos = e.End
	}
	b.Write(src[pos:end])
	return Edit{Start: start, End: end, Replacement: b.String()}
}

// lineEnd is the end of the line from off (before its line break) when the rest of the line is
// blank or an end-of-line comment, so that text inserted there leaves the comment where it is;
// otherwise off.
func lineEnd(text []byte, off, limit uint32) uint32 {
	nl := bytes.IndexByte(text[off:limit], '\n')
	if nl < 0 {
		return off
	}
	rest := strings.TrimSpace(string(text[off : off+uint32(nl)]))
	if rest == "" || strings.HasPrefix(rest, "//") {
		return off + uint32(nl)
	}
	return off
}

// addArgumentEdit adds the argument text at the end of the call's parenthesized arguments:
// `f()` -> `f(x)`, `f(a)` -> `f(a, x)`, `f(a,)` -> `f(a, x,)`, one per line when the arguments
// are (after an end-of-line comment of the last one), `f { }` -> `f(x) { }`. The edit replaces
// the argument list (listEdit).
func addArgumentEdit(t *Tree, n NodeID, text string) (Edit, error) {
	call, err := argumentCall(t, n)
	if err != nil {
		return Edit{}, err
	}
	list := valueArgumentList(t, call)
	if list == none {
		before := calleeExpression(t, call)
		if ta := child(t, call, TYPE_ARGUMENT_LIST); ta != none {
			before = ta
		}
		if before == none {
			return Edit{}, errors.New("the call has no callee")
		}
		at := t.End(before)
		return Edit{Start: at, End: at, Replacement: "(" + text + ")"}, nil
	}
	rpar := child(t, list, RPAR)
	if rpar == none {
		return Edit{}, errors.New("the argument list is not closed")
	}
	args := childrenOfKind(t, list, VALUE_ARGUMENT)
	if len(args) == 0 {
		at := t.Start(rpar)
		return listEdit(t, list, Edit{Start: at, End: at, Replacement: text}), nil
	}
	src := t.Text()
	last := args[len(args)-1]
	multiline := bytes.IndexByte(src[t.End(last):t.Start(rpar)], '\n') >= 0
	indent := lineIndent(src, t.Start(last))
	for c := range children(t, list) {
		if c > last && t.Kind(c) == COMMA {
			at := t.End(c)
			if multiline {
				at = lineEnd(src, at, t.Start(rpar))
				return listEdit(t, list, Edit{Start: at, End: at, Replacement: "\n" + indent + text + ","}), nil
			}
			return listEdit(t, list, Edit{Start: at, End: at, Replacement: " " + text + ","}), nil
		}
	}
	at := t.End(last)
	if multiline {
		if eol := lineEnd(src, at, t.Start(rpar)); eol != at {
			return listEdit(t, list, Edit{Start: at, End: at, Replacement: ","}, Edit{Start: eol, End: eol, Replacement: "\n" + indent + text}), nil
		}
		return listEdit(t, list, Edit{Start: at, End: at, Replacement: ",\n" + indent + text}), nil
	}
	return listEdit(t, list, Edit{Start: at, End: at, Replacement: ", " + text}), nil
}

// removeArgumentEdit removes the call's parenthesized argument named name (index < 0) or at
// index, with its separator: the only argument leaves `()`, another one takes the comma after
// it (the comma before it when it is the last). The edit replaces the argument list (listEdit).
func removeArgumentEdit(t *Tree, n NodeID, name string, index int) (Edit, error) {
	call, err := argumentCall(t, n)
	if err != nil {
		return Edit{}, err
	}
	list := valueArgumentList(t, call)
	lpar, rpar := child(t, list, LPAR), child(t, list, RPAR)
	if list == none || lpar == none || rpar == none {
		return Edit{}, errors.New("the call has no arguments in parentheses")
	}
	args := childrenOfKind(t, list, VALUE_ARGUMENT)
	k := -1
	if index >= 0 {
		if index < len(args) {
			k = index
		}
	} else {
		for i, a := range args {
			if got, ok := argumentName(t, a); ok && got == name {
				k = i
			}
		}
	}
	switch {
	case k < 0 && index >= 0:
		return Edit{}, fmt.Errorf("no argument at index %d (the call has %d in parentheses)", index, len(args))
	case k < 0:
		return Edit{}, fmt.Errorf("no argument named `%s`", name)
	case len(args) == 1:
		return listEdit(t, list, Edit{Start: t.End(lpar), End: t.Start(rpar)}), nil
	case k < len(args)-1:
		return listEdit(t, list, Edit{Start: t.Start(args[k]), End: t.Start(args[k+1])}), nil
	}
	return listEdit(t, list, Edit{Start: t.End(args[k-1]), End: t.End(args[k])}), nil
}
