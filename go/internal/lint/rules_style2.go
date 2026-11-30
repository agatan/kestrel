package lint

// The detekt style rules without type resolution, part 2 (see rules_style1.go).

import (
	"fmt"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	simple("AlsoCouldBeApply", func(ctx *FileContext) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none || t.Str(callee) != "also" {
				continue
			}
			lambda := none
			if las := lambdaArguments(t, call); len(las) == 1 {
				lambda = lambdaArgumentExpression(t, las[0])
			}
			if lambda == none {
				if args := valueArguments(t, call); len(args) == 1 {
					if e := argumentExpression(t, args[0]); e != none && t.Kind(e) == LAMBDA_EXPRESSION {
						lambda = e
					}
				}
			}
			if lambda == none {
				continue
			}
			body := bodyExpression(t, lambda)
			if body == none {
				continue
			}
			statements := blockStatements(t, body)
			all := true
			for _, s := range statements {
				r := none
				if k := t.Kind(s); k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION {
					r = receiverExpression(t, s)
				}
				if r == none || t.Str(r) != "it" {
					all = false
					break
				}
			}
			if len(statements) > 0 && all {
				ctx.Report(callee, "When an `also` block contains only `it`-started expressions, simplify it to the `apply` block.")
			}
		}
	})

	register("ForbiddenSuppress", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rules := cfg.StringList("rules", nil)
		return ruleFunc(func(ctx *FileContext) {
			if len(rules) == 0 {
				return
			}
			t := ctx.Tree
			for _, entry := range ctx.Nodes(ANNOTATION_ENTRY) {
				if n, ok := annotationShortName(t, entry); !ok || (n != "Suppress" && n != "SuppressWarnings") {
					continue
				}
				args := child(t, entry, VALUE_ARGUMENT_LIST)
				if args == none {
					continue
				}
				// The text of the first literal string entry of each argument.
				var forbidden []string
				for _, arg := range childrenOfKind(t, args, VALUE_ARGUMENT) {
					for l := range descendantsOfKind(t, arg, LITERAL_STRING_TEMPLATE_ENTRY) {
						if text := t.Str(l); text != "ForbiddenSuppress" && contains(rules, text) {
							forbidden = append(forbidden, `"`+text+`"`)
						}
						break
					}
				}
				if len(forbidden) == 0 {
					continue
				}
				noun := "rule "
				if len(forbidden) > 1 {
					noun = "rules "
				}
				ctx.Report(entry, "Cannot @Suppress "+noun+strings.Join(forbidden, ", ")+" due to the current configuration.")
			}
		}), nil
	})

	simple("CollapsibleIfStatements", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(IF) {
			if ifElse(t, n) != none {
				continue
			}
			if p := parent(t, n); p != none && (t.Kind(p) == THEN || t.Kind(p) == ELSE || t.Kind(p) == BODY) {
				continue
			}
			then := ifThen(t, n)
			if then == none {
				continue
			}
			if es := expressionChildren(t, then); len(es) == 1 && t.Kind(es[0]) == IF && ifElse(t, es[0]) == none {
				ctx.Report(n, "Two if statements which could be collapsed were detected. These statements can be merged to improve readability.")
			}
		}
	})

	simple("RedundantConstructorKeyword", func(ctx *FileContext) {
		t := ctx.Tree
		for _, constructor := range ctx.Nodes(PRIMARY_CONSTRUCTOR) {
			class := containingClassOrObject(t, constructor)
			if class == none || t.Kind(class) != CLASS {
				continue
			}
			if child(t, constructor, CONSTRUCTOR_KEYWORD) != none && modifierList(t, constructor) == none && !hasPreviousComment(t, constructor) {
				ctx.Report(constructor, "The `constructor` keyword on "+nameOrNull(t, class)+" is redundant and should be removed.")
			}
		}
	})

	simple("UseLet", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(IF) {
			c := ifCondition(t, n)
			if c == none || t.Kind(c) != BINARY_EXPRESSION {
				continue
			}
			if (isNullCheck(t, c, true) && isExpressionNull(t, ifThen(t, n))) || (isNullCheck(t, c, false) && isExpressionNull(t, ifElse(t, n))) {
				ctx.Report(n, "Use `?.let {}` instead of if/else with a null block when checking for nullable values")
			}
		}
	})

	register("ForbiddenImport", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		vs, err := valuesWithReason(meta, cfg, "forbiddenImports", nil)
		if err != nil {
			return nil, err
		}
		type forbiddenImport struct {
			re *JavaRegex
			v  ValueWithReason
		}
		var forbidden []forbiddenImport
		for _, v := range vs {
			r, err := pathGlobRegex(meta, "forbiddenImports", v.Value)
			if err != nil {
				return nil, err
			}
			forbidden = append(forbidden, forbiddenImport{r, v})
		}
		allowed, err := pathGlobRegexes(meta, cfg, "allowedImports", nil)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			if len(forbidden) == 0 {
				return
			}
			t := ctx.Tree
		imports:
			for _, d := range ctx.Nodes(IMPORT_DIRECTIVE) {
				imp, ok := importedFqName(t, d)
				if !ok {
					continue
				}
				for _, f := range forbidden {
					if !f.re.Matches(imp) {
						continue
					}
					for _, a := range allowed {
						if a.Matches(imp) {
							continue imports
						}
					}
					if f.v.HasReason {
						ctx.Report(d, "The import `"+imp+"` has been forbidden: "+f.v.Reason)
					} else {
						ctx.Report(d, "The import `"+imp+"` has been forbidden in the detekt config.")
					}
					continue imports
				}
			}
		}), nil
	})

	register("WildcardImport", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		var exclude []string
		for _, i := range cfg.StringList("excludeImports", []string{"java.util.*"}) {
			exclude = append(exclude, strings.ToLower(strings.TrimSuffix(strings.TrimPrefix(i, "*"), "*")))
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
		imports:
			for _, d := range ctx.Nodes(IMPORT_DIRECTIVE) {
				imp, ok := importPathStr(t, d)
				if !ok || !strings.Contains(imp, "*") {
					continue
				}
				lower := strings.ToLower(imp)
				for _, e := range exclude {
					if strings.Contains(lower, e) {
						continue imports
					}
				}
				ctx.Report(d, imp+" is a wildcard import. Replace it with fully qualified imports.")
			}
		}), nil
	})

	simple("RangeUntilInsteadOfRangeTo", func(ctx *FileContext) {
		t := ctx.Tree
		for _, bin := range ctx.Nodes(BINARY_EXPRESSION) {
			if op := operationReference(t, bin); op != none && t.Str(op) == ".." && isMinusOneExpression(t, binaryRight(t, bin)) {
				ctx.Report(bin, "`..` call can be replaced with `..<`")
			}
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if c := calleeExpression(t, call); c == none || t.Str(c) != "rangeTo" {
				continue
			}
			if args := valueArguments(t, call); len(args) == 1 && isMinusOneExpression(t, argumentExpression(t, args[0])) {
				ctx.Report(call, "`rangeTo` call can be replaced with `..<`")
			}
		}
	})

	simple("ProtectedMemberInFinalClass", func(ctx *FileContext) {
		t := ctx.Tree
		check := func(d NodeID) {
			jvmFinalize := t.Kind(d) == FUN && isJvmFinalizeFunction(t, d)
			if isProtected(t, d) && !isOverride(t, d) && !jvmFinalize {
				ctx.Report(d, "Member with protected visibility in final class is private. Consider using private or internal as modifier.")
			}
		}
		for _, kind := range []Kind{CLASS, ENUM_ENTRY} {
			for _, class := range ctx.Nodes(kind) {
				if isAbstract(t, class) || isOpen(t, class) || isSealed(t, class) || isEnum(t, class) {
					continue
				}
				// Companion objects are visited both as declarations and as companions (twice).
				if p := primaryConstructor(t, class); p != none {
					check(p)
				}
				for _, d := range bodyDeclarations(t, class) {
					check(d)
				}
				for _, c := range companionObjects(t, class) {
					check(c)
				}
			}
		}
	})

	register("ThrowsCount", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("max", 2)
		excludeGuards := cfg.Bool("excludeGuardClauses", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				var statements []NodeID
				if excludeGuards {
					statements = statementsSkippingGuardClauses(t, f, THROW)
				} else if b := bodyBlockExpression(t, f); b != none {
					statements = blockStatements(t, b)
				}
				count := int64(0)
				for _, s := range statements {
					for n, end := s, t.SubtreeEnd(s); n < end; n++ {
						if t.Kind(n) == THROW && strictParentOfKinds(t, n, FUN) == f {
							count++
						}
					}
				}
				if count > max {
					ctx.reportAtName(f, fmt.Sprintf("Too many throw statements in the function %s. The maximum number of allowed throw statements is %d.", nameAsSafeName(t, f), max))
				}
			}
		}), nil
	})
}

