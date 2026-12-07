package lint

// detekt rules requiring type resolution, part 3 (see typed_util.go for the license).

import (
	"slices"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

func lastSegment(s string) string { return s[strings.LastIndexByte(s, '.')+1:] }

// typeClassFqName is `type?.classSymbol?.fqName`.
func typeClassFqName(ty sem.Type, ok bool) (string, bool) {
	if !ok {
		return "", false
	}
	c, ok := ty.ClassSymbol()
	if !ok {
		return "", false
	}
	return c.FqName(), true
}

func init() {
	arrayCalls := []string{"kotlin.arrayOf", "kotlin.emptyArray", "kotlin.booleanArrayOf", "kotlin.charArrayOf", "kotlin.intArrayOf", "kotlin.byteArrayOf",
		"kotlin.shortArrayOf", "kotlin.floatArrayOf", "kotlin.longArrayOf", "kotlin.doubleArrayOf", "kotlin.ubyteArrayOf", "kotlin.ushortArrayOf",
		"kotlin.uintArrayOf", "kotlin.ulongArrayOf", "kotlin.arrayOfNulls"}
	typedSimple("SpreadOperator", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, list := range ctx.Nodes(VALUE_ARGUMENT_LIST) {
			for _, arg := range childrenOfKind(t, list, VALUE_ARGUMENT) {
				if child(t, arg, MUL) == none {
					continue
				}
				canSkip := false
				if e := argumentExpression(t, arg); e != none {
					if c, ok := s.Call(e); ok {
						info := c.Symbol().Info()
						switch c.Kind() {
						case sem.CallVariableAccess:
							canSkip = info.Kind == sem.KindValueParameter && info.Modifiers.IsVararg
						case sem.CallFunction:
							canSkip = info.Kind == sem.KindConstructor || slices.Contains(arrayCalls, info.FqName)
						}
					}
				}
				if !canSkip {
					ctx.Report(list, "Used in this way a spread operator causes a full copy of the array to be created before calling a method. This may result in a performance penalty.")
				}
			}
		}
	})

	typedSimple("DontDowncastCollectionTypes", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		mutable := map[string][]string{
			"kotlin.collections.List": {"kotlin.collections.MutableList", "java.util.ArrayList"},
			"kotlin.collections.Set":  {"kotlin.collections.MutableSet", "java.util.LinkedHashSet", "java.util.HashSet"},
			"kotlin.collections.Map":  {"kotlin.collections.MutableMap", "java.util.LinkedHashMap", "java.util.HashMap"},
		}
		nodes := append(append([]NodeID(nil), ctx.Nodes(IS_EXPRESSION)...), ctx.Nodes(BINARY_WITH_TYPE)...)
		sortNodes(nodes)
		for _, e := range nodes {
			left, right := firstExpressionChild(t, e), child(t, e, TYPE_REFERENCE)
			if left == none || right == none {
				continue
			}
			lt, ok := s.ExpressionType(left)
			leftClass, ok := typeClassFqName(lt, ok)
			if !ok {
				continue
			}
			rt, ok := s.TypeReference(right)
			rightClass, ok := typeClassFqName(rt, ok)
			if !ok {
				continue
			}
			ms, ok := mutable[leftClass]
			if !ok || !slices.Contains(ms, rightClass) {
				continue
			}
			ln, rn := lastSegment(leftClass), lastSegment(rightClass)
			msg := "Down-casting from type " + ln + " to " + rn + " is risky."
			if strings.HasPrefix(rn, "Mutable") {
				msg += " Use `to" + rn + "()` instead."
			}
			ctx.Report(e, msg)
		}
	})

	typedSimple("CoroutineLaunchedInTestWithoutRunTest", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, function := range ctx.Nodes(FUN) {
			body := bodyExpression(t, function)
			if body == none {
				continue
			}
			isTest := false
			for _, a := range annotationEntries(t, function) {
				if r := annotationTypeReference(t, a); r != none && lastSegment(t.Str(r)) == "Test" {
					isTest = true
				}
			}
			if !isTest {
				continue
			}
			if c, ok := s.Call(body); ok && c.FqName() == "kotlinx.coroutines.test.runTest" {
				continue
			}
			if launches(t, s, function, map[sem.SymbolHandle]bool{}) {
				ctx.Report(function, "Launching coroutines in tests without a `runTest` block.")
			}
		}
	})

	typedSimple("CharArrayToStringCall", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		classOf := func(e NodeID) string {
			ty, ok := s.ExpressionType(e)
			n, _ := typeClassFqName(ty, ok)
			return n
		}
		var found []NodeID
		for _, k := range []Kind{DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION} {
			for _, q := range ctx.Nodes(k) {
				sel := selectorExpression(t, q)
				if sel == none || t.Kind(sel) != CALL_EXPRESSION {
					continue
				}
				r := receiverExpression(t, q)
				if r == none || classOf(r) != "kotlin.CharArray" {
					continue
				}
				if c, ok := s.Call(sel); ok && c.Kind() == sem.CallFunction && c.FqName() == "kotlin.Any.toString" {
					found = append(found, q)
				}
			}
		}
		for _, b := range ctx.Nodes(BINARY_EXPRESSION) {
			right := binaryRight(t, b)
			if right != none && classOf(right) == "kotlin.CharArray" && classOf(b) == "kotlin.String" {
				found = append(found, right)
			}
		}
		for _, k := range []Kind{SHORT_STRING_TEMPLATE_ENTRY, LONG_STRING_TEMPLATE_ENTRY} {
			for _, entry := range ctx.Nodes(k) {
				if e := firstExpressionChild(t, entry); e != none && classOf(e) == "kotlin.CharArray" {
					found = append(found, e)
				}
			}
		}
		slices.Sort(found)
		for _, n := range found {
			ctx.Report(n, "Use `concatToString()` call instead of `toString()` call.")
		}
	})

	var anyOrNoneIDs []string
	for _, p := range []string{"kotlin.collections", "kotlin.sequences", "kotlin.text"} {
		for _, n := range []string{"find", "firstOrNull", "lastOrNull"} {
			anyOrNoneIDs = append(anyOrNoneIDs, p+"."+n)
		}
	}
	typedSimple("UseAnyOrNoneInsteadOfFind", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none {
				continue
			}
			q := strictParentOfKinds(t, call, DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION)
			if q == none {
				q = call
			}
			binary := strictParentOfKinds(t, q, BINARY_EXPRESSION)
			if binary == none || (binaryLeft(t, binary) != q && binaryRight(t, binary) != q) {
				continue
			}
			if !isCalling(s, call, anyOrNoneIDs...) {
				continue
			}
			var replacement string
			switch {
			case isNonNullCheck(t, binary):
				replacement = "any"
			case isNullCheck(t, binary, true):
				replacement = "none"
			default:
				continue
			}
			ctx.Report(call, "Use '"+replacement+"' instead of '"+t.Str(callee)+"'")
		}
	})

	typedSimple("UnnecessarySafeCall", func(ctx *FileContext, s sem.Semantic) {
		for _, e := range ctx.Nodes(SAFE_ACCESS_EXPRESSION) {
			for _, d := range s.DiagnosticsOn(e) {
				if d.Factory == "UNNECESSARY_SAFE_CALL" {
					ctx.Report(e, ctx.Tree.Str(e)+" contains an unnecessary safe call operator")
					break
				}
			}
		}
	})

	typedSimple("InstanceOfCheckForException", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, catch := range ctx.Nodes(CATCH) {
			list := child(t, catch, VALUE_PARAMETER_LIST)
			if list == none {
				continue
			}
			param := child(t, list, VALUE_PARAMETER)
			body := child(t, catch, BLOCK)
			if param == none || body == none {
				continue
			}
			paramName, hasName := name(t, param)
			var catchType sem.Type
			hasCatchType := false
			if r := typeReference(t, param); r != none {
				catchType, hasCatchType = s.TypeReference(r)
			}
			for e, end := body+1, t.SubtreeEnd(body); e < end; e++ {
				var left, right NodeID
				switch t.Kind(e) {
				case IS_EXPRESSION:
					left, right = firstExpressionChild(t, e), child(t, e, TYPE_REFERENCE)
				case BINARY_WITH_TYPE:
					if operationToken(t, e) != AS_KEYWORD {
						continue
					}
					left, right = binaryLeft(t, e), child(t, e, TYPE_REFERENCE)
				default:
					continue
				}
				if left == none || t.Kind(left) != REFERENCE_EXPRESSION || !hasName || t.Str(left) != paramName {
					continue
				}
				isCheck := true
				if right != none && hasCatchType {
					if r, ok := s.TypeReference(right); ok {
						_, hasAlias := s.ClassType("kotlinx.coroutines.CancellationException")
						fq, _ := r.FqName()
						cancellation := hasAlias && fq == "java.util.concurrent.CancellationException"
						isCheck = r.IsSubtypeOfType(catchType) && !cancellation
					}
				}
				if isCheck {
					ctx.Report(e, "Instead of catching for a general exception type and checking for a specific exception type, use multiple catch blocks.")
				}
			}
		}
	})

	register("ForbiddenAnnotation", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := func(s string) ValueWithReason { return ValueWithReason{Value: s, HasReason: true} }
		def := []ValueWithReason{r("java.lang.SuppressWarnings"), r("java.lang.Deprecated"), r("java.lang.annotation.Documented"),
			r("java.lang.annotation.Target"), r("java.lang.annotation.Retention"), r("java.lang.annotation.Repeatable")}
		reasons := []string{"it is a java annotation. Use `Suppress` instead.", "it is a java annotation. Use `kotlin.Deprecated` instead.",
			"it is a java annotation. Use `kotlin.annotation.MustBeDocumented` instead.", "it is a java annotation. Use `kotlin.annotation.Target` instead.",
			"it is a java annotation. Use `kotlin.annotation.Retention` instead.", "it is a java annotation. Use `kotlin.annotation.Repeatable` instead."}
		for i := range def {
			def[i].Reason = reasons[i]
		}
		annotations, err := valuesWithReason(meta, cfg, "annotations", def)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for n, end := RootNode+1, NodeID(t.Len()); n < end; n++ {
				var ty sem.Type
				var ok bool
				if t.Kind(n) == ANNOTATION_ENTRY {
					if cc := child(t, n, CONSTRUCTOR_CALLEE); cc != none {
						if tr := child(t, cc, TYPE_REFERENCE); tr != none {
							ty, ok = s.TypeReference(tr)
						}
					}
				} else if isExpression(t.Kind(n)) {
					ty, ok = s.ExpressionType(n)
				}
				if !ok {
					continue
				}
				fq, ok := ty.FqName()
				if !ok {
					continue
				}
				for i := len(annotations) - 1; i >= 0; i-- {
					a := annotations[i]
					if a.Value != fq {
						continue
					}
					msg := "The annotation `" + a.Value + "` has been forbidden in the detekt config."
					if a.HasReason {
						msg = "The annotation `" + a.Value + "` has been forbidden: " + a.Reason
					}
					end := t.End(n)
					for c := range children(t, n) {
						if !t.Kind(c).IsToken() {
							end = t.End(c)
							break
						}
					}
					ctx.ReportRange(n, t.Start(n), end, msg)
					break
				}
			}
		}), nil
	})

	typedSimple("UnnecessaryNotNullOperator", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(POSTFIX_EXPRESSION) {
			if operationToken(t, e) != EXCLEXCL {
				continue
			}
			for _, d := range s.DiagnosticsOn(e) {
				if d.Factory == "UNNECESSARY_NOT_NULL_ASSERTION" {
					ctx.Report(e, t.Str(e)+" contains an unnecessary not-null (!!) operators")
					break
				}
			}
		}
	})

	typedSimple("UnreachableCode", func(ctx *FileContext, s sem.Semantic) {
		var nodes []NodeID
		for _, d := range s.Diagnostics() {
			if (d.Factory == "UNREACHABLE_CODE" || d.Factory == "USELESS_ELVIS") && isExpression(ctx.Tree.Kind(d.Node)) {
				nodes = append(nodes, d.Node)
			}
		}
		nodes = slices.Compact(nodes)
		for _, n := range nodes {
			ctx.Report(n, "This expression is unreachable code which should either be used or removed.")
		}
	})
}

