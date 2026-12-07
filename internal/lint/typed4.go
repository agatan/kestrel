package lint

// detekt rules requiring type resolution, part 4 (see typed_util.go for the license).

import (
	"slices"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

type innerClassVisitor struct {
	t          *Tree
	s          sem.Semantic
	classes    []NodeID
	candidates map[NodeID][]NodeID
	findings   []NodeID
}

func (v *innerClassVisitor) visit(n NodeID) {
	t := v.t
	if t.Kind(n) == CLASS {
		v.classes = append(v.classes, n)
		if isInner(t, n) {
			parents := make([]NodeID, 0, len(v.classes)-1)
			for i := len(v.classes) - 2; i >= 0; i-- {
				parents = append(parents, v.classes[i])
			}
			v.candidates[n] = parents
		}
	}
	// Reference children are visited before the reference itself in detekt.
	for c := range children(t, n) {
		if !t.Kind(c).IsToken() {
			v.visit(c)
		}
	}
	if len(v.classes) > 0 {
		current := v.classes[len(v.classes)-1]
		if parents, ok := v.candidates[current]; ok {
			target, hasTarget := "", false
			switch t.Kind(n) {
			case THIS_EXPRESSION:
				if ty, ok := v.s.ExpressionType(n); ok {
					target, hasTarget = ty.FqName()
				}
			case REFERENCE_EXPRESSION, OPERATION_REFERENCE, ARRAY_ACCESS_EXPRESSION:
				if c, ok := v.s.Call(n); ok {
					if ty, ok := c.DispatchReceiver(); ok {
						target, hasTarget = ty.FqName()
					}
				}
			}
			if hasTarget {
				for i, p := range parents {
					if d, ok := v.s.Declaration(p); ok && d.FqName() == target {
						removed := append([]NodeID(nil), parents[:i]...)
						delete(v.candidates, current)
						for _, r := range removed {
							delete(v.candidates, r)
						}
						break
					}
				}
			}
		}
	}
	if t.Kind(n) == CLASS {
		if parents, ok := v.candidates[n]; ok {
			_, firstIsCandidate := NodeID(0), false
			if len(parents) > 0 {
				_, firstIsCandidate = v.candidates[parents[0]]
			}
			if len(parents) == 0 || !isInner(t, parents[0]) || firstIsCandidate {
				v.findings = append(v.findings, n)
				delete(v.candidates, n)
			}
		}
		v.classes = v.classes[:len(v.classes)-1]
	}
}

func init() {
	typedSimple("UnnecessaryInnerClass", func(ctx *FileContext, s sem.Semantic) {
		v := &innerClassVisitor{t: ctx.Tree, s: s, candidates: map[NodeID][]NodeID{}}
		v.visit(RootNode)
		for _, n := range v.findings {
			nm, ok := name(ctx.Tree, n)
			if !ok {
				nm = "null"
			}
			ctx.Report(n, "Class '"+nm+"' does not require `inner` keyword.")
		}
	})

	typedSimple("MultilineLambdaItParameter", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, l := range ctx.Nodes(LAMBDA_EXPRESSION) {
			f := functionLiteral(t, l)
			if f == none {
				continue
			}
			b := child(t, f, BLOCK)
			if b == none {
				continue
			}
			st := blockStatements(t, b)
			if len(st) == 0 || (len(st) == 1 && !strings.Contains(t.Str(st[0]), "\n")) {
				continue
			}
			params := valueParameters(t, f)
			explicit := false
			for _, p := range params {
				explicit = explicit || nameOf(t, p) == "it"
			}
			implicit := false
			if len(params) == 0 {
				if d, ok := s.Declaration(f); ok {
					var handles []sem.SymbolHandle
					for _, p := range d.ValueParameters() {
						if p.HasSymbol {
							handles = append(handles, p.Symbol)
						}
					}
					for r := range descendantsOfKind(t, b, REFERENCE_EXPRESSION) {
						if x, ok := s.Reference(r); ok && slices.Contains(handles, x.H) {
							implicit = true
							break
						}
					}
				}
			}
			if explicit {
				ctx.Report(l, "The parameter name in a multiline lambda should not be an explicit `it`. Consider giving your parameter a readable and descriptive name.")
			} else if implicit {
				ctx.Report(l, "The implicit `it` should not be used in a multiline lambda. Consider giving your parameter a readable and descriptive name.")
			}
		}
	})

	typedSimple("RedundantExplicitType", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, property := range ctx.Nodes(PROPERTY) {
			if !isLocal(t, property) {
				continue
			}
			reference, init := typeReference(t, property), initializer(t, property)
			if reference == none || init == none {
				continue
			}
			ty, ok := s.TypeReference(reference)
			if !ok {
				continue
			}
			if _, ok := ty.Abbreviation(); ok {
				continue
			}
			text := t.Str(init)
			redundant := false
			switch t.Kind(init) {
			case BOOLEAN_CONSTANT:
				redundant = ty.IsBoolean()
			case CHARACTER_CONSTANT:
				redundant = ty.IsClass("kotlin.Char")
			case INTEGER_CONSTANT:
				if strings.HasSuffix(text, "L") {
					redundant = ty.IsClass("kotlin.Long")
				} else {
					redundant = ty.IsClass("kotlin.Int")
				}
			case FLOAT_CONSTANT:
				if strings.HasSuffix(text, "f") || strings.HasSuffix(text, "F") {
					redundant = ty.IsClass("kotlin.Float")
				} else {
					redundant = ty.IsClass("kotlin.Double")
				}
			case STRING_TEMPLATE:
				redundant = ty.IsString()
			case REFERENCE_EXPRESSION:
				redundant = t.Str(reference) == text
			case CALL_EXPRESSION:
				c := calleeExpression(t, init)
				redundant = c != none && t.Str(reference) == t.Str(c)
			}
			if redundant {
				target := nameIdentifier(t, property)
				if target == none {
					target = property
				}
				ctx.Report(target, "Type does not need to be stated explicitly and can be removed.")
			}
		}
	})

	typedSimple("UnusedUnaryOperator", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(PREFIX_EXPRESSION) {
			if op := operationToken(t, e); unaryBase(t, e) == none || (op != PLUS && op != MINUS) {
				continue
			}
			// The operator starts a line: the whitespace/comments before it contain a line break.
			startsLine := false
		scan:
			for i := e; i > 0; {
				i--
				k := t.Kind(i)
				if !k.IsToken() {
					continue
				}
				switch k {
				case WHITE_SPACE:
					if t.TextContains(i, '\n') {
						startsLine = true
						break scan
					}
				case EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT, SHEBANG_COMMENT:
				default:
					break scan
				}
			}
			if !startsLine {
				continue
			}
			p := e
			for {
				x, ok := t.ParentOK(p)
				if !ok || t.Kind(x) != BINARY_EXPRESSION {
					break
				}
				p = x
			}
			if isUsedAsExpression(t, s, p) {
				continue
			}
			if op := operationReference(t, e); op != none {
				if _, ok := s.Reference(op); ok {
					continue
				}
				if _, ok := s.Call(op); ok {
					continue
				}
			}
			ctx.Report(e, "This '"+t.Str(p)+"' is not used")
		}
	})

	register("UnsafeCallOnNullableType", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, e := range ctx.Nodes(POSTFIX_EXPRESSION) {
				if operationToken(t, e) != EXCLEXCL {
					continue
				}
				base := unaryBase(t, e)
				if base == none {
					continue
				}
				nullable := false
				if detekt1 {
					var ty sem.Type
					var ok bool
					if sc, has := s.SmartCast(base); has {
						ty, ok = s.Ty(sc.OriginalType), true
					} else {
						ty, ok = s.ExpressionType(base)
					}
					nullable = ok && !ty.IsFlexible() && ty.CanBeNull()
				} else if ty, ok := s.ExpressionType(base); ok {
					nullable = ty.IsMarkedNullable()
				}
				if nullable {
					ctx.Report(e, "Calling !! on a nullable type will throw a NullPointerException at runtime in case the value is null. It should be avoided.")
				}
			}
		}), nil
	})

	register("AvoidReferentialEquality", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		patterns, err := pathGlobRegexes(meta, cfg, "forbiddenTypePatterns", []string{"kotlin.String"})
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, e := range ctx.Nodes(BINARY_EXPRESSION) {
				if op := operationToken(t, e); op != EQEQEQ && op != EXCLEQEQEQ {
					continue
				}
				l := binaryLeft(t, e)
				if l == none {
					continue
				}
				ty, ok := s.ExpressionType(l)
				fq, ok := typeClassFqName(ty, ok)
				if !ok {
					continue
				}
				for _, p := range patterns {
					if p.Matches(fq) {
						ctx.Report(e, "Checking referential equality may lead to unwanted results.")
						break
					}
				}
			}
		}), nil
	})

	typedSimple("UselessCallOnNotNull", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		useless := map[string]string{"kotlin.collections.orEmpty": "", "kotlin.sequences.orEmpty": "", "kotlin.text.orEmpty": "",
			"kotlin.text.isNullOrEmpty": "isEmpty", "kotlin.text.isNullOrBlank": "isBlank", "kotlin.collections.isNullOrEmpty": "isEmpty"}
		ofNotNull := map[string]string{"kotlin.collections.listOfNotNull": "listOf", "kotlin.collections.setOfNotNull": "setOf"}
		for _, k := range []Kind{DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION} {
			for _, e := range ctx.Nodes(k) {
				sel := selectorExpression(t, e)
				callee := sel
				if sel != none && t.Kind(sel) == CALL_EXPRESSION {
					callee = calleeExpression(t, sel)
				}
				if callee == none {
					continue
				}
				ct := t.Str(callee)
				if ct != "orEmpty" && ct != "isNullOrEmpty" && ct != "isNullOrBlank" {
					continue
				}
				if r := receiverExpression(t, e); r != none {
					if ty, ok := s.ExpressionType(r); ok && ty.CanBeNull() {
						continue
					}
				}
				c, ok := s.Call(e)
				if !ok || c.Kind() != sem.CallFunction {
					continue
				}
				replacement, ok := useless[c.FqName()]
				if !ok {
					continue
				}
				if replacement != "" {
					ctx.Report(e, "Replace "+ct+" with "+replacement)
				} else {
					ctx.Report(e, "Remove redundant call to "+ct)
				}
			}
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none {
				continue
			}
			ct := t.Str(callee)
			if ct != "listOfNotNull" && ct != "setOfNotNull" {
				continue
			}
			c, ok := s.Call(call)
			if !ok || c.Kind() != sem.CallFunction {
				continue
			}
			replacement, ok := ofNotNull[c.FqName()]
			if !ok {
				continue
			}
			hasNullable := false
			for _, a := range valueArguments(t, call) {
				e := argumentExpression(t, a)
				if e == none {
					continue
				}
				ty, ok := s.ExpressionType(e)
				if ok && child(t, a, MUL) != none {
					ty, ok = ty.Argument(0)
				}
				if ok && ty.CanBeNull() {
					hasNullable = true
					break
				}
			}
			if !hasNullable {
				ctx.Report(call, "Replace "+ct+" with "+replacement)
			}
		}
	})

	typedSimple("SuspendFunSwallowedCancellation", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if c, ok := s.Call(call); ok && c.FqName() == "kotlin.runCatching" && containsSuspend(t, s, call, call) {
				target := calleeExpression(t, call)
				if target == none {
					target = call
				}
				ctx.Report(target, "The `runCatching` has suspend call inside. You should either use specific `try-catch` only catching exception that you are expecting or rethrow the `CancellationException` if already caught.")
			}
		}
		cancellation, ok := s.ClassType("java.util.concurrent.CancellationException")
		if !ok {
			return
		}
		for _, expr := range ctx.Nodes(TRY) {
			function := none
			for a := range ancestors(t, expr) {
				if k := t.Kind(a); k == FUN || k == FUNCTION_LITERAL {
					function = a
					break
				}
			}
			suspending := false
			if function != none {
				if t.Kind(function) == FUN {
					if d, ok := s.Declaration(function); ok {
						suspending = d.Info().Modifiers.IsSuspend
					}
				} else if lambda, ok := t.ParentOK(function); ok {
					// Lambda literals acquire suspendness from their contextual function type.
					if ty, ok := s.ExpressionType(lambda); ok {
						suspending = ty.IsSuspendFunctionType()
					}
				}
			}
			body := child(t, expr, BLOCK)
			if body == none || !suspending || !containsSuspend(t, s, body, body) {
				continue
			}
			for _, catch := range childrenOfKind(t, expr, CATCH) {
				parameter := none
				for p := range descendantsOfKind(t, catch, VALUE_PARAMETER) {
					parameter = p
					break
				}
				if parameter == none {
					continue
				}
				tr := child(t, parameter, TYPE_REFERENCE)
				if tr == none {
					continue
				}
				ty, ok := s.TypeReference(tr)
				if !ok || !cancellation.IsSubtypeOfType(ty) {
					continue
				}
				var statements []NodeID
				if b := child(t, catch, BLOCK); b != none {
					statements = blockStatements(t, b)
				}
				rethrown, ensured := false, false
				if len(statements) > 0 && t.Kind(statements[0]) == THROW {
					if n := firstExpressionChild(t, statements[0]); n != none && t.Kind(n) == REFERENCE_EXPRESSION {
						a, ok1 := s.Reference(n)
						b, ok2 := s.Declaration(parameter)
						rethrown = ok1 && ok2 && a.H == b.H
					}
				}
				if len(statements) > 0 && t.Kind(statements[0]) == IF {
					ensured = ensuresActive(t, s, statements[0], parameter)
				}
				if !rethrown && !ensured {
					ctx.Report(catch, "You should always catch and re-throw CancellationExceptions in a try block from a suspending function. The exception should be re-thrown immediately after catching it - it's intended to completely kill any running jobs in your coroutine.")
				}
				break
			}
		}
	})

	register("ReturnFromFinally", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreLabeled := cfg.Bool("ignoreLabeled", false)
		detekt1 := emulatesDetekt1(cfg)
		const desc = "Do not return within a finally statement. This can discard exceptions."
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, try := range ctx.Nodes(TRY) {
				finally := child(t, try, FINALLY)
				if finally == none {
					continue
				}
				fe := child(t, finally, BLOCK)
				if fe == none {
					continue
				}
				ft, okF := s.ExpressionType(fe)
				tt, okT := s.ExpressionType(try)
				typeEquals := len(blockStatements(t, fe)) > 0 && okF == okT && (!okF || ft.H == tt.H)
				if isUsedAsExpression(t, s, try) && typeEquals && (detekt1 || (okF && !ft.IsUnit())) {
					ctx.Report(finally, "Contents of the finally block do not affect the result of the expression.")
				}
				start, end := t.Start(fe), t.End(fe)
				for r := range descendantsOfKind(t, fe, RETURN) {
					target := strictParentOfKinds(t, r, FUN, FUNCTION_LITERAL, PROPERTY, VALUE_PARAMETER, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, DESTRUCTURING_DECLARATION_ENTRY)
					inside := target != none && t.Start(target) <= start && end <= t.End(target)
					if !inside {
						continue
					}
					if _, labeled := targetLabel(t, r); !ignoreLabeled || !labeled {
						ctx.Report(r, desc)
					}
				}
			}
		}), nil
	})
}

