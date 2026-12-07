package lint

// The detekt style rules without type resolution, part 3 (see rules_style1.go).

import (
	"strings"
	"unicode"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("UseIfInsteadOfWhen", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreDecl := cfg.Bool("ignoreWhenContainingVariableDeclaration", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, w := range ctx.Nodes(WHEN) {
				// subjectExpression is KtProperty: `when (val x = ...)`.
				if ignoreDecl && child(t, w, PROPERTY) != none {
					continue
				}
				entries := childrenOfKind(t, w, WHEN_ENTRY)
				if len(entries) != 2 {
					continue
				}
				// elseExpression: the expression of the first `else` entry.
				elseExpr := none
				for _, e := range entries {
					if child(t, e, ELSE_KEYWORD) != none {
						elseExpr = firstExpressionChild(t, e)
						break
					}
				}
				multi := false
				for _, e := range entries {
					n := 0
					for c := range children(t, e) {
						switch t.Kind(c) {
						case WHEN_CONDITION_EXPRESSION, WHEN_CONDITION_IS_PATTERN, WHEN_CONDITION_IN_RANGE:
							n++
						}
					}
					multi = multi || n > 1
				}
				if elseExpr != none && !multi {
					ctx.Report(w, "Prefer using 'if' for binary conditions instead of 'when'.")
				}
			}
		}), nil
	})

	register("DataClassContainsFunctions", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		prefixes := cfg.StringList("conversionFunctionPrefix", []string{"to"})
		allowOperators := cfg.Bool("allowOperators", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, class := range ctx.Nodes(CLASS) {
				if !isData(t, class) {
					continue
				}
			functions:
				for _, f := range bodyDeclarations(t, class) {
					if t.Kind(f) != FUN || isOverride(t, f) {
						continue
					}
					if n, ok := name(t, f); ok {
						for _, p := range prefixes {
							if strings.HasPrefix(n, p) {
								continue functions
							}
						}
					}
					if allowOperators && hasModifier(t, f, OPERATOR_KEYWORD) {
						continue
					}
					ctx.reportAtName(f, "The data class "+nameOrNull(t, class)+" contains functions which are not registered conversion functions. The offending method is called "+nameOrNull(t, f))
				}
			}
		}), nil
	})

	simple("SafeCast", func(ctx *FileContext) {
		t := ctx.Tree
		single := func(e NodeID) NodeID {
			if e == none || t.Kind(e) != BLOCK {
				return e
			}
			cs := psiChildren(t, e)
			if len(cs) == 1 && isExpression(t.Kind(cs[0])) {
				return cs[0]
			}
			return none
		}
		ifElseNull := func(then, els NodeID, identifier string) bool {
			a, b := single(then), single(els)
			return a != none && t.Str(a) == identifier && b != none && t.Kind(b) == NULL
		}
		for _, n := range ctx.Nodes(IF) {
			c := ifCondition(t, n)
			if c == none || t.Kind(c) != IS_EXPRESSION {
				continue
			}
			lhs := firstExpressionChild(t, c)
			if lhs == none || t.Kind(lhs) != REFERENCE_EXPRESSION {
				continue
			}
			id := t.Str(lhs)
			then, els := ifThen(t, n), ifElse(t, n)
			result := false
			if operationToken(t, c) == NOT_IS {
				result = ifElseNull(els, then, id)
			} else {
				result = ifElseNull(then, els, id)
			}
			if result {
				ctx.Report(n, "This cast should be replaced with a safe cast: as?")
			}
		}
	})

	simple("MandatoryBracesLoops", func(ctx *FileContext) {
		t := ctx.Tree
		const msg = "A multi-line loop was found that does not have braces. These should be added to improve readability."
		lineBreakAfter := func(from NodeID) bool {
			for s := from; s != none; s = nextSibling(t, s) {
				if t.Kind(s) == WHITE_SPACE && strings.Contains(t.Str(s), "\n") {
					return true
				}
			}
			return false
		}
		reportAt := func(body, loop NodeID) {
			if body == none {
				body = loop
			}
			ctx.Report(body, msg)
		}
		for _, kind := range []Kind{FOR, WHILE} {
			for _, loop := range ctx.Nodes(kind) {
				body := loopBody(t, loop)
				if body != none && t.Kind(body) == BLOCK {
					continue
				}
				if rpar := child(t, loop, RPAR); rpar != none && lineBreakAfter(nextSibling(t, rpar)) {
					reportAt(body, loop)
				}
			}
		}
		for _, loop := range ctx.Nodes(DO_WHILE) {
			body := loopBody(t, loop)
			if (body != none && t.Kind(body) == BLOCK) || !spansMultipleCodeLines(t, loop) {
				continue
			}
			// detekt inspects the siblings following the do-while expression itself.
			if lineBreakAfter(nextSibling(t, loop)) {
				reportAt(body, loop)
			}
		}
	})

	simple("SpacingAfterPackageAndImports", func(ctx *FileContext) {
		t := ctx.Tree
		if packageName(t) == "" {
			return
		}
		importList := child(t, RootNode, IMPORT_LIST)
		if importList == none || child(t, importList, IMPORT_DIRECTIVE) == none {
			return
		}
		check := func(element NodeID, message string) {
			if strings.Count(t.Str(element), "\n") != 2 {
				// Whitespace is reported on its parent KtElement (the file).
				owner := element
				if t.Kind(element) == WHITE_SPACE {
					owner = parent(t, element)
				}
				ctx.ReportRange(owner, t.Start(element), t.End(element), message)
			}
		}
		if prev := prevSibling(t, importList); prev != none {
			if (t.Kind(prev) == PACKAGE_DIRECTIVE && t.Str(prev) != "") || t.Kind(prev) == WHITE_SPACE {
				check(prev, "There should be exactly one empty line in between the package declaration and the list of imports.")
			}
		}
		ktElement := none
		for s := nextSibling(t, importList); s != none; s = nextSibling(t, s) {
			if isKtElement(t.Kind(s)) {
				ktElement = s
				break
			}
		}
		next := nextSibling(t, importList)
		if ktElement == none || next == none {
			return
		}
		if t.Kind(next) == WHITE_SPACE || isKtElement(t.Kind(next)) {
			n := "the declaration"
			if isNamedDeclaration(t.Kind(ktElement)) {
				if x, ok := name(t, ktElement); ok {
					n = x
				}
			}
			check(next, "There should be exactly one empty line in between the list of imports and the declaration of "+n+".")
		}
	})

	simple("UseArrayLiteralsInAnnotations", func(ctx *FileContext) {
		t := ctx.Tree
		const msg = "Array literals [...] should be preferred as they are more readable than `arrayOf(...)` expressions."
		isArrayOf := func(e NodeID) bool {
			if e == none || t.Kind(e) != CALL_EXPRESSION {
				return false
			}
			c := calleeExpression(t, e)
			if c == none {
				return false
			}
			switch t.Str(c) {
			case "booleanArrayOf", "charArrayOf", "byteArrayOf", "shortArrayOf", "intArrayOf", "longArrayOf", "floatArrayOf",
				"doubleArrayOf", "ubyteArrayOf", "ushortArrayOf", "uintArrayOf", "ulongArrayOf", "arrayOf":
				return true
			}
			return false
		}
		for _, entry := range ctx.Nodes(ANNOTATION_ENTRY) {
			for _, a := range valueArguments(t, entry) {
				if isArrayOf(argumentExpression(t, a)) {
					ctx.Report(a, msg)
				}
			}
		}
		for _, constructor := range ctx.Nodes(PRIMARY_CONSTRUCTOR) {
			if c := strictParentOfKinds(t, constructor, CLASS); c == none || !isAnnotationClass(t, c) {
				continue
			}
			for _, p := range valueParameters(t, constructor) {
				if d := defaultValue(t, p); isArrayOf(d) {
					ctx.Report(d, msg)
				}
			}
		}
	})

	simple("UtilityClassWithPublicConstructor", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{CLASS, ENUM_ENTRY} {
			for _, class := range ctx.Nodes(kind) {
				if isInterface(t, class) || len(superTypeListEntries(t, class)) > 0 || isAnnotationClass(t, class) || isSealed(t, class) {
					continue
				}
				if !hasOnlyUtilityClassMembers(t, bodyDeclarations(t, class)) {
					continue
				}
				n := nameAsSafeName(t, class)
				if hasConstructorWithoutParameters(t, class, true) {
					ctx.Report(class, "The class "+n+" only contains utility functions. Consider defining it as an object.")
				} else if isOpen(t, class) && hasConstructorWithoutParameters(t, class, false) {
					ctx.Report(class, "The utility class "+n+" should be final.")
				}
			}
		}
	})

	simple("UnnecessaryBackticks", func(ctx *FileContext) {
		t := ctx.Tree
		for _, ident := range ctx.Nodes(IDENTIFIER) {
			// detekt visits the direct children of every KtElement (error elements are not).
			p, ok := t.ParentOK(ident)
			if !ok || t.Kind(p) == ERROR_ELEMENT {
				continue
			}
			if hasUnnecessaryBackticks(t, ident) {
				ctx.ReportRange(p, t.Start(ident), t.End(ident), "Backticks are unnecessary.")
			}
		}
	})
}

