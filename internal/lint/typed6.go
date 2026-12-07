package lint

// detekt rules requiring type resolution, part 6 (see typed_util.go for the license).

import (
	"slices"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// matchersWithReason parses `methods`-like lists of function signatures with reasons.
func matchersWithReason(meta *RuleMeta, cfg *Config, key string, def []ValueWithReason) ([]functionMatcher, []ValueWithReason, error) {
	values, err := valuesWithReason(meta, cfg, key, def)
	if err != nil {
		return nil, nil, err
	}
	ms := make([]functionMatcher, len(values))
	for i, v := range values {
		m, ok := functionMatcherFromSignature(v.Value)
		if !ok {
			return nil, nil, invalidConfig(meta, key, "invalid function signature: "+v.Value)
		}
		ms[i] = m
	}
	return ms, values, nil
}

func (m *functionMatcher) display() string {
	if m.hasParameters {
		return m.fullyQualifiedName + "(" + strings.Join(m.parameters, ", ") + ")"
	}
	return m.fullyQualifiedName
}

func init() {
	typedSimple("UseOrEmpty", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(BINARY_EXPRESSION) {
			if operationToken(t, e) != ELVIS {
				continue
			}
			left, right := binaryLeft(t, e), binaryRight(t, e)
			if left == none || right == none || !isEmptyElement(t, s, right) {
				continue
			}
			lt, ok := s.ExpressionType(left)
			if !ok || !lt.IsMarkedNullable() {
				continue
			}
			if inner := deparenthesize(t, left); inner != none && t.Kind(inner) == ARRAY_ACCESS_EXPRESSION {
				if c, ok := s.Call(inner); ok && c.Kind() == sem.CallFunction {
					if sy := c.Symbol(); sy.Info().Modifiers.IsOperator && len(sy.TypeParameters()) > 0 {
						continue
					}
				}
			}
			rt, ok := s.ExpressionType(right)
			rc, ok := typeClassFqName(rt, ok)
			if !ok || !lt.IsSubtypeOf(rc) {
				continue
			}
			ctx.Report(e, "This '?: "+t.Str(right)+"' can be replaced with 'orEmpty()' call")
		}
	})

	register("ForbiddenNamedParam", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ms, values, err := matchersWithReason(meta, cfg, "methods", nil)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, n := range ctx.Nodes(CALL_EXPRESSION) {
				named := false
				for _, a := range valueArguments(t, n) {
					if _, ok := argumentName(t, a); ok {
						named = true
						break
					}
				}
				if !named {
					continue
				}
				c, ok := s.Call(n)
				if !ok {
					continue
				}
				for _, sy := range append([]sem.Symbol{c.Symbol()}, c.Symbol().AllOverridden()...) {
					for i := range ms {
						if !ms[i].matches(s, sy) {
							continue
						}
						d := ms[i].display()
						if values[i].HasReason {
							ctx.Report(n, "The method `"+d+"` has been forbidden from using named param: "+values[i].Reason)
						} else {
							ctx.Report(n, "The method `"+d+"` has been forbidden from using named param in the detekt config.")
						}
						break
					}
				}
			}
		}), nil
	})

	register("DoubleMutabilityForCollection", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		mutableTypes := cfg.StringList("mutableTypes", []string{"kotlin.collections.MutableList", "kotlin.collections.MutableMap", "kotlin.collections.MutableSet",
			"java.util.ArrayList", "java.util.LinkedHashSet", "java.util.HashSet", "java.util.LinkedHashMap", "java.util.HashMap"})
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, p := range ctx.Nodes(PROPERTY) {
				if !isVar(t, p) {
					continue
				}
				d, ok := s.Declaration(p)
				if !ok {
					continue
				}
				fq, ok := typeClassFqName(d.ReturnType())
				if !ok || !slices.Contains(mutableTypes, fq) {
					continue
				}
				msg := "Variable " + nameOf(t, p) + " is declared as `var` with a mutable type " + fq + ". Consider using `val` or an immutable collection or value type"
				if detekt1 {
					ctx.Report(p, msg)
					continue
				}
				if k := childOfKinds(t, p, VAR_KEYWORD, VAL_KEYWORD); k != none {
					ctx.ReportRange(p, t.Start(k), t.End(k), msg)
				} else {
					ctx.Report(p, msg)
				}
			}
		}), nil
	})

	register("MissingSuperCall", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		annotations := cfg.StringList("mustInvokeSuperAnnotations", []string{"androidx.annotation.CallSuper", "javax.annotation.OverridingMethodsMustInvokeSuper"})
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				if !isOverride(t, f) {
					continue
				}
				sy, ok := s.Declaration(f)
				if !ok {
					continue
				}
				var parent sem.Symbol
				found := false
				for _, o := range sy.AllOverridden() {
					for _, a := range o.Annotations() {
						if slices.Contains(annotations, a.FqName) {
							parent, found = o, true
							break
						}
					}
					if found {
						break
					}
				}
				if !found {
					continue
				}
				id := parent.Info().ID
				called := false
				for e, end := f+1, t.SubtreeEnd(f); e < end && !called; e++ {
					if !isQualifiedKind(t.Kind(e)) {
						continue
					}
					c, ok := s.Call(e)
					if !ok {
						continue
					}
					for _, x := range append([]sem.Symbol{c.Symbol()}, c.Symbol().AllOverridden()...) {
						if x.Info().ID == id {
							called = true
							break
						}
					}
				}
				if !called {
					ctx.Report(f, "Overriding method is missing a call to overridden super method.")
				}
			}
		}), nil
	})

	typedSimple("ObjectLiteralToLambda", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, literal := range ctx.Nodes(OBJECT_LITERAL) {
			declaration := child(t, literal, OBJECT_DECLARATION)
			if declaration == none {
				continue
			}
			if _, ok := name(t, declaration); ok {
				continue
			}
			object, ok := s.Declaration(declaration)
			if !ok {
				if object, ok = s.Declaration(literal); !ok {
					continue
				}
			}
			sup := object.Supertypes()
			if len(sup) != 1 || !isFunctionalInterface(sup[0]) {
				continue
			}
			if hasConvertibleMethod(t, s, declaration, object) {
				ctx.Report(literal, "Report object literals that can be changed to lambdas.")
			}
		}
	})

	register("ImplicitUnitReturnType", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		explicit := cfg.Bool("allowExplicitReturnType", true)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				if isLocal(t, f) || (explicit && typeReference(t, f) != none) {
					continue
				}
				sy, ok := s.Declaration(f)
				if !ok {
					continue
				}
				visible := func(n NodeID) bool {
					d, ok := s.Declaration(n)
					if !ok {
						return false
					}
					v := d.Visibility()
					return v == sem.Public || v == sem.Protected
				}
				all := visible(f)
				for a := range ancestors(t, f) {
					if k := t.Kind(a); all && (k == CLASS || k == OBJECT_DECLARATION) {
						all = visible(a)
					}
				}
				if !all {
					continue
				}
				body := bodyExpression(t, f)
				if body == none || t.Kind(body) == BLOCK || t.Str(body) == "Unit" {
					continue
				}
				if rt, ok := sy.ReturnType(); !ok || !rt.IsUnit() {
					continue
				}
				nm, ok := name(t, f)
				if !ok {
					nm = "null"
				}
				extra := ""
				if explicit {
					extra = " or specify the return type explicitly"
				}
				target := nameIdentifier(t, f)
				if target == none {
					target = f
				}
				ctx.Report(target, "'"+nm+"' has the implicit return type `Unit`. Prefer using a block statement"+extra+".")
			}
		}), nil
	})
}

