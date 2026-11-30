package lint

// ktlint rules, part 9 (see ktlint_rules1.go).

import (
	"strings"
	"unicode"
	"unicode/utf16"
	"unicode/utf8"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// isRustAlphanumeric is Rust's char::is_alphanumeric (Alphabetic or Numeric).
func isRustAlphanumeric(r rune) bool {
	return unicode.In(r, unicode.L, unicode.Nl, unicode.Other_Alphabetic, unicode.Nd, unicode.No)
}

// isStringTemplateText is `${identifier}`.
func isStringTemplateText(text string) bool {
	if !strings.HasPrefix(text, "${") || len(text) < 3 || !utf8.RuneStart(text[len(text)-1]) {
		return false
	}
	inner := text[2 : len(text)-1]
	if inner == "_" {
		return true
	}
	for _, r := range inner {
		if !isRustAlphanumeric(r) {
			return false
		}
	}
	return true
}

func withoutRedundantCurlyBraces(text string) (string, bool) {
	if !isStringTemplateText(text) {
		return "", false
	}
	return "$" + text[2:len(text)-1], true
}

// kindOrZero is the kind of n when ok (0 otherwise).
func kindOrZero(t *Tree, n NodeID, ok bool) Kind {
	if ok {
		return t.Kind(n)
	}
	return 0
}

func shouldNotBeSeparatedBySpace(k Kind) bool {
	switch k {
	case DOT, COMMA, RBRACKET, RPAR, SEMICOLON, SAFE_ACCESS, EXCLEXCL, LBRACKET, LPAR, COLONCOLON, RANGE, RANGE_UNTIL:
		return true
	}
	return false
}

type enumWrapping struct{ ic *indentConfig }

func (r *enumWrapping) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, class := range ctx.Nodes(CLASS) {
		if !t.HasModifier(class, ENUM_KEYWORD) {
			continue
		}
		body, ok := t.FindChild(class, CLASS_BODY)
		if !ok {
			continue
		}
		commentBefore := r.wrapCommentBeforeFirstEntry(ctx, class, body)
		annotated, commented := false, false
		for c := range children(t, body) {
			if t.Kind(c) == ENUM_ENTRY {
				if ml, ok := t.FindChild(c, MODIFIER_LIST); ok {
					if _, ok := t.FindChild(ml, ANNOTATION_ENTRY); ok {
						annotated = true
					}
				}
			}
			for cc := range children(t, c) {
				commented = commented || t.IsPartOfComment(cc)
			}
		}
		if commentBefore || t.TextContains(body, '\n') || annotated || commented {
			for _, e := range childrenOfKind(t, body, ENUM_ENTRY) {
				prev, ok := t.KtPrevLeafMatching(e, func(l NodeID) bool { return !t.IsPartOfComment(l) && !t.IsWhiteSpaceWithoutNewline(l) })
				if ok && !t.IsWhiteSpaceWithNewline(prev) {
					ctx.emitFix(class, t.Start(e), "Enum entry should start on a separate line", func() []Edit {
						return []Edit{upsertWhitespaceAfter(t, prev, r.ic.siblingIndentOf(t, e))}
					})
				}
			}
			if rbrace, ok := t.FindChild(body, RBRACE); ok {
				expected := r.ic.parentIndentOf(t, body)
				if p, ok := t.KtPrevLeaf(rbrace); !ok || t.Str(p) != expected {
					ctx.emitFix(class, t.Start(rbrace), "Expected newline before '}'", func() []Edit {
						return []Edit{upsertWhitespaceBefore(t, rbrace, expected)}
					})
				}
			}
		}
		// addBlankLineBetweenEnumEntriesAndOtherDeclarations
		entries := childrenOfKind(t, body, ENUM_ENTRY)
		if len(entries) == 0 {
			continue
		}
		next, ok := t.NextSiblingMatching(entries[len(entries)-1], func(s NodeID) bool { return !t.IsPartOfComment(s) })
		if !ok {
			continue
		}
		if s, ok := t.NextCodeSibling(next); ok && t.Kind(s) == RBRACE {
			continue
		}
		expected := "\n" + r.ic.siblingIndentOf(t, body)
		if t.Str(next) != expected {
			ctx.emitFix(class, t.Start(next)+1, "Expected blank line between enum entries and other declaration(s)", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, next, expected)}
			})
		}
	}
}

