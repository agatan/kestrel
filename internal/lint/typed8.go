package lint

// detekt rules requiring type resolution, part 8 (see typed_util.go for the license).

import (
	"fmt"
	"slices"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("ElseCaseInsteadOfExhaustiveWhen", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignored := cfg.StringList("ignoredSubjectTypes", nil)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, w := range ctx.Nodes(WHEN) {
				hasElse := false
				for _, e := range childrenOfKind(t, w, WHEN_ENTRY) {
					hasElse = hasElse || child(t, e, ELSE_KEYWORD) != none
				}
				if !hasElse {
					continue
				}
				subject := none
				for c := range children(t, w) {
					switch t.Kind(c) {
					case WHEN_KEYWORD, LPAR, RPAR, LBRACE, RBRACE, WHEN_ENTRY, WHITE_SPACE, EOL_COMMENT, BLOCK_COMMENT:
						continue
					}
					subject = c
					break
				}
				if subject == none {
					continue
				}
				ty, ok := s.ExpressionType(subject)
				if !ok {
					continue
				}
				if fq, ok := ty.FqName(); ok && slices.Contains(ignored, fq) {
					continue
				}
				var label string
				cs, hasClass := ty.ClassSymbol()
				var info sem.SymbolInfo
				if hasClass {
					info = cs.Info()
				}
				switch {
				case hasClass && info.Kind == sem.KindEnumClass:
					label = "enum class"
				case hasClass && info.Modality == sem.Sealed && !info.Modifiers.IsExpect:
					label = "sealed class"
				case ty.IsBoolean():
					label = "boolean"
				default:
					continue
				}
				ctx.Report(w, "When expression with "+label+" subject should not contain an `else` case.")
			}
		}), nil
	})

	sortCalls := []string{"kotlin.collections.sortedBy", "kotlin.collections.sortedByDescending", "kotlin.collections.sorted", "kotlin.collections.sortedDescending"}
	reverseCalls := []string{"kotlin.collections.reversed", "kotlin.collections.asReversed"}
	typedSimple("UnnecessaryReversed", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		fqOf := func(n NodeID) (string, bool) {
			c, ok := s.Call(n)
			if !ok {
				return "", false
			}
			return c.FqName(), true
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			id, ok := fqOf(call)
			if !ok {
				continue
			}
			var opposite []string
			switch {
			case slices.Contains(sortCalls, id):
				opposite = reverseCalls
			case slices.Contains(reverseCalls, id):
				opposite = sortCalls
			default:
				continue
			}
			parent, ok := t.ParentOK(call)
			if !ok {
				continue
			}
			var previous []NodeID
			collectCalls(t, parent, &previous)
			for len(previous) > 0 && previous[len(previous)-1] == call {
				previous = previous[:len(previous)-1]
			}
			prior := none
			for _, c := range previous {
				if f, ok := fqOf(c); ok && slices.Contains(opposite, f) {
					prior = c
					break
				}
			}
			if prior == none {
				continue
			}
			priorID, ok := fqOf(prior)
			if !ok {
				continue
			}
			sorted := id
			if slices.Contains(sortCalls, priorID) {
				sorted = priorID
			}
			replacement := map[string]string{"kotlin.collections.sortedBy": "sortedByDescending", "kotlin.collections.sortedByDescending": "sortedBy",
				"kotlin.collections.sorted": "sortedDescending", "kotlin.collections.sortedDescending": "sorted"}[sorted]
			if replacement == "" {
				ctx.Report(call, "Use single sort operation instead of sorting followed by a reverse operation or vise-versa, eg. use `.sortedByDescending { .. }` instead of `.sortedBy { }.asReversed()`")
				continue
			}
			sequential := false
			if len(previous) > 0 {
				if f, ok := fqOf(previous[len(previous)-1]); ok && f == priorID {
					sequential = true
				}
			}
			n, pn := lastSegment(id), lastSegment(priorID)
			if sequential {
				ctx.Report(call, "Replace `"+pn+"()."+n+"()` by a single `"+replacement+"()`")
			} else {
				ctx.Report(call, "Replace `"+n+"()` following `"+pn+"()` by a single `"+replacement+"() call`")
			}
		}
	})

	register("InjectDispatcher", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		names := cfg.StringList("dispatcherNames", []string{"IO", "Default", "Unconfined"})
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, e := range ctx.Nodes(REFERENCE_EXPRESSION) {
				n := t.Str(e)
				if !slices.Contains(names, n) {
					continue
				}
				if ty, ok := s.ExpressionType(e); !ok || !ty.IsSubtypeOf("kotlinx.coroutines.CoroutineDispatcher") {
					continue
				}
				if strictParentOfKinds(t, e, VALUE_PARAMETER) != none || strictParentOfKinds(t, e, CONSTRUCTOR_DELEGATION_CALL) != none || isReceiverNotInjected(t, s, e) {
					continue
				}
				ctx.Report(e, "Dispatcher "+n+" is used without dependency injection.")
			}
		}), nil
	})

	typedSimple("SleepInsteadOfDelay", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		nodes := append(append([]NodeID(nil), ctx.Nodes(CALL_EXPRESSION)...), ctx.Nodes(CALLABLE_REFERENCE_EXPRESSION)...)
		sortNodes(nodes)
		for _, e := range nodes {
			if isThreadSleep(t, s, e) && shouldReportSleep(t, s, e) {
				ctx.Report(e, "This use of Thread.sleep() inside a suspend function should be replaced by delay().")
			}
		}
	})

	register("NestedScopeFunctions", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("allowedDepth", 1)
		var patterns []functionMatcher
		for _, f := range cfg.StringList("functions", []string{"kotlin.apply", "kotlin.run", "kotlin.with", "kotlin.let", "kotlin.also"}) {
			m, ok := functionMatcherFromSignature(f)
			if !ok {
				return nil, invalidConfig(meta, "functions", "invalid function signature: "+f)
			}
			patterns = append(patterns, m)
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			isScope := func(n NodeID) bool {
				c, ok := s.Call(n)
				if !ok {
					return false
				}
				for _, sy := range append([]sem.Symbol{c.Symbol()}, c.Symbol().AllOverridden()...) {
					for i := range patterns {
						if patterns[i].matches(s, sy) {
							return true
						}
					}
				}
				return false
			}
			for _, f := range outermostFunctions(ctx) {
				for call := range descendantsOfKind(t, f, CALL_EXPRESSION) {
					if !isScope(call) {
						continue
					}
					depth := int64(1)
					for p, ok := t.ParentOK(call); ok && p != f; p, ok = t.ParentOK(p) {
						if t.Kind(p) == CALL_EXPRESSION && isScope(p) {
							depth++
						}
					}
					if depth > max {
						nm := "null"
						if c := calleeExpression(t, call); c != none {
							nm = t.Str(c)
						}
						ctx.Report(call, fmt.Sprintf("The scope function '%s' is nested too deeply ('%d'). The maximum allowed depth is set to '%d'.", nm, depth, max))
					}
				}
			}
		}), nil
	})

	register("MemberNameEqualsClassName", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreOverridden := cfg.Bool("ignoreOverridden", true)
		const classMsg = "A member is named after the class. This might result in confusion. Either rename the member or change it to a constructor."
		const objectMsg = "A member is named after the object. This might result in confusion. Please rename the member."
		misnamed := func(t *Tree, class NodeID, nm string, hasName bool) []NodeID {
			body := classBody(t, class)
			if body == none || !hasName {
				return nil
			}
			members := append(childrenOfKind(t, body, FUN), childrenOfKind(t, body, PROPERTY)...)
			var out []NodeID
			for _, m := range members {
				if ignoreOverridden && isOverride(t, m) {
					continue
				}
				if n, ok := name(t, m); ok && (strings.ToLower(n) == strings.ToLower(nm) || strings.ToUpper(n) == strings.ToUpper(nm)) {
					out = append(out, m)
				}
			}
			return out
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, class := range ctx.Nodes(CLASS) {
				if isInterface(t, class) {
					continue
				}
				nm, hasName := name(t, class)
				found := misnamed(t, class, nm, hasName)
				for _, companion := range companionObjects(t, class) {
					for _, m := range misnamed(t, companion, nm, hasName) {
						if !(t.Kind(m) == FUN && isFactoryMethodOf(t, s, m, class)) {
							found = append(found, m)
						}
					}
				}
				for _, m := range found {
					ctx.Report(m, classMsg)
				}
			}
			for _, object := range ctx.Nodes(OBJECT_DECLARATION) {
				if isCompanion(t, object) {
					continue
				}
				nm, hasName := name(t, object)
				for _, m := range misnamed(t, object, nm, hasName) {
					ctx.Report(m, objectMsg)
				}
			}
		}), nil
	})
}

