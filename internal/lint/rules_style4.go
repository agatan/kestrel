package lint

// The detekt style rules without type resolution, part 4 (see rules_style1.go).

import (
	"sort"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// modifierOrder is the subset of KtTokens.MODIFIER_KEYWORDS_ARRAY in the expected order.
var modifierOrder = []Kind{PUBLIC_KEYWORD, PROTECTED_KEYWORD, PRIVATE_KEYWORD, INTERNAL_KEYWORD, EXPECT_KEYWORD, ACTUAL_KEYWORD,
	FINAL_KEYWORD, OPEN_KEYWORD, ABSTRACT_KEYWORD, SEALED_KEYWORD, CONST_KEYWORD, EXTERNAL_KEYWORD, OVERRIDE_KEYWORD,
	LATEINIT_KEYWORD, TAILREC_KEYWORD, VARARG_KEYWORD, SUSPEND_KEYWORD, INNER_KEYWORD, ENUM_KEYWORD, ANNOTATION_KEYWORD,
	FUN_KEYWORD, COMPANION_KEYWORD, INLINE_KEYWORD, VALUE_KEYWORD, INFIX_KEYWORD, OPERATOR_KEYWORD, DATA_KEYWORD}

func modifierOrderIndex(k Kind) int {
	for i, x := range modifierOrder {
		if x == k {
			return i
		}
	}
	return -1
}

func init() {
	register("LoopWithTooManyJumpStatements", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("maxJumpCount", 1)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			const msg = "The loop contains more than one break or continue statement. The code should be refactored to increase readability."
			for _, kind := range []Kind{FOR, WHILE, DO_WHILE} {
				for _, l := range ctx.Nodes(kind) {
					count := int64(0)
					if b := loopBody(t, l); b != none {
						// Not descending into nested loops (b itself is skipped when a loop).
						for i, end := b, t.SubtreeEnd(b); i < end; {
							k := t.Kind(i)
							if isLoopKind(k) {
								i = t.SubtreeEnd(i)
								continue
							}
							if k == BREAK || k == CONTINUE {
								count++
							}
							i++
						}
					}
					if count <= max {
						continue
					}
					kw := DO_KEYWORD
					switch kind {
					case FOR:
						kw = FOR_KEYWORD
					case WHILE:
						kw = WHILE_KEYWORD
					}
					if k := child(t, l, kw); k != none {
						ctx.ReportRange(l, t.Start(k), t.End(k), msg)
					} else {
						ctx.Report(l, msg)
					}
				}
			}
		}), nil
	})

	simple("ModifierOrder", func(ctx *FileContext) {
		t := ctx.Tree
		for _, list := range ctx.Nodes(MODIFIER_LIST) {
			var modifiers []NodeID
			for c := range children(t, list) {
				if t.Kind(c).IsModifierKeyword() {
					modifiers = append(modifiers, c)
				}
			}
			if len(modifiers) < 2 {
				continue
			}
			sorted := append([]NodeID(nil), modifiers...)
			// Stable sort, like Kotlin's sortedWith.
			sort.SliceStable(sorted, func(i, j int) bool {
				return modifierOrderIndex(t.Kind(sorted[i])) < modifierOrderIndex(t.Kind(sorted[j]))
			})
			differs := false
			texts := make([]string, len(sorted))
			for i := range sorted {
				differs = differs || t.Kind(sorted[i]) != t.Kind(modifiers[i])
				texts[i] = t.Str(sorted[i])
			}
			if differs {
				ctx.Report(list, "Modifier order should be: "+strings.Join(texts, " "))
			}
		}
	})

	register("TrimMultilineRawString", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		methods := cfg.StringList("trimmingMethods", []string{"trimIndent", "trimMargin"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, s := range ctx.Nodes(STRING_TEMPLATE) {
				text := t.Str(s)
				if !strings.HasPrefix(text, `"""`) || !strings.HasSuffix(text, `"""`) {
					continue
				}
				lineBreak := false
				for _, e := range childrenOfKind(t, s, LITERAL_STRING_TEMPLATE_ENTRY) {
					lineBreak = lineBreak || strings.Contains(t.Str(e), "\n")
				}
				if lineBreak && !isTrimmed(t, s, methods) && !isExpectedAsConstant(t, s) {
					ctx.Report(s, "Multiline raw strings should be followed by `trimMargin()` or `trimIndent()`")
				}
			}
		}), nil
	})

	register("ExpressionBodySyntax", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		includeLineWrapping := cfg.Bool("includeLineWrapping", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			check := func(declaration NodeID) {
				body := bodyExpression(t, declaration)
				if body == none || t.Kind(body) != BLOCK {
					return
				}
				s := blockStatements(t, body)
				if len(s) != 1 || t.Kind(s[0]) != RETURN {
					return
				}
				stmt := s[0]
				// containsReturnStmtsInNullableArguments() || containsReturnInWhenExpressions()
				for _, r := range descendantsOrSelfOfKind(t, stmt, RETURN) {
					if p := parent(t, r); p != none && (t.Kind(p) == WHEN_ENTRY || (t.Kind(p) == BINARY_EXPRESSION && operationToken(t, p) == ELVIS)) {
						return
					}
				}
				wrapped := false
				for _, c := range psiChildren(t, stmt) {
					wrapped = wrapped || strings.Contains(t.Str(c), "\n")
				}
				if includeLineWrapping || !wrapped {
					ctx.Report(stmt, "Functions with exact one statement, the return statement, can be rewritten with ExpressionBodySyntax.")
				}
			}
			for _, p := range ctx.Nodes(PROPERTY) {
				for _, getter := range []bool{true, false} {
					if a := propertyAccessor(t, p, getter); a != none {
						check(a)
					}
				}
			}
			for _, f := range ctx.Nodes(FUN) {
				check(f)
			}
		}), nil
	})

	register("FunctionOnlyReturningConstant", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreOverridable := cfg.Bool("ignoreOverridableFunction", true)
		ignoreActual := cfg.Bool("ignoreActualFunction", true)
		excluded, err := pathGlobRegexes(meta, cfg, "excludedFunctions", nil)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				c := strictParentOfKinds(t, f, CLASS)
				overridable := isOverride(t, f) || isOpen(t, f) || (c != none && isInterface(t, c))
				if (ignoreOverridable && overridable) || (ignoreActual && hasModifier(t, f, ACTUAL_KEYWORD)) {
					continue
				}
				if n, ok := name(t, f); ok {
					ex := false
					for _, r := range excluded {
						ex = ex || r.Matches(n)
					}
					if ex {
						continue
					}
				}
				if isReturningAConstant(t, f) {
					ctx.reportAtName(f, nameAsSafeName(t, f)+" is returning a constant. Prefer declaring a constant instead.")
				}
			}
		}), nil
	})
}

