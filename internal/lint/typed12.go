package lint

// detekt rules requiring type resolution, part 12 (see typed_util.go for the license).

import (
	"slices"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

const (
	anyOmit     = "`any {  }` expression can be omitted"
	anyContains = "Use `contains` instead of `any {  }` call to check the presence of the element"
)

var collectionClasses = []string{"kotlin.collections.List", "kotlin.collections.Set", "kotlin.collections.Collection", "kotlin.collections.Map",
	"kotlin.collections.MutableList", "kotlin.collections.MutableSet", "kotlin.collections.MutableCollection", "kotlin.collections.MutableMap"}

type unnamedParamInfo struct {
	name                    string
	hasName                 bool
	named, vararg, sameName bool
}

func init() {
	register("UnnamedParameterUse", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		single := cfg.Bool("allowSingleParamUse", true)
		adjacent := cfg.Bool("allowAdjacentDifferentTypeParams", true)
		same := cfg.Bool("ignoreArgumentsMatchingNames", true)
		ignored, _, err := matchersWithReason(meta, cfg, "ignoreFunctionCall", nil)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
		calls:
			for _, node := range ctx.Nodes(CALL_EXPRESSION) {
				list := child(t, node, VALUE_ARGUMENT_LIST)
				if list == none {
					continue
				}
				args := childrenOfKind(t, list, VALUE_ARGUMENT)
				if len(args) == 0 {
					continue
				}
				call, ok := s.Call(node)
				if !ok {
					continue
				}
				symbol := call.Symbol()
				info := symbol.Info()
				if !info.HasStableParameterNames || info.Origin == sem.OriginJavaSource || info.Origin == sem.OriginJavaLibrary {
					continue
				}
				for i := range ignored {
					if ignored[i].matches(s, symbol) {
						continue calls
					}
				}
				params := symbol.ValueParameters()
				mapped := make([]unnamedParamInfo, len(args))
				for i, arg := range args {
					e := argumentExpression(t, arg)
					var p *sem.ParameterInfo
					if e != none {
						for _, m := range call.Arguments() {
							if m.Node == e {
								if int(m.Parameter) < len(params) {
									p = &params[m.Parameter]
								}
								break
							}
						}
					}
					x := unnamedParamInfo{named: child(t, arg, VALUE_ARGUMENT_NAME) != none}
					if p != nil {
						x.name, x.hasName = p.Name, true
						x.vararg = p.HasVarargElement
						x.sameName = e != none && p.Name == t.Str(e)
					}
					mapped[i] = x
				}
				if single {
					allSame := true
					for _, m := range mapped {
						allSame = allSame && m == mapped[0]
					}
					if allSame {
						continue
					}
				}
				if adjacent {
					all := true
					for i := 0; i+1 < len(args) && all; i++ {
						a, b := mapped[i], mapped[i+1]
						if (same && (a.sameName || b.sameName)) || t.Str(args[i]) == t.Str(args[i+1]) || a.named || b.named || a.vararg || b.vararg {
							continue
						}
						ea, eb := argumentExpression(t, args[i]), argumentExpression(t, args[i+1])
						differ := false
						if ea != none && eb != none {
							ta, okA := s.ExpressionType(ea)
							tb, okB := s.ExpressionType(eb)
							differ = okA && okB && !ta.IsSubtypeOfType(tb) && !tb.IsSubtypeOfType(ta)
						}
						all = differ
					}
					if all {
						continue
					}
				}
				for _, m := range mapped {
					if !m.named && !(same && m.sameName) {
						target := calleeExpression(t, node)
						if target == none {
							target = node
						}
						ctx.Report(target, "Consider using named parameters in "+t.Str(target)+" as they make usage of the function more safe.")
						break
					}
				}
			}
		}), nil
	})

	typedSimple("UnnecessaryAny", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if !isCalling(s, call, "kotlin.collections.any") {
				continue
			}
			args := valueArguments(t, call)
			if len(args) != 1 {
				continue
			}
			e := argumentExpression(t, args[0])
			if e == none {
				continue
			}
			f := none
			switch t.Kind(e) {
			case LAMBDA_EXPRESSION:
				f = functionLiteral(t, e)
			case FUN:
				f = e
			}
			if f == none {
				continue
			}
			b := bodyExpression(t, f)
			if b == none {
				continue
			}
			ps := valueParameters(t, f)
			var parameters []sem.SymbolHandle
			var destructured []NodeID
			if len(ps) > 0 {
				for d := range descendantsOfKind(t, ps[0], DESTRUCTURING_DECLARATION_ENTRY) {
					destructured = append(destructured, d)
				}
			}
			switch {
			case len(destructured) > 0:
				for _, d := range destructured {
					if x, ok := s.Declaration(d); ok {
						parameters = append(parameters, x.H)
					}
				}
			case len(ps) > 0:
				if x, ok := s.Declaration(ps[0]); ok {
					parameters = append(parameters, x.H)
				}
			default:
				if x, ok := s.Declaration(f); ok {
					if vps := x.ValueParameters(); len(vps) > 0 && vps[0].HasSymbol {
						parameters = append(parameters, vps[0].Symbol)
					}
				}
			}
			if len(parameters) == 0 {
				continue
			}
			msg := ""
			if t.Kind(b) == BLOCK {
				st := blockStatements(t, b)
				switch {
				case len(st) == 0:
				case countParameterReferences(t, s, b, parameters) == 0:
					msg = anyOmit
				case len(destructured) > 0:
				default:
					first := st[0]
					if t.Kind(first) == RETURN {
						first = returnedExpression(t, first)
					}
					if first != none {
						msg = anyStatement(t, s, first, parameters)
					}
				}
			} else {
				msg = anyStatement(t, s, b, parameters)
			}
			if msg != "" {
				ctx.Report(call, msg)
			}
		}
	})

	typedSimple("UseIsNullOrEmpty", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(BINARY_EXPRESSION) {
			if operationToken(t, e) != OROR {
				continue
			}
			left, right := binaryLeft(t, e), binaryRight(t, e)
			if left == none || right == none || t.Kind(left) != BINARY_EXPRESSION {
				continue
			}
			nullChecked := nullCheckedExpression(t, s, left)
			if nullChecked == none {
				continue
			}
			sizeChecked := sizeCheckedExpression(t, s, right)
			if sizeChecked == none || !isSimpleNameExpression(t, nullChecked) || !isSimpleNameExpression(t, sizeChecked) {
				continue
			}
			if t.Str(nullChecked) != t.Str(sizeChecked) {
				continue
			}
			ctx.Report(e, "This '"+t.Str(e)+"' can be replaced with 'isNullOrEmpty()' call")
		}
	})
}