func collectCalls(t *Tree, n NodeID, out *[]NodeID) {
	for c := range children(t, n) {
		if !t.Kind(c).IsTrivia() {
			collectCalls(t, c, out)
		}
	}
	if t.Kind(n) == CALL_EXPRESSION {
		*out = append(*out, n)
	}
}

func receiverOfSelector(t *Tree, e NodeID) NodeID {
	p, ok := t.ParentOK(e)
	if !ok || !isQualifiedKind(t.Kind(p)) || selectorExpression(t, p) != e {
		return none
	}
	return receiverExpression(t, p)
}

func isReceiverNotInjected(t *Tree, s sem.Semantic, e NodeID) bool {
	receiver := receiverOfSelector(t, e)
	if receiver == none {
		return false
	}
	ty, ok := s.ExpressionType(receiver)
	fqn, ok := typeClassFqName(ty, ok)
	if !ok {
		return false
	}
	rt := t.Str(receiver)
	matches := func(p NodeID) bool {
		tr := typeReference(t, p)
		n, ok := name(t, p)
		return ok && n == rt && tr != none && t.Str(tr) == fqn
	}
	if class := strictParentOfKinds(t, e, CLASS, OBJECT_DECLARATION); class != none {
		var ctors []NodeID
		if pc := primaryConstructor(t, class); pc != none {
			ctors = append(ctors, pc)
		}
		ctors = append(ctors, secondaryConstructors(t, class)...)
		for _, c := range ctors {
			for _, p := range valueParameters(t, c) {
				if matches(p) {
					return true
				}
			}
		}
	}
	if f := strictParentOfKinds(t, e, FUN); f != none {
		for _, p := range valueParameters(t, f) {
			if matches(p) {
				return true
			}
		}
	}
	return false
}

