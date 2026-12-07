package lint

// The detekt style rules without type resolution, part 5 (see rules_style1.go).

import (
	"fmt"
	"strconv"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("ReturnCount", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("max", 2)
		excluded, err := pathGlobRegexes(meta, cfg, "excludedFunctions", []string{"equals"})
		if err != nil {
			return nil, err
		}
		excludeLabeled := cfg.Bool("excludeLabeled", false)
		excludeFromLambda := cfg.Bool("excludeReturnFromLambda", true)
		excludeGuards := cfg.Bool("excludeGuardClauses", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			isExcluded := func(ret NodeID) bool {
				_, labeled := targetLabel(t, ret)
				if excludeLabeled && labeled {
					return true
				}
				if !excludeFromLambda || !labeled {
					return false
				}
				// getParentOfType<KtLambdaExpression>(strict = true, KtNamedFunction::class.java)
				for a := range ancestors(t, ret) {
					if t.Kind(a) == FUN {
						return false
					}
					if t.Kind(a) == LAMBDA_EXPRESSION {
						return true
					}
				}
				return false
			}
		functions:
			for _, f := range ctx.Nodes(FUN) {
				n, hasName := name(t, f)
				if hasName {
					for _, r := range excluded {
						if r.Matches(n) {
							continue functions
						}
					}
				}
				var statements []NodeID
				if excludeGuards {
					statements = statementsSkippingGuardClauses(t, f, RETURN)
				} else if b := bodyBlockExpression(t, f); b != none {
					statements = blockStatements(t, b)
				}
				count := int64(0)
				for _, s := range statements {
					for r, end := s, t.SubtreeEnd(s); r < end; r++ {
						if t.Kind(r) == RETURN && !isExcluded(r) && strictParentOfKinds(t, r, FUN) == f {
							count++
						}
					}
				}
				if count > max {
					ctx.reportAtName(f, fmt.Sprintf("Function %s has %d return statements which exceeds the limit of %d.", nameOrNull(t, f), count, max))
				}
			}
		}), nil
	})

	simple("MayBeConstant", func(ctx *FileContext) {
		t := ctx.Tree
		var topLevel []string
		topLevelDone := false
		for _, property := range ctx.Nodes(PROPERTY) {
			if !mayBeConstCandidate(t, property) {
				continue
			}
			init := initializer(t, property)
			if init == none {
				continue
			}
			// detekt collects the const names of the file and of the enclosing (non-literal)
			// objects; properties inside object literals are never visited.
			if !topLevelDone {
				topLevel, topLevelDone = constNames(t, RootNode), true
			}
			constants := append([]string(nil), topLevel...)
			inLiteral := false
			for a := range ancestors(t, property) {
				if t.Kind(a) != OBJECT_DECLARATION {
					continue
				}
				if isObjectLiteral(t, a) {
					inLiteral = true
					break
				}
				if b := classBody(t, a); b != none {
					constants = append(constants, constNames(t, b)...)
				}
			}
			if inLiteral || !isMayBeConstantExpression(t, init, constants) {
				continue
			}
			ctx.reportAtName(property, nameAsSafeName(t, property)+" can be a `const val`.")
		}
	})

	simple("SerialVersionUIDInSerializableClass", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{CLASS, ENUM_ENTRY} {
			for _, class := range ctx.Nodes(kind) {
				if isInterface(t, class) || !isImplementingSerializable(t, class) {
					continue
				}
				element, msg := none, ""
				if cs := companionObjects(t, class); len(cs) == 0 {
					element, msg = class, serialIssueMessage(t, class, "class")
				} else {
					element, msg = searchSerialVersionUIDFinding(t, cs[0], class)
				}
				if element != none {
					ctx.reportAtName(element, msg)
				}
			}
		}
		for _, object := range ctx.Nodes(OBJECT_DECLARATION) {
			if !isCompanion(t, object) && isImplementingSerializable(t, object) {
				if element, msg := searchSerialVersionUIDFinding(t, object, object); element != none {
					ctx.reportAtName(element, msg)
				}
			}
		}
	})

	simple("RedundantVisibilityModifier", func(ctx *FileContext) {
		t := ctx.Tree
		// ClassVisitor: every class in the file.
		for _, class := range ctx.Nodes(CLASS) {
			if hasModifier(t, class, PUBLIC_KEYWORD) {
				ctx.reportAtName(class, nameOrNull(t, class)+" is explicitly marked as public. Public is the default visibility for classes. The public modifier is redundant.")
			}
		}
		// ChildrenVisitor runs on the children of each of the file's declarations: the file's own
		// top-level functions and properties are skipped (a script's are not).
		childPublic := func(id NodeID) bool {
			return !isTopLevel(t, id) && hasModifier(t, id, PUBLIC_KEYWORD) && !isOverride(t, id)
		}
		for _, f := range ctx.Nodes(FUN) {
			if childPublic(f) {
				ctx.reportAtName(f, nameOrNull(t, f)+" is explicitly marked as public. Functions are public by default so this modifier is redundant.")
			}
		}
		for _, p := range ctx.Nodes(PROPERTY) {
			if childPublic(p) {
				ctx.reportAtName(p, nameOrNull(t, p)+" is explicitly marked as public. Properties are public by default so this modifier is redundant.")
			}
		}
		// visitDeclaration: `internal` inside a local or private class.
		for _, keyword := range ctx.Nodes(INTERNAL_KEYWORD) {
			ml := parent(t, keyword)
			if ml == none {
				continue
			}
			declaration := parent(t, ml)
			if declaration == none || !isDeclaration(t.Kind(declaration)) || modifier(t, declaration, INTERNAL_KEYWORD) != keyword {
				continue
			}
			container := containingClassOrObject(t, declaration)
			if container == none {
				continue
			}
			if isLocalClassOrObject(t, container) || isPrivate(t, container) {
				named := declaration
				if k := t.Kind(declaration); k == PRIMARY_CONSTRUCTOR || k == SECONDARY_CONSTRUCTOR {
					named = container
				}
				ctx.Report(declaration, "The `internal` modifier on "+nameOrNull(t, named)+" is redundant and should be removed.")
			}
		}
	})
}

