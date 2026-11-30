package lint

// ktlint rules, part 3 (see ktlint_rules1.go).

import (
	"regexp"
	"strings"
	"unicode"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// regexIgnoringDiacritics is regexIgnoringDiacriticsAndStrokesOnLetters: A-Z and a-z stand for
// any upper and lower case letter; the whole input must match.
func regexIgnoringDiacritics(pattern string) *regexp.Regexp {
	p := strings.NewReplacer("A-Z", `\p{Lu}`, "a-z", `\p{Ll}`).Replace(pattern)
	return regexp.MustCompile(`^(?:` + p + `)$`)
}

var validPackageNameRegexp = regexIgnoringDiacritics(`[a-z_][a-zA-Z0-9_]*(\.[a-z_][a-zA-Z0-9_]*)*`)

// lengthUntilNewline is the summed UTF-16 length of the leaves before the first whitespace with
// a newline.
func lengthUntilNewline(t *Tree, leaves func(func(NodeID) bool)) int {
	n := 0
	leaves(func(l NodeID) bool {
		if t.IsWhiteSpaceWithNewline(l) {
			return false
		}
		n += UTF16Len(t.Str(l))
		return true
	})
	return n
}

func logicalOperation(t *Tree, n NodeID) Kind {
	op, ok := t.FindChild(n, OPERATION_REFERENCE)
	if !ok {
		return 0
	}
	if c, ok := t.FirstChild(op); ok && (t.Kind(c) == OROR || t.Kind(c) == ANDAND) {
		return t.Kind(c)
	}
	return 0
}

func commentType(k Kind) string {
	switch k {
	case EOL_COMMENT:
		return "an EOL comment"
	case BLOCK_COMMENT:
		return "a block comment"
	}
	return "a KDoc"
}

func init() {
	register("FunctionReturnTypeSpacing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		maxLen := ktMaxLineLength(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(FUN) {
				colon, ok := t.FindChild(n, COLON)
				if !ok {
					continue
				}
				if ws, ok := prevLeafIf(t, colon, t.IsWhiteSpace); ok {
					ctx.emitFix(n, t.Start(ws), "Unexpected whitespace", func() []Edit { return []Edit{removeEdit(t, ws)} })
				}
				wsAfter, hasWS := nextLeafIf(t, colon, t.IsWhiteSpace)
				if hasWS && t.Str(wsAfter) == " " {
					continue
				}
				// Replacing a newline merges lines: only when the merged line fits.
				length := lengthUntilNewline(t, func(y func(NodeID) bool) { t.LeavesBefore(colon, y) }) + UTF16Len(t.Str(colon)) + 1
				if hasWS {
					length += lengthUntilNewline(t, func(y func(NodeID) bool) { t.LeavesAfter(wsAfter, y) })
				}
				if length <= maxLen {
					ctx.emitFix(n, t.Start(colon), "Single space expected between colon and return type", func() []Edit {
						return []Edit{upsertWhitespaceAfter(t, colon, " ")}
					})
				}
			}
		}), nil
	})

	ktSimple("NoMultipleSpaces", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(WHITE_SPACE) {
			text := t.Str(n)
			before, _, _ := strings.Cut(text, "\n")
			if len(before) > 1 {
				ctx.emitFix(n, t.Start(n)+1, "Unnecessary long whitespace", func() []Edit {
					return []Edit{replaceEdit(t, n, " "+text[len(before):])}
				})
			}
		}
		// A KDoc is one token: multiple spaces between a tag name and its subject are a PSI leaf.
		for _, n := range ctx.Nodes(DOC_COMMENT) {
			text := t.Str(n)
			if !strings.Contains(text, "  ") {
				continue
			}
			lineStart := 0
			for _, line := range strings.Split(text, "\n") {
				trimmed := strings.TrimLeft(strings.TrimLeft(strings.TrimLeft(line, " \t"), "*"), " \t")
				if rest, ok := strings.CutPrefix(trimmed, "@"); ok {
					nameLen := strings.IndexFunc(rest, unicode.IsSpace)
					if nameLen < 0 {
						nameLen = len(rest)
					}
					after := rest[nameLen:]
					spaces := len(after) - len(strings.TrimLeft(after, " "))
					if spaces > 1 && strings.TrimLeftFunc(after, unicode.IsSpace) != "" {
						o := t.Start(n) + uint32(lineStart+(len(line)-len(trimmed))+1+nameLen)
						ctx.emitFix(n, o+1, "Unnecessary long whitespace", func() []Edit {
							return []Edit{{Start: o, End: o + uint32(spaces), Replacement: " "}}
						})
					}
				}
				lineStart += len(line) + 1
			}
		}
	})

	ktSimple("MixedConditionOperators", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(BINARY_EXPRESSION) {
			first := logicalOperation(t, n)
			if first == 0 {
				continue
			}
			mixed := false
			for c, ok := n, true; ok && t.Kind(c) == BINARY_EXPRESSION; c, ok = t.ParentOK(c) {
				if op := logicalOperation(t, c); op != 0 && op != first {
					mixed = true
					break
				}
			}
			if !mixed {
				continue
			}
			root, ok := parentMatching(t, n, func(p NodeID) bool {
				pp, ok := t.ParentOK(p)
				return t.Kind(p) == BINARY_EXPRESSION && (!ok || t.Kind(pp) != BINARY_EXPRESSION)
			})
			if ok {
				ctx.emit(n, t.Start(root), "A condition with mixed usage of '&&' and '||' is hard to read. Use parenthesis to clarify the (sub)condition.")
			}
		}
	})

	ktSimple("NoConsecutiveComments", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT} {
			for _, n := range ctx.Nodes(kind) {
				prev, ok := t.KtPrevLeafMatching(n, func(l NodeID) bool { return !t.IsWhiteSpace(l) && t.TextLen(l) != 0 })
				if !ok {
					continue
				}
				pk := t.Kind(prev)
				if pk != EOL_COMMENT && pk != BLOCK_COMMENT && pk != DOC_COMMENT {
					continue
				}
				var msg string
				switch {
				case pk == DOC_COMMENT && kind == DOC_COMMENT:
					msg = commentType(kind) + " may not be preceded by " + commentType(pk)
				case pk == DOC_COMMENT:
					msg = commentType(kind) + " may not be preceded by " + commentType(pk) + ". Reversed order is allowed though when separated by a newline."
				case pk == BLOCK_COMMENT && kind == BLOCK_COMMENT:
					msg = commentType(kind) + " may not be preceded by " + commentType(pk)
				case pk == EOL_COMMENT && kind == EOL_COMMENT:
					continue
				default:
					if pk != kind {
						if l, ok := prevLeafIf(t, n, t.IsWhiteSpace); ok && strings.Count(t.Str(l), "\n") > 1 {
							continue
						}
					}
					msg = commentType(kind) + " may not be preceded by " + commentType(pk) + " unless separated by a blank line"
				}
				ctx.emit(n, t.Start(n), msg)
			}
		}
	})

	ktSimple("NoLineBreakBeforeAssignment", func(ctx *FileContext) {
		t := ctx.Tree
		var run []NodeID
		for _, eq := range ctx.Nodes(EQ) {
			p, ok := t.ParentOK(eq)
			if !ok {
				continue
			}
			// The run of non-code siblings directly before `=`.
			run = run[:0]
			for c := range children(t, p) {
				if c == eq {
					break
				}
				if t.IsCode(c) {
					run = run[:0]
				} else {
					run = append(run, c)
				}
			}
			if len(run) == 0 || !t.IsWhiteSpaceWithNewline(run[len(run)-1]) {
				continue
			}
			ws, before := run[len(run)-1], run[0]
			ctx.emitFix(eq, t.Start(ws), "Line break before assignment is not allowed", func() []Edit {
				inserted := " ="
				if !t.IsWhiteSpace(before) {
					inserted += " "
				}
				end := t.End(eq)
				if x, ok := t.NextSibling(eq); ok && t.IsWhiteSpace(x) {
					end = t.End(x)
				}
				return []Edit{insertAt(t.Start(before), inserted), {Start: t.Start(eq), End: end}}
			})
		}
	})

	ktSimple("PackageName", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(PACKAGE_DIRECTIVE) {
			first, ok := t.FirstChild(n)
			if !ok {
				continue
			}
			e, ok := t.NextCodeSibling(first)
			if !ok || (t.Kind(e) != DOT_QUALIFIED_EXPRESSION && t.Kind(e) != REFERENCE_EXPRESSION) {
				continue
			}
			if text := t.Str(e); strings.Contains(text, "_") {
				ctx.emit(n, t.Start(e), "Package name must not contain underscore")
			} else if !validPackageNameRegexp.MatchString(text) {
				ctx.emit(n, t.Start(e), "Package name contains a disallowed character")
			}
		}
	})

	ktSimple("SpacingAroundDoubleColon", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(COLONCOLON) {
			p, hasP := prevLeafIf(t, n, t.IsWhiteSpace)
			x, hasX := nextLeafIf(t, n, t.IsWhiteSpace)
			removeSingle, before := false, false
			if hasP {
				switch {
				case t.IsPartOf(n, CLASS_LITERAL_EXPRESSION):
					before = true
				case t.IsPartOf(n, CALLABLE_REFERENCE_EXPRESSION):
					if _, ok := t.PrevSibling(n); !ok {
						removeSingle = true
						before = t.IsWhiteSpaceWithoutNewline(p) && t.TextLen(p) > 1
					} else {
						before = t.IsWhiteSpaceWithoutNewline(p)
					}
				}
			}
			removeSelf := func() Edit {
				if removeSingle {
					text := t.Str(p)
					return replaceEdit(t, p, text[:len(text)-1])
				}
				return removeEdit(t, p)
			}
			switch {
			case before && hasX:
				ctx.emitFix(n, t.Start(n), `Unexpected spacing around "::"`, func() []Edit { return []Edit{removeSelf(), removeEdit(t, x)} })
			case before:
				ctx.emitFix(n, t.Start(p), `Unexpected spacing before "::"`, func() []Edit { return []Edit{removeSelf()} })
			case hasX:
				ctx.emitFix(n, t.Start(x), `Unexpected spacing after "::"`, func() []Edit { return []Edit{removeEdit(t, x)} })
			}
		}
	})
}
