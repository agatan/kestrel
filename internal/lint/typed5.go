package lint

// detekt rules requiring type resolution, part 5 (see typed_util.go for the license).

import (
	"fmt"
	"strings"
	"unicode"
	"unicode/utf8"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// accessorName is the getter/setter name of a property accessor (getX / setX).
func accessorName(property, accessor sem.Symbol, setter bool) string {
	if property.Kind() == sem.KindJavaSyntheticProperty {
		return accessor.FqName()
	}
	fq := property.FqName()
	prefix, n := "", fq
	if i := strings.LastIndexByte(fq, '.'); i >= 0 {
		prefix, n = fq[:i], fq[i+1:]
	}
	if r, size := utf8.DecodeRuneInString(n); size > 0 {
		n = strings.ToUpperSpecial(unicode.SpecialCase(nil), string(r)) + n[size:]
	}
	verb := "get"
	if setter {
		verb = "set"
	}
	if prefix != "" {
		prefix += "."
	}
	return prefix + verb + n
}

func isRustUppercase(r rune) bool { return unicode.In(r, unicode.Lu, unicode.Other_Uppercase) }

func init() {
	register("ForbiddenMethodCall", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := func(v, reason string) ValueWithReason {
			return ValueWithReason{Value: v, Reason: reason, HasReason: true}
		}
		values, err := valuesWithReason(meta, cfg, "methods", []ValueWithReason{
			r("kotlin.io.print", "print does not allow you to configure the output stream. Use a logger instead."),
			r("kotlin.io.println", "println does not allow you to configure the output stream. Use a logger instead."),
			r("java.math.BigDecimal.<init>(kotlin.Double)", "using `BigDecimal(Double)` can result in unexpected floating point precision behavior. Use `BigDecimal.valueOf(Double)` or `String.toBigDecimalOrNull()` instead."),
			r("java.math.BigDecimal.<init>(kotlin.String)", "using `BigDecimal(String)` can result in a `NumberFormatException`. Use `String.toBigDecimalOrNull()`"),
			r("kotlin.system.measureTimeMillis", "It is marked as obsolete. Use `kotlin.time.measureTime` instead."),
		})
		if err != nil {
			return nil, err
		}
		type method struct {
			m functionMatcher
			v ValueWithReason
		}
		var methods []method
		for _, v := range values {
			m, ok := functionMatcherFromSignature(v.Value)
			if !ok {
				return nil, invalidConfig(meta, "methods", "invalid function signature: "+v.Value)
			}
			methods = append(methods, method{m, v})
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok || len(methods) == 0 {
				return
			}
			t := ctx.Tree
			for n, end := RootNode+1, NodeID(t.Len()); n < end; n++ {
				check := false
				switch t.Kind(n) {
				case CALL_EXPRESSION, OPERATION_REFERENCE:
					check = true
				case DOT_QUALIFIED_EXPRESSION:
					sel := selectorExpression(t, n)
					check = sel != none && t.Kind(sel) != CALL_EXPRESSION
				case REFERENCE_EXPRESSION:
					check = parentKind(t, n) == CALLABLE_REFERENCE_EXPRESSION
				}
				if !check {
					continue
				}
				call, ok := s.Call(n)
				if !ok {
					if p, isRef := t.ParentOK(n); isRef && t.Kind(p) == CALLABLE_REFERENCE_EXPRESSION {
						call, ok = s.Call(p)
					}
				}
				if !ok {
					continue
				}
				symbols := append([]sem.Symbol{call.Symbol()}, call.Symbol().AllOverridden()...)
				for _, sy := range symbols {
					setter := false
					if p, ok := t.ParentOK(n); ok && t.Kind(p) == BINARY_EXPRESSION && operationToken(t, p) == EQ {
						setter = true
					}
					k := sy.Kind()
					accessor := (k == sem.KindProperty || k == sem.KindJavaSyntheticProperty) && t.Kind(n) != OPERATION_REFERENCE
					target, nm := sy, ""
					if accessor {
						a, ok := sy.PropertyAccessor(setter)
						if !ok {
							continue
						}
						target, nm = a, accessorName(sy, a, setter)
					} else {
						nm = callableFqNameString(target)
					}
					for i := range methods {
						m := &methods[i]
						found := false
						if accessor {
							found = m.m.fullyQualifiedName == nm
						} else {
							found = m.m.matchesNamed(s, target, nm)
						}
						if !found {
							continue
						}
						display := m.m.fullyQualifiedName
						if m.m.hasParameters {
							display += "(" + strings.Join(m.m.parameters, ", ") + ")"
						}
						if m.v.HasReason {
							ctx.Report(n, "The method `"+display+"` has been forbidden: "+m.v.Reason)
						} else {
							ctx.Report(n, "The method `"+display+"` has been forbidden in the detekt config.")
						}
						break
					}
				}
			}
		}), nil
	})

	typedSimple("DoubleNegativeExpression", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, kind := range []Kind{PREFIX_EXPRESSION, DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION} {
			for _, e := range ctx.Nodes(kind) {
				if pk := parentKind(t, e); pk == PREFIX_EXPRESSION || pk == DOT_QUALIFIED_EXPRESSION || pk == SAFE_ACCESS_EXPRESSION {
					continue
				}
				current, count := e, 0
			walk:
				for current != none && count < 2 {
					switch k := t.Kind(current); {
					case k == PREFIX_EXPRESSION && operationToken(t, current) == EXCL:
						count++
						next := none
						for c := range children(t, current) {
							if t.Kind(c) != OPERATION_REFERENCE && isExpression(t.Kind(c)) {
								next = c
								break
							}
						}
						current = next
					case (k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION) && func() bool {
						sel := selectorExpression(t, current)
						return sel != none && isCalling(s, sel, "kotlin.Boolean.not")
					}():
						count++
						current = receiverExpression(t, current)
					case k == CALL_EXPRESSION && isCalling(s, current, "kotlin.Boolean.not"):
						count++
						current = none
					default:
						break walk
					}
				}
				if count == 2 {
					ctx.Report(e, "Expression with two or more calls of operator `not` could be simplified.")
				}
			}
		}
	})

	typedSimple("ReplaceSafeCallChainWithRun", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(SAFE_ACCESS_EXPRESSION) {
			if parentKind(t, e) == SAFE_ACCESS_EXPRESSION {
				continue
			}
			r, count := receiverExpression(t, e), 0
			for r != none && t.Kind(r) == SAFE_ACCESS_EXPRESSION {
				if c, ok := s.Call(r); ok {
					if ty, ok := c.ReturnType(); ok && ty.CanBeNull() {
						break
					}
				}
				count++
				r = receiverExpression(t, r)
			}
			if count >= 1 {
				ctx.Report(e, "Chains of safe calls on non-nullable types can be surrounded with `run {}`.")
			}
		}
	})

	register("ForbiddenVoid", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreOverridden := cfg.Bool("ignoreOverridden", false)
		ignoreGenerics := cfg.Bool("ignoreUsageInGenerics", false)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, r := range ctx.Nodes(TYPE_REFERENCE) {
				ty, ok := s.TypeReference(r)
				fq, ok := typeClassFqName(ty, ok)
				if !ok || fq != "java.lang.Void" {
					continue
				}
				if ignoreOverridden && isPartOfOverriddenSignature(t, r) {
					continue
				}
				if ignoreGenerics && strictParentOfKinds(t, r, TYPE_ARGUMENT_LIST) != none {
					continue
				}
				ctx.Report(r, "'Void' should be replaced with 'Unit'.")
			}
		}), nil
	})

	register("CastNullableToNonNullableType", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignorePlatform := cfg.Bool("ignorePlatformTypes", true)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, e := range ctx.Nodes(BINARY_WITH_TYPE) {
				op := operationReference(t, e)
				if op == none || operationToken(t, e) != AS_KEYWORD {
					continue
				}
				left := binaryLeft(t, e)
				if left == none || t.Str(left) == "null" {
					continue
				}
				tr := child(t, e, TYPE_REFERENCE)
				if tr == none {
					continue
				}
				if ty, ok := s.TypeReference(tr); !ok || ty.CanBeNull() {
					continue
				}
				if !isNullableExpression(t, s, left, !ignorePlatform) {
					continue
				}
				ctx.Report(op, fmt.Sprintf("Use separate `null` assertion and type cast like ('(%s ?: error(\"null assertion message\")) as %s') instead of '%s'.",
					t.Str(left), t.Str(tr), t.Str(e)))
			}
		}), nil
	})

	register("BooleanPropertyNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		pattern := cfg.String("allowedPattern", "^(is|has|are)")
		allowed, err := NewJavaRegex(pattern)
		if err != nil {
			return nil, invalidRegexConfig(meta, "allowedPattern", err.Error(), err)
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, d := range propertyLikeDeclarations(ctx) {
				nm, ok := name(t, d)
				if !ok {
					continue
				}
				isBoolean := false
				if sy, ok := s.Declaration(d); ok {
					if ty, ok := sy.ReturnType(); ok {
						isBoolean = ty.IsClass("kotlin.Boolean") || ty.IsClass("java.lang.Boolean")
					}
				}
				if !isBoolean || hasModifier(t, d, CONST_KEYWORD) || allowed.ContainsMatchIn(nm) || isOverride(t, d) {
					continue
				}
				msg := "Boolean property name should match a " + pattern + " pattern. Actual name is " + nm
				if n := nameIdentifier(t, d); n != none {
					ctx.ReportRange(d, t.Start(n), t.End(n), msg)
				} else {
					ctx.Report(d, msg)
				}
			}
		}), nil
	})

	typedSimple("UnnecessaryApply", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			c := calleeExpression(t, call)
			if c == none || t.Str(c) != "apply" {
				continue
			}
			if isCalling(s, call, "kotlin.apply") && hasOnlyOneMemberAccessStatement(t, s, call) && !receiverIsUsed(t, s, call) {
				msg := "apply expression can be omitted"
				if parentKind(t, call) == SAFE_ACCESS_EXPRESSION {
					msg = "apply can be replaced with let or an if"
				}
				ctx.Report(call, msg)
			}
		}
	})

	register("NonBooleanPropertyPrefixedWithIs", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowGenerics := cfg.Bool("allowSingleTypedGenerics", false)
		booleanTypes := []string{"kotlin.Boolean", "java.lang.Boolean", "java.util.concurrent.atomic.AtomicBoolean"}
		isBool := func(fq string) bool {
			for _, b := range booleanTypes {
				if b == fq {
					return true
				}
			}
			return false
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, d := range propertyLikeDeclarations(ctx) {
				nm, ok := name(t, d)
				if !ok || !strings.HasPrefix(nm, "is") {
					continue
				}
				third := []rune(nm)
				if len(third) < 3 || !isRustUppercase(third[2]) {
					continue
				}
				sy, ok := s.Declaration(d)
				if !ok {
					continue
				}
				ty, ok := sy.ReturnType()
				if !ok {
					continue
				}
				if ty.IsFunctionType() {
					if args := ty.Arguments(); len(args) > 0 && !args[len(args)-1].Star {
						ty = s.Ty(args[len(args)-1].Type)
					}
				}
				fq, ok := typeClassFqName(ty, true)
				if !ok || isBool(fq) {
					continue
				}
				if allowGenerics {
					if args := ty.Arguments(); len(args) == 1 && !args[0].Star {
						if afq, ok := typeClassFqName(s.Ty(args[0].Type), true); ok && isBool(afq) {
							continue
						}
					}
				}
				ctx.Report(d, "Non-boolean properties shouldn't start with 'is' prefix. Actual type of "+nm+": "+lastSegment(fq))
			}
		}), nil
	})
}

