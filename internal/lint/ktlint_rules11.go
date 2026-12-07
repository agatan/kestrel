package lint

// ktlint rules: AnnotationSpacing, ChainWrapping, IfElseWrapping (see ktlint_rules1.go for the license).

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	ktSimple("AnnotationSpacing", func(ctx *FileContext) {
		// ktlint also visits FILE_ANNOTATION_LIST, but never emits for it.
		for _, n := range ctx.Nodes(MODIFIER_LIST) {
			annotationSpacing(ctx, n)
		}
	})
	register("ChainWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			for _, k := range []Kind{DOT, SAFE_ACCESS, ELVIS} {
				for _, n := range ctx.Nodes(k) {
					chainWrappingNextLine(ctx, ic, n)
				}
			}
			for _, k := range []Kind{MUL, DIV, PERC, ANDAND, OROR, PLUS, MINUS} {
				for _, n := range ctx.Nodes(k) {
					chainWrappingSameLine(ctx, n, k)
				}
			}
		}), nil
	})
	register("IfElseWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(IF) {
				outer := n
				for a := range ancestors(t, n) {
					if k := t.Kind(a); k != IF && k != THEN && k != ELSE {
						break
					}
					outer = a
				}
				multiline := t.TextContains(outer, '\n')
				nested := false
				for _, k := range []Kind{THEN, ELSE} {
					if b, ok := t.FindChild(outer, k); ok {
						if c, ok := t.FirstChild(b); ok && t.Kind(c) == IF {
							nested = true
						}
					}
				}
				for _, k := range []Kind{THEN, ELSE_KEYWORD, ELSE} {
					e, ok := t.FindChild(n, k)
					if !ok {
						continue
					}
					if !multiline {
						if _, ok := t.FindChild(e, BLOCK); ok {
							name := "ELSE"
							if t.Kind(e) == THEN {
								name = "THEN"
							}
							ctx.emit(n, t.Start(e), "A single line if-statement should be kept simple. The '"+name+"' may not be wrapped in a block.")
						}
					}
					if multiline || nested {
						ifElseWrappingBranch(ctx, ic, n, e, multiline)
					}
				}
			}
			for _, k := range []Kind{EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT} {
				for _, c := range ctx.Nodes(k) {
					if parentKind(t, c) != IF {
						continue
					}
					if t.BetweenCodeSiblings(c, RPAR, THEN) || t.BetweenCodeSiblings(c, THEN, ELSE_KEYWORD) || t.BetweenCodeSiblings(c, ELSE_KEYWORD, ELSE) {
						ctx.emit(c, t.Start(c), "No comment expected at this location")
					}
				}
			}
		}), nil
	})
}

func annotationSpacing(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	count := 0
	var last NodeID
	for c := range children(t, n) {
		if t.Kind(c) == ANNOTATION_ENTRY {
			count++
			last = c
		}
	}
	if count == 0 {
		return
	}
	multipleNewlines := func(w NodeID) bool { return strings.Count(t.Str(w), "\n") > 1 }
	// The whitespace following the annotations, then the one following the modifier list.
	var after []NodeID
	for c := range children(t, n) {
		if t.Kind(c) == ANNOTATION_ENTRY {
			if s, ok := t.NextSibling(c); ok {
				after = append(after, s)
			}
		}
	}
	if s, ok := t.NextSibling(n); ok {
		after = append(after, s)
	}
	hasMultipleNewlines := false
	taken := 0
	for _, w := range after {
		if !t.IsWhiteSpace(w) {
			continue
		}
		if taken == count {
			break
		}
		taken++
		if multipleNewlines(w) {
			hasMultipleNewlines = true
			break
		}
	}
	occurrences := 0
	var next NodeID
	hasNext := false
	for s, ok := t.NextSibling(n); ok; s, ok = t.NextSibling(s) {
		if t.IsWhiteSpace(s) {
			str := t.Str(s)
			if strings.IndexByte(str, '\n') != strings.LastIndexByte(str, '\n') {
				occurrences++
			}
		} else if t.IsPartOfComment(s) && !isCommentOnSameLineAsPrevLeaf(t, s) {
			occurrences++
		}
		if !t.IsWhiteSpace(s) && t.TextLen(s) > 0 && !t.IsPartOf(s, FILE_ANNOTATION_LIST) && !isCommentOnSameLineAsPrevLeaf(t, s) {
			next, hasNext = s, occurrences > 0
			break
		}
	}
	const msg = "Annotations should occur immediately before the annotated construct"
	if hasNext && t.IsPartOfComment(next) {
		ctx.emitFix(n, t.End(n), msg, func() []Edit { return moveAnnotationsAfterComment(t, n, next) })
	}
	if hasMultipleNewlines {
		ctx.emitFix(n, t.End(n), msg, func() []Edit { return annotationRemoveLineBreaks(t, n, last) })
	}
}

