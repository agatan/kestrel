package lint

// ktlint rules, part 6 (see ktlint_rules1.go).

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// contextListWrapping is the shared logic of ContextReceiverMapping (receivers) and
// ContextReceiverListWrapping (context parameters).
type contextListWrapping struct {
	ic       *indentConfig
	maxLen   int
	noun     string // "context receiver" / "context parameter"
	item     Kind   // CONTEXT_RECEIVER / VALUE_PARAMETER
	ftOwner  Kind   // the ancestor above the VALUE_PARAMETER_LIST that exempts function types (0: none)
	receiver bool
}

func (r *contextListWrapping) functionTypeInValueParameterList(t *Tree, n NodeID) bool {
	cur := n
	for _, k := range []Kind{FUNCTION_TYPE, TYPE_REFERENCE, VALUE_PARAMETER, VALUE_PARAMETER_LIST} {
		p, ok := t.ParentOK(cur)
		if !ok || t.Kind(p) != k {
			return false
		}
		cur = p
	}
	if r.ftOwner == 0 {
		return true
	}
	p, ok := t.ParentOK(cur)
	return ok && t.Kind(p) == r.ftOwner
}

func (r *contextListWrapping) visitList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	if !r.functionTypeInValueParameterList(t, n) {
		after, ok := t.KtNextLeafMatching(t.LastLeaf(n), func(l NodeID) bool { return !t.IsWhiteSpaceWithoutNewline(l) && !t.IsPartOfComment(l) })
		if ok && !t.IsWhiteSpaceWithNewline(after) {
			ctx.emitFix(n, t.Start(after), "Expected a newline after the "+r.noun, func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, t.FirstLeaf(after), r.ic.parentIndentOf(t, n))}
			})
		}
	}
	if !t.TextContains(n, '\n') && UTF16Len(t.KtIndentWithoutNewline(n))+UTF16Len(t.Str(n)) > r.maxLen {
		for _, item := range childrenOfKind(t, n, r.item) {
			ctx.emitFix(n, t.Start(item), "Newline expected before "+r.noun+" as max line length is violated", func() []Edit {
				if p, ok := t.KtPrevLeaf(item); ok {
					return []Edit{upsertWhitespaceAfter(t, p, r.ic.childIndentOf(t, n))}
				}
				return nil
			})
		}
		if rpar, ok := t.FindChild(n, RPAR); ok {
			ctx.emitFix(n, t.Start(rpar), "Newline expected before closing parenthesis as max line length is violated", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, rpar, t.KtIndent(n))}
			})
		}
	}
}

func (r *contextListWrapping) visitTypeArguments(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	text := ""
	if p, ok := t.ParentOK(n); ok {
		text = t.Str(p)
	}
	if strings.Contains(text, "\n") || UTF16Len(t.KtIndentWithoutNewline(n))+UTF16Len(text) <= r.maxLen {
		return
	}
	for _, p := range childrenOfKind(t, n, TYPE_PROJECTION) {
		ctx.emitFix(n, t.Start(p), "Newline expected before "+r.noun+" type projection as max line length is violated", func() []Edit {
			return []Edit{upsertWhitespaceBefore(t, p, r.ic.childIndentOf(t, n))}
		})
	}
	if gt, ok := t.FindChild(n, GT); ok {
		ctx.emitFix(n, t.Start(gt), "Newline expected before closing angle bracket as max line length is violated", func() []Edit {
			return []Edit{upsertWhitespaceBefore(t, gt, r.ic.childIndentOf(t, n))}
		})
	}
}

func (r *contextListWrapping) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, n := range ctx.Nodes(CONTEXT_PARAMETER_LIST) {
		if _, has := t.FindChild(n, CONTEXT_RECEIVER); has == r.receiver {
			r.visitList(ctx, n)
		}
	}
	anc := CONTEXT_PARAMETER_LIST
	if r.receiver {
		anc = CONTEXT_RECEIVER
	}
	for _, n := range ctx.Nodes(TYPE_ARGUMENT_LIST) {
		if _, ok := t.AncestorOfKind(n, anc); ok {
			r.visitTypeArguments(ctx, n)
		}
	}
}

// trimBeforeLastLine is the text from its last newline on.
func trimBeforeLastLine(text string) string {
	if i := strings.LastIndexByte(text, '\n'); i >= 0 {
		return text[i:]
	}
	return text
}