// propertyLikeDeclarations are the val/var parameters and the properties, in order.
func propertyLikeDeclarations(ctx *FileContext) []NodeID {
	t := ctx.Tree
	var out []NodeID
	for _, p := range ctx.Nodes(VALUE_PARAMETER) {
		if hasValOrVar(t, p) {
			out = append(out, p)
		}
	}
	out = append(out, ctx.Nodes(PROPERTY)...)
	sortNodes(out)
	return out
}

func isPartOfOverriddenSignature(t *Tree, r NodeID) bool {
	function := strictParentOfKinds(t, r, FUN)
	inReturnType := false
	if function != none {
		if tr := typeReference(t, function); tr != none && t.Contains(tr, r) {
			inReturnType = true
		}
	}
	isParameterType := strictParentOfKinds(t, r, VALUE_PARAMETER) != none
	return (inReturnType || isParameterType) && function != none && isOverride(t, function)
}

func hasOnlyOneMemberAccessStatement(t *Tree, s sem.Semantic, call NodeID) bool {
	las := lambdaArguments(t, call)
	if len(las) == 0 {
		return false
	}
	lambda := lambdaArgumentExpression(t, las[0])
	if lambda == none {
		return false
	}
	f := functionLiteral(t, lambda)
	if f == none {
		return false
	}
	body := child(t, f, BLOCK)
	if body == none {
		return false
	}
	st := blockStatements(t, body)
	if len(st) != 1 {
		return false
	}
	single := st[0]
	switch k := t.Kind(single); {
	case k == BINARY_EXPRESSION:
		switch operationToken(t, single) {
		case EQ, PLUSEQ, MINUSEQ, MULTEQ, DIVEQ, PERCEQ:
		default:
			return false
		}
		if single = binaryLeft(t, single); single == none {
			return false
		}
	case k == THIS_EXPRESSION || k == REFERENCE_EXPRESSION || k == DOT_QUALIFIED_EXPRESSION || k == CALL_EXPRESSION || k == ARRAY_ACCESS_EXPRESSION:
	default:
		return false
	}
	lambdaSymbol, ok := s.Declaration(f)
	if !ok {
		return false
	}
	uses := 0
	for n, end := single, t.SubtreeEnd(single); n < end; n++ {
		if t.Kind(n) != REFERENCE_EXPRESSION {
			continue
		}
		var owner sem.ReceiverOwner
		if p, ok := t.ParentOK(n); ok && t.Kind(p) == THIS_EXPRESSION {
			owner, _ = s.ThisOwner(p)
		} else if c, ok := s.Call(n); ok {
			owner = c.ImplicitReceiver()
		}
		if owner.Kind == sem.OwnerExtensionReceiverOf && owner.Symbol == lambdaSymbol.H {
			uses++
		}
	}
	return uses == 1
}

// receiverIsUsed is detekt-psi-utils KtCallExpression.receiverIsUsed().
func receiverIsUsed(t *Tree, s sem.Semantic, call NodeID) bool {
	q, ok := t.ParentOK(call)
	if !ok || !isQualifiedKind(t.Kind(q)) {
		return true
	}
	scope, hasScope := t.ParentOK(q)
	return !((!hasScope || t.Kind(scope) == BLOCK) && !isUsedAsExpression(t, s, q))
}