// hasPreviousComment: a comment among the trivia siblings directly preceding id.
func hasPreviousComment(t *Tree, id NodeID) bool {
	for c := prevSibling(t, id); c != none && t.Kind(c).IsTrivia(); c = prevSibling(t, c) {
		if t.Kind(c) != WHITE_SPACE {
			return true
		}
	}
	return false
}

func isExpressionNull(t *Tree, branch NodeID) bool {
	if branch == none {
		return false
	}
	statement := branch
	switch k := t.Kind(branch); {
	case k == BLOCK:
		s := blockStatements(t, branch)
		if len(s) != 1 {
			return false
		}
		statement = s[0]
	case constantKinds.Contains(k):
	default:
		return false
	}
	// KtPsiUtil.isNullConstant
	return t.Kind(deparenthesize(t, statement)) == NULL
}

// isMinusOneExpression: `left - 1` where 1 is a constant (not deparenthesized, like detekt).
func isMinusOneExpression(t *Tree, e NodeID) bool {
	if e == none || t.Kind(e) != BINARY_EXPRESSION || binaryLeft(t, e) == none || operationToken(t, e) != MINUS {
		return false
	}
	r := binaryRight(t, e)
	return r != none && constantKinds.Contains(t.Kind(r)) && t.Str(r) == "1"
}
