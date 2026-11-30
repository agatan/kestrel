package lint

// ktlint naming rules (ClassName, PropertyName, FunctionName, BackingPropertyNaming) and
// ArgumentListWrapping (see ktlint_rules1.go for the license).

import (
	"regexp"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// ktKeywords are the debug names of KtTokens.KEYWORDS and SOFT_KEYWORDS without uppercase ones.
var ktKeywords = []string{"package", "as", "typealias", "class", "interface", "this", "super", "val", "var", "fun", "for", "null",
	"true", "false", "is", "in", "throw", "return", "break", "continue", "object", "if", "else", "while", "do", "try", "when", "typeof",
	"file", "import", "where", "by", "get", "set", "abstract", "enum", "contract", "open", "inner", "override", "private", "public",
	"internal", "protected", "catch", "finally", "out", "final", "vararg", "reified", "dynamic", "companion", "constructor", "init",
	"sealed", "field", "property", "receiver", "param", "setparam", "delegate", "all", "lateinit", "data", "inline", "noinline",
	"tailrec", "external", "annotation", "crossinline", "const", "operator", "infix", "suspend", "expect", "actual", "value",
	"context", "error"}

// isTokenKeywordBetweenBackticks is isTokenKeywordBetweenBackticks() on an IDENTIFIER's text.
func isTokenKeywordBetweenBackticks(text string) bool { return contains(ktKeywords, unquote(text)) }

var (
	validClassNameRegexp       = regexIgnoringDiacritics("[A-Z][A-Za-z0-9]*")
	lowerCamelCaseRegexp       = regexIgnoringDiacritics("[a-z][a-zA-Z0-9]*")
	backingPropertyRegexp      = regexIgnoringDiacritics("_[a-z][a-zA-Z0-9]*")
	validFunctionNameRegexp    = regexp.MustCompile(`^\p{Ll}[\p{Lu}\p{Ll}0-9]*$`)
	validTestFunctionNameRegex = regexp.MustCompile("^(?:(`[^\n\r\u0085  ]*`)|(\\p{Ll}[\\p{Lu}\\p{Ll}0-9_]*))$")
)

// importPathText is KtImportDirective.importPath.pathStr for FunctionName.
func importPathText(t *Tree, imp NodeID) string {
	var b strings.Builder
	seenKeyword := false
	for c := range children(t, imp) {
		switch k := t.Kind(c); {
		case k == IMPORT_KEYWORD:
			seenKeyword = true
		case k == IMPORT_ALIAS:
			return b.String()
		case seenKeyword:
			for d, end := c, t.SubtreeEnd(c); d < end; d++ {
				if !t.IsLeaf(d) || !t.IsCode(d) {
					continue
				}
				switch t.Kind(d) {
				case IDENTIFIER:
					b.WriteString(unquote(t.Str(d)))
				case DOT, MUL:
					b.WriteString(t.Str(d))
				}
			}
		}
	}
	return b.String()
}

func init() {
	ktSimple("ClassName", func(ctx *FileContext) {
		t := ctx.Tree
		// allowBacktickedClassName is set by the first JUnit Jupiter import.
		junit, hasJunit := NodeID(0), false
		for _, imp := range ctx.Nodes(IMPORT_DIRECTIVE) {
			if dqe, ok := t.FindChild(imp, DOT_QUALIFIED_EXPRESSION); ok && strings.HasPrefix(t.Str(dqe), "org.junit.jupiter.api") {
				junit, hasJunit = imp, true
				break
			}
		}
		decls := append(append([]NodeID(nil), ctx.Nodes(CLASS)...), ctx.Nodes(OBJECT_DECLARATION)...)
		sortNodes(decls)
		for _, n := range decls {
			id, ok := t.FindChild(n, IDENTIFIER)
			if !ok {
				continue
			}
			text := t.Str(id)
			testClass := hasJunit && junit < n && len(text) >= 2 && text[0] == '`' && text[len(text)-1] == '`' &&
				!strings.ContainsAny(text, "\n\r\u0085  ")
			if validClassNameRegexp.MatchString(text) || testClass || isTokenKeywordBetweenBackticks(text) {
				continue
			}
			ctx.emit(n, t.Start(id), "Class or object name should start with an uppercase letter and use camel case")
		}
	})

	register("PropertyName", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		re, msg := regexIgnoringDiacritics("[A-Z][_A-Z0-9]*"), "Property name should use the screaming snake case notation when the value can not be changed"
		if strings.ToLower(cfg.String("constantNamingStyle", "screaming_snake_case")) == "pascal_case" {
			re, msg = regexIgnoringDiacritics("[A-Z][a-zA-Z0-9]*"), "Property name should use the pascal case notation when the value can not be changed"
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, p := range ctx.Nodes(PROPERTY) {
				id, ok := t.FindChild(p, IDENTIFIER)
				if !ok {
					continue
				}
				text := t.Str(id)
				if isTokenKeywordBetweenBackticks(text) {
					continue
				}
				if t.HasModifier(p, CONST_KEYWORD) {
					if text != "serialVersionUID" && !re.MatchString(text) {
						ctx.emit(p, t.Start(id), msg)
					}
					continue
				}
				_, hasVal := t.FindChild(p, VAL_KEYWORD)
				customGetter := false
				if a, ok := t.FindChild(p, PROPERTY_ACCESSOR); ok {
					_, customGetter = t.FindChild(a, GET_KEYWORD)
				}
				topLevelValue := parentKind(t, p) == KT_FILE && hasVal
				objectValue := false
				if par, ok := t.ParentOK(p); ok && t.Kind(par) == CLASS_BODY && parentKind(t, par) == OBJECT_DECLARATION && hasVal && !t.HasModifier(p, OVERRIDE_KEYWORD) {
					objectValue = true
				}
				if customGetter || topLevelValue || objectValue {
					continue
				}
				if !lowerCamelCaseRegexp.MatchString(text) && !strings.HasPrefix(text, "_") {
					ctx.emit(p, t.Start(id), "Property name should start with a lowercase letter and use camel case")
				}
			}
		}), nil
	})

	ktSimple("FunctionName", func(ctx *FileContext) {
		t := ctx.Tree
		testImport, hasTestImport := NodeID(0), false
		for _, imp := range ctx.Nodes(IMPORT_DIRECTIVE) {
			p := importPathText(t, imp)
			if p == "" {
				continue
			}
			for _, lib := range []string{"io.kotest", "junit.framework", "kotlin.test", "org.junit", "org.testng"} {
				if strings.HasPrefix(p, lib) {
					testImport, hasTestImport = imp, true
				}
			}
			if hasTestImport {
				break
			}
		}
		for _, n := range ctx.Nodes(FUN) {
			testClass := hasTestImport && testImport < n
			id, hasID := t.FindChild(n, IDENTIFIER)
			name := ""
			if hasID {
				name = t.Str(id)
			}
			if isFactoryMethod(t, n, id, hasID) || (testClass && validTestFunctionNameRegex.MatchString(name)) ||
				validFunctionNameRegexp.MatchString(name) {
				continue
			}
			// isAnonymousFunction / isOverrideFunction
			if k, ok := t.FindChild(n, FUN_KEYWORD); ok {
				if s, ok := t.NextCodeSibling(k); ok && t.Kind(s) == VALUE_PARAMETER_LIST {
					continue
				}
			}
			if ml, ok := t.FindChild(n, MODIFIER_LIST); ok {
				if _, ok := t.FindChild(ml, OVERRIDE_KEYWORD); ok {
					continue
				}
			}
			if !hasID || contains(ktKeywords, unquote(name)) {
				continue
			}
			ctx.emit(n, t.Start(id), "Function name should start with a lowercase letter (except factory methods) and use camel case")
		}
	})

	register("BackingPropertyNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		style := ktCodeStyle(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, p := range ctx.Nodes(PROPERTY) {
				id, ok := t.FindChild(p, IDENTIFIER)
				if !ok {
					continue
				}
				text := t.Str(id)
				if !strings.HasPrefix(text, "_") || len(text) == 1 || t.HasModifier(p, OVERRIDE_KEYWORD) {
					continue
				}
				offset := t.Start(id)
				if !backingPropertyRegexp.MatchString(text) {
					ctx.emit(p, offset, "Backing property should start with underscore followed by lower camel case")
				}
				if !t.HasModifier(p, PRIVATE_KEYWORD) && !isDeclaredInPrivateCompanionObject(t, p) {
					ctx.emit(p, offset, "Backing property not allowed when 'private' modifier is missing")
				}
				if c, ok := findCorrelatedPropertyOrFunction(t, id); !ok {
					ctx.emit(p, offset, "Backing property is only allowed when a matching property or function exists")
				} else if style != styleAndroidStudio && (t.HasModifier(c, PRIVATE_KEYWORD) || t.HasModifier(c, PROTECTED_KEYWORD) || t.HasModifier(c, INTERNAL_KEYWORD)) {
					ctx.emit(p, offset, "Backing property is only allowed when the matching property or function is public")
				}
			}
		}), nil
	})

	register("ArgumentListWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return &argumentListWrapping{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg), threshold: cfg.Int("ignoreRuleParameterThreshold", 8)}, nil
	})
}