func ensuresActive(t *Tree, s sem.Semantic, ifNode, parameter NodeID) bool {
	condition := ifCondition(t, ifNode)
	if condition == none || t.Kind(condition) != IS_EXPRESSION {
		return false
	}
	reference := firstExpressionChild(t, condition)
	pn, hasName := name(t, parameter)
	sameName := reference != none && t.Kind(reference) == REFERENCE_EXPRESSION && hasName && t.Str(reference) == pn
	sameType := false
	if tr := child(t, condition, TYPE_REFERENCE); tr != none {
		if ty, ok := s.TypeReference(tr); ok {
			sameType = ty.IsClass("java.util.concurrent.CancellationException") && !ty.CanBeNull()
		}
	}
	if !sameName || !sameType {
		return false
	}
	q := ifThen(t, ifNode)
	if q == none || t.Kind(q) != DOT_QUALIFIED_EXPRESSION {
		return false
	}
	r, sel := receiverExpression(t, q), selectorExpression(t, q)
	return r != none && t.Str(r) == "currentCoroutineContext()" && sel != none && t.Str(sel) == "ensureActive()"
}

func containsSuspend(t *Tree, s sem.Semantic, node, root NodeID) bool {
	k := t.Kind(node)
	if k == FOR {
		for _, c := range s.ForLoopCalls(node) {
			if c.Symbol().Info().Modifiers.IsSuspend {
				return true
			}
		}
	}
	// Inspect the call itself before deciding whether its arguments can be traversed.
	if node != root {
		switch k {
		case CALL_EXPRESSION, BINARY_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, ARRAY_ACCESS_EXPRESSION, OPERATION_REFERENCE, BINARY_WITH_TYPE, IS_EXPRESSION:
			if c, ok := s.Call(node); ok && c.Symbol().Info().Modifiers.IsSuspend {
				return true
			}
		}
	}
	if k == REFERENCE_EXPRESSION {
		if c, ok := s.Call(node); ok && c.FqName() == "kotlin.coroutines.coroutineContext" {
			return true
		}
	}
	if node != root && k == CALL_EXPRESSION {
		c, ok := s.Call(node)
		if !(ok && c.FqName() != "kotlin.runCatching" && c.Symbol().Info().Modifiers.IsInline) {
			return false
		}
	}
	if k == VALUE_ARGUMENT || k == LAMBDA_ARGUMENT {
		var call sem.Call
		found := false
		for a := range ancestors(t, node) {
			if t.Kind(a) == CALL_EXPRESSION {
				call, found = s.Call(a)
				break
			}
		}
		if !found {
			return false
		}
		argument := argumentExpression(t, node)
		if argument == none {
			return false
		}
		params := call.Symbol().ValueParameters()
		ok := false
		for _, a := range call.Arguments() {
			if a.Node == argument {
				ok = int(a.Parameter) < len(params) && !params[a.Parameter].IsCrossinline && !params[a.Parameter].IsNoinline
				break
			}
		}
		if !ok {
			return false
		}
	}
	for c := range children(t, node) {
		if containsSuspend(t, s, c, root) {
			return true
		}
	}
	return false
}
