package lint

// detekt rules requiring type resolution, part 9 (see typed_util.go for the license).

import (
	"cmp"
	"fmt"
	"regexp"
	"slices"
	"strings"

	sem "github.com/agatan/ktrs/go/internal/semantic"
	. "github.com/agatan/ktrs/go/internal/syntax"
)

// anchoredGlobRegexes compile `.`-literal, `*`-any globs matching whole names.
func anchoredGlobRegexes(meta *RuleMeta, key string, globs []string) ([]*regexp.Regexp, error) {
	var out []*regexp.Regexp
	for _, g := range globs {
		re, err := regexp.Compile("^(?:" + strings.ReplaceAll(strings.ReplaceAll(g, ".", "\\."), "*", ".*") + ")$")
		if err != nil {
			return nil, invalidConfig(meta, key, err.Error())
		}
		out = append(out, re)
	}
	return out, nil
}

func init() {
	typedSimple("ExplicitCollectionElementAccessMethod", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, q := range ctx.Nodes(DOT_QUALIFIED_EXPRESSION) {
			call := selectorExpression(t, q)
			if call == none || t.Kind(call) != CALL_EXPRESSION {
				continue
			}
			callee := calleeExpression(t, call)
			if callee == none {
				continue
			}
			c, ok := s.Call(call)
			if !ok {
				continue
			}
			f := c.Symbol()
			args := valueArguments(t, call)
			recommended := false
			switch t.Str(callee) {
			case "get":
				spread := false
				for _, a := range args {
					spread = spread || child(t, a, MUL) != none
				}
				recommended = len(args) > 0 && !spread && canReplaceAccess(s, f, len(args)) && shouldReplaceAccess(f)
			case "set":
				recommended = len(args) >= 2 && canReplaceAccess(s, f, len(args)) && shouldReplaceAccess(f) && unusedReturn(t, s, call)
			case "put":
				if len(args) == 2 {
					if info := f.Info(); info.HasContainingClass {
						if ty, ok := s.ClassType(info.ContainingClass); ok && ty.IsSubtypeOf("kotlin.collections.Map") {
							recommended = unusedReturn(t, s, call)
						}
					}
				}
			}
			if recommended {
				ctx.Report(q, "Prefer usage of the indexed access operator [] for map element access or insert methods.")
			}
		}
	})

	typedSimple("UseIfEmptyOrIfBlank", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, node := range ctx.Nodes(IF) {
			if parentKind(t, node) == ELSE {
				continue
			}
			condition, then, other := ifCondition(t, node), ifThen(t, node), ifElse(t, node)
			if condition == none || then == none || other == none || t.Kind(other) == IF {
				continue
			}
			negated := t.Kind(condition) == PREFIX_EXPRESSION
			if negated {
				if operationToken(t, condition) != EXCL {
					continue
				}
				if condition = unaryBase(t, condition); condition == none {
					continue
				}
			}
			call := condition
			if t.Kind(condition) == DOT_QUALIFIED_EXPRESSION {
				call = selectorExpression(t, condition)
			}
			if call == none || t.Kind(call) != CALL_EXPRESSION {
				continue
			}
			callee := calleeExpression(t, call)
			if callee == none {
				continue
			}
			nm := t.Str(callee)
			if nm != "isEmpty" && nm != "isNotEmpty" && nm != "isBlank" && nm != "isNotBlank" {
				continue
			}
			resolved, ok := s.Call(call)
			if !ok {
				continue
			}
			if rt, ok := resolved.Symbol().ReceiverType(); ok {
				if fq, ok := rt.FqName(); ok && (fq == "kotlin.Array" || (strings.HasPrefix(fq, "kotlin.") && strings.HasSuffix(fq, "Array"))) {
					continue
				}
			}
			var replacement string
			switch resolved.FqName() {
			case "kotlin.text.isBlank", "kotlin.text.isNotBlank":
				replacement = "ifBlank"
			case "kotlin.text.isEmpty", "kotlin.text.isNotEmpty", "kotlin.collections.isNotEmpty", "kotlin.String.isEmpty", "kotlin.collections.List.isEmpty",
				"kotlin.collections.Set.isEmpty", "kotlin.collections.Map.isEmpty", "kotlin.collections.Collection.isEmpty":
				replacement = "ifEmpty"
			default:
				continue
			}
			branch := other
			if negated != strings.HasPrefix(nm, "isNot") {
				branch = then
			}
			statements := []NodeID{branch}
			if t.Kind(branch) == BLOCK {
				statements = blockStatements(t, branch)
			}
			if len(statements) != 1 {
				continue
			}
			value := statements[0]
			if t.Kind(condition) == DOT_QUALIFIED_EXPRESSION {
				if r := receiverExpression(t, condition); r == none || t.Str(r) != t.Str(value) {
					continue
				}
			} else if t.Kind(value) != THIS_EXPRESSION {
				continue
			}
			ctx.Report(callee, "This '"+nm+"' call can be replaced with '"+replacement+"'")
		}
	})

	register("LongParameterList", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		maxFunction := cfg.Int("allowedFunctionParameters", 5)
		maxConstructor := cfg.Int("allowedConstructorParameters", 6)
		ignoreDefault := cfg.Bool("ignoreDefaultParameters", false)
		ignoreData := cfg.Bool("ignoreDataClasses", true)
		ignoreAnnotated, err := anchoredGlobRegexes(meta, "ignoreAnnotatedParameter", cfg.StringList("ignoreAnnotatedParameter", nil))
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			s, hasSem := ctx.Semantic()
			if !hasSem {
				return
			}
			t := ctx.Tree
			excluder := newAnnotationExcluder(t, func(n string) bool {
				for _, x := range ignoreAnnotated {
					if x.MatchString(n) {
						return true
					}
				}
				return false
			})
			type finding struct {
				node       NodeID
				start, end uint32
				msg        string
			}
			var found []finding
			check := func(function NodeID, maximum int64, identifier string) {
				if isOverride(t, function) {
					return
				}
				list := child(t, function, VALUE_PARAMETER_LIST)
				if list == none {
					return
				}
				params := childrenOfKind(t, list, VALUE_PARAMETER)
				number := int64(0)
				for _, p := range params {
					if excluder.shouldExclude(t, s, true, p) {
						continue
					}
					if ignoreDefault && defaultValue(t, p) != none {
						continue
					}
					number++
				}
				if number <= maximum {
					return
				}
				prints := make([]string, len(params))
				for i, p := range params {
					nm, ok := name(t, p)
					if !ok {
						nm = "<no name provided>"
					}
					ty := "null"
					if r := typeReference(t, p); r != none {
						ty = t.Str(r)
					}
					prints[i] = nm + ": " + ty
				}
				found = append(found, finding{function, t.Start(list), t.End(list),
					fmt.Sprintf("The %s(%s) has too many parameters. The current maximum allowed parameters are %d.", identifier, strings.Join(prints, ", "), maximum)})
			}
			for _, f := range ctx.Nodes(FUN) {
				nm, ok := name(t, f)
				if !ok {
					nm = "<no name provided>"
				}
				check(f, maxFunction, "function "+nm)
			}
			ctors := append(append([]NodeID(nil), ctx.Nodes(PRIMARY_CONSTRUCTOR)...), ctx.Nodes(SECONDARY_CONSTRUCTOR)...)
			sortNodes(ctors)
			for _, c := range ctors {
				if o := strictParentOfKinds(t, c, CLASS, OBJECT_DECLARATION); o != none && t.Kind(o) == CLASS && ignoreData && isData(t, o) {
					continue
				}
				check(c, maxConstructor, "constructor")
			}
			for _, f := range found {
				ctx.ReportRange(f.node, f.start, f.end, f.msg)
			}
		}), nil
	})

	register("CouldBeSequence", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedOperations", 2)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			visited := map[NodeID]bool{}
			cache := map[string]bool{}
			// KtTreeVisitorVoid visits children before evaluating the call: postorder.
			calls := slices.Clone(ctx.Nodes(CALL_EXPRESSION))
			slices.SortStableFunc(calls, func(a, b NodeID) int {
				return cmp.Or(cmp.Compare(t.End(a), t.End(b)), cmp.Compare(b, a))
			})
			for _, call := range calls {
				if visited[call] || !sequenceEligible(t, s, call, cache) {
					continue
				}
				count := int64(1)
				for n := nextChainCall(t, call); n != none; n = nextChainCall(t, n) {
					visited[n] = true
					if !sequenceEligible(t, s, n, cache) {
						break
					}
					count++
				}
				if count > allowed {
					text := t.Str(call)
					ctx.Report(call, text+" could be .asSequence()."+text)
				}
			}
		}), nil
	})
}

