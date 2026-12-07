package lint

// detekt rules requiring type resolution, part 13 (see typed_util.go for the license).

import (
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

var filterCalls = []string{"kotlin.collections.filter", "kotlin.sequences.filter", "kotlin.text.filter"}

// filterSecondCalls are (FQ name of the second call, the operator replacing filter + it).
var filterSecondCalls = [][2]string{
	{"kotlin.collections.List.size", "count"}, {"kotlin.collections.List.isEmpty", "none"}, {"kotlin.collections.isNotEmpty", "any"},
	{"kotlin.collections.count", "count"}, {"kotlin.collections.any", "any"}, {"kotlin.collections.none", "none"},
	{"kotlin.collections.first", "first"}, {"kotlin.collections.firstOrNull", "firstOrNull"}, {"kotlin.collections.last", "last"},
	{"kotlin.collections.lastOrNull", "lastOrNull"}, {"kotlin.collections.single", "single"}, {"kotlin.collections.singleOrNull", "singleOrNull"},
	{"kotlin.sequences.count", "count"}, {"kotlin.sequences.any", "any"}, {"kotlin.sequences.none", "none"},
	{"kotlin.sequences.first", "first"}, {"kotlin.sequences.firstOrNull", "firstOrNull"}, {"kotlin.sequences.last", "last"},
	{"kotlin.sequences.lastOrNull", "lastOrNull"}, {"kotlin.sequences.single", "single"}, {"kotlin.sequences.singleOrNull", "singleOrNull"},
	{"kotlin.text.isEmpty", "none"}, {"kotlin.text.isNotEmpty", "any"}, {"kotlin.text.count", "count"}, {"kotlin.text.any", "any"},
	{"kotlin.text.none", "none"}, {"kotlin.text.first", "first"}, {"kotlin.text.firstOrNull", "firstOrNull"}, {"kotlin.text.last", "last"},
	{"kotlin.text.lastOrNull", "lastOrNull"}, {"kotlin.text.single", "single"}, {"kotlin.text.singleOrNull", "singleOrNull"},
}

func init() {
	register("IgnoredReturnValue", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		restrict := cfg.Bool("restrictToConfig", true)
		returnAnnotations, err := pathGlobRegexes(meta, cfg, "returnValueAnnotations", []string{"CheckResult", "*.CheckResult", "CheckReturnValue", "*.CheckReturnValue"})
		if err != nil {
			return nil, err
		}
		ignoreAnnotations, err := pathGlobRegexes(meta, cfg, "ignoreReturnValueAnnotations", []string{"CanIgnoreReturnValue", "*.CanIgnoreReturnValue"})
		if err != nil {
			return nil, err
		}
		returnTypes, err := pathGlobRegexes(meta, cfg, "returnValueTypes", []string{"kotlin.Function*", "kotlin.sequences.Sequence", "kotlinx.coroutines.flow.*Flow", "java.util.stream.*Stream"})
		if err != nil {
			return nil, err
		}
		var ignoreCalls []functionMatcher
		for _, f := range cfg.StringList("ignoreFunctionCall", nil) {
			m, ok := functionMatcherFromSignature(f)
			if !ok {
				return nil, invalidConfig(meta, "ignoreFunctionCall", f+" doesn't match a method signature")
			}
			ignoreCalls = append(ignoreCalls, m)
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
		calls:
			for _, call := range ctx.Nodes(CALL_EXPRESSION) {
				c, ok := s.Call(call)
				if !ok || c.Kind() != sem.CallFunction {
					continue
				}
				symbol := c.Symbol()
				rt, ok := c.ReturnType()
				if !ok || rt.IsUnit() || rt.IsNothing() {
					continue
				}
				for i := range ignoreCalls {
					if ignoreCalls[i].matches(s, symbol) {
						continue calls
					}
				}
				if callIsUsed(t, s, call, rt) {
					continue
				}
				info := symbol.Info()
				var annotations []string
				for _, a := range symbol.Annotations() {
					annotations = append(annotations, a.FqName)
				}
				if info.HasContainingClass {
					if ty, ok := s.ClassType(info.ContainingClass); ok {
						if cs, ok := ty.ClassSymbol(); ok {
							for _, a := range cs.Annotations() {
								annotations = append(annotations, a.FqName)
							}
						}
					}
				}
				anyMatches := func(patterns []*JavaRegex) bool {
					for _, a := range annotations {
						for _, p := range patterns {
							if p.Matches(a) {
								return true
							}
						}
					}
					return false
				}
				if anyMatches(ignoreAnnotations) {
					continue
				}
				typeMatches := false
				if k := rt.Kind(); k.Tag == sem.TypeClass {
					for _, p := range returnTypes {
						typeMatches = typeMatches || p.Matches(k.FqName)
					}
				}
				if restrict && !typeMatches && !anyMatches(returnAnnotations) {
					continue
				}
				text := t.Str(call)
				if ce := calleeExpression(t, call); ce != none {
					text = t.Str(ce)
				}
				ctx.Report(call, "The call "+text+" is returning a value that is ignored.")
			}
		}), nil
	})

	typedSimple("UnnecessaryFilter", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		var secondNames []string
		for _, x := range filterSecondCalls {
			secondNames = append(secondNames, x[0])
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if _, ok := matchingCall(t, s, call, filterCalls); !ok {
				continue
			}
			var argument NodeID
			if las := lambdaArguments(t, call); len(las) == 1 {
				argument = las[0]
			} else if vas := valueArguments(t, call); len(vas) == 1 {
				argument = vas[0]
			} else {
				continue
			}
			lambda := unpackFunctionLiteral(t, argumentExpression(t, argument))
			if lambda == none {
				continue
			}
			next := nextFilterCall(t, s, qualifiedForSelectorOrThis(t, call))
			if next == none || (t.Kind(next) == CALL_EXPRESSION && len(valueArguments(t, next)) > 0) {
				continue
			}
			fq, ok := matchingCall(t, s, next, secondNames)
			if !ok {
				continue
			}
			op := ""
			for _, x := range filterSecondCalls {
				if x[0] == fq {
					op = x[1]
					break
				}
			}
			ctx.Report(call, "'"+t.Str(call)+"' can be replaced by '"+op+" "+t.Str(lambda)+"'")
		}
	})
}

