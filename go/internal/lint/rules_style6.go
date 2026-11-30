package lint

// The detekt style rules without type resolution, part 6 (see rules_style1.go).

import (
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func braceMessage(p bracePolicy, necessary string) string {
	switch p {
	case braceAlways:
		return "Missing braces on this branch, add them."
	case braceConsistent:
		return "Inconsistent braces, make sure all branches either have or don't have braces."
	case braceNecessary:
		return necessary
	}
	return "Extra braces exist on this branch, remove them."
}

func init() {
	register("BracesOnWhenStatements", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		single, err := bracePolicyFromConfig(meta, cfg, "singleLine", "necessary")
		if err != nil {
			return nil, err
		}
		multi, err := bracePolicyFromConfig(meta, cfg, "multiLine", "consistent")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			entryBlock := func(e NodeID) NodeID {
				if x := firstExpressionChild(t, e); x != none && t.Kind(x) == BLOCK {
					return x
				}
				return none
			}
			hasNoBraces := func(e NodeID) bool { return entryBlock(e) == none }
			unnecessary := func(e NodeID) bool {
				b := entryBlock(e)
				if b == none {
					return false
				}
				s := blockStatements(t, b)
				switch {
				case len(s) == 0:
					return false
				case len(s) == 1 && t.Kind(s[0]) == LAMBDA_EXPRESSION:
					f := functionLiteral(t, s[0])
					return f != none && child(t, f, ARROW) != none
				}
				return true
			}
			multiStatement := func(e NodeID) bool { b := entryBlock(e); return b != none && len(blockStatements(t, b)) > 1 }
			for _, w := range ctx.Nodes(WHEN) {
				entries := childrenOfKind(t, w, WHEN_ENTRY)
				isMulti := false
				for _, e := range entries {
					if arrow := child(t, e, ARROW); arrow != none && strings.Contains(string(t.Text()[t.End(arrow):t.End(e)]), "\n") {
						isMulti = true
					}
				}
				policy := single
				if isMulti {
					policy = multi
				}
				var violators []NodeID
				switch policy {
				case braceAlways:
					for _, e := range entries {
						if hasNoBraces(e) {
							violators = append(violators, e)
						}
					}
				case braceNecessary:
					for _, e := range entries {
						if !multiStatement(e) && unnecessary(e) {
							violators = append(violators, e)
						}
					}
				case braceNever:
					for _, e := range entries {
						if unnecessary(e) {
							violators = append(violators, e)
						}
					}
				case braceConsistent:
					braces, noBraces := 0, 0
					for _, e := range entries {
						if unnecessary(e) {
							braces++
						}
						if hasNoBraces(e) {
							noBraces++
						}
					}
					if braces != 0 && noBraces != 0 {
						violators = entries[:1]
					}
				}
				for _, v := range violators {
					reported := child(t, v, ARROW)
					if policy == braceConsistent {
						reported = child(t, w, WHEN_KEYWORD)
					}
					if reported == none {
						continue
					}
					element := parent(t, reported)
					if element == none {
						element = w
					}
					ctx.ReportRange(element, t.Start(reported), t.End(reported), braceMessage(policy, "Extra braces exist on this branch, remove them."))
				}
			}
		}), nil
	})

	register("BracesOnIfStatements", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		single, err := bracePolicyFromConfig(meta, cfg, "singleLine", "never")
		if err != nil {
			return nil, err
		}
		multi, err := bracePolicyFromConfig(meta, cfg, "multiLine", "always")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			hasBraces := func(b NodeID) bool { return t.Kind(b) == BLOCK }
			multiStatement := func(b NodeID) bool { return t.Kind(b) == BLOCK && len(blockStatements(t, b)) > 1 }
			for _, n := range ctx.Nodes(IF) {
				// else branches are handled by the visit of the initial if of the chain.
				if p := parent(t, n); p != none && t.Kind(p) == ELSE {
					if pi := parent(t, p); pi != none && t.Kind(pi) == IF && ifElse(t, pi) == n {
						continue
					}
				}
				policy := single
				if strings.Contains(t.Str(n), "\n") {
					policy = multi
				}
				// The then/else branches of the if-else if-else chain.
				var branches []NodeID
				for c := n; c != none && t.Kind(c) == IF; {
					if th := ifThen(t, c); th != none {
						branches = append(branches, th)
					}
					el := ifElse(t, c)
					if el != none {
						switch t.Kind(el) {
						case IF, DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION, BINARY_EXPRESSION:
						default:
							branches = append(branches, el)
						}
					}
					c = el
				}
				var violators []NodeID
				switch policy {
				case braceAlways:
					for _, b := range branches {
						if !hasBraces(b) {
							violators = append(violators, b)
						}
					}
				case braceNecessary:
					for _, b := range branches {
						if !multiStatement(b) && hasBraces(b) {
							violators = append(violators, b)
						}
					}
				case braceNever:
					for _, b := range branches {
						if hasBraces(b) {
							violators = append(violators, b)
						}
					}
				case braceConsistent:
					braces := 0
					for _, b := range branches {
						if hasBraces(b) {
							braces++
						}
					}
					if braces != 0 && braces != len(branches) {
						violators = branches[:1]
					}
				}
				msgFor := braceMessage(policy, "Extra braces exist on this branch, remove them (ignore multi-statement).")
				for _, v := range violators {
					container := parent(t, v)
					if container == none {
						continue
					}
					ifNode := parent(t, container)
					if ifNode == none {
						continue
					}
					kw := ELSE_KEYWORD
					if t.Kind(container) == THEN {
						kw = IF_KEYWORD
					}
					if k := child(t, ifNode, kw); k != none {
						ctx.ReportRange(ifNode, t.Start(k), t.End(k), msgFor)
					} else {
						ctx.Report(v, msgFor)
					}
				}
			}
		}), nil
	})

	register("DoubleNegativeLambda", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		negative, err := valuesWithReason(meta, cfg, "negativeFunctions", []ValueWithReason{
			{Value: "takeUnless", Reason: "Use `takeIf` instead.", HasReason: true},
			{Value: "none", Reason: "Use `all` instead.", HasReason: true},
		})
		if err != nil {
			return nil, err
		}
		parts := cfg.StringList("negativeFunctionNameParts", []string{"not", "non"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			forbiddenNegation := func(id NodeID) bool {
				switch t.Kind(id) {
				case OPERATION_REFERENCE:
					if op := firstChild(t, id); op != none {
						switch t.Kind(op) {
						case EXCL, EXCLEQ, EXCLEQEQEQ, NOT_IN, NOT_IS:
							return true
						}
					}
				case CALL_EXPRESSION:
					text := t.Str(id)
					if text == "not()" {
						return true
					}
					for _, part := range camelCaseParts(text) {
						if contains(parts, strings.ToLower(part)) {
							return true
						}
					}
				}
				return false
			}
			// collectDescendantsOfType<KtExpression> { isForbiddenNegation() }: postorder.
			var collect func(id NodeID, out []NodeID) []NodeID
			collect = func(id NodeID, out []NodeID) []NodeID {
				for c := range children(t, id) {
					if !t.Kind(c).IsToken() {
						out = collect(c, out)
					}
				}
				if forbiddenNegation(id) {
					out = append(out, id)
				}
				return out
			}
			for _, call := range ctx.Nodes(CALL_EXPRESSION) {
				callee := calleeExpression(t, call)
				if callee == none {
					continue
				}
				var fn *ValueWithReason
				for i := range negative {
					if negative[i].Value == t.Str(callee) {
						fn = &negative[i]
						break
					}
				}
				las := lambdaArguments(t, call)
				if fn == nil || len(las) == 0 {
					continue
				}
				forbidden := collect(las[0], nil)
				if len(forbidden) == 0 {
					continue
				}
				names := make([]string, len(forbidden))
				for i, e := range forbidden {
					names[i] = "`" + t.Str(e) + "`"
				}
				rec := "Rewrite in the positive."
				if fn.HasReason {
					rec = fn.Reason
				}
				ctx.Report(call, "Double negative through using "+strings.Join(names, ", ")+" inside a `"+fn.Value+"` lambda. "+rec)
			}
		}), nil
	})

	simple("ClassOrdering", classOrdering)
}

