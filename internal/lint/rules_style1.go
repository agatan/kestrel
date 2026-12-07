package lint

// The detekt style rules without type resolution, part 1: ports of
// crates/kestrel_lint/src/rules/detekt/style, themselves ports of detekt-rules-style (Copyright
// detekt contributors, Apache License 2.0). Modified: translated to Rust, then to Go.

import (
	"fmt"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	simple("NewLineAtEndOfFile", func(ctx *FileContext) {
		text := ctx.Tree.Str(RootNode)
		if text != "" && !strings.HasSuffix(text, "\n") {
			end := uint32(len(text))
			n := ctx.Path[strings.LastIndexAny(ctx.Path, `/\`)+1:]
			ctx.ReportRange(RootNode, end, end, "The file "+n+" is not ending with a new line.")
		}
	})

	simple("ExplicitItLambdaMultipleParameters", func(ctx *FileContext) {
		t := ctx.Tree
		for _, lambda := range ctx.Nodes(LAMBDA_EXPRESSION) {
			params := valueParameters(t, lambda)
			if len(params) <= 1 {
				continue
			}
			for _, p := range params {
				if n, ok := name(t, p); ok && n == "it" {
					ctx.Report(lambda, "`it` should not be used as name for a lambda parameter.")
					break
				}
			}
		}
	})

	register("DestructuringDeclarationWithTooManyEntries", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("maxDestructuringEntries", 3)
		return ruleFunc(func(ctx *FileContext) {
			for _, d := range ctx.Nodes(DESTRUCTURING_DECLARATION) {
				if n := int64(len(childrenOfKind(ctx.Tree, d, DESTRUCTURING_DECLARATION_ENTRY))); n > max {
					ctx.Report(d, fmt.Sprintf("The destructuring declaration contains %d but only %d are allowed.", n, max))
				}
			}
		}), nil
	})

	simple("EqualsNullCall", func(ctx *FileContext) {
		t := ctx.Tree
		// detekt does not visit the children of a reported call.
		reportedEnd := NodeID(0)
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if call < reportedEnd {
				continue
			}
			c := calleeExpression(t, call)
			args := valueArguments(t, call)
			if c != none && t.Str(c) == "equals" && len(args) == 1 && t.Str(args[0]) == "null" {
				ctx.Report(call, "Equals() method is called with null as parameter. Consider using == to compare to null.")
				reportedEnd = t.SubtreeEnd(call)
			}
		}
	})

	simple("ExplicitItLambdaParameter", func(ctx *FileContext) {
		t := ctx.Tree
		for _, lambda := range ctx.Nodes(LAMBDA_EXPRESSION) {
			params := valueParameters(t, lambda)
			if len(params) != 1 {
				continue
			}
			if n, ok := name(t, params[0]); !ok || n != "it" {
				continue
			}
			msg := "`it` should not be used as name for a lambda parameter."
			if typeReference(t, params[0]) == none {
				msg = "This explicit usage of `it` as the lambda parameter name can be omitted."
			}
			ctx.Report(lambda, msg)
		}
	})

	simple("UnnecessaryInheritance", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{CLASS, OBJECT_DECLARATION} {
			for _, c := range ctx.Nodes(kind) {
				for _, entry := range superTypeListEntries(t, c) {
					var msg string
					switch t.Str(entry) {
					case "Any()":
						msg = "Unnecessary inheritance of 'Any'."
					case "Object()":
						msg = "Unnecessary inheritance of 'Object'."
					default:
						continue
					}
					ctx.reportAtName(c, msg)
				}
			}
		}
	})

	simple("TrailingWhitespace", func(ctx *FileContext) {
		t := ctx.Tree
		i := -1
		for l := range kotlinLineSeq(t.Str(RootNode)) {
			i++
			trailing := len(l.text) - len(strings.TrimRight(l.text, " \t"))
			if trailing == 0 {
				continue
			}
			lineEnd := l.start + uint32(len(l.text))
			// detekt looks up the element starting at the line *end*; kept for compatibility.
			es := ktElementsInParents(t, lineEnd, uint32(len(l.text)))
			if len(es) == 0 || !isPartOfString(t, es[0]) {
				ctx.ReportRange(RootNode, lineEnd-uint32(trailing), lineEnd, fmt.Sprintf("Line %d ends with a whitespace.", i+1))
			}
		}
	})

	simple("DataClassShouldBeImmutable", func(ctx *FileContext) {
		t := ctx.Tree
		for _, class := range ctx.Nodes(CLASS) {
			if !isData(t, class) {
				continue
			}
			elements := valueParameters(t, class)
			if b := classBody(t, class); b != none {
				elements = append(elements, childrenOfKind(t, b, PROPERTY)...)
			}
			for _, e := range elements {
				if isVar(t, e) {
					ctx.Report(e, "The data class "+nameOrNull(t, class)+" contains a mutable property. The offending property is called "+nameOrNull(t, e))
				}
			}
		}
	})

	simple("EqualsOnSignatureLine", func(ctx *FileContext) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			eq := equalsToken(t, f)
			if eq == none {
				continue
			}
			lineBreak := false
			for s := prevSibling(t, eq); s != none && t.Kind(s).IsTrivia(); s = prevSibling(t, s) {
				lineBreak = lineBreak || (t.Kind(s) == WHITE_SPACE && strings.Contains(t.Str(s), "\n"))
			}
			if lineBreak {
				ctx.ReportRange(f, t.Start(eq), t.End(eq), "Equals signs for expression style functions should be on the same line as the signature.")
			}
		}
	})

	simple("NestedClassesVisibility", func(ctx *FileContext) {
		t := ctx.Tree
		for _, class := range ctx.Nodes(CLASS) {
			if isInterface(t, class) || !isTopLevel(t, class) || !isInternal(t, class) {
				continue
			}
			for _, d := range bodyDeclarations(t, class) {
				if (t.Kind(d) == CLASS || t.Kind(d) == OBJECT_DECLARATION) && hasModifier(t, d, PUBLIC_KEYWORD) &&
					!hasModifier(t, d, ENUM_KEYWORD) && !hasModifier(t, d, COMPANION_KEYWORD) {
					ctx.Report(d, "The explicit public modifier still results in an internal nested class.")
				}
			}
		}
	})

	simple("OptionalAbstractKeyword", func(ctx *FileContext) {
		t := ctx.Tree
		handle := func(d NodeID) {
			ml := modifierList(t, d)
			if ml == none {
				return
			}
			if m := child(t, ml, ABSTRACT_KEYWORD); m != none {
				ctx.ReportRange(ml, t.Start(m), t.End(m), "The abstract keyword on this declaration is unnecessary.")
			}
		}
		for _, class := range ctx.Nodes(CLASS) {
			if !isInterface(t, class) {
				continue
			}
			handle(class)
			if b := classBody(t, class); b != none {
				for c := range children(t, b) {
					if t.Kind(c) == PROPERTY || t.Kind(c) == FUN {
						handle(c)
					}
				}
			}
		}
	})
}
