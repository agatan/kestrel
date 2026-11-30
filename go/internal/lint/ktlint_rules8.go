package lint

// ktlint rules, part 8 (see ktlint_rules1.go).

import (
	"fmt"
	"strings"
	"unicode/utf16"
	"unicode/utf8"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// parentKind is the kind of n's parent (0 for the root).
func parentKind(t *Tree, n NodeID) Kind {
	if p, ok := t.ParentOK(n); ok {
		return t.Kind(p)
	}
	return 0
}

// advanceUTF16 is the byte offset reached from start after units UTF-16 code units.
func advanceUTF16(text string, start uint32, units int) uint32 {
	pos := int(start)
	for units > 0 && pos < len(text) {
		r, n := utf8.DecodeRuneInString(text[pos:])
		units -= max(utf16.RuneLen(r), 1)
		pos += n
	}
	return uint32(pos)
}

func init() {
	register("TypeArgumentListSpacing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			noWS := func(visited, ws NodeID) {
				if t.TextLen(ws) != 0 {
					ctx.emitFix(visited, t.Start(ws), "No whitespace expected at this position", func() []Edit { return []Edit{removeEdit(t, ws)} })
				}
			}
			inside := func(n NodeID) {
				multiline := t.TextContains(n, '\n')
				expected := ""
				if multiline {
					expected = ic.childIndentOf(t, n)
				}
				if lt, ok := t.FindChild(n, LT); ok {
					if x, ok := t.NextSibling(lt); ok {
						switch {
						case multiline:
							// A whitespace with a wrong indent is left to the indentation rule.
							if t.Str(x) != expected && t.IsWhiteSpaceWithoutNewline(x) {
								ctx.emitFix(n, t.Start(x), "Expected newline", func() []Edit { return []Edit{upsertWhitespaceAfter(t, x, expected)} })
							}
						case t.IsWhiteSpace(x):
							noWS(n, x)
						}
					}
				}
				if gt, ok := t.FindChild(n, GT); ok {
					if p, ok := t.PrevSibling(gt); ok {
						switch {
						case multiline:
							if t.Str(p) != expected && t.IsWhiteSpaceWithoutNewline(p) {
								ctx.emitFix(n, t.Start(p), "Expected newline", func() []Edit { return []Edit{upsertWhitespaceBefore(t, p, expected)} })
							}
						case t.IsWhiteSpace(p):
							noWS(n, p)
						}
					}
				}
			}
			for _, n := range ctx.Nodes(TYPE_ARGUMENT_LIST) {
				// No whitespace before (`listOf <String>()`) or after (`listOf<String> ()`) the list,
				// unless in a type reference or a call followed by a lambda.
				if ws, ok := prevLeafIf(t, n, t.IsWhiteSpace); ok {
					noWS(n, ws)
				}
				skipAfter := t.IsPartOf(n, TYPE_REFERENCE)
				if c, ok := t.AncestorOfKind(n, CALL_EXPRESSION); ok {
					if _, ok := t.FindChild(c, LAMBDA_ARGUMENT); ok {
						skipAfter = true
					}
				}
				if !skipAfter {
					if l, ok := t.LastChild(n); ok {
						if ws, ok := nextLeafIf(t, l, t.IsWhiteSpace); ok {
							noWS(n, ws)
						}
					}
				}
				inside(n)
			}
			for _, n := range ctx.Nodes(SUPER_EXPRESSION) {
				inside(n)
			}
		}), nil
	})

	register("MaximumLineLength", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		maxLen := ktMaxLineLength(cfg)
		ignoreBackticked := cfg.Bool("ignoreBackTickedIdentifier", false)
		return ruleFunc(func(ctx *FileContext) {
			if maxLen == maxLineLengthOff {
				return
			}
			t := ctx.Tree
			if !ctx.hasLineLongerThan(maxLen) {
				return
			}
			text := t.Str(RootNode)
			lineLength := func(leaves []NodeID) int {
				if !ignoreBackticked {
					return t.LineLength(leaves)
				}
				var filtered []NodeID
				for _, l := range leaves {
					s := t.Str(l)
					// BACKTICKED_IDENTIFIER_REGEX "`.*`" (full match)
					if !(t.Kind(l) == IDENTIFIER && len(s) >= 2 && s[0] == '`' && s[len(s)-1] == '`' && !strings.Contains(s, "\n")) {
						filtered = append(filtered, l)
					}
				}
				if len(filtered) == 0 || len(leaves) == 0 || filtered[0] != leaves[0] {
					return t.LineLength(leaves)
				}
				return t.LineLength(filtered)
			}
			singleTemplateLine := func(n NodeID) bool {
				p, ok := t.ParentOK(n)
				if !ok || t.Kind(p) != STRING_TEMPLATE {
					return false
				}
				l, ok := t.KtPrevLeaf(p)
				return !ok || t.IsWhiteSpaceWithNewline(l)
			}
			var leaves []NodeID
			for i := 0; i < t.Len(); i++ {
				n := NodeID(i)
				k := t.Kind(n)
				if !k.IsToken() || k == WHITE_SPACE || t.TextLen(n) == 0 {
					continue
				}
				if x, ok := t.KtNextLeaf(n); ok && !t.IsWhiteSpaceWithNewline(x) {
					continue
				}
				leaves = t.LeavesOnLine(n, leaves[:0])
				if lineLength(leaves) <= maxLen {
					continue
				}
				if t.IsPartOf(n, PACKAGE_DIRECTIVE) || t.IsPartOf(n, IMPORT_DIRECTIVE) || k == DOC_COMMENT || singleTemplateLine(n) {
					continue
				}
				if st, ok := t.AncestorOfKind(n, STRING_TEMPLATE); ok {
					if f, ok := t.FirstChild(st); ok && t.Str(f) == `"""` && t.TextContains(st, '\n') {
						continue
					}
				}
				if p, ok := t.KtPrevLeaf(n); k == COMMA && ok && singleTemplateLine(p) {
					continue
				}
				if p, ok := t.KtPrevLeaf(n); t.IsPartOfComment(n) && (!ok || t.IsWhiteSpaceWithNewline(p)) {
					continue
				}
				if len(leaves) == 0 {
					continue
				}
				ctx.emit(n, advanceUTF16(text, t.Start(leaves[0]), maxLen+1), fmt.Sprintf("Exceeded max line length (%d)", maxLen))
			}
		}), nil
	})

	ktSimple("BlankLineBeforeDeclaration", func(ctx *FileContext) {
		t := ctx.Tree
		propertyRelated := func(n NodeID) bool { return t.Kind(n) == PROPERTY || t.Kind(n) == PROPERTY_ACCESSOR }
		firstCodeSiblingIn := func(n NodeID, pk Kind) bool {
			p, ok := t.ParentOK(n)
			if !ok || t.Kind(p) != pk {
				return false
			}
			l, ok := t.FindChild(p, LBRACE)
			if !ok {
				return false
			}
			s, ok := t.NextCodeSibling(l)
			return ok && s == n
		}
		firstInFunctionLiteralBody := func(n NodeID) bool {
			p, ok := t.ParentOK(n)
			if !ok || t.Kind(p) != BLOCK {
				return false
			}
			fl, ok := t.ParentOK(p)
			if !ok || t.Kind(fl) != FUNCTION_LITERAL {
				return false
			}
			b, ok := t.FindChild(fl, BLOCK)
			if !ok {
				return false
			}
			f, ok := t.FirstChild(b)
			return ok && f == n
		}
		for _, kind := range []Kind{CLASS, CLASS_INITIALIZER, FUN, OBJECT_DECLARATION, PROPERTY} {
			for _, n := range ctx.Nodes(kind) {
				pk := parentKind(t, n)
				if firstCodeSiblingIn(n, CLASS_BODY) || firstCodeSiblingIn(n, BLOCK) || firstInFunctionLiteralBody(n) {
					continue
				}
				prev, hasPrev := prevCodeSiblingFast(t, n)
				if propertyRelated(n) && hasPrev {
					if propertyRelated(prev) {
						continue
					}
					if pp, ok := t.ParentOK(prev); ok && propertyRelated(pp) {
						continue
					}
				}
				if (propertyRelated(n) && pk == BLOCK) || (kind == PROPERTY && pk == WHEN) ||
					(kind == FUN && hasPrev && (t.Kind(prev) == EQ || t.Kind(prev) == RETURN_KEYWORD)) ||
					(kind == FUN && pk == VALUE_ARGUMENT) || (kind == OBJECT_DECLARATION && pk == OBJECT_LITERAL) || !t.IsDeclaration(n) {
					continue
				}
				if p, ok := t.KtPrevLeaf(n); !ok || strings.HasPrefix(t.Str(p), "\n\n") {
					continue
				}
				ctx.emitFix(n, t.Start(n), "Expected a blank line for this declaration", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, n, "\n"+t.KtIndent(n))}
				})
			}
		}
	})
}
