package lint

// ktlint rules, part 7 (see ktlint_rules1.go).

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// prevCodeSiblingFast is prevCodeSibling20 (PrevSibling of syntax is linear in the siblings).
func prevSiblingFast(t *Tree, id NodeID) (NodeID, bool) {
	parent, ok := t.ParentOK(id)
	if !ok || id == 0 {
		return 0, false
	}
	cur := id - 1
	if cur == parent {
		return 0, false
	}
	for p, ok := t.ParentOK(cur); ok; p, ok = t.ParentOK(cur) {
		if p == parent {
			return cur, true
		}
		cur = p
	}
	return 0, false
}

func prevCodeSiblingFast(t *Tree, id NodeID) (NodeID, bool) {
	for c, ok := prevSiblingFast(t, id); ok; c, ok = prevSiblingFast(t, c) {
		if t.IsCode(c) {
			return c, true
		}
	}
	return 0, false
}

func init() {
	ktSimple("SpacingBetweenDeclarationsWithAnnotations", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{CLASS, OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, CLASS_INITIALIZER, SECONDARY_CONSTRUCTOR, ENUM_ENTRY, PROPERTY_ACCESSOR} {
			for _, n := range ctx.Nodes(kind) {
				ml, ok := t.FindChild(n, MODIFIER_LIST)
				if !ok {
					continue
				}
				if _, ok := t.FindChild(ml, ANNOTATION_ENTRY); !ok {
					continue
				}
				prevDecl, ok := prevCodeSiblingFast(t, n)
				if !ok || !(t.IsDeclaration(prevDecl) || t.Kind(prevDecl) == PROPERTY_ACCESSOR) {
					continue
				}
				// hasNoBlankLineBetweenDeclarations
				blank := false
				t.LeavesBefore(n, func(l NodeID) bool {
					if t.IsCode(l) || l == prevDecl {
						return false
					}
					if t.IsWhiteSpace(l) && strings.Count(t.Str(l), "\n") > 1 {
						blank = true
						return false
					}
					return true
				})
				if blank {
					continue
				}
				pcl, ok := t.KtPrevCodeLeaf(n)
				if !ok {
					continue
				}
				prevLeaf, ok := t.KtNextLeafMatching(pcl, t.IsWhiteSpace)
				if !ok {
					continue
				}
				ctx.emitFix(n, t.Start(prevLeaf)+1, "Declarations and declarations with annotations should have an empty space between.", func() []Edit {
					return []Edit{replaceEdit(t, prevLeaf, "\n"+t.KtIndent(n))}
				})
			}
		}
	})

	register("BlankLineBetweenWhenConditions", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		lineBreak := cfg.Bool("lineBreakAfterWhenEntries", true)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			containsBlank := func(n NodeID) bool { return t.IsWhiteSpace(n) && strings.Count(t.Str(n), "\n") > 1 }
			for _, n := range ctx.Nodes(WHEN) {
				anyMultiline := false
				prevNonWS, hasPrevNonWS := NodeID(0), false
				for c := range children(t, n) {
					if t.Kind(c) == WHEN_ENTRY && (t.TextContains(c, '\n') || (hasPrevNonWS && t.IsPartOfComment(prevNonWS))) {
						anyMultiline = true
						break
					}
					if !t.IsWhiteSpace(c) {
						prevNonWS, hasPrevNonWS = c, true
					}
				}
				add := lineBreak && anyMultiline
				prevCode, hasPrevCode := NodeID(0), false
				first := true
				for c := range children(t, n) {
					if t.Kind(c) == WHEN_ENTRY {
						if !first && hasPrevCode {
							if ws, ok := t.KtNextLeafMatching(t.LastLeaf(prevCode), t.IsWhiteSpace); ok {
								entry := c
								if add && !containsBlank(ws) {
									ctx.emitFix(n, t.Start(ws)+1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement", func() []Edit {
										return []Edit{replaceEdit(t, ws, "\n"+t.KtIndent(entry))}
									})
								} else if !add && containsBlank(ws) {
									ctx.emitFix(n, t.Start(ws)+1, "Unexpected blank lines between when-condition if all when-conditions are single lines", func() []Edit {
										return []Edit{replaceEdit(t, ws, "\n"+t.KtIndentWithoutNewline(entry))}
									})
								}
							}
						}
						first = false
					}
					if t.IsCode(c) {
						prevCode, hasPrevCode = c, true
					}
				}
			}
		}), nil
	})

	register("PropertyWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		maxLen := ktMaxLineLength(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			before := func(visited, n NodeID) {
				ctx.emitFix(visited, offsetBefore(t, n), `Missing newline before "`+t.Str(n)+`"`, func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, n, ic.childIndentOf(t, n))}
				})
			}
			after := func(visited, n NodeID) {
				ctx.emitFix(visited, t.Start(n)+1, `Missing newline after "`+t.Str(n)+`"`, func() []Edit {
					return []Edit{upsertWhitespaceAfter(t, n, ic.childIndentOf(t, n))}
				})
			}
			for _, n := range ctx.Nodes(PROPERTY) {
				base := UTF16Len(t.KtIndentWithoutNewline(n))
				from := fromNode(t, n)
				exceeds := func(until NodeID) bool { return base+sumOfTextLengthUntil(t, from, until) > maxLen }
				if c, ok := t.FindChild(n, COLON); ok && exceeds(c) {
					after(n, c)
					continue
				}
				if tr, ok := t.FindChild(n, TYPE_REFERENCE); ok && exceeds(tr) {
					before(n, tr)
					continue
				}
				if eq, ok := t.FindChild(n, EQ); ok && exceeds(eq) {
					after(n, eq)
					continue
				}
				if call, ok := t.FindChild(n, CALL_EXPRESSION); ok && exceeds(call) {
					before(n, call)
				}
			}
		}), nil
	})

	ktSimple("NoSemicolons", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(SEMICOLON) {
			next, hasNext := t.KtNextLeaf(n)
			if doesNotRequirePreSemi(t, next, hasNext) && isNoSemicolonRequiredAfter(t, n) {
				ctx.emitFix(n, t.Start(n), "Unnecessary semicolon", func() []Edit {
					start := t.Start(n)
					if p, ok := t.KtPrevLeaf(n); ok && t.IsWhiteSpace(p) && (!hasNext || t.IsWhiteSpace(next)) {
						start = t.Start(p)
					}
					return []Edit{{Start: start, End: t.End(n)}}
				})
			} else if !(hasNext && t.IsWhiteSpace(next)) {
				if p, ok := t.KtPrevLeaf(n); ok && t.IsWhiteSpaceWithNewline(p) {
					continue
				}
				ctx.emitFix(n, t.Start(n)+1, `Missing spacing after ";"`, func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
			}
		}
	})
}

