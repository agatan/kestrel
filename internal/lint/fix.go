package lint

// Autocorrection of custom rules (ktrs-rules.yml `fix:`, script `ctx.report(node, message,
// fix)`). A custom fix is a set of text edits plus imports to add; it goes through the same
// pipeline as the fixes of built-in rules (Finding.Edits, ApplyEdits), marked atomic: its edits
// apply all together or not at all.

import (
	"fmt"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	. "github.com/agatan/ktrs/internal/syntax"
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

// importOf is whether fq is visible in the file by its simple name: imported explicitly or by a
// star import of its package, or declared in the file's package.
func importOf(t *Tree, fq string) importState {
	dot := strings.LastIndexByte(fq, '.')
	pkg, simple := fq[:dot], fq[dot+1:]
	state := importMissing
	if packageName(t) == pkg {
		state = importPresent
	}
	list := child(t, RootNode, IMPORT_LIST)
	if list == none {
		return state
	}
	for _, d := range childrenOfKind(t, list, IMPORT_DIRECTIVE) {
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

// importEdits are the edits adding `import fq` for each of fqs to the file: after the last
// import, else after the package directive or the file annotations, else at the start of the
// file. After the package directive, the blank line before the imports is an edit of its own:
// equal in the fixes of every finding, it is inserted once (selectEdits), so the imports that
// several fixes add form one block.
func importEdits(t *Tree, fqs []string) []Edit {
	lines := "import " + strings.Join(fqs, "\nimport ")
	if list := child(t, RootNode, IMPORT_LIST); list != none {
		if ds := childrenOfKind(t, list, IMPORT_DIRECTIVE); len(ds) > 0 {
			end := t.End(ds[len(ds)-1])
			return []Edit{{Start: end, End: end, Replacement: "\n" + lines}}
		}
	}
	for _, k := range []Kind{PACKAGE_DIRECTIVE, FILE_ANNOTATION_LIST} {
		if n := child(t, RootNode, k); n != none && t.Start(n) < t.End(n) {
			end := t.End(n)
			return []Edit{{Start: end, End: end, Replacement: "\n"}, {Start: end, End: end, Replacement: "\n" + lines}}
		}
	}
	start := uint32(0)
	if list := child(t, RootNode, IMPORT_LIST); list != none {
		start = t.Start(list)
	}
	return []Edit{{Start: start, End: start, Replacement: lines + "\n\n"}}
}

// reportCustomFix reports a finding of a custom rule on element with its fix: edits (validated
// with validateFixEdits) and the imports to add (validImportName). The fix is dropped, and the
// finding reported as not correctable, when it changes nothing, when an import would clash
// with an import of another declaration with the same simple name, or when an added import
// overlaps an edit.
func (c *FileContext) reportCustomFix(element NodeID, message string, edits []Edit, imports []string) {
	t := c.Tree
	text := t.Text()
	var all []Edit
	for _, e := range edits {
		if string(text[e.Start:e.End]) != e.Replacement {
			all = append(all, e)
		}
	}
	var missing []string
	for i, fq := range imports {
		if slices.Contains(imports[:i], fq) {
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
	if len(missing) > 0 {
		all = append(all, importEdits(t, missing)...)
	}
	if len(all) == 0 {
		c.Report(element, message)
		return
	}
	all, err := validateFixEdits(text, all)
	if err != nil {
		c.Report(element, message)
		return
	}
	c.ReportWithFix(element, t.Start(element), t.End(element), message, all)
	c.findings[len(c.findings)-1].Atomic = true
}
