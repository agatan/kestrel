package lint

// detekt rules requiring type resolution, part 10 (see typed_util.go for the license).

import (
	"fmt"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// unpackLambda looks through parentheses, labels and annotations to a lambda.
func unpackLambda(t *Tree, n NodeID) NodeID {
	for n != none {
		switch t.Kind(n) {
		case LAMBDA_EXPRESSION:
			return n
		case PARENTHESIZED, LABELED_EXPRESSION, ANNOTATED_EXPRESSION:
			n = lastExpressionChild(t, n)
		default:
			return none
		}
	}
	return none
}

func eligibleLambdaType(ty sem.Type) bool {
	return ty.IsFunctionType() || ty.Kind().Tag == sem.TypeTypeParameter
}

// noScopeBetween: no FUN, CLASS or OBJECT_DECLARATION between n (exclusive) and root.
func noScopeBetween(t *Tree, n, root NodeID) bool {
	for a, ok := t.ParentOK(n); ok && a != root; a, ok = t.ParentOK(a) {
		if k := t.Kind(a); k == FUN || k == CLASS || k == OBJECT_DECLARATION {
			return false
		}
	}
	return true
}

func init() {
	typedSimple("UnnecessaryBracesAroundTrailingLambda", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if !shouldReportBraces(t, s, call) {
				continue
			}
			issue := calleeExpression(t, call)
			if issue == none || t.Kind(issue) != REFERENCE_EXPRESSION {
				issue = call
			}
			ctx.Report(issue, "Braces around trailing lambda can be removed.")
		}
	})

	register("NamedArguments", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedArguments", 3)
		same := cfg.Bool("ignoreArgumentsMatchingNames", false)
		ignored, _, err := matchersWithReason(meta, cfg, "ignoreMethods", nil)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			var reported []NodeID
		calls:
			for _, call := range ctx.Nodes(CALL_EXPRESSION) {
				for _, r := range reported {
					if r != call && t.Contains(r, call) {
						continue calls
					}
				}
				var args []NodeID
				for _, a := range valueArguments(t, call) {
					if t.Kind(a) != LAMBDA_ARGUMENT {
						args = append(args, a)
					}
				}
				if int64(len(args)) <= allowed {
					continue
				}
				c, ok := s.Call(call)
				if !ok {
					continue
				}
				sy := c.Symbol()
				if o := sy.Info().Origin; o == sem.OriginJavaSource || o == sem.OriginJavaLibrary {
					continue
				}
				for i := range ignored {
					if ignored[i].matches(s, sy) {
						continue calls
					}
				}
				params := sy.ValueParameters()
				unnamed, spreads, vararg := 0, 0, false
				for _, a := range args {
					if child(t, a, VALUE_ARGUMENT_NAME) != none {
						continue
					}
					e := argumentExpression(t, a)
					if e == none {
						continue
					}
					var mapping sem.CallArgument
					found := false
					for _, m := range c.Arguments() {
						if m.Node == e {
							mapping, found = m, true
							break
						}
					}
					if !found || int(mapping.Parameter) >= len(params) {
						continue
					}
					p := params[mapping.Parameter]
					if same && p.Name == t.Str(e) {
						continue
					}
					unnamed++
					if mapping.IsSpread {
						spreads++
					} else if p.HasVarargElement {
						vararg = true
					}
				}
				if unnamed > 0 && spreads <= 1 && !vararg {
					ctx.Report(call, fmt.Sprintf("This function call has %d arguments. To call a function with more than %d arguments you should set the name of each argument.", len(args), allowed))
					reported = append(reported, call)
				}
			}
		}), nil
	})

	typedSimple("PropertyUsedBeforeDeclaration", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		classes := append(append([]NodeID(nil), ctx.Nodes(CLASS)...), ctx.Nodes(OBJECT_DECLARATION)...)
		for _, class := range classes {
			body := child(t, class, CLASS_BODY)
			if body == none {
				continue
			}
			var members []NodeID
			for c := range children(t, body) {
				if k := t.Kind(c); k != CLASS && k != OBJECT_DECLARATION {
					members = append(members, c)
				}
			}
			properties := map[sem.SymbolHandle]bool{}
			for _, m := range members {
				if t.Kind(m) == PROPERTY {
					if d, ok := s.Declaration(m); ok {
						properties[d.H] = true
					}
				}
			}
			declared := map[sem.SymbolHandle]bool{}
			reported := map[NodeID]bool{}
			for _, member := range members {
				roots := []NodeID{member}
				init := none
				switch t.Kind(member) {
				case PROPERTY:
					init = initializer(t, member)
				case CLASS_INITIALIZER:
					init = child(t, member, BLOCK)
				}
				var pending []NodeID
				if init != none {
					pending = append(pending, init)
				}
				visited := map[NodeID]bool{}
				for len(pending) > 0 {
					root := pending[len(pending)-1]
					pending = pending[:len(pending)-1]
					for call := range descendantsOfKind(t, root, CALL_EXPRESSION) {
						if !noScopeBetween(t, call, root) {
							continue
						}
						c, ok := s.Call(call)
						if !ok {
							continue
						}
						sy := c.Symbol()
						if sy.Info().Visibility != sem.Private {
							continue
						}
						f, ok := sy.DeclarationNode()
						if !ok {
							continue
						}
						if p, ok := t.ParentOK(f); ok && p == body && !visited[f] {
							visited[f] = true
							roots = append(roots, f)
							pending = append(pending, f)
						}
					}
				}
				for _, root := range roots {
					for r := range descendantsOfKind(t, root, REFERENCE_EXPRESSION) {
						if root != member && !noScopeBetween(t, r, root) {
							continue
						}
						x, ok := s.Reference(r)
						if ok && properties[x.H] && !declared[x.H] && !reported[r] {
							reported[r] = true
							ctx.Report(r, "'"+t.Str(r)+"' is used before declaration.")
						}
					}
				}
				if t.Kind(member) == PROPERTY {
					if d, ok := s.Declaration(member); ok {
						declared[d.H] = true
					}
				}
			}
		}
	})

	register("MaxChainedCallsOnSameLine", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		maximum := cfg.Int("maxChainedCalls", 5)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, k := range []Kind{DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION} {
				for _, node := range ctx.Nodes(k) {
					if p, ok := t.ParentOK(node); ok {
						if isQualifiedKind(t.Kind(p)) && !chainNewLine(t, p) {
							continue
						}
						if pk := t.Kind(p); pk == IMPORT_DIRECTIVE || pk == PACKAGE_DIRECTIVE {
							continue
						}
					}
					count := countChainedCalls(t, s, node) + 1
					if count > maximum {
						ctx.Report(node, fmt.Sprintf("%d chained calls on a single line; more than %d calls should be wrapped to a new line.", count, maximum))
					}
				}
			}
		}), nil
	})
}