func (r *enumWrapping) wrapCommentBeforeFirstEntry(ctx *FileContext, class, body NodeID) bool {
	t := ctx.Tree
	e, ok := t.FindChild(body, ENUM_ENTRY)
	if !ok {
		return false
	}
	firstEntryLeaf := t.FirstLeaf(e)
	comment, found := NodeID(0), false
	t.LeavesForwardsIncludingSelf(t.FirstLeaf(body), func(l NodeID) bool {
		if l == firstEntryLeaf {
			return false
		}
		if t.IsPartOfComment(l) {
			comment, found = l, true
			return false
		}
		return true
	})
	if !found {
		return false
	}
	if p, ok := t.KtPrevLeaf(comment); ok && t.Str(p) == r.ic.childIndentOf(t, body) {
		return false
	}
	ctx.emitFix(class, t.Start(body), "Expected a (single) newline before comment", func() []Edit {
		return []Edit{upsertWhitespaceBefore(t, comment, r.ic.siblingIndentOf(t, body))}
	})
	return true
}

func init() {
	ktSimple("StringTemplate", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(LONG_STRING_TEMPLATE_ENTRY) {
			// removeRedundantToString
			if dqe, ok := t.FindChild(n, DOT_QUALIFIED_EXPRESSION); ok {
				code := codeChildren(t, dqe)
				if len(code) == 3 {
					receiver, dot, selector := code[0], code[1], code[2]
					if t.Kind(receiver) != SUPER_EXPRESSION && t.Kind(selector) == CALL_EXPRESSION && t.Str(selector) == "toString()" {
						ctx.emitFix(n, t.Start(dot), `Redundant ".toString()" call in string template`, func() []Edit {
							entry := t.Str(n)
							nt := entry[:t.Start(dqe)-t.Start(n)] + t.Str(receiver) + entry[t.End(dqe)-t.Start(n):]
							if r, ok := withoutRedundantCurlyBraces(nt); ok {
								nt = r
							}
							return []Edit{replaceEdit(t, n, nt)}
						})
					}
				}
			}
			// checkForRedundantCurlyBraces
			text := t.Str(n)
			if !isStringTemplateText(text) {
				continue
			}
			first := none
			for c := range children(t, n) {
				if t.Kind(c) != LONG_TEMPLATE_ENTRY_START {
					first = c
					break
				}
			}
			if first == none || (t.Kind(first) != REFERENCE_EXPRESSION && t.Kind(first) != THIS_EXPRESSION) {
				continue
			}
			next, ok := t.NextSibling(n)
			redundant := false
			if ok {
				if t.Kind(next) == CLOSING_QUOTE {
					redundant = true
				} else if t.Kind(next) == LITERAL_STRING_TEMPLATE_ENTRY {
					// substring(0, 1).isPartOfIdentifier(): only the first UTF-16 unit.
					r, _ := utf8.DecodeRuneInString(t.Str(next))
					startsIdent := r != utf8.RuneError && utf16.RuneLen(r) == 1 && (r == '_' || isRustAlphanumeric(r))
					redundant = !startsIdent
				}
			}
			if !redundant {
				continue
			}
			prev, ok := t.PrevSibling(n)
			if !ok {
				continue
			}
			ctx.emitFix(n, advanceUTF16(t.Str(RootNode), t.Start(prev), 2), "Redundant curly braces", func() []Edit {
				if r, ok := withoutRedundantCurlyBraces(text); ok {
					return []Edit{replaceEdit(t, n, r)}
				}
				return nil
			})
		}
	})

	register("EnumWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return &enumWrapping{ic: indentConfigFrom(cfg)}, nil
	})

	ktSimple("SpacingAroundCurly", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{LBRACE, RBRACE} {
			for _, n := range ctx.Nodes(kind) {
				if t.IsPartOfString(n) {
					continue
				}
				text := t.Str(n)
				prev, hasPrev := t.KtPrevLeaf(n)
				next, hasNext := t.KtNextLeaf(n)
				pk, nk := kindOrZero(t, prev, hasPrev), kindOrZero(t, next, hasNext)
				prevWS := hasPrev && t.IsWhiteSpace(prev)
				nextWS := hasNext && t.IsWhiteSpace(next)
				var before, after bool
				if kind == LBRACE {
					p, hasP := t.ParentOK(n)
					parK := kindOrZero(t, p, hasP)
					gpK := Kind(0)
					if hasP {
						gp, ok := t.ParentOK(p)
						gpK = kindOrZero(t, gp, ok)
					}
					before = prevWS || pk == AT || ((pk == LPAR || pk == LBRACKET) && (parK == LAMBDA_EXPRESSION || gpK == LAMBDA_EXPRESSION))
					after = nextWS || nk == RBRACE
					if hasPrev {
						if pp, ok := t.KtPrevLeaf(prev); t.IsWhiteSpaceWithoutNewline(prev) && ok && (t.Kind(pp) == LPAR || t.Kind(pp) == AT) {
							ctx.emitFix(n, t.Start(n), `Unexpected space before "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, prev)} })
						}
						if t.IsWhiteSpaceWithNewline(prev) && (parK == CLASS_BODY || parK == BLOCK) {
							ctx.emitFix(n, t.Start(n), `Unexpected newline before "`+text+`"`, func() []Edit { return newlineBeforeLbraceFix(t, n, prev) })
						}
					}
				} else {
					before = prevWS || pk == LBRACE
					after = !hasNext || nextWS || shouldNotBeSeparatedBySpace(nk)
					if hasNext && t.IsWhiteSpaceWithoutNewline(next) {
						if nn, ok := t.KtNextLeaf(next); ok && shouldNotBeSeparatedBySpace(t.Kind(nn)) {
							ctx.emitFix(n, t.Start(n), `Unexpected space after "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, next)} })
						}
					}
				}
				// A curly directly after another curly leaves the space to the preceding one's fix.
				spaceBefore := func() []Edit {
					if pk == LBRACE || pk == RBRACE {
						return nil
					}
					return []Edit{upsertWhitespaceBefore(t, n, " ")}
				}
				switch {
				case !before && !after:
					ctx.emitFix(n, t.Start(n), `Missing spacing around "`+text+`"`, func() []Edit {
						return append(spaceBefore(), upsertWhitespaceAfter(t, n, " "))
					})
				case !before:
					ctx.emitFix(n, t.Start(n), `Missing spacing before "`+text+`"`, spaceBefore)
				case !after:
					ctx.emitFix(n, t.Start(n)+1, `Missing spacing after "`+text+`"`, func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
				}
			}
		}
	})
}

// newlineBeforeLbraceFix is the autocorrect of an unexpected newline before `{` (see
// spacing_around_curly.rs).
func newlineBeforeLbraceFix(t *Tree, n, prev NodeID) []Edit {
	if l, ok := t.KtPrevLeaf(prev); !ok || !t.IsPartOfComment(l) {
		return []Edit{replaceEdit(t, prev, " ")}
	}
	first := prev
	t.LeavesBefore(prev, func(l NodeID) bool {
		if t.IsCode(l) {
			return false
		}
		first = l
		return true
	})
	moved := string(t.Text()[t.Start(first):t.Start(prev)])
	insertion := moved
	if r, _ := utf8.DecodeRuneInString(moved); moved == "" || !unicode.Is(unicode.White_Space, r) {
		insertion = " " + moved
	}
	return []Edit{{Start: t.Start(first), End: t.End(prev), Replacement: " "}, insertAt(t.End(n), insertion)}
}
