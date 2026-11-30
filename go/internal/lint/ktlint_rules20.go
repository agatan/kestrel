package lint

// ktlint rule AnnotationOnSeparateLine (see ktlint_rules1.go for the license).

import (
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	register("AnnotationOnSeparateLine", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &annotationOnSeparateLine{style: ktCodeStyle(cfg), ic: indentConfigFrom(cfg)}
		return ruleFunc(r.check), nil
	})
}

type annotationOnSeparateLine struct {
	style codeStyle
	ic    *indentConfig
}

// annotationWithArgumentsToWrap: the wrapper sets ANNOTATIONS_WITH_PARAMETERS_NOT_TO_BE_WRAPPED
// to "" ({""} for ktlint's parser), so an entry with a value argument list is wrapped.
func annotationWithArgumentsToWrap(t *Tree, n NodeID) bool {
	if t.Kind(n) != ANNOTATION_ENTRY {
		return false
	}
	_, ok := t.FindChild(n, VALUE_ARGUMENT_LIST)
	return ok
}

// prevSiblingsClosestFirst is siblings(forward = false).
func prevSiblingsClosestFirst(t *Tree, n NodeID) []NodeID {
	p, ok := t.ParentOK(n)
	if !ok {
		return nil
	}
	var v []NodeID
	for c := range children(t, p) {
		if c == n {
			break
		}
		v = append(v, c)
	}
	for i, j := 0, len(v)-1; i < j; i, j = i+1, j-1 {
		v[i], v[j] = v[j], v[i]
	}
	return v
}

func precededByAnnotationEntryOnSameLine(t *Tree, n NodeID) bool {
	for _, s := range prevSiblingsClosestFirst(t, n) {
		if t.IsWhiteSpaceWithNewline(s) {
			return false
		}
		if t.Kind(s) == ANNOTATION_ENTRY {
			return true
		}
	}
	return false
}

func precededByAnnotationEntryWithoutParametersOnSameLine(t *Tree, n NodeID) bool {
	for _, s := range prevSiblingsClosestFirst(t, n) {
		if t.IsWhiteSpaceWithNewline(s) || annotationWithArgumentsToWrap(t, s) {
			return false
		}
		if t.Kind(s) == ANNOTATION_ENTRY {
			return true
		}
	}
	return false
}

func precededByAnnotationOnAnotherLine(t *Tree, n NodeID) bool {
	first, hasFirst := NodeID(0), false
	if p, ok := t.ParentOK(n); ok {
		first, hasFirst = t.FindChild(p, ANNOTATION_ENTRY)
	}
	for _, s := range prevSiblingsClosestFirst(t, n) {
		if hasFirst && s == first {
			return false
		}
		if t.IsWhiteSpaceWithNewline(s) {
			return true
		}
	}
	return false
}

func isLastAnnotationEntry(t *Tree, n NodeID) bool {
	p, ok := t.ParentOK(n)
	if !ok {
		return false
	}
	l, ok := lastChildOfKind(t, p, ANNOTATION_ENTRY)
	return ok && l == n
}

func annotationNewlineWithIndent(t *Tree, root NodeID) string {
	before := ""
	if p, ok := t.ParentOK(root); ok {
		if s, ok := t.PrevSibling(p); ok {
			before = t.Str(s)
		}
	}
	return "\n" + before[strings.LastIndexByte(before, '\n')+1:]
}