func isThreadSleep(t *Tree, s sem.Semantic, e NodeID) bool {
	if t.Kind(e) == CALLABLE_REFERENCE_EXPRESSION {
		if k := parentKind(t, e); k != VALUE_ARGUMENT && k != LAMBDA_ARGUMENT {
			return false
		}
		c, ok := s.Call(e)
		return ok && c.FqName() == "java.lang.Thread.sleep"
	}
	if c, ok := s.Call(e); ok && c.Kind() == sem.CallFunction {
		return c.Symbol().FqName() == "java.lang.Thread.sleep"
	}
	r, ok := s.Reference(e)
	return ok && r.FqName() == "java.lang.Thread.sleep"
}

// argumentParameter is the callee and the parameter an argument is passed to.
func argumentParameter(t *Tree, s sem.Semantic, arg NodeID) (sem.Symbol, sem.ParameterInfo, bool) {
	call := strictParentOfKinds(t, arg, CALL_EXPRESSION)
	if call == none {
		return sem.Symbol{}, sem.ParameterInfo{}, false
	}
	resolved, ok := s.Call(call)
	if !ok || resolved.Kind() != sem.CallFunction {
		return sem.Symbol{}, sem.ParameterInfo{}, false
	}
	expr := argumentExpression(t, arg)
	if expr == none {
		return sem.Symbol{}, sem.ParameterInfo{}, false
	}
	inner := deparenthesize(t, expr)
	for _, a := range resolved.Arguments() {
		if a.Node == expr || a.Node == inner {
			sy := resolved.Symbol()
			ps := sy.ValueParameters()
			if int(a.Parameter) >= len(ps) {
				return sem.Symbol{}, sem.ParameterInfo{}, false
			}
			return sy, ps[a.Parameter], true
		}
	}
	return sem.Symbol{}, sem.ParameterInfo{}, false
}

func nearestParentForSuspension(t *Tree, s sem.Semantic, e NodeID) NodeID {
	for x := range ancestors(t, e) {
		found := false
		switch t.Kind(x) {
		case VALUE_ARGUMENT, LAMBDA_ARGUMENT:
			if f, p, ok := argumentParameter(t, s, x); ok {
				info := f.Info()
				found = info.Kind == sem.KindFunction && (!info.Modifiers.IsInline || p.IsNoinline || p.IsCrossinline)
			}
		case FUN:
			found = true
		case LAMBDA_EXPRESSION:
		up:
			for y := range ancestors(t, x) {
				switch t.Kind(y) {
				case PROPERTY:
					found = true
					break up
				case VALUE_ARGUMENT, LAMBDA_ARGUMENT:
					break up
				}
			}
		}
		if found {
			return x
		}
	}
	return none
}

func shouldReportSleep(t *Tree, s sem.Semantic, e NodeID) bool {
	parent := nearestParentForSuspension(t, s, e)
	if parent == none {
		return false
	}
	switch t.Kind(parent) {
	case VALUE_ARGUMENT, LAMBDA_ARGUMENT:
		_, p, ok := argumentParameter(t, s, parent)
		return ok && s.Ty(p.Ty).IsSuspendFunctionType()
	case FUN:
		d, ok := s.Declaration(parent)
		return ok && d.Info().Modifiers.IsSuspend
	case LAMBDA_EXPRESSION:
		p := strictParentOfKinds(t, parent, PROPERTY)
		if p == none {
			return false
		}
		d, ok := s.Declaration(p)
		if !ok {
			return false
		}
		ty, ok := d.ReturnType()
		return ok && ty.IsSuspendFunctionType()
	}
	return false
}

// isFactoryMethodOf: the companion function returns its class.
func isFactoryMethodOf(t *Tree, s sem.Semantic, function, class NodeID) bool {
	if r := typeReference(t, function); r != none {
		refName := t.Str(r)
		if e := typeElement(t, r); e != none && t.Kind(e) == USER_TYPE {
			if n, ok := userTypeReferencedName(t, e); ok {
				refName = n
			}
		}
		n, ok := name(t, class)
		return ok && refName == n
	}
	if b := bodyExpression(t, function); b != none && t.Kind(b) == BLOCK {
		return false
	}
	cs, ok := s.Declaration(class)
	if !ok {
		return false
	}
	fs, ok := s.Declaration(function)
	if !ok {
		return false
	}
	rt, ok := fs.ReturnType()
	if !ok {
		return false
	}
	rc, ok := rt.ClassSymbol()
	return ok && rc.H == cs.H
}
