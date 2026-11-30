package lint

// The detekt empty-blocks rule set: ports of crates/ktrs_lint/src/rules/detekt/empty_blocks,
// themselves ports of detekt-rules-empty-blocks (dev/detekt/rules/emptyblocks/*.kt, Copyright
// detekt contributors, Apache License 2.0). Modified: translated to Rust, then to Go.

import (
	"fmt"
	"regexp"
	"strings"
	"unicode"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

const (
	emptyDefaultMessage = "This empty block of code can be removed."
	emptyCatchMessage   = "Empty catch block detected. If the exception can be safely ignored, name the exception according to one of the exemptions as per the configuration of this rule."
)

// ruleFunc adapts a check function to Rule.
type ruleFunc func(ctx *FileContext)

func (f ruleFunc) Check(ctx *FileContext) { f(ctx) }

// simple registers a rule without settings.
func simple(id string, check func(ctx *FileContext)) {
	register(id, func(*RuleMeta, *Config) (Rule, error) { return ruleFunc(check), nil })
}

// hasCommentInside is PsiElement.hasCommentInside(): a direct comment child.
func hasCommentInside(t *Tree, id NodeID) bool {
	for c := range children(t, id) {
		if t.Kind(c).IsComment() {
			return true
		}
	}
	return false
}

// isEmptyBlock is checkBlockExpr: a block without composite children and without comments.
func isEmptyBlock(t *Tree, expr NodeID) bool {
	if t.Kind(expr) != BLOCK || hasCommentInside(t, expr) {
		return false
	}
	for c := range children(t, expr) {
		if !t.Kind(c).IsToken() {
			return false
		}
	}
	return true
}

// reportIfEmptyBlock is addFindingIfBlockExprIsEmpty().
func reportIfEmptyBlock(ctx *FileContext, expr NodeID, ok bool, message string) {
	if ok && isEmptyBlock(ctx.Tree, expr) {
		ctx.Report(expr, message)
	}
}

// followedByLoneSemicolon is checkThenBodyForLoneSemicolon: `if (c);` leaves the `;` right
// after the IF node.
func followedByLoneSemicolon(t *Tree, n NodeID) bool {
	s, ok := t.NextSibling(n)
	return ok && t.Kind(s) == SEMICOLON
}

// javaRegex compiles the regex setting key: Kotlin's toRegex(), for patterns in the syntax
// shared by Java and RE2.
func javaRegex(meta *RuleMeta, cfg *Config, key, def string) (*regexp.Regexp, error) {
	pattern := cfg.String(key, def)
	re, err := regexp.Compile(`\A(?:` + pattern + `)\z`)
	if err != nil {
		return nil, invalidConfig(meta, key, fmt.Sprintf("invalid regex %q: %v", pattern, err))
	}
	return re, nil
}

func init() {
	register("EmptyCatchBlock", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed, err := javaRegex(meta, cfg, "allowedExceptionNameRegex", "_|(ignore|expected).*")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, catch := range ctx.Nodes(CATCH) {
				// KtCatchClause.isAllowedExceptionName: the parameter's name fully matches.
				if ps := valueParameters(t, catch); len(ps) > 0 {
					if n, ok := name(t, ps[0]); ok && allowed.MatchString(n) {
						continue
					}
				}
				body, ok := firstExpressionChild(t, catch)
				reportIfEmptyBlock(ctx, body, ok, emptyCatchMessage)
			}
		}), nil
	})

	simple("EmptyClassBlock", func(ctx *FileContext) {
		t := ctx.Tree
		// visitClassOrObject also visits enum entries (KtEnumEntry is a KtClass).
		for _, kind := range []Kind{CLASS, OBJECT_DECLARATION, ENUM_ENTRY} {
		classes:
			for _, class := range ctx.Nodes(kind) {
				if isObjectLiteral(t, class) {
					continue
				}
				body, ok := classBody(t, class)
				if !ok || hasCommentInside(t, body) {
					continue
				}
				for c := range children(t, body) {
					if isDeclaration(t.Kind(c)) {
						continue classes
					}
				}
				// The name of an unnamed companion object is "Companion"; other unnamed
				// declarations interpolate as "null".
				n, ok := name(t, class)
				switch {
				case ok:
				case isCompanion(t, class):
					n = "Companion"
				default:
					n = "null"
				}
				ctx.Report(body, "The class or object "+n+" is empty.")
			}
		}
	})

	simple("EmptyDefaultConstructor", func(ctx *FileContext) {
		t := ctx.Tree
		for _, constructor := range ctx.Nodes(PRIMARY_CONSTRUCTOR) {
			// visitPrimaryConstructor does not call super: nested primary constructors (classes
			// inside default values) are never visited.
			if _, nested := strictParentOfKinds(t, constructor, PRIMARY_CONSTRUCTOR); nested {
				continue
			}
			class, ok := t.ParentOK(constructor)
			if !ok {
				continue
			}
			suitable := isPublic(t, constructor) && len(annotationEntries(t, constructor)) == 0 && len(valueParameters(t, constructor)) == 0
			// Classes with expect or actual need the explicit default constructor.
			expectOrActual := t.Kind(class) == CLASS && (hasModifier(t, class, EXPECT_KEYWORD) || hasModifier(t, class, ACTUAL_KEYWORD))
			if suitable && !calledByThis(t, class) && !expectOrActual {
				ctx.Report(constructor, "An empty default constructor can be removed.")
			}
		}
	})

	simple("EmptyDoWhileBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(DO_WHILE) {
			body, ok := loopBody(ctx.Tree, n)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})

	simple("EmptyElseBlock", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(IF) {
			if e, ok := ifElse(t, n); ok {
				reportIfEmptyBlock(ctx, e, true, emptyDefaultMessage)
			} else if followedByLoneSemicolon(t, n) {
				// Like detekt, this also fires for an if without else followed by `;`.
				ctx.Report(n, "This else block is empty and can be removed.")
			}
		}
	})

	simple("EmptyFinallyBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(FINALLY) {
			body, ok := ctx.Tree.FindChild(n, BLOCK)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})

	simple("EmptyForBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(FOR) {
			body, ok := loopBody(ctx.Tree, n)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})

	register("EmptyFunctionBlock", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreOverridden := cfg.Bool("ignoreOverridden", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, function := range ctx.Nodes(FUN) {
				if hasModifier(t, function, OPEN_KEYWORD) {
					continue
				}
				body, hasBody := bodyExpression(t, function)
				// isDefaultFunction: the nearest enclosing KtClass is an interface.
				if c, ok := strictParentOfKinds(t, function, CLASS, ENUM_ENTRY); ok && isInterface(t, c) && hasBody {
					continue
				}
				if ignoreOverridden && hasModifier(t, function, OVERRIDE_KEYWORD) {
					continue
				}
				reportIfEmptyBlock(ctx, body, hasBody, emptyDefaultMessage)
			}
		}), nil
	})

	simple("EmptyIfBlock", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(IF) {
			if then, ok := ifThen(t, n); ok {
				reportIfEmptyBlock(ctx, then, true, emptyDefaultMessage)
			} else if followedByLoneSemicolon(t, n) {
				ctx.Report(n, "This if block is empty and can be removed.")
			}
		}
	})

	simple("EmptyInitBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(CLASS_INITIALIZER) {
			if _, nested := strictParentOfKinds(ctx.Tree, n, CLASS_INITIALIZER); nested {
				continue
			}
			body, ok := bodyExpression(ctx.Tree, n)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})

	simple("EmptyKotlinFile", func(ctx *FileContext) {
		t := ctx.Tree
		text := t.Str(RootNode)
		pkg, hasPkg := t.FindChild(RootNode, PACKAGE_DIRECTIVE)
		before, after := text, ""
		if hasPkg {
			before, after = text[:t.Start(pkg)], text[t.End(pkg):]
		}
		// The file text with the package directive removed is blank.
		if strings.TrimFunc(before, unicode.IsSpace) != "" || strings.TrimFunc(after, unicode.IsSpace) != "" {
			return
		}
		// Entity.atPackageOrFirstDecl(file).
		element, ok := pkg, hasPkg
		if !ok {
			element, ok = t.FirstChild(RootNode)
		}
		if !ok {
			return
		}
		fileName := ctx.Path[strings.LastIndexAny(ctx.Path, `/\`)+1:]
		ctx.Report(element, "The empty Kotlin file "+fileName+" can be removed.")
	})

	simple("EmptySecondaryConstructor", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(SECONDARY_CONSTRUCTOR) {
			if _, nested := strictParentOfKinds(ctx.Tree, n, SECONDARY_CONSTRUCTOR); nested {
				continue
			}
			body, ok := bodyExpression(ctx.Tree, n)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})

	simple("EmptyTryBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(TRY) {
			body, ok := ctx.Tree.FindChild(n, BLOCK)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})

	simple("EmptyWhenBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(WHEN) {
			if _, ok := ctx.Tree.FindChild(n, WHEN_ENTRY); !ok {
				ctx.Report(n, "This when block is empty.")
			}
		}
	})

	simple("EmptyWhileBlock", func(ctx *FileContext) {
		for _, n := range ctx.Nodes(WHILE) {
			body, ok := loopBody(ctx.Tree, n)
			reportIfEmptyBlock(ctx, body, ok, emptyDefaultMessage)
		}
	})
}

// calledByThis: a secondary constructor delegates to this() without arguments.
func calledByThis(t *Tree, class NodeID) bool {
	for _, sc := range secondaryConstructors(t, class) {
		call, ok := t.FindChild(sc, CONSTRUCTOR_DELEGATION_CALL)
		if !ok {
			continue
		}
		// isCallToThis: the reference is the this keyword (an implicit call's is empty).
		ref, ok := t.FindChild(call, CONSTRUCTOR_DELEGATION_REFERENCE)
		if !ok {
			continue
		}
		if k, ok := t.FirstChild(ref); ok && t.Kind(k) == THIS_KEYWORD && len(valueArguments(t, call)) == 0 {
			return true
		}
	}
	return false
}