// isEmptyElement is KtExpression.isEmptyElement().
func isEmptyElement(t *Tree, s sem.Semantic, e NodeID) bool {
	empty := map[string]string{"emptyList": "kotlin.collections.emptyList", "emptySet": "kotlin.collections.emptySet", "emptyMap": "kotlin.collections.emptyMap",
		"emptySequence": "kotlin.sequences.emptySequence", "emptyArray": "kotlin.emptyArray"}
	factory := map[string]string{"listOf": "kotlin.collections.listOf", "setOf": "kotlin.collections.setOf", "mapOf": "kotlin.collections.mapOf",
		"sequenceOf": "kotlin.sequences.sequenceOf", "arrayOf": "kotlin.arrayOf"}
	switch t.Kind(e) {
	case CALL_EXPRESSION:
		c := calleeExpression(t, e)
		if c == none {
			return false
		}
		callee := t.Str(c)
		em, hasEmpty := empty[callee]
		fa, hasFactory := factory[callee]
		if !hasEmpty && !hasFactory {
			return false
		}
		call, ok := s.Call(e)
		if !ok || call.Kind() != sem.CallFunction {
			return false
		}
		fq := call.FqName()
		return (hasEmpty && fq == em) || (hasFactory && fq == fa && len(valueArguments(t, e)) == 0)
	case STRING_TEMPLATE:
		return len(stringEntries(t, e)) == 0
	}
	return false
}