// callIsUsed is isUsedAsExpression(call, returnType) of IgnoredReturnValue.
func callIsUsed(t *Tree, s sem.Semantic, call NodeID, rt sem.Type) bool {
	if rt.IsFunctionType() {
		if pc := strictParentOfKinds(t, call, CALL_EXPRESSION); pc != none {
			if c := calleeExpression(t, pc); c != none && deparenthesize(t, c) == call {
				return true
			}
		}
	}
	if !isUsedAsExpression(t, s, call) {
		return false
	}
	if f := strictParentOfKinds(t, call, FUNCTION_LITERAL); f != none {
		if lambda, ok := t.ParentOK(f); ok && t.Kind(lambda) == LAMBDA_EXPRESSION && isLambdaResult(t, call, lambda) {
			parentCall := none
			if a, ok := t.ParentOK(lambda); ok && (t.Kind(a) == VALUE_ARGUMENT || t.Kind(a) == LAMBDA_ARGUMENT) {
				parentCall = strictParentOfKinds(t, a, CALL_EXPRESSION)
			}
			isScope := parentCall != none && isCalling(s, parentCall, "kotlin.with", "kotlin.run", "kotlin.let")
			parentUsed := parentCall != none && isUsedAsExpression(t, s, parentCall)
			if isScope && !parentUsed {
				return false
			}
		}
	}
	return true
}