// launches: the function launches a coroutine (directly or through the functions it calls).
func launches(t *Tree, s sem.Semantic, function NodeID, seen map[sem.SymbolHandle]bool) bool {
	symbol, ok := s.Declaration(function)
	if !ok || seen[symbol.H] {
		return false
	}
	seen[symbol.H] = true
	for node, end := function+1, t.SubtreeEnd(function); node < end; node++ {
		if t.Kind(node) == DOT_QUALIFIED_EXPRESSION {
			receiver, callee := receiverExpression(t, node), calleeExpressionIfAny(t, node)
			if receiver != none && callee != none {
				if ty, ok := s.ExpressionType(receiver); ok {
					name := t.Str(callee)
					if (ty.IsSubtypeOf("kotlinx.coroutines.CoroutineScope") && (name == "launch" || name == "async")) ||
						(ty.IsSubtypeOf("kotlinx.coroutines.flow.Flow") && name == "launchIn") {
						return true
					}
				}
			}
		}
		if c, ok := s.Call(node); ok && c.Kind() == sem.CallFunction {
			childLaunches := false
			c.Symbol().InspectDeclaration(func(tree *Tree, child NodeID, cs sem.Semantic) {
				if tree.Kind(child) == FUN {
					childLaunches = launches(tree, cs, child, seen)
				}
			})
			if childLaunches {
				return true
			}
		}
	}
	return false
}