func shouldReportBraces(t *Tree, s sem.Semantic, call NodeID) bool {
	for a := range ancestors(t, call) {
		if t.Kind(a) == DELEGATED_SUPER_TYPE_ENTRY {
			return false
		}
	}
	if len(lambdaArguments(t, call)) > 0 {
		return false
	}
	args := valueArguments(t, call)
	if len(args) == 0 {
		return false
	}
	last := args[len(args)-1]
	if _, ok := argumentName(t, last); ok {
		return false
	}
	lambda := unpackLambda(t, argumentExpression(t, last))
	if lambda == none {
		return false
	}
	labels := 0
	for a, ok := t.ParentOK(lambda); ok && a != last; a, ok = t.ParentOK(a) {
		if t.Kind(a) == LABELED_EXPRESSION {
			labels++
		}
	}
	if labels > 1 {
		return false
	}
	lambdaCount, refs := 0, 0
	for _, a := range args {
		e := argumentExpression(t, a)
		if unpackLambda(t, e) != none {
			lambdaCount++
		}
		if e != none && t.Kind(e) == CALLABLE_REFERENCE_EXPRESSION {
			refs++
		}
	}
	if lambdaCount > 1 {
		return false
	}
	callee := calleeExpression(t, call)
	if callee == none {
		return false
	}
	if t.Kind(callee) != REFERENCE_EXPRESSION {
		return true
	}
	c, ok := s.Call(callee)
	if !ok {
		return false
	}
	var params []sem.Type
	if c.Kind() == sem.CallVariableAccess {
		ty, ok := c.Symbol().ReturnType()
		if !ok {
			return false
		}
		for _, a := range ty.Arguments() {
			if !a.Star {
				params = append(params, s.Ty(a.Type))
			}
		}
		if len(params) > 0 {
			params = params[:len(params)-1]
		}
	} else {
		ps := c.Symbol().ValueParameters()
		if len(ps) == 0 || ps[len(ps)-1].HasVarargElement {
			return false
		}
		for _, p := range ps {
			params = append(params, s.Ty(p.Ty))
		}
	}
	if len(params) == 0 || !eligibleLambdaType(params[len(params)-1]) {
		return false
	}
	eligible := 0
	for _, p := range params {
		if eligibleLambdaType(p) {
			eligible++
		}
	}
	return eligible == lambdaCount+refs
}

func countChainedCalls(t *Tree, s sem.Semantic, node NodeID) int64 {
	switch k := t.Kind(node); {
	case isQualifiedKind(k):
		receiver := receiverExpression(t, node)
		if receiver == none {
			return 0
		}
		selected := receiver
		if isQualifiedKind(t.Kind(receiver)) {
			if sel := selectorExpression(t, receiver); sel != none {
				selected = sel
			}
		}
		isRef := t.Kind(selected) == REFERENCE_EXPRESSION
		classLike := false
		if isRef {
			if s.IsPackageReference(selected) {
				classLike = true
			} else if r, ok := s.Reference(selected); ok && r.Kind().IsClassLike() {
				classLike = true
			}
		}
		if (isRef && classLike) || chainNewLine(t, node) {
			return 0
		}
		return countChainedCalls(t, s, receiver) + 1
	case k == PREFIX_EXPRESSION || k == POSTFIX_EXPRESSION:
		if b := unaryBase(t, node); b != none {
			return countChainedCalls(t, s, b)
		}
	}
	return 0
}

func chainNewLine(t *Tree, node NodeID) bool {
	receiver, selector := receiverExpression(t, node), selectorExpression(t, node)
	if receiver == none || selector == none {
		return false
	}
	passed := false
	stack := []NodeID{receiver}
	call := none
	for len(stack) > 0 {
		n := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if n != receiver && passed && t.Kind(n) == DOT_QUALIFIED_EXPRESSION {
			continue
		}
		if t.Kind(n) == DOT_QUALIFIED_EXPRESSION {
			passed = true
		}
		if n != receiver && t.Kind(n) == CALL_EXPRESSION {
			call = n
			break
		}
		var cs []NodeID
		for c := range children(t, n) {
			if !t.Kind(c).IsTrivia() {
				cs = append(cs, c)
			}
		}
		for i := len(cs) - 1; i >= 0; i-- {
			stack = append(stack, cs[i])
		}
	}
	end := t.End(receiver) - 1
	if call != none {
		if c := calleeExpression(t, call); c != none {
			end = t.End(c) - 1
		}
	}
	stop := t.Start(selector) + 1
	if end > stop {
		return false
	}
	return strings.Contains(t.StrRange(end, stop), "\n")
}