func isCommentOnSameLineAsPrevLeaf(t *Tree, n NodeID) bool {
	if !t.IsPartOfComment(n) {
		return false
	}
	newline := false
	t.LeavesBefore(n, func(l NodeID) bool {
		if !t.IsWhiteSpace(l) {
			return false
		}
		if t.TextContains(l, '\n') {
			newline = true
			return false
		}
		return true
	})
	return !newline
}

func moveAnnotationsAfterComment(t *Tree, n, next NodeID) []Edit {
	var edits []Edit
	eol, hasEol := t.NextSiblingMatching(n, func(s NodeID) bool { return isCommentOnSameLineAsPrevLeaf(t, s) })
	if hasEol {
		if w, ok := t.PrevSiblingMatching(eol, t.IsWhiteSpace); ok {
			edits = append(edits, removeEdit(t, w))
		}
		if w, ok := t.NextSiblingMatching(eol, t.IsWhiteSpace); ok {
			edits = append(edits, removeEdit(t, w))
		}
		edits = append(edits, removeEdit(t, eol))
	} else if w, ok := t.NextSiblingMatching(n, t.IsWhiteSpace); ok {
		edits = append(edits, removeEdit(t, w))
	}
	edits = append(edits, removeEdit(t, n))
	var anchor uint32
	if a, ok := t.NextCodeSibling(next); ok {
		anchor = t.Start(a)
	} else if p, ok := t.ParentOK(next); ok {
		anchor = t.End(p)
	} else {
		return nil
	}
	inserted := t.Str(n)
	if hasEol {
		inserted += " " + t.Str(eol)
	}
	return append(edits, insertAt(anchor, inserted+"\n"))
}

// withoutExtraLineBreaks is rawReplaceExtraLineBreaks: keep the first line break only.
func withoutExtraLineBreaks(text string) string {
	i := strings.IndexByte(text, '\n')
	if i < 0 {
		return text
	}
	return text[:i+1] + strings.ReplaceAll(text[i+1:], "\n", "")
}

func annotationRemoveLineBreaks(t *Tree, n, last NodeID) []Edit {
	lastText := t.Str(last)
	var edits []Edit
	push := func(w NodeID) {
		for _, e := range edits {
			if e.Start == t.Start(w) {
				return
			}
		}
		edits = append(edits, replaceEdit(t, w, withoutExtraLineBreaks(t.Str(w))))
	}
	from := n
	for {
		nextLeaf, ok := t.KtNextLeaf(from)
		if t.IsWhiteSpace(from) && strings.Count(t.Str(from), "\n") > 1 {
			push(from)
		}
		if !ok || strings.HasSuffix(lastText, t.Str(nextLeaf)) {
			break
		}
		from = nextLeaf
	}
	if w, ok := t.NextSiblingMatching(n, t.IsWhiteSpaceWithNewline); ok {
		push(w)
	}
	return edits
}

// ktOperations is KtTokens.OPERATIONS.
var ktOperations = NewKindSet(AS_KEYWORD, AS_SAFE, IS_KEYWORD, IN_KEYWORD, DOT, PLUSPLUS, MINUSMINUS, EXCLEXCL, MUL, PLUS, MINUS, EXCL, DIV, PERC,
	LT, GT, LTEQ, GTEQ, EQEQEQ, EXCLEQEQEQ, EQEQ, EXCLEQ, ANDAND, OROR, SAFE_ACCESS, ERROR_SAFE_ACCESS, ELVIS, RANGE,
	RANGE_UNTIL, EQ, MULTEQ, DIVEQ, PERCEQ, PLUSEQ, MINUSEQ, NOT_IN, NOT_IS, IDENTIFIER)