// isFactoryMethod is isFactoryMethod of FunctionName.
func isFactoryMethod(t *Tree, fun, id NodeID, hasID bool) bool {
	name := ""
	if hasID {
		name = unquote(t.Str(id))
	}
	// KtFunction.typeReference: the first TYPE_REFERENCE after the COLON.
	tr, hasTR := NodeID(0), false
	afterColon := false
	for c := range children(t, fun) {
		if t.Kind(c) == COLON {
			afterColon = true
		}
		if afterColon && t.Kind(c) == TYPE_REFERENCE {
			tr, hasTR = c, true
			break
		}
	}
	if hasTR {
		if u, ok := t.FindChild(tr, USER_TYPE); ok {
			if r, ok := t.FindChild(u, REFERENCE_EXPRESSION); ok {
				return hasID && name == t.Str(r)
			}
		}
		return false
	}
	body, ok := t.FindChild(fun, BLOCK)
	if !ok {
		if eq, ok2 := t.FindChild(fun, EQ); ok2 {
			body, ok = t.NextCodeSibling(eq)
		}
	}
	if !ok || t.Kind(body) != CALL_EXPRESSION {
		return false
	}
	r, ok := t.FindChild(body, REFERENCE_EXPRESSION)
	if !ok {
		return false
	}
	i, ok := t.FindChild(r, IDENTIFIER)
	return ok && hasID && name == t.Str(i)
}

