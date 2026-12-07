package lint

// ktlint rules, part 5 (see ktlint_rules1.go).

import (
	"regexp"
	"sort"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// offsetBefore is ktlint's node.startOffset - 1 on a character boundary.
func offsetBefore(t *Tree, n NodeID) uint32 {
	s := t.Start(n)
	if s == 0 {
		return 0
	}
	return floorCharBoundary(t.Str(RootNode), s-1)
}

// fromNode is fromNode of PropertyWrapping / ParameterWrapping: the first leaf after the
// indenting whitespace on the line of node's identifier.
func fromNode(t *Tree, n NodeID) NodeID {
	first := t.FirstLeaf(n)
	id, ok := t.FindChild(n, IDENTIFIER)
	if !ok {
		return n
	}
	result, found := NodeID(0), false
	ktLeavesBackwardsIncludingSelf(t, id, func(l NodeID) bool {
		if p, ok := t.KtPrevLeaf(l); (ok && t.IsWhiteSpaceWithNewline(p)) || l == first {
			result, found = l, true
			return false
		}
		return true
	})
	if !found {
		return n
	}
	return result
}

// sumOfTextLengthUntil: the length of the leaves from `from` up to the last leaf of until,
// stopping at a whitespace with a newline.
func sumOfTextLengthUntil(t *Tree, from, until NodeID) int {
	stop := t.LastLeaf(until)
	n := 0
	t.LeavesForwardsIncludingSelf(from, func(l NodeID) bool {
		if t.IsWhiteSpaceWithNewline(l) {
			return false
		}
		if p, ok := t.KtPrevLeaf(l); ok && p == stop {
			return false
		}
		n += UTF16Len(t.Str(l))
		return true
	})
	return n
}

var orderedModifiers = []Kind{ANNOTATION_ENTRY, CONTEXT_PARAMETER_LIST, PUBLIC_KEYWORD, PROTECTED_KEYWORD, PRIVATE_KEYWORD,
	INTERNAL_KEYWORD, EXPECT_KEYWORD, ACTUAL_KEYWORD, FINAL_KEYWORD, OPEN_KEYWORD, ABSTRACT_KEYWORD, SEALED_KEYWORD, CONST_KEYWORD,
	EXTERNAL_KEYWORD, OVERRIDE_KEYWORD, LATEINIT_KEYWORD, TAILREC_KEYWORD, VARARG_KEYWORD, SUSPEND_KEYWORD, INNER_KEYWORD,
	ENUM_KEYWORD, ANNOTATION_KEYWORD, COMPANION_KEYWORD, INLINE_KEYWORD, INFIX_KEYWORD, OPERATOR_KEYWORD, DATA_KEYWORD}

func modifierRank(k Kind) int {
	for i, x := range orderedModifiers {
		if x == k {
			return i
		}
	}
	return -1
}

var trailingSpacesRegexp = regexp.MustCompile(" +\n")

func init() {
	ktSimple("SpacingAroundOperators", func(ctx *FileContext) {
		t := ctx.Tree
		visit := func(n NodeID) {
			k := t.Kind(n)
			p, hasP := t.ParentOK(n)
			pk := Kind(0)
			if hasP {
				pk = t.Kind(p)
			}
			// Unary operator: `val foo = -1`.
			if hasP && pk == OPERATION_REFERENCE {
				if gp, ok := t.ParentOK(p); ok && t.Kind(gp) == PREFIX_EXPRESSION {
					return
				}
			}
			// Spread operator, `<T> fun`, `Foo<*>`, imports.
			if (k == MUL && hasP && pk == VALUE_ARGUMENT) || ((k == LT || k == GT || k == MUL) && !(hasP && pk == OPERATION_REFERENCE)) || t.IsPartOf(n, IMPORT_DIRECTIVE) {
				return
			}
			pl, ok := t.KtPrevLeaf(n)
			before := ok && t.IsWhiteSpace(pl)
			nl, ok := t.KtNextLeaf(n)
			after := ok && t.IsWhiteSpace(nl)
			text := t.Str(n)
			switch {
			case !before && !after:
				ctx.emitFix(n, t.Start(n), `Missing spacing around "`+text+`"`, func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, n, " "), upsertWhitespaceAfter(t, n, " ")}
				})
			case !before:
				ctx.emitFix(n, t.Start(n), `Missing spacing before "`+text+`"`, func() []Edit { return []Edit{upsertWhitespaceBefore(t, n, " ")} })
			case !after:
				ctx.emitFix(n, t.End(n), `Missing spacing after "`+text+`"`, func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
			}
		}
		for _, k := range []Kind{ANDAND, ARROW, DIV, DIVEQ, ELVIS, EQ, EQEQ, EQEQEQ, EXCLEQ, EXCLEQEQEQ, GT, GTEQ, LT, LTEQ, MINUS, MINUSEQ, MUL, MULTEQ, OROR, PERC, PERCEQ, PLUS, PLUSEQ} {
			for _, n := range ctx.Nodes(k) {
				visit(n)
			}
		}
		// Infix function calls (`a shl b`).
		for _, op := range ctx.Nodes(OPERATION_REFERENCE) {
			for c := range children(t, op) {
				if t.Kind(c) == IDENTIFIER {
					visit(c)
				}
			}
		}
	})

	ktSimple("SpacingAroundKeyword", func(ctx *FileContext) {
		t := ctx.Tree
		for _, k := range []Kind{CATCH_KEYWORD, DO_KEYWORD, ELSE_KEYWORD, FINALLY_KEYWORD, FOR_KEYWORD, IF_KEYWORD, TRY_KEYWORD, WHEN_KEYWORD, WHILE_KEYWORD} {
			for _, n := range ctx.Nodes(k) {
				if x, ok := t.KtNextLeaf(n); !ok || !t.IsWhiteSpace(x) {
					ctx.emitFix(n, t.End(n), `Missing spacing after "`+t.Str(n)+`"`, func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
				}
			}
		}
		for _, k := range []Kind{GET_KEYWORD, SET_KEYWORD} {
			for _, n := range ctx.Nodes(k) {
				p, ok := t.ParentOK(n)
				if !ok || t.Kind(p) != PROPERTY_ACCESSOR {
					continue
				}
				if _, ok := t.FindChild(p, VALUE_PARAMETER_LIST); !ok {
					continue
				}
				if x, ok := nextLeafIf(t, n, t.IsWhiteSpace); ok {
					ctx.emitFix(n, t.Start(n), `Unexpected spacing after "`+t.Str(n)+`"`, func() []Edit { return []Edit{removeEdit(t, x)} })
				}
			}
		}
		for _, k := range []Kind{ELSE_KEYWORD, CATCH_KEYWORD, FINALLY_KEYWORD} {
			for _, n := range ctx.Nodes(k) {
				prev, ok := prevLeafIf(t, n, t.IsWhiteSpaceWithNewline)
				if !ok {
					continue
				}
				isElse := k == ELSE_KEYWORD
				parent, hasParent := t.ParentOK(n)
				if isElse && hasParent && t.Kind(parent) == WHEN_ENTRY {
					continue
				}
				r, ok := t.KtPrevLeaf(prev)
				if !ok || t.Kind(r) != RBRACE {
					continue
				}
				b, ok := t.ParentOK(r)
				if !ok || t.Kind(b) != BLOCK {
					continue
				}
				if isElse {
					bp, ok1 := t.ParentOK(b)
					var bpp NodeID
					ok2 := false
					if ok1 {
						bpp, ok2 = t.ParentOK(bp)
					}
					if !(ok2 && hasParent && bpp == parent) && !(!ok2 && !hasParent) {
						continue
					}
				}
				ctx.emitFix(n, t.Start(n), `Unexpected newline before "`+t.Str(n)+`"`, func() []Edit { return []Edit{replaceEdit(t, prev, " ")} })
			}
		}
	})

	ktSimple("ModifierOrdering", func(ctx *FileContext) {
		t := ctx.Tree
		type mod struct {
			rank int
			node NodeID
		}
		var modifiers []mod
		for _, n := range ctx.Nodes(MODIFIER_LIST) {
			modifiers = modifiers[:0]
			for c := range children(t, n) {
				if r := modifierRank(t.Kind(c)); r >= 0 {
					modifiers = append(modifiers, mod{r, c})
				}
			}
			ordered := true
			for i := 1; i < len(modifiers); i++ {
				ordered = ordered && modifiers[i-1].rank <= modifiers[i].rank
			}
			if ordered {
				continue
			}
			originals := append([]mod(nil), modifiers...)
			sorted := append([]mod(nil), modifiers...)
			sort.SliceStable(sorted, func(i, j int) bool { return sorted[i].rank < sorted[j].rank })
			// squashAnnotations: annotations collapse into one placeholder.
			var parts []string
			hasAnnotation := false
			for _, m := range sorted {
				if t.Kind(m.node) == ANNOTATION_ENTRY {
					hasAnnotation = true
				}
			}
			if hasAnnotation {
				parts = append(parts, "@Annotation...")
			}
			for _, m := range sorted {
				if t.Kind(m.node) != ANNOTATION_ENTRY {
					parts = append(parts, t.Str(m.node))
				}
			}
			ctx.emitFix(n, t.Start(n), `Incorrect modifier order (should be "`+strings.Join(parts, " ")+`")`, func() []Edit {
				var edits []Edit
				for i := range originals {
					if originals[i].node != sorted[i].node {
						edits = append(edits, replaceEdit(t, originals[i].node, t.Str(sorted[i].node)))
					}
				}
				return edits
			})
		}
	})

	ktSimple("NoTrailingSpaces", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(DOC_COMMENT) {
			// A KDoc is one token: each maximal whitespace run is a PSI leaf; ` +\n` reported once per run.
			text := t.Str(n)
			if !strings.Contains(text, " \n") {
				continue
			}
			start := t.Start(n)
			isWS := func(c byte) bool { return c == ' ' || c == '\t' || c == '\n' }
			for i := 0; i < len(text); {
				if !isWS(text[i]) {
					i++
					continue
				}
				runStart := i
				for i < len(text) && isWS(text[i]) {
					i++
				}
				run := text[runStart:i]
				if pos := strings.Index(run, " \n"); pos >= 0 {
					first := len(strings.TrimRight(run[:pos], " "))
					rs, re := start+uint32(runStart), start+uint32(i)
					ctx.emitFix(n, start+uint32(runStart+first), "Trailing space(s)", func() []Edit {
						return []Edit{{Start: rs, End: re, Replacement: trailingSpacesRegexp.ReplaceAllString(run, "\n")}}
					})
				}
			}
		}
		for _, kind := range []Kind{WHITE_SPACE, EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT} {
			for _, n := range ctx.Nodes(kind) {
				text := t.Str(n)
				if !strings.Contains(text, " \n") && !strings.HasSuffix(text, " ") {
					continue
				}
				_, hasNext := t.KtNextLeaf(n)
				count := strings.Count(text, "\n") + 1
				keep := func(i int) bool { return kind != EOL_COMMENT && i == count-1 && hasNext }
				offset := t.Start(n)
				rest := text
				for i := 0; i < count; i++ {
					line := rest
					if j := strings.IndexByte(rest, '\n'); j >= 0 {
						line, rest = rest[:j], rest[j+1:]
					}
					if !keep(i) && strings.HasSuffix(line, " ") {
						ctx.emitFix(n, offset+uint32(len(strings.TrimRightFunc(line, isRustWhitespace))), "Trailing space(s)", func() []Edit {
							lines := strings.Split(text, "\n")
							fixed := make([]string, len(lines))
							for j, l := range lines {
								if keep(j) {
									fixed[j] = l
								} else {
									fixed[j] = strings.TrimRightFunc(l, isRustWhitespace)
								}
							}
							return []Edit{replaceEdit(t, n, strings.Join(fixed, "\n"))}
						})
					}
					offset += uint32(len(line)) + 1
				}
			}
		}
	})

	register("ParameterWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		maxLen := ktMaxLineLength(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			orTrailingComma := func(n NodeID) NodeID {
				if x, ok := t.KtNextCodeLeaf(t.LastLeaf(n)); ok && t.Kind(x) == COMMA {
					return x
				}
				return n
			}
			before := func(visited, n NodeID) {
				ctx.emitFix(visited, offsetBefore(t, n), `Missing newline before "`+t.Str(n)+`"`, func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, n, t.KtIndent(n))}
				})
			}
			after := func(visited, n NodeID) {
				ctx.emitFix(visited, t.Start(n)+1, `Missing newline after "`+t.Str(n)+`"`, func() []Edit {
					return []Edit{upsertWhitespaceAfter(t, n, ic.childIndentOf(t, n))}
				})
			}
			for _, n := range ctx.Nodes(VALUE_PARAMETER) {
				base := UTF16Len(t.KtIndentWithoutNewline(n))
				from := fromNode(t, n)
				exceeds := func(until NodeID) bool { return base+sumOfTextLengthUntil(t, from, until) > maxLen }
				if c, ok := t.FindChild(n, COLON); ok && exceeds(c) {
					after(n, c)
					continue
				}
				if tr, ok := t.FindChild(n, TYPE_REFERENCE); ok && exceeds(orTrailingComma(tr)) {
					before(n, tr)
					continue
				}
				if eq, ok := t.FindChild(n, EQ); ok && exceeds(orTrailingComma(eq)) {
					after(n, eq)
					continue
				}
				if call, ok := t.FindChild(n, CALL_EXPRESSION); ok && exceeds(orTrailingComma(call)) {
					before(n, call)
				}
			}
		}), nil
	})

	register("ModifierListSpacing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			isAnnotationElement := func(n NodeID, ok bool) bool {
				return ok && (t.Kind(n) == ANNOTATION || t.Kind(n) == ANNOTATION_ENTRY)
			}
			isAnnotation := func(n NodeID) bool {
				if isAnnotationElement(n, true) {
					return true
				}
				lc, ok := t.LastChild(n)
				return t.Kind(n) == MODIFIER_LIST && isAnnotationElement(lc, ok)
			}
			var isContextReceiverList func(n NodeID) bool
			isContextReceiverList = func(n NodeID) bool {
				if t.Kind(n) == CONTEXT_PARAMETER_LIST {
					return true
				}
				lc, ok := t.LastChild(n)
				return t.Kind(n) == MODIFIER_LIST && ok && isContextReceiverList(lc)
			}
			visit := func(list, n NodeID) {
				if t.IsWhiteSpace(n) {
					return
				}
				ws, ok := t.NextSiblingMatching(n, func(s NodeID) bool {
					l, ok := t.KtNextLeaf(s)
					return t.IsWhiteSpace(s) && !(ok && t.IsPartOfComment(l))
				})
				if !ok {
					return
				}
				text := t.Str(ws)
				// A single newline after a comment is always ok.
				if p, ok := t.KtPrevLeaf(ws); strings.Contains(strings.Trim(text, " \t"), "\n") && ok && t.IsPartOfComment(p) {
					return
				}
				offset := t.Start(ws)
				switch {
				case isAnnotation(n):
					if strings.Contains(text, "\n\n") {
						ctx.emitFix(list, offset, "Single newline expected after annotation", func() []Edit {
							return []Edit{replaceEdit(t, ws, "\n"+text[strings.LastIndexByte(text, '\n')+1:])}
						})
					} else if !strings.Contains(text, "\n") && text != " " {
						ctx.emitFix(list, offset, "Single whitespace or newline expected after annotation", func() []Edit { return []Edit{replaceEdit(t, ws, " ")} })
					}
				case isContextReceiverList(n):
					if !strings.Contains(text, "\n") {
						ctx.emitFix(list, offset, "Single newline expected after context receiver list", func() []Edit {
							return []Edit{replaceEdit(t, ws, ic.parentIndentOf(t, n))}
						})
					}
				case text != " ":
					ctx.emitFix(list, offset, "Single whitespace expected after modifier", func() []Edit { return []Edit{replaceEdit(t, ws, " ")} })
				}
			}
			for _, n := range ctx.Nodes(MODIFIER_LIST) {
				for c := range children(t, n) {
					visit(n, c)
				}
				// The whitespace of the last entry is placed outside the modifier list.
				visit(n, n)
			}
		}), nil
	})
}

// isRustWhitespace is Rust's char::is_whitespace (Unicode White_Space), for trim_end ports.
func isRustWhitespace(r rune) bool { return isUnicodeWhiteSpace(r) }