func (r *annotationOnSeparateLine) check(ctx *FileContext) {
	t := ctx.Tree
	for _, n := range ctx.Nodes(FILE_ANNOTATION_LIST) {
		r.visitAnnotationList(ctx, n)
		if cl, ok := t.KtNextCodeLeaf(t.LastLeaf(n)); ok {
			if w, ok := t.KtPrevLeafMatching(cl, t.IsWhiteSpace); !ok || t.Str(w) != "\n\n" {
				ctx.emitFix(n, t.Start(cl), "File annotations should be separated from file contents with a blank line", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, cl, "\n\n")}
				})
			}
		}
	}
	for _, k := range []Kind{ANNOTATED_EXPRESSION, MODIFIER_LIST} {
		for _, n := range ctx.Nodes(k) {
			r.visitAnnotationList(ctx, n)
		}
	}
	for _, n := range ctx.Nodes(ANNOTATION) {
		annotationVisitAnnotation(ctx, n)
	}
	for _, n := range ctx.Nodes(ANNOTATION_ENTRY) {
		if precededByAnnotationEntryOnSameLine(t, n) && precededByAnnotationOnAnotherLine(t, n) {
			ctx.emitFix(n, t.Start(n), "All annotations should either be on a single line or all annotations should be on a separate line", func() []Edit {
				p, ok := t.ParentOK(n)
				if !ok {
					return nil
				}
				return []Edit{upsertWhitespaceBefore(t, t.FirstLeaf(n), annotationNewlineWithIndent(t, p))}
			})
		}
	}
	for _, n := range ctx.Nodes(TYPE_ARGUMENT_LIST) {
		wrap := false
		for _, p := range childrenOfKind(t, n, TYPE_PROJECTION) {
			if tr, ok := t.FindChild(p, TYPE_REFERENCE); ok {
				if m, ok := t.FindChild(tr, MODIFIER_LIST); ok && r.shouldWrap(t, m) {
					wrap = true
					break
				}
			}
		}
		if wrap {
			r.wrapTypeArgumentList(ctx, n)
		}
	}
}

func annotationVisitAnnotation(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	followed, sameLineAsNext, passedEntry := false, true, false
	for s, ok := t.NextSibling(n); ok; s, ok = t.NextSibling(s) {
		if t.Kind(s) == ANNOTATION_ENTRY {
			followed, passedEntry = true, true
		}
		if !passedEntry && t.IsWhiteSpaceWithNewline(s) {
			sameLineAsNext = false
		}
	}
	preceded, sameLineAsPrev, passedEntry := false, true, false
	for _, s := range prevSiblingsClosestFirst(t, n) {
		if t.Kind(s) == ANNOTATION_ENTRY {
			preceded, passedEntry = true, true
		}
		if !passedEntry && t.IsWhiteSpaceWithNewline(s) {
			sameLineAsPrev = false
		}
	}
	if (followed && sameLineAsNext) || (preceded && sameLineAsPrev) {
		ctx.emitFix(n, t.Start(n), "@[...] style annotations should be on a separate line from other annotations.", func() []Edit {
			p, ok := t.ParentOK(n)
			if !ok {
				return nil
			}
			indent := annotationNewlineWithIndent(t, p)
			if followed {
				return []Edit{upsertWhitespaceAfter(t, n, indent)}
			}
			return []Edit{upsertWhitespaceBefore(t, n, indent)}
		})
	}
}

func (r *annotationOnSeparateLine) annotationBeforeConstructor(t *Tree, n NodeID) bool {
	if r.style != styleKtlintOfficial {
		return false
	}
	if _, ok := t.FindChild(n, ANNOTATION_ENTRY); !ok {
		return false
	}
	s, ok := t.NextCodeSibling(n)
	return ok && t.Kind(s) == CONSTRUCTOR_KEYWORD
}

func (r *annotationOnSeparateLine) shouldWrap(t *Tree, n NodeID) bool {
	gpParam := func(c NodeID) bool {
		p, ok := t.ParentOK(c)
		if !ok {
			return false
		}
		gp, ok := t.ParentOK(p)
		return ok && (t.Kind(gp) == VALUE_PARAMETER || t.Kind(gp) == VALUE_ARGUMENT)
	}
	for c := range children(t, n) {
		if annotationWithArgumentsToWrap(t, c) && !gpParam(c) {
			if tg, ok := t.FindChild(c, ANNOTATION_TARGET); !ok || t.Str(tg) != "receiver" {
				return true
			}
		}
	}
	for c := range children(t, n) {
		if parentKind(t, c) != ANNOTATION && !gpParam(c) && precededByAnnotationEntryOnSameLine(t, c) && isLastAnnotationEntry(t, c) {
			return true
		}
	}
	return r.annotationBeforeConstructor(t, n)
}