// findCompanionObject is the COMPANION_KEYWORD of the object declaration owning node.
func findCompanionObject(t *Tree, n NodeID) (NodeID, bool) {
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) != OBJECT_DECLARATION {
		return 0, false
	}
	ml, ok := t.FindChild(p, MODIFIER_LIST)
	if !ok {
		return 0, false
	}
	return t.FindChild(ml, COMPANION_KEYWORD)
}

func isDeclaredInPrivateCompanionObject(t *Tree, property NodeID) bool {
	p, ok := t.ParentOK(property)
	if !ok {
		return false
	}
	c, ok := findCompanionObject(t, p)
	if !ok {
		return false
	}
	ml, ok := t.ParentOK(c)
	if !ok {
		return false
	}
	obj, ok := t.ParentOK(ml)
	return ok && t.HasModifier(obj, PRIVATE_KEYWORD)
}

func findCorrelatedPropertyOrFunction(t *Tree, id NodeID) (NodeID, bool) {
	text := t.Str(id)
	name := strings.TrimPrefix(text, "_")
	findIn := func(find func(body NodeID) (NodeID, bool)) (NodeID, bool) {
		body, ok := t.AncestorOfKind(id, CLASS_BODY)
		if !ok {
			return 0, false
		}
		if r, ok := find(body); ok {
			return r, true
		}
		c, ok := findCompanionObject(t, body)
		if !ok {
			return 0, false
		}
		outer, ok := t.AncestorOfKind(c, CLASS_BODY)
		if !ok {
			return 0, false
		}
		return find(outer)
	}
	if r, ok := findIn(func(body NodeID) (NodeID, bool) {
		for _, c := range childrenOfKind(t, body, PROPERTY) {
			if i, ok := t.FindChild(c, IDENTIFIER); ok && t.Str(i) == name {
				return c, true
			}
		}
		return 0, false
	}); ok {
		return r, true
	}
	fname := "get"
	for i, r := range name {
		fname += strings.ToUpper(string(r)) + name[i+len(string(r)):]
		break
	}
	return findIn(func(body NodeID) (NodeID, bool) {
		for _, c := range childrenOfKind(t, body, FUN) {
			// hasNonEmptyParameterList: true when the list has no parameters.
			l, ok := t.FindChild(c, VALUE_PARAMETER_LIST)
			if !ok {
				continue
			}
			if _, has := t.FindChild(l, VALUE_PARAMETER); has {
				continue
			}
			if i, ok := t.FindChild(c, IDENTIFIER); ok && t.Str(i) == fname {
				return c, true
			}
		}
		return 0, false
	})
}

type argumentListWrapping struct {
	ic        *indentConfig
	maxLen    int
	threshold int64
}

func (r *argumentListWrapping) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, n := range ctx.Nodes(VALUE_ARGUMENT_LIST) {
		if !r.needToWrap(ctx, n) {
			continue
		}
		for c := range children(t, n) {
			r.wrapArgument(ctx, c)
		}
	}
}

