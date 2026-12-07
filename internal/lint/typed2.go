package lint

// detekt rules requiring type resolution, part 2 (see typed_util.go for the license).

import (
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	typedSimple("NullableBooleanCheck", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(BINARY_EXPRESSION) {
			if operationToken(t, e) != ELVIS {
				continue
			}
			left, right := binaryLeft(t, e), binaryRight(t, e)
			if left == none || right == none || t.Kind(right) != BOOLEAN_CONSTANT {
				continue
			}
			if ty, ok := s.ExpressionType(left); !ok || !ty.IsBoolean() || !ty.IsMarkedNullable() {
				continue
			}
			suffix := "`== true` rather than `?: false`"
			if t.Str(right) == "true" {
				suffix = "`!= false` rather than `?: true`"
			}
			ctx.Report(e, "The nullable boolean check `"+t.Str(e)+"` should use "+suffix)
		}
	})

	typedSimple("ImplicitDefaultLocale", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		check := func(e NodeID) {
			sel := selectorExpression(t, e)
			callee := sel
			if sel != none && t.Kind(sel) == CALL_EXPRESSION {
				callee = calleeExpression(t, sel)
			}
			if callee == none || t.Str(callee) != "format" {
				return
			}
			c, ok := s.Call(e)
			if !ok || c.Kind() != sem.CallFunction || c.FqName() != "kotlin.text.format" {
				return
			}
			if ps := c.Symbol().ValueParameters(); len(ps) > 0 && s.Ty(ps[0].Ty).IsClass("java.util.Locale") {
				return
			}
			ctx.Report(e, t.Str(e)+" uses implicitly default locale for string formatting.")
		}
		for _, e := range ctx.Nodes(DOT_QUALIFIED_EXPRESSION) {
			check(e)
		}
		for _, e := range ctx.Nodes(SAFE_ACCESS_EXPRESSION) {
			check(e)
		}
	})

	typedSimple("UnreachableCatchBlock", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		catchType := func(c NodeID) (sem.Type, bool) {
			list := child(t, c, VALUE_PARAMETER_LIST)
			if list == none {
				return sem.Type{}, false
			}
			param := child(t, list, VALUE_PARAMETER)
			if param == none {
				return sem.Type{}, false
			}
			d, ok := s.Declaration(param)
			if !ok {
				return sem.Type{}, false
			}
			return d.ReturnType()
		}
		for _, catch := range ctx.Nodes(CATCH) {
			try, ok := t.ParentOK(catch)
			if !ok || t.Kind(try) != TRY {
				continue
			}
			var previous []NodeID
			for _, c := range childrenOfKind(t, try, CATCH) {
				if c == catch {
					break
				}
				previous = append(previous, c)
			}
			if len(previous) == 0 {
				continue
			}
			ty, ok := catchType(catch)
			if !ok {
				continue
			}
			for _, p := range previous {
				if prev, ok := catchType(p); ok && ty.IsSubtypeOfType(prev) {
					ctx.Report(catch, "This catch block is unreachable.")
					break
				}
			}
		}
	})

	typedSimple("HasPlatformType", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		check := func(d NodeID) {
			if isLocal(t, d) || typeReference(t, d) != none {
				return
			}
			if c := containingClassOrObject(t, d); c != none && isLocal(t, c) {
				return
			}
			sym, ok := s.Declaration(d)
			if !ok || sym.Visibility() != sem.Public {
				return
			}
			if ty, ok := sym.ReturnType(); ok && ty.IsFlexible() {
				kind := "PROPERTY"
				if t.Kind(d) == FUN {
					kind = "FUN"
				}
				ctx.Report(d, kind+" has implicit platform type. Type must be declared explicitly.")
			}
		}
		for _, d := range ctx.Nodes(FUN) {
			check(d)
		}
		for _, d := range ctx.Nodes(PROPERTY) {
			check(d)
		}
	})

	typedSimple("UseSumOfInsteadOfFlatMapSize", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none || !isCalling(s, call, "kotlin.collections.flatMap", "kotlin.collections.flatten") {
				continue
			}
			receiver := call
			if p, ok := t.ParentOK(call); ok && isQualifiedKind(t.Kind(p)) && selectorExpression(t, p) == call {
				receiver = p
			}
			q, ok := t.ParentOK(receiver)
			if !ok || !isQualifiedKind(t.Kind(q)) || receiverExpression(t, q) != receiver {
				continue
			}
			selector := selectorExpression(t, q)
			if selector == none {
				continue
			}
			sizeOrCount := false
			if t.Kind(selector) == REFERENCE_EXPRESSION && t.Str(selector) == "size" {
				ty, ok := s.ExpressionType(receiver)
				sizeOrCount = ok && ty.IsSubtypeOf("kotlin.collections.List")
			} else {
				sizeOrCount = t.Kind(selector) == CALL_EXPRESSION && isCalling(s, selector, "kotlin.collections.count")
			}
			if !sizeOrCount {
				continue
			}
			selText := t.Str(selector)
			if t.Kind(selector) == CALL_EXPRESSION {
				selText = ""
				if c := calleeExpression(t, selector); c != none {
					selText = t.Str(c)
				}
			}
			ctx.Report(call, "Use 'sumOf' instead of '"+t.Str(callee)+"' and '"+selText+"'")
		}
	})

	typedSimple("CastToNullableType", func(ctx *FileContext, s sem.Semantic) {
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
			right := child(t, e, TYPE_REFERENCE)
			if right == none {
				continue
			}
			nullable := typeElement(t, right)
			if nullable == none || t.Kind(nullable) != NULLABLE_TYPE {
				continue
			}
			exprType, ok := s.ExpressionType(left)
			if !ok {
				continue
			}
			rt, ok := s.TypeReference(right)
			if !ok {
				continue
			}
			cs, ok := rt.ClassSymbol()
			if !ok {
				continue
			}
			casted := cs.FqName()
			if c, ok := exprType.ClassSymbol(); (ok && c.FqName() == casted) || exprType.IsSubtypeOf(casted) {
				continue
			}
			inner := ""
			for c := range children(t, nullable) {
				if !t.Kind(c).IsToken() {
					inner = t.Str(c)
					break
				}
			}
			ctx.Report(op, "Use the safe cast ('as? "+inner+"') instead of 'as "+t.Str(nullable)+"'.")
		}
	})

	register("ForbiddenOptIn", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		markers, err := valuesWithReason(meta, cfg, "markerClasses", nil)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, n := range ctx.Nodes(ANNOTATION_ENTRY) {
				cc := child(t, n, CONSTRUCTOR_CALLEE)
				if cc == none {
					continue
				}
				tr := child(t, cc, TYPE_REFERENCE)
				if tr == none {
					continue
				}
				if ty, ok := s.TypeReference(tr); !ok || !ty.IsClass("kotlin.OptIn") {
					continue
				}
				seen := map[string]bool{}
				for _, a := range valueArguments(t, n) {
					e := argumentExpression(t, a)
					if e == none || t.Kind(e) != CLASS_LITERAL_EXPRESSION {
						continue
					}
					r := firstExpressionChild(t, e)
					if r == none || t.Kind(r) != REFERENCE_EXPRESSION {
						continue
					}
					name := strings.Trim(t.Str(r), "`")
					if seen[name] {
						continue
					}
					seen[name] = true
					for i := len(markers) - 1; i >= 0; i-- {
						if markers[i].Value != name {
							continue
						}
						if markers[i].HasReason {
							ctx.Report(n, "The opt-in `"+name+"` has been forbidden: "+markers[i].Reason)
						} else {
							ctx.Report(n, "The opt-in `"+name+"` has been forbidden in the detekt config.")
						}
						break
					}
				}
			}
		}), nil
	})

	typedSimple("UseEmptyCounterpart", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		counterparts := [][2]string{{"kotlin.arrayOf", "emptyArray"}, {"kotlin.collections.listOf", "emptyList"}, {"kotlin.collections.listOfNotNull", "emptyList"},
			{"kotlin.collections.mapOf", "emptyMap"}, {"kotlin.sequences.sequenceOf", "emptySequence"}, {"kotlin.collections.setOf", "emptySet"}}
		short := func(fq string) string { return fq[strings.LastIndexByte(fq, '.')+1:] }
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none {
				continue
			}
			known := false
			for _, c := range counterparts {
				known = known || short(c[0]) == t.Str(callee)
			}
			if !known {
				continue
			}
			c, ok := s.Call(call)
			if !ok || c.Kind() != sem.CallFunction {
				continue
			}
			fq := c.FqName()
			for _, x := range counterparts {
				if x[0] == fq {
					if len(valueArguments(t, call)) == 0 {
						ctx.Report(call, short(fq)+" can be replaced with "+x[1])
					}
					break
				}
			}
		}
	})

	typedSimple("NullableToStringCall", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		var found []NodeID
		for _, e := range ctx.Nodes(REFERENCE_EXPRESSION) {
			call, isCall := t.ParentOK(e)
			isCall = isCall && t.Kind(call) == CALL_EXPRESSION
			base := e
			if isCall {
				base = call
			}
			qualified, hasQ := t.ParentOK(base)
			hasQ = hasQ && isQualifiedKind(t.Kind(qualified)) && selectorExpression(t, qualified) == base
			top := base
			if hasQ {
				top = qualified
			}
			entry, hasEntry := t.ParentOK(top)
			hasEntry = hasEntry && (t.Kind(entry) == SHORT_STRING_TEMPLATE_ENTRY || t.Kind(entry) == LONG_STRING_TEMPLATE_ENTRY)
			if isCall && isCalling(s, call, "kotlin.toString") {
				found = append(found, top)
			} else if hasEntry {
				if x := firstExpressionChild(t, entry); x != none && isNullableExpression(t, s, x, false) {
					found = append(found, entry)
				}
			}
		}
		for _, n := range found {
			ctx.Report(n, "This call '"+t.Str(n)+"' may return the string \"null\".")
		}
	})

	typedSimple("ArrayPrimitive", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		const desc = "Using `Array<Primitive>` leads to implicit boxing and a performance hit."
		isArrayPrimitive := func(ty sem.Type, ok bool) bool {
			if !ok {
				return false
			}
			c, ok := ty.ClassSymbol()
			if !ok || c.FqName() != "kotlin.Array" {
				return false
			}
			e, ok := ty.Argument(0)
			return ok && e.IsPrimitive()
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none || (t.Str(callee) != "arrayOf" && t.Str(callee) != "emptyArray") {
				continue
			}
			c, ok := s.Call(call)
			if !ok || c.Kind() != sem.CallFunction {
				continue
			}
			if isArrayPrimitive(c.ReturnType()) {
				ctx.Report(call, desc)
			}
		}
		var decls []NodeID
		for _, k := range []Kind{FUN, PROPERTY, VALUE_PARAMETER, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, DESTRUCTURING_DECLARATION_ENTRY} {
			decls = append(decls, ctx.Nodes(k)...)
		}
		sortNodes(decls)
		for _, d := range decls {
			for _, r := range []NodeID{typeReference(t, d), receiverTypeReference(t, d)} {
				if r == none {
					continue
				}
				refs := []NodeID{r}
				for n := range descendantsOfKind(t, r, TYPE_REFERENCE) {
					refs = append(refs, n)
				}
				for _, n := range refs {
					if isArrayPrimitive(s.TypeReference(n)) {
						ctx.Report(n, desc)
					}
				}
			}
		}
	})

	typedSimple("RedundantSuspendModifier", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			suspend := modifier(t, f, SUSPEND_KEYWORD)
			if suspend == none {
				continue
			}
			if bodyExpression(t, f) == none || isOverride(t, f) || hasModifier(t, f, ACTUAL_KEYWORD) || hasModifier(t, f, OPEN_KEYWORD) {
				continue
			}
			if d, ok := s.Declaration(f); ok && d.Info().Modality == sem.Open {
				continue
			}
			hasSuspendCalls := false
			for d, end := f+1, t.SubtreeEnd(f); d < end && !hasSuspendCalls; d++ {
				switch t.Kind(d) {
				case OPERATION_REFERENCE, REFERENCE_EXPRESSION, CALL_EXPRESSION, ARRAY_ACCESS_EXPRESSION:
				default:
					continue
				}
				c, ok := s.Call(d)
				if !ok {
					continue
				}
				switch c.Kind() {
				case sem.CallFunction:
					hasSuspendCalls = c.Symbol().Info().Modifiers.IsSuspend
				case sem.CallVariableAccess:
					hasSuspendCalls = c.FqName() == "kotlin.coroutines.coroutineContext"
				}
			}
			if !hasSuspendCalls {
				ctx.ReportRange(f, t.Start(suspend), t.End(suspend), "Function has redundant `suspend` modifier.")
			}
		}
	})
}