// isFunctionalInterface is KaType.isFunctionalInterface.
func isFunctionalInterface(ty sem.Type) bool {
	class, ok := ty.ClassSymbol()
	if !ok {
		return false
	}
	info := class.Info()
	if info.Kind != sem.KindInterface {
		return false
	}
	if info.Modifiers.IsFunInterface {
		return true
	}
	if info.Origin != sem.OriginJavaLibrary && info.Origin != sem.OriginJavaSource {
		return false
	}
	var abstract []sem.Symbol
	for _, m := range class.MemberScopeCallables() {
		if m.Info().Modality == sem.Abstract {
			abstract = append(abstract, m)
		}
	}
	return len(abstract) == 1 && abstract[0].Kind() == sem.KindFunction
}

func isObjectType(ty sem.Type, ok bool, object sem.Symbol) bool {
	if !ok {
		return false
	}
	c, ok := ty.ClassSymbol()
	return ok && c.H == object.H
}

func containsMethodOf(t *Tree, s sem.Semantic, body NodeID, object sem.Symbol) bool {
	classOwner := sem.ReceiverOwner{Kind: sem.OwnerClass, Symbol: object.H}
	for e, end := body, t.SubtreeEnd(body); e < end; e++ {
		if t.Kind(e) == THIS_EXPRESSION {
			if o, ok := s.ThisOwner(e); ok && o == classOwner {
				return true
			}
			if ty, ok := s.ExpressionType(e); isObjectType(ty, ok, object) {
				return true
			}
		}
		if !isExpression(t.Kind(e)) {
			continue
		}
		if c, ok := s.Call(e); ok {
			if c.ImplicitReceiver() == classOwner {
				return true
			}
			if dt, ok := c.DispatchReceiver(); isObjectType(dt, ok, object) {
				return true
			}
			if et, ok := c.ExtensionReceiver(); isObjectType(et, ok, object) {
				return true
			}
		}
	}
	return false
}

func hasConvertibleMethod(t *Tree, s sem.Semantic, declaration NodeID, object sem.Symbol) bool {
	b := classBody(t, declaration)
	if b == none {
		return false
	}
	var decls []NodeID
	for c := range children(t, b) {
		if isDeclaration(t.Kind(c)) {
			decls = append(decls, c)
		}
	}
	if len(decls) != 1 || t.Kind(decls[0]) != FUN {
		return false
	}
	body := bodyExpression(t, decls[0])
	return body != none && isOverride(t, decls[0]) && !containsMethodOf(t, s, body, object)
}