func textContainsIgnoringLambda(t *Tree, n NodeID) bool {
	for c := range children(t, n) {
		switch {
		case t.IsWhiteSpace(c) && t.TextContains(c, '\n'), t.Kind(c) == COLLECTION_LITERAL_EXPRESSION && t.TextContains(c, '\n'):
			return true
		case t.Kind(c) == VALUE_ARGUMENT:
			for cc := range children(t, c) {
				if textContainsIgnoringLambda(t, cc) {
					return true
				}
			}
		}
	}
	return false
}

func (r *argumentListWrapping) needToWrap(ctx *FileContext, n NodeID) bool {
	t := ctx.Tree
	if f, ok := t.FirstChild(n); ok {
		if x, ok := t.NextSibling(f); ok && t.Kind(x) == RPAR {
			return false
		}
	}
	if parentKind(t, n) == FUNCTION_LITERAL || int64(len(childrenOfKind(t, n, VALUE_ARGUMENT))) > r.threshold {
		return false
	}
	if textContainsIgnoringLambda(t, n) {
		return true
	}
	if r.maxLen == maxLineLengthOff || t.TextContains(n, '\n') {
		return false
	}
	return t.LineLength(ctx.lineLeaves(n)) > r.maxLen
}

func (r *argumentListWrapping) intendedIndent(t *Tree, c NodeID) string {
	p, ok := t.ParentOK(c)
	if !ok {
		return "\n"
	}
	fix := 0
	// hasTypeArgumentListInFront / isPartOfDotQualifiedAssignmentExpression
	if pp, ok := t.ParentOK(p); ok {
		if l, ok := t.FindChild(pp, TYPE_ARGUMENT_LIST); ok {
			for cc := range children(t, l) {
				if t.IsWhiteSpaceWithNewline(cc) {
					fix = -1
					break
				}
			}
		}
		if b, ok := t.ParentOK(pp); fix == 0 && ok && t.Kind(b) == BINARY_EXPRESSION {
			if f, ok := t.FirstChild(b); ok && t.Kind(f) == DOT_QUALIFIED_EXPRESSION {
				if o, ok := t.FindChild(b, OPERATION_REFERENCE); ok {
					if of, ok := t.FirstChild(o); ok && t.Kind(of) == EQ {
						fix = -1
					}
				}
			}
		}
	}
	// isOnSameLineAsControlFlowKeyword
	for prev, ok := t.KtPrevLeaf(p); ok; prev, ok = t.KtPrevLeaf(prev) {
		k := t.Kind(prev)
		if k == IF_KEYWORD || k == WHEN_KEYWORD || k == TRY_KEYWORD || k == OBJECT_KEYWORD || k == FOR_KEYWORD || k == WHILE_KEYWORD || k == DO_KEYWORD {
			fix++
			break
		}
		if t.IsWhiteSpaceWithNewline(prev) {
			break
		}
	}
	if t.Kind(c) == VALUE_ARGUMENT {
		fix++
	}
	level := r.ic.indentLevelFrom(t.KtIndentWithoutNewline(p)) + fix
	return "\n" + strings.Repeat(r.ic.indent, max(level, 0))
}

func (r *argumentListWrapping) wrapArgument(ctx *FileContext, c NodeID) {
	t := ctx.Tree
	list, ok := t.ParentOK(c)
	if !ok {
		return
	}
	switch t.Kind(c) {
	case LPAR:
		if p, ok := prevLeafIf(t, c, t.IsWhiteSpaceWithNewline); ok {
			ctx.emitFix(list, t.Start(c), `Unnecessary newline before "("`, func() []Edit { return []Edit{removeEdit(t, p)} })
		}
	case VALUE_ARGUMENT, RPAR:
		msg := `Missing newline before ")"`
		if t.Kind(c) == VALUE_ARGUMENT {
			msg = "Argument should be on a separate line (unless all arguments can fit a single line)"
		}
		// prevWhiteSpaceWithNewline, else the previous leaf.
		prev, hasPrev := NodeID(0), false
		for p, ok := t.KtPrevLeaf(c); ok && (t.IsWhiteSpace(p) || t.IsPartOfComment(p)); p, ok = t.KtPrevLeaf(p) {
			if t.IsWhiteSpaceWithNewline(p) {
				prev, hasPrev = p, true
				break
			}
		}
		if !hasPrev {
			prev, hasPrev = t.KtPrevLeaf(c)
		}
		switch {
		case hasPrev && t.IsWhiteSpaceWithNewline(prev):
		case hasPrev && t.IsWhiteSpace(prev):
			ctx.emitFix(list, t.Start(c), msg, func() []Edit { return []Edit{replaceEdit(t, prev, r.intendedIndent(t, c))} })
		default:
			ctx.emitFix(list, t.Start(c), msg, func() []Edit { return []Edit{insertAt(t.Start(c), r.intendedIndent(t, c))} })
		}
	}
}
