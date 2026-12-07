package lint

// detekt rules requiring type resolution, part 14 (see typed_util.go for the license).

import (
	"slices"
	"sort"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// operatorTokens is OperatorConventions.getOperationSymbolForName.
func operatorTokens(name string) []string {
	switch name {
	case "inc":
		return []string{"++"}
	case "dec":
		return []string{"--"}
	case "unaryPlus", "plus":
		return []string{"+"}
	case "unaryMinus", "minus":
		return []string{"-"}
	case "not":
		return []string{"!"}
	case "times":
		return []string{"*"}
	case "div":
		return []string{"/"}
	case "rem":
		return []string{"%"}
	case "rangeTo":
		return []string{".."}
	case "rangeUntil":
		return []string{"..<"}
	case "timesAssign":
		return []string{"*="}
	case "divAssign":
		return []string{"/="}
	case "remAssign":
		return []string{"%="}
	case "plusAssign":
		return []string{"+="}
	case "minusAssign":
		return []string{"-="}
	case "compareTo":
		return []string{"<", ">", "<=", ">="}
	case "equals":
		return []string{"==", "!="}
	}
	return nil
}

type nodeMessage struct {
	node NodeID
	msg  string
}

func sortNodeMessages(found []nodeMessage) {
	sort.SliceStable(found, func(i, j int) bool {
		if found[i].node != found[j].node {
			return found[i].node < found[j].node
		}
		return found[i].msg < found[j].msg
	})
}

func init() {
	register("UnusedPrivateFunction", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed, err := NewJavaRegex(cfg.String("allowedNames", ""))
		if err != nil {
			return nil, invalidRegexConfig(meta, "allowedNames", err.Error(), err)
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			declarations := map[string][]NodeID{}
			for _, f := range ctx.Nodes(FUN) {
				if c := strictParentOfKinds(t, f, CLASS); c != none && isInterface(t, c) {
					continue
				}
				if !isPrivate(t, f) {
					continue
				}
				nm, ok := name(t, f)
				if !ok {
					nm = "<no name provided>"
				}
				if !allowed.Matches(nm) {
					declarations[nm] = append(declarations[nm], f)
				}
			}
			if len(declarations) == 0 {
				return
			}
			references := map[string][]NodeID{}
			for _, r := range ctx.Nodes(REFERENCE_EXPRESSION) {
				k := strings.Trim(t.Str(r), "`")
				references[k] = append(references[k], r)
			}
			for _, r := range ctx.Nodes(OPERATION_REFERENCE) {
				references[t.Str(r)] = append(references[t.Str(r)], r)
			}
			for _, r := range ctx.Nodes(ARRAY_ACCESS_EXPRESSION) {
				references["get"] = append(references["get"], r)
			}
			type invokeRef struct {
				h sem.SymbolHandle
				c NodeID
			}
			var invokeRefs []invokeRef
			for _, c := range ctx.Nodes(CALL_EXPRESSION) {
				x, ok := s.Call(c)
				if !ok || x.Kind() != sem.CallFunction {
					continue
				}
				sy := x.Symbol()
				if d, ok := sy.DeclarationNode(); ok && t.Kind(d) == FUN && hasModifier(t, d, OPERATOR_KEYWORD) {
					invokeRefs = append(invokeRefs, invokeRef{sy.H, c})
				}
			}
			hasDelegates := len(ctx.Nodes(PROPERTY_DELEGATE)) > 0
			names := make([]string, 0, len(declarations))
			for n := range declarations {
				names = append(names, n)
			}
			sort.Strings(names)
			var found []nodeMessage
			for _, nm := range names {
				functions := declarations[nm]
				isOperator := false
				for _, f := range functions {
					isOperator = isOperator || hasModifier(t, f, OPERATOR_KEYWORD)
				}
				refs := references[nm]
				var unused []NodeID
				switch {
				case len(functions) > 1 || isOperator:
					if isOperator && (nm == "getValue" || nm == "setValue" || nm == "provideDelegate") && hasDelegates {
						break
					}
					var viaOperator []NodeID
					if isOperator && nm != "invoke" {
						for _, tok := range operatorTokens(nm) {
							viaOperator = append(viaOperator, references[tok]...)
						}
						switch nm {
						case "plus", "minus", "times", "div", "rem":
							for _, tok := range operatorTokens(nm) {
								viaOperator = append(viaOperator, references[tok+"="]...)
							}
						}
						if nm == "contains" {
							viaOperator = append(viaOperator, references["in"]...)
							viaOperator = append(viaOperator, references["!in"]...)
						}
					} else if nm == "invoke" {
						for _, f := range functions {
							if d, ok := s.Declaration(f); ok {
								for _, ir := range invokeRefs {
									if ir.h == d.H {
										viaOperator = append(viaOperator, ir.c)
									}
								}
							}
						}
					}
					var referenced []NodeID
					for _, r := range append(slices.Clone(refs), viaOperator...) {
						if d, ok := referencedFunction(s, r); ok {
							referenced = append(referenced, d)
						}
					}
					for _, f := range functions {
						if !slices.Contains(referenced, f) {
							unused = append(unused, f)
						}
					}
				case len(refs) == 0:
					unused = functions
				}
				for _, f := range unused {
					found = append(found, nodeMessage{f, "Private function `" + nm + "` is unused."})
				}
			}
			sortNodeMessages(found)
			for _, f := range found {
				reportAtName(ctx, f.node, f.msg)
			}
		}), nil
	})

	register("UnusedPrivateProperty", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed, err := NewJavaRegex(cfg.String("allowedNames", "ignored|expected|serialVersionUID"))
		if err != nil {
			return nil, invalidRegexConfig(meta, "allowedNames", err.Error(), err)
		}
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			if detekt1 {
				for _, p := range unusedPrivateProperty1x(ctx, allowed) {
					nm, ok := name(t, p)
					if !ok {
						nm = "<no name provided>"
					}
					reportAtName(ctx, p, "Private property `"+nm+"` is unused.")
				}
				return
			}
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			var topLevel, classProperties, ctorParams []NodeID
			for _, c := range ctx.Nodes(PRIMARY_CONSTRUCTOR) {
				class, ok := t.ParentOK(c)
				isClass := ok && t.Kind(class) == CLASS
				expect := isClass && hasModifier(t, class, EXPECT_KEYWORD)
				dataOrValue := isClass && (isData(t, class) || hasModifier(t, class, VALUE_KEYWORD) || hasModifier(t, class, INLINE_KEYWORD))
				for _, p := range valueParameters(t, c) {
					if (isPrivate(t, p) || !hasValOrVar(t, p)) && !expect && !dataOrValue {
						if hasValOrVar(t, p) {
							classProperties = append(classProperties, p)
						} else {
							ctorParams = append(ctorParams, p)
						}
					}
				}
			}
			for _, c := range ctx.Nodes(SECONDARY_CONSTRUCTOR) {
				ctorParams = append(ctorParams, valueParameters(t, c)...)
			}
			for _, p := range ctx.Nodes(PROPERTY) {
				if !isPrivate(t, p) {
					continue
				}
				if isTopLevel(t, p) {
					topLevel = append(topLevel, p)
				} else {
					classProperties = append(classProperties, p)
				}
			}
			usedTop, usedClass, usedCtor := map[NodeID]bool{}, map[NodeID]bool{}, map[NodeID]bool{}
			record := func(reference NodeID, symbol sem.Symbol) {
				kind := symbol.Kind()
				psi, ok := symbol.DeclarationNode()
				if !ok {
					return
				}
				isCtorParam := false
				if kind == sem.KindValueParameter {
					if l, ok := t.ParentOK(psi); ok {
						if c, ok := t.ParentOK(l); ok && (t.Kind(c) == PRIMARY_CONSTRUCTOR || t.Kind(c) == SECONDARY_CONSTRUCTOR) {
							isCtorParam = true
						}
					}
				}
				isPrivateProperty := kind == sem.KindProperty && symbol.Visibility() == sem.Private
				if !isPrivateProperty && !isCtorParam {
					return
				}
				switch {
				case t.Kind(psi) == PROPERTY && isTopLevel(t, psi):
					usedTop[psi] = true
				case t.Kind(psi) == PROPERTY:
					usedClass[psi] = true
				case t.Kind(psi) == VALUE_PARAMETER && hasValOrVar(t, psi):
					if !isInPropertyInitializer(t, reference, psi) {
						usedClass[psi] = true
					}
				default:
					usedCtor[psi] = true
				}
			}
			for _, r := range ctx.Nodes(REFERENCE_EXPRESSION) {
				if x, ok := s.Reference(r); ok {
					record(r, x)
				}
			}
			for _, c := range ctx.Nodes(CALL_EXPRESSION) {
				list := valueArgumentList(t, c)
				if list == none {
					continue
				}
				for _, a := range childrenOfKind(t, list, VALUE_ARGUMENT) {
					if e := argumentExpression(t, a); e != none && t.Kind(e) == REFERENCE_EXPRESSION {
						if x, ok := s.Reference(e); ok {
							record(c, x)
						}
					}
				}
			}
			var found []nodeMessage
			for _, p := range classProperties {
				if !usedClass[p] {
					found = append(found, nodeMessage{p, "Private property"})
				}
			}
			for _, p := range ctorParams {
				if !usedCtor[p] {
					found = append(found, nodeMessage{p, "Constructor parameter"})
				}
			}
			for _, p := range topLevel {
				if !usedTop[p] {
					found = append(found, nodeMessage{p, "Private top level property"})
				}
			}
			for _, f := range found {
				nm, ok := name(t, f.node)
				if !ok {
					nm = "<no name provided>"
				}
				if allowed.Matches(nm) {
					continue
				}
				reportAtName(ctx, f.node, f.msg+" `"+nm+"` is unused.")
			}
		}), nil
	})
}