func countParameterReferences(t *Tree, s sem.Semantic, e NodeID, parameters []sem.SymbolHandle) int {
	n := 0
	for x, end := e, t.SubtreeEnd(e); x < end; x++ {
		if t.Kind(x) != REFERENCE_EXPRESSION {
			continue
		}
		if r, ok := s.Reference(x); ok && slices.Contains(parameters, r.H) {
			n++
		}
	}
	return n
}

func anyStatement(t *Tree, s sem.Semantic, st NodeID, parameters []sem.SymbolHandle) string {
	omitUnlessUsed := func() string {
		if countParameterReferences(t, s, st, parameters) == 0 {
			return anyOmit
		}
		return ""
	}
	var left, right NodeID
	switch {
	case t.Kind(st) == BINARY_EXPRESSION && operationToken(t, st) == EQEQ:
		left, right = binaryLeft(t, st), binaryRight(t, st)
	case t.Kind(st) == DOT_QUALIFIED_EXPRESSION:
		selector := selectorExpression(t, st)
		if selector == none {
			return ""
		}
		call, ok := s.Call(selector)
		if !ok {
			return ""
		}
		sy := call.Symbol()
		ps := sy.ValueParameters()
		rt, okR := sy.ReturnType()
		if sy.Info().Name != "equals" || !okR || !rt.IsBoolean() || len(ps) != 1 || !s.Ty(ps[0].Ty).IsAny() || !s.Ty(ps[0].Ty).IsMarkedNullable() {
			return omitUnlessUsed()
		}
		left = receiverExpression(t, st)
		if args := valueArguments(t, selector); len(args) > 0 {
			right = argumentExpression(t, args[0])
		}
	default:
		return omitUnlessUsed()
	}
	if left == none || right == none {
		return ""
	}
	lc, rc := countParameterReferences(t, s, left, parameters), countParameterReferences(t, s, right, parameters)
	if lc > 0 && rc > 0 {
		return ""
	}
	if lc == 0 && rc == 0 {
		return anyOmit
	}
	if rc == 1 {
		left, right = right, left
		lc, rc = rc, lc
	}
	if lc != 1 || t.Kind(left) != REFERENCE_EXPRESSION {
		return ""
	}
	r, ok := s.Reference(left)
	if !ok {
		return ""
	}
	itTy, ok := r.ReturnType()
	if !ok {
		return ""
	}
	c, ok := s.Call(right)
	if !ok {
		return ""
	}
	valueTy, ok := c.Symbol().ReturnType()
	if !ok || !valueTy.IsSubtypeOfType(itTy) {
		return ""
	}
	return anyContains
}