// camelCaseParts is text.split("(?<=[a-z])(?=[A-Z])".toRegex()).
func camelCaseParts(text string) []string {
	var out []string
	last := 0
	for i := 1; i < len(text); i++ {
		if 'a' <= text[i-1] && text[i-1] <= 'z' && 'A' <= text[i] && text[i] <= 'Z' {
			out = append(out, text[last:i])
			last = i
		}
	}
	return append(out, text[last:])
}

func classOrderingSection(t *Tree, d NodeID) int {
	switch t.Kind(d) {
	case PROPERTY, CLASS_INITIALIZER:
		return 0
	case SECONDARY_CONSTRUCTOR:
		return 1
	case FUN:
		return 2
	case OBJECT_DECLARATION:
		if isCompanion(t, d) {
			return 3
		}
	}
	return -1
}

var sectionDescriptions = []string{"property declarations and initializer blocks", "secondary constructors", "method declarations", "companion object"}

func classOrderingDescription(t *Tree, d NodeID) string {
	switch t.Kind(d) {
	case PROPERTY:
		return "property `" + nameOrNull(t, d) + "`"
	case CLASS_INITIALIZER:
		return "initializer blocks"
	case SECONDARY_CONSTRUCTOR:
		return "secondary constructor"
	case FUN:
		return "method `" + nameOrNull(t, d) + "()`"
	case OBJECT_DECLARATION:
		if isCompanion(t, d) {
			return "companion object"
		}
	}
	return ""
}