// referencedFunction is the declaration of the function a reference resolves to.
func referencedFunction(s sem.Semantic, r NodeID) (NodeID, bool) {
	if c, ok := s.Call(r); ok && c.Kind() == sem.CallFunction {
		return c.Symbol().DeclarationNode()
	}
	if x, ok := s.Reference(r); ok && x.Kind() == sem.KindFunction {
		return x.DeclarationNode()
	}
	return 0, false
}

// unusedPrivateProperty1x is detekt 1.23.8's UnusedPrivatePropertyVisitor, by name.
func unusedPrivateProperty1x(ctx *FileContext, allowed *JavaRegex) []NodeID {
	t := ctx.Tree
	var candidates []NodeID
	for _, p := range ctx.Nodes(VALUE_PARAMETER) {
		if parentKind(t, p) != FOR {
			continue
		}
		if d := child(t, p, DESTRUCTURING_DECLARATION); d != none {
			candidates = append(candidates, childrenOfKind(t, d, DESTRUCTURING_DECLARATION_ENTRY)...)
		} else {
			candidates = append(candidates, p)
		}
	}
	for _, c := range ctx.Nodes(PRIMARY_CONSTRUCTOR) {
		class, ok := t.ParentOK(c)
		isClass := ok && t.Kind(class) == CLASS
		expect := !isClass || hasModifier(t, class, EXPECT_KEYWORD)
		dataOrValue := isClass && (isData(t, class) || hasModifier(t, class, VALUE_KEYWORD) || hasModifier(t, class, INLINE_KEYWORD))
		actual := hasModifier(t, c, ACTUAL_KEYWORD)
		for _, p := range valueParameters(t, c) {
			if (isPrivate(t, p) || (!hasValOrVar(t, p) && !actual)) && !expect && !dataOrValue {
				candidates = append(candidates, p)
			}
		}
	}
	for _, c := range ctx.Nodes(SECONDARY_CONSTRUCTOR) {
		candidates = append(candidates, valueParameters(t, c)...)
	}
	for _, p := range ctx.Nodes(PROPERTY) {
		if (isPrivate(t, p) && (isMember(t, p) || isTopLevel(t, p))) || isLocal(t, p) {
			candidates = append(candidates, p)
		}
	}
	accessed := map[string]bool{}
	for _, r := range ctx.Nodes(REFERENCE_EXPRESSION) {
		if _, ok := t.AncestorOfKind(r, PACKAGE_DIRECTIVE); ok {
			continue
		}
		if _, ok := t.AncestorOfKind(r, IMPORT_DIRECTIVE); ok {
			continue
		}
		accessed[strings.Trim(t.Str(r), "`")] = true
	}
	var out []NodeID
	for _, p := range candidates {
		if n, ok := name(t, p); ok && !allowed.Matches(n) && !accessed[n] {
			out = append(out, p)
		}
	}
	return out
}

func isInPropertyInitializer(t *Tree, reference, parameter NodeID) bool {
	if p, ok := t.ParentOK(reference); ok {
		explicit := false
		switch t.Kind(p) {
		case CALLABLE_REFERENCE_EXPRESSION:
			explicit = lastExpressionChild(t, p) == reference
		case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
			explicit = selectorExpression(t, p) == reference
		}
		if explicit {
			return false
		}
	}
	parameterClass := containingClassOrObject(t, parameter)
	for p := strictParentOfKinds(t, reference, PROPERTY); p != none; p = strictParentOfKinds(t, p, PROPERTY) {
		if !isLocal(t, p) && containingClassOrObject(t, p) == parameterClass {
			if init := initializer(t, p); init != none && t.Start(init) <= t.Start(reference) && t.End(reference) <= t.End(init) {
				return true
			}
		}
	}
	return false
}