func doesNotRequirePreSemi(t *Tree, leaf NodeID, ok bool) bool {
	if !ok {
		return true
	}
	if !t.IsWhiteSpace(leaf) {
		return false
	}
	next, ok := t.KtNextLeafMatching(leaf, func(it NodeID) bool {
		_, inAnnotation := t.AncestorOfKind(it, ANNOTATION_ENTRY)
		return t.IsCode(it) && !inAnnotation
	})
	return !ok || (t.TextContains(leaf, '\n') && t.Kind(next) != LBRACE)
}

func isNoSemicolonRequiredAfter(t *Tree, n NodeID) bool {
	if pcl, ok := t.KtPrevCodeLeaf(n); ok {
		if t.Kind(pcl) == OBJECT_KEYWORD {
			return false // ktlint #281
		}
		if p, ok := t.ParentOK(pcl); ok {
			// Loops without body (ktlint #955) and ifs without then.
			if k := t.Kind(p); k == WHILE || k == FOR {
				if b, ok := t.FindChild(p, BODY); ok {
					if _, ok := t.FirstChild(b); !ok {
						return false
					}
				}
			}
			if t.Kind(p) == IF {
				if th, ok := t.FindChild(p, THEN); ok {
					if _, ok := t.FirstChild(th); !ok {
						return false
					}
				}
			}
		}
	}
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == ENUM_ENTRY {
		return isLastCodeLeafBeforeClosingOfClassBody(t, n)
	}
	return !isEnumClassWithoutValues(t, n)
}

func isLastCodeLeafBeforeClosingOfClassBody(t *Tree, n NodeID) bool {
	body, ok := t.AncestorOfKind(n, CLASS_BODY)
	if !ok {
		return false
	}
	l, ok := t.KtPrevCodeLeaf(t.LastLeaf(body))
	return ok && l == n
}

func isEnumClassWithoutValues(t *Tree, n NodeID) bool {
	if isLastCodeLeafBeforeClosingOfClassBody(t, n) {
		return false
	}
	body, ok := t.AncestorOfKind(n, CLASS_BODY)
	if !ok {
		return false
	}
	first, ok := t.FirstChild(body)
	if !ok {
		return false
	}
	if s, ok := t.NextCodeSibling(first); !ok || s != n {
		return false
	}
	c, ok := t.AncestorOfKind(body, CLASS)
	return ok && t.HasModifier(c, ENUM_KEYWORD)
}
