package lint

// ktlint standard rules as wrapped by detekt's detekt-rules-ktlint-wrapper (rule set ktlint),
// part 1: ports of crates/kestrel_lint/src/rules/ktlint, themselves ports of
// ktlint-ruleset-standard (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley
// Shyiko; MIT License) with the wrapper metadata of detekt-rules-ktlint-wrapper (detekt
// contributors; Apache License 2.0). Modified: translated to Rust, then to Go.

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// ktSimple registers a ktlint rule without settings.
func ktSimple(id string, check func(ctx *FileContext)) { simple(id, check) }

// prevLeafIf is kt_prev_leaf(n).filter(pred).
func prevLeafIf(t *Tree, n NodeID, pred func(NodeID) bool) (NodeID, bool) {
	p, ok := t.KtPrevLeaf(n)
	if ok && pred(p) {
		return p, true
	}
	return 0, false
}

func nextLeafIf(t *Tree, n NodeID, pred func(NodeID) bool) (NodeID, bool) {
	p, ok := t.KtNextLeaf(n)
	if ok && pred(p) {
		return p, true
	}
	return 0, false
}

func init() {
	// In ktlint 1.8 ConditionWrapping is deprecated and its visitor is empty.
	ktSimple("ConditionWrapping", func(*FileContext) {})

	ktSimple("NullableTypeSpacing", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(QUEST) {
			if ws, ok := prevLeafIf(t, n, t.IsWhiteSpace); ok {
				ctx.emitFix(n, t.Start(ws), "Unexpected whitespace", func() []Edit { return []Edit{removeEdit(t, ws)} })
			}
		}
	})

	ktSimple("SpacingBetweenFunctionNameAndOpeningParenthesis", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(FUN) {
			id, ok := t.FindChild(n, IDENTIFIER)
			if !ok {
				continue
			}
			if ws, ok := t.NextSibling(id); ok && t.IsWhiteSpace(ws) {
				ctx.emitFix(n, t.Start(ws), "Unexpected whitespace", func() []Edit { return []Edit{removeEdit(t, ws)} })
			}
		}
	})

	ktSimple("NoLineBreakAfterElse", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(WHITE_SPACE) {
			if !t.IsWhiteSpaceWithNewline(n) {
				continue
			}
			p, ok1 := t.KtPrevLeaf(n)
			x, ok2 := t.KtNextLeaf(n)
			if ok1 && t.Kind(p) == ELSE_KEYWORD && ok2 && (t.Kind(x) == IF_KEYWORD || t.Kind(x) == LBRACE) {
				ctx.emitFix(n, t.Start(n)+1, `Unexpected line break after "else"`, func() []Edit { return []Edit{replaceEdit(t, n, " ")} })
			}
		}
	})

	ktSimple("SpacingAroundDot", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(DOT) {
			if p, ok := prevLeafIf(t, n, t.IsWhiteSpaceWithoutNewline); ok {
				ctx.emitFix(n, t.Start(p), `Unexpected spacing before "."`, func() []Edit { return []Edit{removeEdit(t, p)} })
			}
			if x, ok := nextLeafIf(t, n, t.IsWhiteSpace); ok {
				ctx.emitFix(n, t.Start(x), `Unexpected spacing after "."`, func() []Edit { return []Edit{removeEdit(t, x)} })
			}
		}
	})

	ktSimple("KdocWrapping", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(DOC_COMMENT) {
			if p, ok := t.KtPrevLeaf(n); ok && !t.IsWhiteSpaceWithNewline(p) {
				ctx.emit(n, t.Start(n), "A KDoc comment after any other element on the same line must be separated by a new line")
			}
			if x, ok := t.KtNextLeaf(n); ok && !t.IsWhiteSpaceWithNewline(x) {
				ctx.emitFix(n, t.Start(x), "A KDoc comment may not be followed by any other element on that same line", func() []Edit {
					return []Edit{upsertWhitespaceAfter(t, n, t.KtIndent(n))}
				})
			}
		}
	})

	ktSimple("ValueArgumentComment", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT} {
			for _, n := range ctx.Nodes(kind) {
				if p, ok := t.ParentOK(n); ok && t.Kind(p) == VALUE_ARGUMENT {
					ctx.emit(n, t.Start(n), "A (block or EOL) comment inside or on same line after a 'value_argument' is not allowed. It may be placed on a separate line above.")
				}
			}
		}
	})

	ktSimple("Kdoc", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(DOC_COMMENT) {
			p, ok := t.ParentOK(n)
			if !ok {
				continue
			}
			switch pk := t.Kind(p); pk {
			case CLASS, ENUM_ENTRY, FUN, OBJECT_DECLARATION, PROPERTY, SECONDARY_CONSTRUCTOR, TYPEALIAS, VALUE_PARAMETER:
				if f, ok := t.FirstChild(p); !ok || f != n {
					ctx.emit(n, t.Start(n), "A KDoc is allowed only at start of '"+strings.ToLower(pk.DebugName())+"'")
				}
			case KT_FILE:
				ctx.emit(n, t.Start(n), "A dangling toplevel KDoc is not allowed")
			default:
				ctx.emit(n, t.Start(n), "A KDoc is not allowed inside '"+strings.ToLower(pk.DebugName())+"'")
			}
		}
	})

	ktSimple("NoEmptyFile", func(ctx *FileContext) {
		t := ctx.Tree
		for c := range children(t, RootNode) {
			k := t.Kind(c)
			if t.IsCode(c) && k != PACKAGE_DIRECTIVE && k != IMPORT_LIST && !(k == SCRIPT && strings.TrimSpace(t.Str(c)) == "") {
				return
			}
		}
		path := strings.ReplaceAll(ctx.Path, `\`, "/")
		ctx.emit(RootNode, 0, "File '"+path[strings.LastIndexByte(path, '/')+1:]+"' should not be empty")
	})

	ktSimple("TypeArgumentComment", func(ctx *FileContext) {
		commentInList(ctx, TYPE_PROJECTION, TYPE_ARGUMENT_LIST,
			"A (block or EOL) comment inside or on same line after a 'type_projection' is not allowed. It may be placed on a separate line above.",
			"A comment in a 'type_argument_list' is only allowed when placed on a separate line")
	})

	ktSimple("TypeParameterComment", func(ctx *FileContext) {
		commentInList(ctx, TYPE_PARAMETER, TYPE_PARAMETER_LIST,
			"A (block or EOL) comment inside or on same line after a 'type_parameter' is not allowed. It may be placed on a separate line above.",
			"A comment in a 'value_argument_list' is only allowed when placed on a separate line")
	})

	ktSimple("ValueParameterComment", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT} {
			for _, n := range ctx.Nodes(kind) {
				p, ok := t.ParentOK(n)
				if !ok || t.Kind(p) != VALUE_PARAMETER {
					continue
				}
				if f, ok := t.FirstChild(p); kind == DOC_COMMENT && ok && f == n {
					continue
				}
				ctx.emit(n, t.Start(n), "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above.")
			}
		}
	})

	ktSimple("NoBlankLineBeforeRbrace", func(ctx *FileContext) {
		t := ctx.Tree
		for _, rbrace := range ctx.Nodes(RBRACE) {
			n, ok := prevLeafIf(t, rbrace, t.IsWhiteSpaceWithNewline)
			if !ok {
				continue
			}
			if strings.Count(t.Str(n), "\n") < 2 {
				continue
			}
			split := strings.Split(t.Str(n), "\n")
			{
				first, last := split[0], split[len(split)-1]
				ctx.emitFix(n, t.Start(n)+uint32(len(split[0])+len(split[1])+1), `Unexpected blank line(s) before "}"`, func() []Edit {
					return []Edit{replaceEdit(t, n, first+"\n"+last)}
				})
			}
		}
	})

	ktSimple("NoBlankLinesInChainedMethodCalls", func(ctx *FileContext) {
		t := ctx.Tree
		for _, dqe := range ctx.Nodes(DOT_QUALIFIED_EXPRESSION) {
			for n := range children(t, dqe) {
				if !t.IsWhiteSpace(n) || !strings.Contains(t.Str(n), "\n\n") {
					continue
				}
				ctx.emitFix(n, t.Start(n)+1, "Needless blank line(s)", func() []Edit {
					parts := strings.Split(t.Str(n), "\n\n")
					return []Edit{replaceEdit(t, n, "\n"+parts[1])}
				})
			}
		}
	})

	register("NoEmptyFirstLineInClassBody", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(CLASS_BODY) {
				first, ok := t.FirstChild(n)
				if !ok {
					continue
				}
				ws, ok := nextLeafIf(t, first, t.IsWhiteSpaceWithNewline)
				if ok && strings.Count(t.Str(ws), "\n") > 1 {
					ctx.emitFix(n, t.Start(ws)+1, "Class body should not start with blank line", func() []Edit {
						return []Edit{replaceEdit(t, ws, ic.childIndentOf(t, n))}
					})
				}
			}
		}), nil
	})

	ktSimple("FunctionTypeModifierSpacing", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(MODIFIER_LIST) {
			ft, ok := t.NextCodeSibling(n)
			if !ok || t.Kind(ft) != FUNCTION_TYPE {
				continue
			}
			if p, ok := t.PrevSibling(ft); ok && t.IsWhiteSpace(p) && t.Str(p) == " " {
				continue
			}
			ctx.emitFix(n, t.Start(ft), "Expected a single space between the modifier list and the function type", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, ft, " ")}
			})
		}
	})

	ktSimple("ThenSpacing", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(THEN) {
			if p, ok := t.PrevSibling(n); !ok || !t.IsWhiteSpace(p) {
				ctx.emitFix(n, t.Start(n), "Expected a whitespace before 'then' block", func() []Edit {
					if prev, ok := t.KtPrevLeaf(n); ok {
						return []Edit{upsertWhitespaceAfter(t, prev, " ")}
					}
					return nil
				})
			}
			if x, ok := t.NextSibling(n); ok && !t.IsWhiteSpace(x) {
				ctx.emitFix(n, t.End(t.LastLeaf(n)), "Expected a whitespace after 'then' block", func() []Edit {
					return []Edit{insertAt(t.End(n), " ")}
				})
			}
		}
	})

	ktSimple("SpacingBetweenDeclarationsWithComments", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT, SHEBANG_COMMENT} {
			for _, comment := range ctx.Nodes(kind) {
				decl, ok := t.ParentOK(comment)
				// isTailComment()
				if !ok || t.Start(comment) > t.Start(decl) || !t.IsDeclaration(decl) {
					continue
				}
				if p, ok := t.PrevCodeSibling(decl); !ok || !t.IsDeclaration(p) {
					continue
				}
				prev, ok := t.PrevSibling(decl)
				if !ok || (t.IsWhiteSpace(prev) && strings.HasPrefix(t.Str(prev), "\n\n")) {
					continue
				}
				ctx.emitFix(comment, t.Start(decl), "Declarations and declarations with comments should have an empty space between.", func() []Edit {
					indent := ""
					if l, ok := t.KtPrevLeaf(decl); ok {
						indent = strings.Trim(t.Str(l), "\n")
					}
					return []Edit{replaceEdit(t, prev, "\n\n"+indent)}
				})
			}
		}
	})

	ktSimple("NoEmptyFirstLineInMethodBlock", func(ctx *FileContext) {
		t := ctx.Tree
		for _, lbrace := range ctx.Nodes(LBRACE) {
			n, ok := nextLeafIf(t, lbrace, t.IsWhiteSpaceWithNewline)
			if !ok {
				continue
			}
			if _, inFun := t.AncestorOfKind(n, FUN); !inFun {
				continue
			}
			if p, ok := t.ParentOK(n); ok && t.Kind(p) == CLASS_BODY {
				continue
			}
			split := strings.Split(t.Str(n), "\n")
			if len(split) > 2 {
				first, last := split[0], split[len(split)-1]
				ctx.emitFix(n, t.Start(n)+1, "First line in a method block should not be empty", func() []Edit {
					return []Edit{replaceEdit(t, n, first+"\n"+last)}
				})
			}
		}
	})

	ktSimple("NoSingleLineBlockComment", func(ctx *FileContext) {
		t := ctx.Tree
		nlOrNone := func(n NodeID, ok bool) bool { return !ok || t.IsWhiteSpaceWithNewline(n) }
		firstLeafAfter := func(n NodeID) (NodeID, bool) {
			var r NodeID
			found := false
			t.LeavesAfter(n, func(l NodeID) bool { r, found = l, true; return false })
			return r, found
		}
		firstLeafBefore := func(n NodeID) (NodeID, bool) {
			var r NodeID
			found := false
			t.LeavesBefore(n, func(l NodeID) bool { r, found = l, true; return false })
			return r, found
		}
		for _, n := range ctx.Nodes(BLOCK_COMMENT) {
			if t.TextContains(n, '\n') {
				continue
			}
			after := n
			if l, ok := firstLeafAfter(n); ok && t.IsWhiteSpaceWithoutNewline(l) {
				after = l
			}
			if x, ok := t.KtNextLeaf(after); !nlOrNone(x, ok) {
				continue
			}
			ctx.emitFix(n, t.Start(n), "Replace the block comment with an EOL comment", func() []Edit {
				before := n
				if l, ok := firstLeafBefore(n); ok && t.IsWhiteSpaceWithoutNewline(l) {
					before = l
				}
				text := t.Str(n)
				content := text
				if c, ok := strings.CutPrefix(text, "/*"); ok {
					if c2, ok := strings.CutSuffix(c, "*/"); ok {
						content = c2
					}
				}
				content = strings.TrimSpace(content)
				var edits []Edit
				if p, ok := t.KtPrevLeaf(before); !nlOrNone(p, ok) && before == n {
					edits = append(edits, insertAt(t.Start(n), " "))
				}
				return append(edits, replaceEdit(t, n, "// "+content))
			})
		}
	})

	ktSimple("SpacingAroundUnaryOperator", func(ctx *FileContext) {
		t := ctx.Tree
		visit := func(n NodeID) {
			ws := none
			for c := range children(t, n) {
				if t.IsPartOfComment(c) {
					return
				}
				if ws == none && t.IsWhiteSpace(c) {
					ws = c
				}
			}
			if ws != none {
				msg := "Unexpected spacing in " + strings.ReplaceAll(t.Str(n), "\n", `\n`)
				ctx.emitFix(n, t.Start(ws), msg, func() []Edit { return []Edit{removeEdit(t, ws)} })
			}
		}
		for _, n := range ctx.Nodes(PREFIX_EXPRESSION) {
			visit(n)
		}
		for _, n := range ctx.Nodes(POSTFIX_EXPRESSION) {
			visit(n)
		}
	})

	ktSimple("CommentSpacing", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(EOL_COMMENT) {
			if p, ok := t.KtPrevLeaf(n); ok && !t.IsWhiteSpace(p) {
				ctx.emitFix(n, t.Start(n), "Missing space before //", func() []Edit { return []Edit{upsertWhitespaceBefore(t, n, " ")} })
			}
			text := t.Str(n)
			if UTF16Len(text) != 2 && !strings.HasPrefix(text, "// ") && !strings.HasPrefix(text, "//noinspection") &&
				!strings.HasPrefix(text, "//region") && !strings.HasPrefix(text, "//endregion") && !strings.HasPrefix(text, "//language=") {
				ctx.emitFix(n, t.Start(n), "Missing space after //", func() []Edit {
					return []Edit{replaceEdit(t, n, "// "+strings.TrimPrefix(text, "//"))}
				})
			}
		}
	})

	ktSimple("FunKeywordSpacing", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(FUN_KEYWORD) {
			leaf, ok := t.KtNextLeaf(n)
			if !ok {
				continue
			}
			switch t.Kind(leaf) {
			case WHITE_SPACE:
				if t.Str(leaf) != " " {
					ctx.emitFix(n, t.Start(leaf), "Single space expected after the fun keyword", func() []Edit { return []Edit{replaceEdit(t, leaf, " ")} })
				}
			case IDENTIFIER:
				ctx.emitFix(n, t.Start(leaf), "Space expected between the fun keyword and backtick", func() []Edit { return []Edit{insertAt(t.Start(leaf), " ")} })
			}
		}
	})

	register("FinalNewline", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		insert := cfg.Bool("insertFinalNewLine", true)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			n := t.TextLen(RootNode)
			if n == 0 {
				return
			}
			last := t.LastLeaf(RootNode)
			if insert {
				if !t.IsWhiteSpace(last) || t.IsWhiteSpaceWithoutNewline(last) {
					text := t.Str(RootNode)
					lastStart := floorCharBoundary(text, uint32(len(text)-1))
					ctx.emitFix(RootNode, lastStart, `File must end with a newline (\n)`, func() []Edit { return []Edit{insertAt(n, "\n")} })
				}
			} else if t.IsWhiteSpaceWithNewline(last) {
				ctx.emitFix(RootNode, t.Start(last), `Redundant newline (\n) at the end of file`, func() []Edit { return []Edit{removeEdit(t, last)} })
			}
		}), nil
	})
}

// commentInList is TypeArgumentComment / TypeParameterComment.
func commentInList(ctx *FileContext, element, list Kind, inside, inList string) {
	t := ctx.Tree
	for _, kind := range []Kind{EOL_COMMENT, BLOCK_COMMENT} {
		for _, n := range ctx.Nodes(kind) {
			p, ok := t.ParentOK(n)
			if !ok {
				continue
			}
			switch t.Kind(p) {
			case element:
				ctx.emit(n, t.Start(n), inside)
			case list:
				if prev, ok := t.KtPrevLeaf(n); !ok || !t.IsWhiteSpaceWithNewline(prev) {
					ctx.emit(n, t.Start(n), inList)
				}
			}
		}
	}
}