func classOrdering(ctx *FileContext) {
	t := ctx.Tree
	type decl struct {
		id NodeID
		p  int
	}
	for _, body := range ctx.Nodes(CLASS_BODY) {
		var ds []decl
		for c := range children(t, body) {
			if isDeclaration(t.Kind(c)) {
				if s := classOrderingSection(t, c); s >= 0 {
					ds = append(ds, decl{c, s})
				}
			}
		}
		n := len(ds)
		if n == 0 {
			continue
		}
		// Longest non-decreasing subsequence (detekt's O(n^2) DP, same tie-breaking).
		dp := make([]int, n)
		back := make([]int, n)
		for i := range dp {
			dp[i], back[i] = 1, i
			for j := 0; j < i; j++ {
				if ds[i].p >= ds[j].p && dp[i] < dp[j]+1 {
					dp[i], back[i] = dp[j]+1, j
				}
			}
		}
		index := 0
		for i := range dp {
			if dp[i] > dp[index] {
				index = i
			}
		}
		var idx []int
		for {
			idx = append(idx, index)
			old := index
			index = back[index]
			if index == old {
				break
			}
		}
		inc := map[int]bool{}
		var increasing []decl
		for i := len(idx) - 1; i >= 0; i-- {
			inc[idx[i]] = true
			increasing = append(increasing, ds[idx[i]])
		}
		for i, d := range ds {
			if inc[i] {
				continue
			}
			direction, anchor := "", -1
			for _, a := range increasing {
				if a.id >= d.id {
					break
				}
				if a.p > d.p {
					direction, anchor = "before", a.p
					break
				}
			}
			if anchor < 0 {
				for k := len(increasing) - 1; k >= 0; k-- {
					if increasing[k].p < d.p {
						direction, anchor = "after", increasing[k].p
						break
					}
				}
			}
			if anchor < 0 {
				continue
			}
			ctx.Report(d.id, classOrderingDescription(t, d.id)+" should be declared "+direction+" "+sectionDescriptions[anchor]+".")
		}
	}
}