// constNames are the names of the const properties among id's children.
func constNames(t *Tree, id NodeID) []string {
	var out []string
	for c := range children(t, id) {
		if t.Kind(c) == PROPERTY && hasModifier(t, c, CONST_KEYWORD) {
			if n, ok := name(t, c); ok {
				out = append(out, n)
			}
		}
	}
	return out
}

// mayBeConstCandidate is canBeConst without the initializer check.
func mayBeConstCandidate(t *Tree, property NodeID) bool {
	if isLocal(t, property) || isVar(t, property) || hasModifier(t, property, ACTUAL_KEYWORD) || propertyAccessor(t, property, true) != none ||
		hasModifier(t, property, CONST_KEYWORD) || isOverride(t, property) {
		return false
	}
	// isInObject: not top level and not a member of an object declaration.
	if !isTopLevel(t, property) {
		if c := containingClassOrObject(t, property); c == none || t.Kind(c) != OBJECT_DECLARATION {
			return false
		}
	}
	annotations := annotationEntries(t, property)
	if len(annotations) > 0 {
		jvmField := false
		for _, a := range annotations {
			jvmField = jvmField || t.Str(a) == "@JvmField"
		}
		if !jvmField {
			return false
		}
	}
	return true
}

func isMayBeConstantExpression(t *Tree, e NodeID, constants []string) bool {
	switch k := t.Kind(e); {
	case k == STRING_TEMPLATE:
		return !hasInterpolation(t, e)
	case k == BOOLEAN_CONSTANT || k == INTEGER_CONSTANT || k == CHARACTER_CONSTANT || k == FLOAT_CONSTANT:
		return true
	case contains(constants, t.Str(e)):
		return true
	case k == BINARY_EXPRESSION:
		switch operationToken(t, e) {
		case PLUS, MINUS, MUL, DIV, PERC:
		default:
			return false
		}
		l, r := binaryLeft(t, e), binaryRight(t, e)
		return l != none && isMayBeConstantExpression(t, l, constants) && r != none && isMayBeConstantExpression(t, r, constants)
	case k == PARENTHESIZED:
		x := firstExpressionChild(t, e)
		return x != none && isMayBeConstantExpression(t, x, constants)
	}
	return false
}

func isImplementingSerializable(t *Tree, c NodeID) bool {
	for _, e := range superTypeListEntries(t, c) {
		if t.Str(e) == "Serializable" {
			return true
		}
	}
	return false
}

func serialIssueMessage(t *Tree, declaration NodeID, typeOf string) string {
	return "The " + typeOf + " " + nameAsSafeName(t, declaration) + " implements the `Serializable` interface and should thus define a `serialVersionUID`."
}

func searchSerialVersionUIDFinding(t *Tree, object, parentDecl NodeID) (NodeID, string) {
	property := none
	if b := classBody(t, object); b != none {
		for _, p := range childrenOfKind(t, b, PROPERTY) {
			if n, ok := name(t, p); ok && n == "serialVersionUID" {
				property = p
				break
			}
		}
	}
	if property == none {
		typeOf := "object"
		if t.Kind(parentDecl) == CLASS {
			typeOf = "class"
		}
		return parentDecl, serialIssueMessage(t, parentDecl, typeOf)
	}
	private := isPrivate(t, object) || isPrivate(t, property)
	if hasModifier(t, property, CONST_KEYWORD) && isLongProperty(t, property) && private {
		return none, ""
	}
	return property, "The property `serialVersionUID` signature is not correct. `serialVersionUID` should be `private` and `constant` and its type should be `Long`"
}

func isLongProperty(t *Tree, property NodeID) bool {
	if tr := typeReference(t, property); tr != none && t.Str(tr) == "Long" {
		return true
	}
	var candidates []NodeID
	for _, c := range psiChildren(t, property) {
		if constantKinds.Contains(t.Kind(c)) || t.Kind(c) == PREFIX_EXPRESSION {
			candidates = append(candidates, c)
		}
	}
	if len(candidates) != 1 {
		return false
	}
	digits, ok := strings.CutSuffix(t.Str(candidates[0]), "L")
	if !ok {
		return false
	}
	_, err := strconv.ParseInt(digits, 10, 64)
	return err == nil
}