func init() {
	register("ContextReceiverMapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return &contextListWrapping{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg), noun: "context receiver", item: CONTEXT_RECEIVER, receiver: true}, nil
	})
	register("ContextReceiverListWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return &contextListWrapping{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg), noun: "context parameter", item: VALUE_PARAMETER, ftOwner: FUN}, nil
	})

	ktSimple("SpacingAroundAngleBrackets", func(ctx *FileContext) {
		t := ctx.Tree
		visit := func(n NodeID) {
			if open, ok := t.FirstChild(n); ok {
				// Rogue spacing before `<`, unless after val/var/fun (`fun <T> f()`).
				if b, ok := prevLeafIf(t, open, t.IsWhiteSpace); ok {
					if l, ok := t.KtPrevLeaf(b); !(ok && (t.Kind(l) == VAL_KEYWORD || t.Kind(l) == VAR_KEYWORD || t.Kind(l) == FUN_KEYWORD)) {
						ctx.emitFix(n, t.Start(b), `Unexpected spacing before "<"`, func() []Edit { return []Edit{removeEdit(t, b)} })
					}
				}
				if a, ok := nextLeafIf(t, open, t.IsWhiteSpace); ok {
					if t.IsWhiteSpaceWithoutNewline(a) {
						ctx.emitFix(n, t.Start(a), `Unexpected spacing after "<"`, func() []Edit { return []Edit{removeEdit(t, a)} })
					} else if nl := trimBeforeLastLine(t.Str(a)); nl != t.Str(a) {
						ctx.emitFix(n, t.Start(a), `Single newline expected after "<"`, func() []Edit { return []Edit{replaceEdit(t, a, nl)} })
					}
				}
			}
			if closing, ok := t.LastChild(n); ok {
				if b, ok := prevLeafIf(t, closing, t.IsWhiteSpace); ok {
					if t.IsWhiteSpaceWithoutNewline(b) {
						ctx.emitFix(n, t.Start(b), `Unexpected spacing before ">"`, func() []Edit { return []Edit{removeEdit(t, b)} })
					} else if nl := trimBeforeLastLine(t.Str(b)); nl != t.Str(b) {
						ctx.emitFix(n, t.Start(b), `Single newline expected before ">"`, func() []Edit { return []Edit{replaceEdit(t, b, nl)} })
					}
				}
			}
		}
		for _, n := range ctx.Nodes(TYPE_PARAMETER_LIST) {
			visit(n)
		}
		for _, n := range ctx.Nodes(TYPE_ARGUMENT_LIST) {
			visit(n)
		}
	})

	register("TrailingCommaOnCallSite", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allow := boolWithAndroidVariant(cfg, "useTrailingCommaOnCallSite", true, false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			isMultiline := func(n NodeID) bool {
				if t.Kind(n) == VALUE_ARGUMENT_LIST {
					arg, ok := t.FindChild(n, VALUE_ARGUMENT)
					if !ok {
						return false
					}
					_, ok = t.NextSiblingMatching(arg, t.IsWhiteSpaceWithNewline)
					return ok
				}
				return t.TextContains(n, '\n')
			}
			report := func(n, inspect NodeID) {
				comma, hasComma := NodeID(0), false
				if p, ok := t.KtPrevLeaf(inspect); ok {
					c, ok := p, true
					if !t.IsCode(p) {
						c, ok = t.KtPrevCodeLeaf(p)
					}
					if ok && t.Kind(c) == COMMA {
						comma, hasComma = c, true
					}
				}
				text := t.Str(inspect)
				if isMultiline(n) {
					switch {
					case hasComma && !allow:
						ctx.emitFix(n, t.Start(comma), `Unnecessary trailing comma before "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, comma)} })
					case !hasComma && allow:
						prev, ok := t.KtPrevCodeLeaf(inspect)
						if !ok {
							return
						}
						ctx.emitFix(n, t.End(prev), `Missing trailing comma before "`+text+`"`, func() []Edit {
							if s, ok := t.PrevCodeSibling(inspect); ok {
								return []Edit{insertAt(t.End(s), ",")}
							}
							return nil
						})
					}
				} else if hasComma {
					ctx.emitFix(n, t.Start(comma), `Unnecessary trailing comma before "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, comma)} })
				}
			}
			lastChildOfKind := func(n NodeID, k Kind) (NodeID, bool) {
				var last NodeID
				found := false
				for c := range children(t, n) {
					if t.Kind(c) == k {
						last, found = c, true
					}
				}
				return last, found
			}
			for _, k := range []Kind{COLLECTION_LITERAL_EXPRESSION, INDICES} {
				for _, n := range ctx.Nodes(k) {
					if i, ok := lastChildOfKind(n, RBRACKET); ok {
						report(n, i)
					}
				}
			}
			for _, n := range ctx.Nodes(TYPE_ARGUMENT_LIST) {
				if i, ok := t.FindChild(n, GT); ok {
					report(n, i)
				}
			}
			for _, n := range ctx.Nodes(VALUE_ARGUMENT_LIST) {
				if p, ok := t.ParentOK(n); ok && t.Kind(p) == FUNCTION_LITERAL {
					continue
				}
				if i, ok := lastChildOfKind(n, RPAR); ok {
					report(n, i)
				}
			}
		}), nil
	})

	register("EnumEntryNameCase", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		pattern, msg := "[A-Z]([A-Za-z0-9]*|[A-Z_0-9]*)", `Enum entry name should be uppercase underscore-separated names like "ENUM_ENTRY" or upper camel-case like "EnumEntry"`
		switch strings.ToLower(cfg.String("enumEntryNameCasing", "upper_or_camel_cases")) {
		case "upper_cases":
			pattern, msg = "[A-Z][A-Z_0-9]*", `Enum entry name should be uppercase underscore-separated names like "ENUM_ENTRY"`
		case "camel_cases":
			pattern, msg = "[A-Z]([A-Za-z0-9]*)", `Enum entry name should be upper camel-case like "EnumEntry"`
		}
		re := regexIgnoringDiacritics(pattern)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(ENUM_ENTRY) {
				if id, ok := t.FindChild(n, IDENTIFIER); ok && !re.MatchString(unquote(t.Str(id))) {
					ctx.emit(n, t.Start(n), msg)
				}
			}
		}), nil
	})

	register("TryCatchFinallySpacing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			isTCF := func(n NodeID) bool {
				p, ok := t.ParentOK(n)
				return ok && (t.Kind(p) == TRY || t.Kind(p) == CATCH || t.Kind(p) == FINALLY)
			}
			for _, k := range []Kind{EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT} {
				for _, c := range ctx.Nodes(k) {
					if isTCF(c) {
						ctx.emit(c, t.Start(c), "No comment expected at this location")
					}
				}
			}
			for _, n := range ctx.Nodes(BLOCK) {
				if !isTCF(n) {
					continue
				}
				lbrace, hasL := t.FindChild(n, LBRACE)
				if hasL {
					if x, ok := t.NextSiblingMatching(lbrace, func(s NodeID) bool { return !t.IsPartOfComment(s) }); ok && !strings.HasPrefix(t.Str(x), "\n") {
						ctx.emitFix(n, t.Start(lbrace)+1, "Expected a newline after '{'", func() []Edit {
							return []Edit{upsertWhitespaceAfter(t, lbrace, ic.siblingIndentOf(t, n))}
						})
					}
				}
				if rbrace, ok := t.FindChild(n, RBRACE); ok {
					if p, ok := t.PrevSiblingMatching(rbrace, func(s NodeID) bool { return !t.IsPartOfComment(s) }); ok && !strings.HasPrefix(t.Str(p), "\n") {
						ctx.emitFix(n, t.Start(rbrace), "Expected a newline before '}'", func() []Edit {
							if hasL && p == lbrace {
								// ktlint fixes the `{` first, leaving the `}` unchanged.
								return nil
							}
							return []Edit{upsertWhitespaceBefore(t, rbrace, ic.parentIndentOf(t, n))}
						})
					}
				}
			}
			for _, k := range []Kind{CATCH, FINALLY} {
				for _, n := range ctx.Nodes(k) {
					prev, ok := t.KtPrevLeafMatching(n, func(l NodeID) bool { return !t.IsPartOfComment(l) })
					if !ok || t.Str(prev) == " " {
						continue
					}
					name := "finally"
					if k == CATCH {
						name = "catch"
					}
					ctx.emitFix(n, t.Start(n), "A single space is required before '"+name+"'", func() []Edit {
						return []Edit{upsertWhitespaceBefore(t, n, " ")}
					})
				}
			}
		}), nil
	})
}