func isSimpleNameExpression(t *Tree, e NodeID) bool {
	if t.Kind(e) == REFERENCE_EXPRESSION {
		return true
	}
	if t.Kind(e) != DOT_QUALIFIED_EXPRESSION {
		return false
	}
	sel := selectorExpression(t, e)
	return sel != none && t.Kind(sel) == REFERENCE_EXPRESSION
}

func nullCheckedExpression(t *Tree, s sem.Semantic, b NodeID) NodeID {
	if operationToken(t, b) != EQEQ {
		return none
	}
	left, right := binaryLeft(t, b), binaryRight(t, b)
	isNull := func(e NodeID) bool { return e != none && t.Str(e) == "null" }
	e := none
	if isNull(right) {
		e = left
	} else if isNull(left) {
		e = right
	}
	if e == none {
		return none
	}
	if ty, ok := s.ExpressionType(e); ok && (ty.IsMarkedNullable() || ty.IsFlexible()) {
		return e
	}
	return none
}

// expressionClassOf is `type?.symbol?.classId ?: type?.upperBoundIfFlexible()?.symbol?.classId`.
func expressionClassOf(s sem.Semantic, e NodeID) string {
	ty, ok := s.ExpressionType(e)
	if !ok {
		return ""
	}
	if c, ok := ty.ClassSymbol(); ok {
		return c.FqName()
	}
	if c, ok := ty.UpperBound().ClassSymbol(); ok {
		return c.FqName()
	}
	return ""
}

func isCollectionOrArrayOrString(s sem.Semantic, e NodeID) bool {
	c := expressionClassOf(s, e)
	return c != "" && (slices.Contains(collectionClasses, c) || c == "kotlin.Array" || c == "kotlin.String")
}

func isCollectionOrArray(s sem.Semantic, e NodeID) bool {
	c := expressionClassOf(s, e)
	return c != "" && (slices.Contains(collectionClasses, c) || c == "kotlin.Array")
}

func isCallingAny(t *Tree, s sem.Semantic, e NodeID, fqNames []string) bool {
	if e == none {
		return false
	}
	call := none
	switch t.Kind(e) {
	case CALL_EXPRESSION:
		call = e
	case DOT_QUALIFIED_EXPRESSION:
		if sel := selectorExpression(t, e); sel != none && t.Kind(sel) == CALL_EXPRESSION {
			call = sel
		}
	}
	if call == none {
		return false
	}
	callee := calleeExpression(t, call)
	if callee == none {
		return false
	}
	known := false
	for _, f := range fqNames {
		known = known || lastSegment(f) == t.Str(callee)
	}
	return known && isCalling(s, call, fqNames...)
}

func sizeCheckedExpression(t *Tree, s sem.Semantic, e NodeID) NodeID {
	switch t.Kind(e) {
	case DOT_QUALIFIED_EXPRESSION:
		var checks []string
		for _, c := range collectionClasses {
			checks = append(checks, c+".isEmpty")
		}
		checks = append(checks, "kotlin.collections.isEmpty", "kotlin.text.isEmpty")
		if !isCallingAny(t, s, selectorExpression(t, e), checks) {
			return none
		}
		if r := receiverExpression(t, e); r != none && isCollectionOrArrayOrString(s, r) {
			return r
		}
	case BINARY_EXPRESSION:
		if operationToken(t, e) != EQEQ {
			return none
		}
		left, right := binaryLeft(t, e), binaryRight(t, e)
		textIs := func(x NodeID, str string) bool { return x != none && t.Str(x) == str }
		switch {
		case textIs(right, `""`):
			if left != none && expressionClassOf(s, left) == "kotlin.String" {
				return left
			}
		case textIs(left, `""`):
			if right != none && expressionClassOf(s, right) == "kotlin.String" {
				return right
			}
		case textIs(right, "0"):
			if left != none {
				return sizeCheckedEqualToZero(t, s, left)
			}
		case textIs(left, "0"):
			if right != none {
				return sizeCheckedEqualToZero(t, s, right)
			}
		}
	}
	return none
}

func sizeCheckedEqualToZero(t *Tree, s sem.Semantic, e NodeID) NodeID {
	if t.Kind(e) != DOT_QUALIFIED_EXPRESSION {
		return none
	}
	receiver, selector := receiverExpression(t, e), selectorExpression(t, e)
	if receiver == none || selector == none {
		return none
	}
	switch {
	case t.Kind(selector) == CALL_EXPRESSION:
		if !isCollectionOrArrayOrString(s, receiver) || !isCallingAny(t, s, selector, []string{"kotlin.collections.count", "kotlin.text.count"}) {
			return none
		}
	case t.Str(selector) == "size":
		if !isCollectionOrArray(s, receiver) {
			return none
		}
	case t.Str(selector) == "length" && expressionClassOf(s, receiver) != "kotlin.String":
		return none
	}
	return receiver
}