func canReplaceAccess(s sem.Semantic, f sem.Symbol, n int) bool {
	if !f.Info().Modifiers.IsOperator {
		return false
	}
	ps := f.ValueParameters()
	required, vararg := 0, false
	for _, p := range ps {
		if !p.HasVarargElement && !p.HasDefaultValue {
			required++
		}
		vararg = vararg || p.HasVarargElement
	}
	if n < required || (!vararg && n > len(ps)) {
		return false
	}
	for _, tp := range f.TypeParameters() {
		nm := tp.Info().Name
		found := false
		for _, p := range ps {
			if s.Ty(p.Ty).Render() == nm {
				found = true
				break
			}
		}
		if !found {
			return false
		}
	}
	return true
}

func shouldReplaceAccess(f sem.Symbol) bool {
	i := f.Info()
	if i.Origin != sem.OriginJavaSource && i.Origin != sem.OriginJavaLibrary {
		return true
	}
	return i.HasContainingClass && (i.ContainingClass == "java.util.ArrayList" || i.ContainingClass == "java.util.HashMap" || i.ContainingClass == "java.util.LinkedHashMap")
}

func unusedReturn(t *Tree, s sem.Semantic, call NodeID) bool {
	q, ok := t.ParentOK(call)
	if !ok {
		return false
	}
	b, ok := t.ParentOK(q)
	if !ok || t.Kind(b) != BLOCK {
		return false
	}
	if f, ok := t.ParentOK(b); ok && t.Kind(f) == FUNCTION_LITERAL {
		if st := blockStatements(t, b); len(st) > 0 && st[len(st)-1] == q {
			d, ok := s.Declaration(f)
			if !ok {
				return false
			}
			ty, ok := d.ReturnType()
			return ok && ty.IsUnit()
		}
	}
	return true
}