func (r *annotationOnSeparateLine) visitAnnotationList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	if !r.shouldWrap(t, n) {
		return
	}
	var expected string
	switch {
	case t.Kind(n) == ANNOTATED_EXPRESSION:
		expected = r.ic.siblingIndentOf(t, n)
	case r.annotationBeforeConstructor(t, n):
		p, ok := t.ParentOK(n)
		if !ok {
			return
		}
		if _, ok := t.ParentOK(p); !ok {
			return
		}
		expected = r.ic.siblingIndentOf(t, p)
	default:
		expected = r.ic.parentIndentOf(t, n)
	}
	index := 0
	for e := range children(t, n) {
		if t.Kind(e) != ANNOTATION_ENTRY {
			continue
		}
		if !annotationWithArgumentsToWrap(t, e) && precededByAnnotationEntryWithoutParametersOnSameLine(t, e) {
			continue
		}
		i := index
		index++
		prev, ok := t.KtPrevLeaf(e)
		if !ok {
			continue
		}
		if i == 0 && r.style == styleKtlintOfficial && annotationOnSameLineAsClosingParenOfClassParams(t, prev) {
			continue
		}
		if t.IsWhiteSpaceWithNewline(prev) {
			continue
		}
		ctx.emitFix(n, t.Start(prev), "Expected newline before annotation", func() []Edit {
			s := t.Str(prev)
			keep := ""
			if i := strings.LastIndexByte(s, '\n'); i >= 0 {
				keep = s[:i]
			}
			return []Edit{upsertWhitespaceBefore(t, prev, keep+expected)}
		})
	}
	if last, ok := lastChildOfKind(t, n, ANNOTATION_ENTRY); ok {
		if l, ok := t.KtNextCodeLeaf(t.LastLeaf(last)); ok {
			if prev, ok := t.KtPrevLeaf(l); ok && !t.IsWhiteSpaceWithNewline(prev) {
				ctx.emitFix(n, t.Start(prev), "Expected newline after last annotation", func() []Edit {
					return []Edit{upsertWhitespaceAfter(t, prev, expected)}
				})
			}
		}
	}
	if t.Kind(n) == ANNOTATED_EXPRESSION {
		if s, ok := t.NextCodeSibling(n); ok && t.Kind(s) == OPERATION_REFERENCE {
			return
		}
		if l, ok := t.KtNextCodeLeaf(t.LastLeaf(n)); ok {
			if leaf, ok := t.KtPrevLeaf(l); ok && !t.IsWhiteSpaceWithNewline(leaf) {
				ctx.emitFix(n, t.Start(leaf), "Expected newline", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, leaf, t.KtIndent(n))}
				})
			}
		}
	}
}

func annotationOnSameLineAsClosingParenOfClassParams(t *Tree, leaf NodeID) bool {
	if parentKind(t, leaf) != CLASS {
		return false
	}
	s, ok := t.PrevCodeSibling(leaf)
	if !ok || t.Kind(s) != COLON {
		return false
	}
	l, ok := t.KtPrevCodeLeaf(s)
	if !ok || t.Kind(l) != RPAR {
		return false
	}
	w, ok := t.KtPrevLeaf(l)
	return ok && t.IsWhiteSpaceWithNewline(w)
}

func (r *annotationOnSeparateLine) wrapTypeArgumentList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	check := func(x NodeID, offset uint32) {
		if p, ok := t.KtPrevLeaf(x); !ok || !t.IsWhiteSpace(p) || t.IsWhiteSpaceWithoutNewline(p) {
			ctx.emitFix(n, offset, "Expected newline", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, x, r.ic.childIndentOf(t, n))}
			})
		}
	}
	for _, p := range childrenOfKind(t, n, TYPE_PROJECTION) {
		check(p, t.Start(p)-1)
	}
	if gt, ok := t.FindChild(n, GT); ok {
		check(gt, t.Start(gt))
	}
}