func isLambdaResult(t *Tree, call, lambda NodeID) bool {
	statement := call
	for {
		p, ok := t.ParentOK(statement)
		if !ok || !isQualifiedKind(t.Kind(p)) || selectorExpression(t, p) != statement {
			break
		}
		statement = p
	}
	if ret := strictParentOfKinds(t, statement, RETURN); ret != none {
		label, ok := targetLabel(t, ret)
		if !ok {
			return false
		}
		label = strings.TrimLeft(label, "@")
		own, hasOwn := "", false
		if p, ok := t.ParentOK(lambda); ok && t.Kind(p) == LABELED_EXPRESSION {
			if q := child(t, p, LABEL_QUALIFIER); q != none {
				own, hasOwn = strings.TrimRight(t.Str(q), "@"), true
			}
		}
		callName, hasCallName := "", false
		if a, ok := t.ParentOK(lambda); ok && (t.Kind(a) == VALUE_ARGUMENT || t.Kind(a) == LAMBDA_ARGUMENT) {
			if c := strictParentOfKinds(t, a, CALL_EXPRESSION); c != none {
				if ce := calleeExpression(t, c); ce != none {
					callName, hasCallName = t.Str(ce), true
				}
			}
		}
		return (hasOwn && own == label) || (!hasOwn && hasCallName && callName == label)
	}
	f := functionLiteral(t, lambda)
	if f == none {
		return false
	}
	b := child(t, f, BLOCK)
	if b == none {
		return false
	}
	last := none
	for c := range children(t, b) {
		if !t.Kind(c).IsToken() {
			last = c
		}
	}
	return last != none && last == statement
}

func filterCalleeExpressionIfAny(t *Tree, e NodeID) NodeID {
	switch t.Kind(e) {
	case CALL_EXPRESSION:
		return calleeExpression(t, e)
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		if sel := selectorExpression(t, e); sel != none {
			return filterCalleeExpressionIfAny(t, sel)
		}
	case REFERENCE_EXPRESSION:
		return e
	}
	return none
}

func matchingCall(t *Tree, s sem.Semantic, e NodeID, fqNames []string) (string, bool) {
	ce := filterCalleeExpressionIfAny(t, e)
	if ce == none {
		return "", false
	}
	callee := t.Str(ce)
	known := false
	for _, f := range fqNames {
		known = known || lastSegment(f) == callee
	}
	if !known {
		return "", false
	}
	fq := ""
	if c, ok := s.Call(e); ok {
		fq = c.FqName()
	} else if r, ok := s.Reference(e); ok {
		fq = r.FqName()
	} else {
		return "", false
	}
	for _, f := range fqNames {
		if f == fq {
			return f, true
		}
	}
	return "", false
}

func unpackFunctionLiteral(t *Tree, e NodeID) NodeID {
	for e != none {
		switch t.Kind(e) {
		case LAMBDA_EXPRESSION:
			return e
		case LABELED_EXPRESSION, ANNOTATED_EXPRESSION:
			e = lastExpressionChild(t, e)
		default:
			return none
		}
	}
	return none
}

func qualifiedForSelectorOrThis(t *Tree, e NodeID) NodeID {
	if p, ok := t.ParentOK(e); ok && isQualifiedKind(t.Kind(p)) && selectorExpression(t, p) == e {
		return p
	}
	return e
}

func qualifiedForReceiver(t *Tree, e NodeID) NodeID {
	if p, ok := t.ParentOK(e); ok && isQualifiedKind(t.Kind(p)) && receiverExpression(t, p) == e {
		return p
	}
	return none
}

func nextFilterCall(t *Tree, s sem.Semantic, e NodeID) NodeID {
	if q := qualifiedForReceiver(t, e); q != none {
		if sel := selectorExpression(t, q); sel != none {
			return sel
		}
	}
	property, ok := t.ParentOK(e)
	if !ok || t.Kind(property) != PROPERTY || initializer(t, property) != e {
		return none
	}
	symbol, ok := s.Declaration(property)
	if !ok {
		return none
	}
	nm, ok := name(t, property)
	if !ok {
		return none
	}
	var referrers []NodeID
	for sib, ok := t.NextSibling(property); ok; sib, ok = t.NextSibling(sib) {
		for d, end := sib, t.SubtreeEnd(sib); d < end; d++ {
			if t.Kind(d) != REFERENCE_EXPRESSION || t.Str(d) != nm {
				continue
			}
			if r, ok := s.Reference(d); ok && r.H == symbol.H {
				referrers = append(referrers, d)
			}
		}
	}
	if len(referrers) != 1 {
		return none
	}
	q := qualifiedForReceiver(t, referrers[0])
	if q == none {
		return none
	}
	if p, ok := t.ParentOK(q); ok {
		if (t.Kind(p) == PROPERTY && initializer(t, p) == q) || (t.Kind(p) == RETURN && returnedExpression(t, p) == q) {
			return selectorExpression(t, q)
		}
	}
	return none
}