func hasOnlyUtilityClassMembers(t *Tree, declarations []NodeID) bool {
	if len(declarations) == 0 {
		return false
	}
	companion, candidate := false, true
	for _, d := range declarations {
		if isCompanion(t, d) {
			companion = true
		} else if k := t.Kind(d); k != SECONDARY_CONSTRUCTOR && k != CLASS_INITIALIZER {
			candidate = false
		}
	}
	return companion && candidate
}

func hasConstructorWithoutParameters(t *Tree, class NodeID, public bool) bool {
	if p := primaryConstructor(t, class); p != none {
		return isPublic(t, p) == public && len(valueParameters(t, p)) == 0
	}
	sc := secondaryConstructors(t, class)
	if len(sc) == 0 {
		return true
	}
	for _, c := range sc {
		if isPublic(t, c) == public && len(valueParameters(t, c)) == 0 {
			return true
		}
	}
	return false
}

// hardKeywords are KtTokens.KEYWORDS as text.
var hardKeywords = []string{"package", "as", "typealias", "class", "interface", "this", "super", "val", "var", "fun", "for", "null",
	"true", "false", "is", "in", "throw", "return", "break", "continue", "object", "if", "else", "while", "do", "try", "when", "!in",
	"!is", "as?", "typeof"}

func hasUnnecessaryBackticks(t *Tree, ident NodeID) bool {
	text := t.Str(ident)
	if len(text) < 2 || text[0] != '`' || text[len(text)-1] != '`' {
		return false
	}
	unquoted := text[1 : len(text)-1]
	if !isKotlinIdentifier(unquoted) || contains(hardKeywords, unquoted) || strings.Trim(unquoted, "_") == "" {
		return false
	}
	// canPlaceAfterSimpleNameEntry: the following text does not continue the identifier.
	if e := strictParentOfKinds(t, ident, SHORT_STRING_TEMPLATE_ENTRY); e != none {
		if next := nextSibling(t, e); next != none {
			for _, r := range t.Str(next) {
				// Character.isJavaIdentifierPart, approximated with alphanumerics, `_` and `$`.
				return !(unicode.IsLetter(r) || unicode.IsDigit(r) || unicode.In(r, unicode.Nl, unicode.Other_Alphabetic, unicode.Nd, unicode.No) || r == '_' || r == '$')
			}
		}
	}
	return true
}

// isKotlinIdentifier is psiUtil String.isIdentifier(): the lexer produces exactly one IDENTIFIER.
func isKotlinIdentifier(s string) bool {
	toks, err := Tokenize([]byte(s))
	return err == nil && toks.Len() == 1 && toks.Kinds[0] == IDENTIFIER
}