// descendantsOrSelfOfKind is descendantsOfKind including id itself.
func descendantsOrSelfOfKind(t *Tree, id NodeID, kind Kind) []NodeID {
	var out []NodeID
	for d, end := id, t.SubtreeEnd(id); d < end; d++ {
		if t.Kind(d) == kind {
			out = append(out, d)
		}
	}
	return out
}

// isTrimmed: `"""...""".method()` with the string as direct receiver.
func isTrimmed(t *Tree, s NodeID, methods []string) bool {
	q := parent(t, s)
	if q == none || (t.Kind(q) != DOT_QUALIFIED_EXPRESSION && t.Kind(q) != SAFE_ACCESS_EXPRESSION) || receiverExpression(t, q) != s {
		return false
	}
	c := selectorExpression(t, q)
	if c == none || t.Kind(c) != CALL_EXPRESSION {
		return false
	}
	callee := calleeExpression(t, c)
	return callee != none && contains(methods, t.Str(callee))
}

// isExpectedAsConstant: const initializer, annotation argument or annotation constructor default.
func isExpectedAsConstant(t *Tree, s NodeID) bool {
	if p := strictParentOfKinds(t, s, PROPERTY); p != none && initializer(t, p) == s && hasModifier(t, p, CONST_KEYWORD) {
		return true
	}
	if arg := strictParentOfKinds(t, s, VALUE_ARGUMENT); arg != none && argumentExpression(t, arg) == s {
		if l := parent(t, arg); l != none {
			if e := parent(t, l); e != none && t.Kind(e) == ANNOTATION_ENTRY {
				return true
			}
		}
	}
	if param := strictParentOfKinds(t, s, VALUE_PARAMETER); param != none && defaultValue(t, param) == s {
		if l := parent(t, param); l != none {
			if ctor := parent(t, l); ctor != none && t.Kind(ctor) == PRIMARY_CONSTRUCTOR {
				if class := parent(t, ctor); class != none && t.Kind(class) == CLASS && isAnnotationClass(t, class) {
					return true
				}
			}
		}
	}
	return false
}

func isConstantExpression(t *Tree, e NodeID) bool {
	switch t.Kind(e) {
	case NULL, BOOLEAN_CONSTANT, FLOAT_CONSTANT, CHARACTER_CONSTANT, INTEGER_CONSTANT:
		return true
	case STRING_TEMPLATE:
		return !hasInterpolation(t, e)
	}
	return false
}

func isReturningAConstant(t *Tree, f NodeID) bool {
	body := bodyExpression(t, f)
	if body == none {
		return false
	}
	if isConstantExpression(t, body) {
		return true
	}
	cs := psiChildren(t, body)
	if len(cs) != 1 || t.Kind(cs[0]) != RETURN {
		return false
	}
	e := returnedExpression(t, cs[0])
	return e != none && isConstantExpression(t, e)
}