func sequenceEligible(t *Tree, s sem.Semantic, node NodeID, cache map[string]bool) bool {
	if t.Kind(node) != CALL_EXPRESSION || callName(t, node) == "asSequence" {
		return false
	}
	c, ok := s.Call(node)
	if !ok {
		return false
	}
	info := c.Symbol().Info()
	i := strings.LastIndexByte(info.ID, '/')
	if i < 0 || info.ID[:i] != "kotlin/collections" {
		return false
	}
	if v, ok := cache[info.Name]; ok {
		return v
	}
	v := false
	for _, x := range s.TopLevelCallables("kotlin.sequences", info.Name) {
		if rt, ok := x.ReturnType(); ok {
			if cs, ok := rt.ClassSymbol(); ok && cs.FqName() == "kotlin.sequences.Sequence" {
				v = true
				break
			}
		}
	}
	cache[info.Name] = v
	return v
}

func nextChainCall(t *Tree, node NodeID) NodeID {
	expression := node
	if p, ok := t.ParentOK(node); ok && isQualifiedKind(t.Kind(p)) && selectorExpression(t, p) == node {
		expression = p
	}
	parent, ok := t.ParentOK(expression)
	if !ok || !isQualifiedKind(t.Kind(parent)) || receiverExpression(t, parent) != expression {
		return none
	}
	return selectorExpression(t, parent)
}