func chainWrappingNextLine(ctx *FileContext, ic *indentConfig, n NodeID) {
	t := ctx.Tree
	l, ok := t.KtNextCodeLeaf(n)
	if !ok {
		return
	}
	nextLeaf, ok := t.KtPrevLeaf(l)
	if !ok || !t.IsWhiteSpaceWithNewline(nextLeaf) {
		return
	}
	if t.Kind(n) == ELVIS {
		if a, ok := firstLeafAfter(t, n); ok && (t.IsWhiteSpaceWithoutNewline(a) || t.IsPartOfComment(a)) {
			return
		}
	}
	text := t.Str(n)
	ctx.emitFix(n, t.Start(n), `Line must not end with "`+text+`"`, func() []Edit {
		if t.Kind(n) == ELVIS {
			return []Edit{upsertWhitespaceBefore(t, n, ic.childIndentOf(t, n)), upsertWhitespaceAfter(t, n, " ")}
		}
		return []Edit{removeEdit(t, n), insertAt(t.End(nextLeaf), text)}
	})
}

func chainWrappingSameLine(ctx *FileContext, n NodeID, k Kind) {
	t := ctx.Tree
	if k == MUL {
		if l, ok := t.KtPrevCodeLeaf(n); ok {
			if lk := t.Kind(l); lk == LPAR || lk == COMMA || lk == LBRACE || lk == ELSE_KEYWORD || ktOperations.Contains(lk) {
				return
			}
		}
	}
	if k == PLUS || k == MINUS {
		if p, ok := t.ParentOK(n); ok && parentKind(t, p) == PREFIX_EXPRESSION {
			return
		}
	}
	prev, ok := t.KtPrevLeaf(n)
	if !ok || !t.IsWhiteSpaceWithNewline(prev) {
		return
	}
	text := t.Str(n)
	ctx.emitFix(n, t.Start(n), `Line must not begin with "`+text+`"`, func() []Edit {
		var del NodeID
		hasDel := false
		if nl, ok := t.KtNextLeaf(n); ok {
			if t.IsWhiteSpaceWithNewline(nl) {
				del, hasDel = prev, true
			} else if t.IsWhiteSpaceWithoutNewline(nl) {
				del, hasDel = nl, true
			}
		}
		var edits []Edit
		if p, ok := t.ParentOK(n); ok && t.Kind(p) == OPERATION_REFERENCE {
			a, ok := t.PrevCodeSibling(p)
			if !ok {
				return nil
			}
			edits = append(edits, insertAt(t.End(a), " "+t.Str(p)), removeEdit(t, p))
		} else {
			ip, ok := t.KtPrevCodeLeaf(prev)
			if !ok {
				return nil
			}
			edits = append(edits, insertAt(t.End(ip), " "+text), removeEdit(t, n))
		}
		if hasDel {
			edits = append(edits, removeEdit(t, del))
		}
		return edits
	})
}

func ifElseWrappingBranch(ctx *FileContext, ic *indentConfig, ifNode, n NodeID, multiline bool) {
	t := ctx.Tree
	k := t.Kind(n)
	nextCodeIs := func(kind Kind) bool {
		l, ok := t.KtNextCodeLeaf(n)
		return ok && t.Kind(l) == kind
	}
	if multiline {
		if (k == ELSE || k == ELSE_KEYWORD) && nextCodeIs(IF_KEYWORD) {
			return
		}
		if k == ELSE_KEYWORD && nextCodeIs(LBRACE) {
			return
		}
	} else if k == ELSE && nextCodeIs(IF_KEYWORD) {
		return
	}
	target := n
	if b, ok := t.FindChild(n, BLOCK); ok {
		for c := range children(t, b) {
			if t.Kind(c) == LBRACE || t.IsPartOfComment(c) {
				continue
			}
			if t.IsWhiteSpaceWithoutNewline(c) {
				if nl, ok := t.KtNextLeaf(c); ok && t.IsPartOfComment(nl) {
					continue
				}
			}
			target = c
			break
		}
	}
	checked := target
	if tk := t.Kind(target); tk == THEN || tk == ELSE || tk == ELSE_KEYWORD {
		p, ok := t.KtPrevLeaf(target)
		if !ok {
			return
		}
		checked = p
	}
	if t.IsWhiteSpaceWithNewline(checked) {
		return
	}
	ctx.emitFix(ifNode, t.Start(target), "Expected a newline", func() []Edit {
		indent := ic.siblingIndentOf(t, n)
		if s, ok := t.NextSibling(target); ok && t.Kind(s) == RBRACE {
			indent = t.KtIndent(n)
		}
		return []Edit{upsertWhitespaceBefore(t, target, indent)}
	})
}
