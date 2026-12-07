package lint

// The detekt complexity rules without type resolution and the detekt-metrics parts they use:
// ports of crates/kestrel_lint/src/rules/detekt/complexity, themselves ports of
// detekt-rules-complexity and detekt-metrics (Copyright detekt contributors, Apache License
// 2.0). Modified: translated to Rust, then to Go.

import (
	"fmt"
	"path"
	"sort"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// nameAsSafeName is KtNamedDeclaration.nameAsSafeName as text.
func nameAsSafeName(t *Tree, decl NodeID) string {
	if n, ok := name(t, decl); ok {
		return n
	}
	return "<no name provided>"
}

// nameOrNull is KtNamedDeclaration.name interpolated into a Kotlin string.
func nameOrNull(t *Tree, decl NodeID) string {
	if n, ok := name(t, decl); ok {
		return n
	}
	return "null"
}

// outermostFunctions are the functions a visitor whose visitNamedFunction does not call super
// sees: those without an enclosing function.
func outermostFunctions(ctx *FileContext) []NodeID {
	var out []NodeID
	for _, f := range ctx.Nodes(FUN) {
		if strictParentOfKinds(ctx.Tree, f, FUN) == none {
			out = append(out, f)
		}
	}
	return out
}

// atPackageOrFirstDecl is Entity.atPackageOrFirstDecl(file) (none for an empty file).
func atPackageOrFirstDecl(t *Tree) NodeID {
	if p := child(t, RootNode, PACKAGE_DIRECTIVE); p != none {
		return p
	}
	return firstChild(t, RootNode)
}

// ------------------------------------------------------------------ metrics

// linesOfCode is KtElement.linesOfCode(): the number of distinct lines on which a code token of
// element starts.
func (c *FileContext) linesOfCode(element NodeID) int64 {
	t := c.Tree
	prefix := c.newLinePrefix()
	end := t.SubtreeEnd(element)
	// The first code token of element counts as a line; every later one counts when it starts
	// a new line (relative to the previous code token, which is inside element too).
	for id := element; id < end; id++ {
		if k := t.Kind(id); t.IsLeaf(id) && k.IsToken() && !k.IsTrivia() {
			return 1 + int64(prefix[end]-prefix[id+1])
		}
	}
	return 0
}

// newLinePrefix: prefix[i] is the number of code tokens before node i that start on a later line
// than the previous code token of the file (built once per file).
func (c *FileContext) newLinePrefix() []uint32 {
	if c.lineOfNode != nil {
		return c.lineOfNode
	}
	t := c.Tree
	text := t.Text()
	n := t.Len()
	prefix := append(c.lineBuf[:0], 0)
	count, line, pos := uint32(0), uint32(0), 0
	prevLine := int64(-1)
	for i := 0; i < n; i++ {
		id := NodeID(i)
		if k := t.Kind(id); t.IsLeaf(id) && k.IsToken() && !k.IsTrivia() {
			for start := int(t.Start(id)); pos < start; pos++ {
				if text[pos] == '\n' {
					line++
				}
			}
			if prevLine >= 0 && int64(line) != prevLine {
				count++
			}
			prevLine = int64(line)
		}
		prefix = append(prefix, count)
	}
	c.lineBuf, c.lineOfNode = prefix, prefix
	return prefix
}

func containsNewline(b []byte) bool {
	for _, c := range b {
		if c == '\n' {
			return true
		}
	}
	return false
}

var defaultNestingFunctions = []string{"run", "let", "apply", "with", "also", "use", "forEach", "isNotNull", "ifNull"}

type cyclomaticConfig struct {
	ignoreSimpleWhenEntries, ignoreNestingFunctions, ignoreLocalFunctions bool
	nestingFunctions                                                      []string
}

// cyclomaticComplexity is CyclomaticComplexity.calculate(node).
func cyclomaticComplexity(t *Tree, node NodeID, cfg *cyclomaticConfig) int64 {
	complexity := int64(0)
	end := t.SubtreeEnd(node)
	for id := node; id < end; {
		skip := false
		switch t.Kind(id) {
		case FUN:
			// Functions of object literals are neither counted nor visited.
			if strictParentOfKinds(t, id, OBJECT_LITERAL) != none {
				skip = true
			} else {
				complexity++
				skip = cfg.ignoreLocalFunctions && strictParentOfKinds(t, id, FUN) != none
			}
		case BINARY_EXPRESSION:
			if op := operationToken(t, id); op == ELVIS || op == ANDAND || op == OROR {
				complexity++
			}
		case CONTINUE, BREAK, IF, FOR, WHILE, DO_WHILE:
			complexity++
		case WHEN:
			entries := int64(0)
			for _, e := range childrenOfKind(t, id, WHEN_ENTRY) {
				if !cfg.ignoreSimpleWhenEntries {
					entries++
				} else if x := firstExpressionChild(t, e); x != none && t.Kind(x) == BLOCK {
					entries++
				}
			}
			if cfg.ignoreSimpleWhenEntries && entries == 0 {
				entries = 1
			}
			complexity += entries
		case TRY:
			complexity += int64(len(childrenOfKind(t, id, CATCH)))
		case CALL_EXPRESSION:
			if !cfg.ignoreNestingFunctions && isUsedForNesting(t, id, cfg.nestingFunctions) && firstLambdaHasBody(t, id) {
				complexity++
			}
		}
		if skip {
			id = t.SubtreeEnd(id)
		} else {
			id++
		}
	}
	return complexity
}

// isUsedForNesting is getCallNameExpression()?.text in names.
func isUsedForNesting(t *Tree, call NodeID, names []string) bool {
	c := calleeExpression(t, call)
	return c != none && t.Kind(c) == REFERENCE_EXPRESSION && contains(names, t.Str(c))
}

// firstLambdaHasBody is lambdaArguments.firstOrNull()?.getLambdaExpression()?.bodyExpression != null.
func firstLambdaHasBody(t *Tree, call NodeID) bool {
	a := child(t, call, LAMBDA_ARGUMENT)
	if a == none {
		return false
	}
	l := lambdaArgumentExpression(t, a)
	return l != none && bodyExpression(t, l) != none
}

// cognitiveComplexity is CognitiveComplexity.calculate(element).
func cognitiveComplexity(t *Tree, element NodeID) int64 {
	c := int64(0)
	end := t.SubtreeEnd(element)
	for id := element; id < end; {
		if t.Kind(id) == FUN {
			c += functionCognitiveComplexity(t, id)
			id = t.SubtreeEnd(id)
		} else {
			id++
		}
	}
	return c
}

// functionCognitiveComplexity walks function in preorder; nestAround { ... } is a stack of the
// subtree ends of the nodes whose children are nested.
func functionCognitiveComplexity(t *Tree, function NodeID) int64 {
	complexity := int64(0)
	var nestingEnds []NodeID
	topMostBinExprEnd := NodeID(0)
	end := t.SubtreeEnd(function)
	for id := function; id < end; {
		for len(nestingEnds) > 0 && nestingEnds[len(nestingEnds)-1] <= id {
			nestingEnds = nestingEnds[:len(nestingEnds)-1]
		}
		nesting := int64(len(nestingEnds))
		subtreeEnd := t.SubtreeEnd(id)
		nest := false
		switch k := t.Kind(id); {
		case k == FUN && id != function:
			if strictParentOfKinds(t, id, OBJECT_LITERAL) != none {
				id = subtreeEnd
				continue
			}
			nest = true
		case k == WHEN || k == FOR || k == WHILE || k == DO_WHILE || k == CATCH:
			complexity += 1 + nesting
			nest = true
		case k == THEN && t.Kind(parent(t, id)) == IF:
			p := parent(t, id)
			if g := parent(t, p); g != none && t.Kind(g) == ELSE {
				complexity++
			} else {
				complexity += 1 + nesting
			}
			nest = true
		case k == ELSE && t.Kind(parent(t, id)) == IF:
			// `else if`: the nested if's THEN counts instead.
			if e := firstExpressionChild(t, id); e == none || t.Kind(e) != IF {
				complexity++
				nest = true
			}
		case (k == BREAK || k == CONTINUE || k == RETURN) && child(t, id, LABEL_QUALIFIER) != none:
			complexity++
		case k == CALL_EXPRESSION && isRecursion(t, id, function):
			complexity++
		case k == LAMBDA_EXPRESSION:
			nest = true
		case k == BINARY_EXPRESSION && id >= topMostBinExprEnd:
			complexity += binaryExprComplexity(t, id)
			topMostBinExprEnd = subtreeEnd
		}
		if nest {
			nestingEnds = append(nestingEnds, subtreeEnd)
		}
		id++
	}
	return complexity
}

// isRecursion is KtCallExpression.isRecursion().
func isRecursion(t *Tree, call, function NodeID) bool {
	// valueArguments of a call already include its lambda arguments, so they count twice.
	args := len(lambdaArguments(t, call)) + len(valueArguments(t, call))
	sameScope := true
	if p := parent(t, call); p != none && (t.Kind(p) == DOT_QUALIFIED_EXPRESSION || t.Kind(p) == SAFE_ACCESS_EXPRESSION) {
		r := receiverExpression(t, p)
		sameScope = r != none && t.Kind(r) == THIS_EXPRESSION
	}
	cn := callName(t, call)
	fn, ok := name(t, function)
	return sameScope && cn != "" && ok && cn == fn && args == len(valueParameters(t, function))
}

// binaryExprComplexity is calculateBinaryExprComplexity over the &&/|| expressions of topMost's
// subtree (itself included), by operator position.
func binaryExprComplexity(t *Tree, topMost NodeID) int64 {
	type use struct {
		start    uint32
		op       Kind
		enclosed bool
	}
	var used []use
	for b, end := topMost, t.SubtreeEnd(topMost); b < end; b++ {
		if t.Kind(b) != BINARY_EXPRESSION {
			continue
		}
		opRef := operationReference(t, b)
		op := operationToken(t, b)
		if opRef == none || (op != ANDAND && op != OROR) {
			continue
		}
		p := parent(t, b)
		used = append(used, use{t.Start(opRef), op, p != none && t.Kind(p) == PARENTHESIZED})
	}
	sort.SliceStable(used, func(i, j int) bool { return used[i].start < used[j].start })
	c := int64(0)
	last := Kind(0)
	for i, u := range used {
		if i == 0 || last != u.op || u.enclosed {
			c++
		}
		last = u.op
	}
	return c
}

// ------------------------------------------------------------------ rules

func init() {
	register("CognitiveComplexMethod", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedComplexity", 15)
		return ruleFunc(func(ctx *FileContext) {
			for _, f := range outermostFunctions(ctx) {
				if c := cognitiveComplexity(ctx.Tree, f); c > allowed {
					ctx.reportAtName(f, fmt.Sprintf("The function %s appears to be too complex based on Cognitive Complexity (complexity: %d). Defined maximum allowed complexity for methods is set to '%d'",
						nameAsSafeName(ctx.Tree, f), c, allowed))
				}
			}
		}), nil
	})

	register("ComplexCondition", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedConditions", 3)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, kind := range []Kind{IF, WHILE, DO_WHILE} {
				for _, expr := range ctx.Nodes(kind) {
					condition := childExpression(t, expr, CONDITION)
					if condition == none {
						continue
					}
					// collectDescendantsOfType<KtBinaryExpression>() includes the condition; the
					// first longest one (UTF-16 length).
					count, longest, longestLen := 0, "", -1
					for b, end := condition, t.SubtreeEnd(condition); b < end; b++ {
						if t.Kind(b) != BINARY_EXPRESSION {
							continue
						}
						count++
						if text := t.Str(b); UTF16Len(text) > longestLen {
							longest, longestLen = text, UTF16Len(text)
						}
					}
					if count <= 1 {
						continue
					}
					n := int64(strings.Count(longest, "&&") + strings.Count(longest, "||") + 1)
					if n > allowed {
						ctx.Report(condition, fmt.Sprintf("This condition is too complex (%d). The defined maximum number of allowed conditions is set to '%d'", n, allowed))
					}
				}
			}
		}), nil
	})

	register("ComplexInterface", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedDefinitions", 10)
		includeStatic := cfg.Bool("includeStaticDeclarations", false)
		includePrivate := cfg.Bool("includePrivateDeclarations", false)
		ignoreOverloaded := cfg.Bool("ignoreOverloaded", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			members := func(body NodeID) int64 {
				n := int64(0)
				seen := map[string]bool{}
				for c := range children(t, body) {
					k := t.Kind(c)
					if (k != PROPERTY && k != FUN) || (!includePrivate && isPrivate(t, c)) {
						continue
					}
					if k == PROPERTY || !ignoreOverloaded {
						n++
						continue
					}
					// distinctBy: the receiver type and the (nullable) name.
					key := "\x00"
					if r := receiverTypeReference(t, c); r != none {
						key = t.Str(r)
					}
					if fn, ok := name(t, c); ok {
						key += "\x01" + fn
					} else {
						key += "\x02"
					}
					if !seen[key] {
						seen[key] = true
						n++
					}
				}
				return n
			}
			for _, class := range ctx.Nodes(CLASS) {
				if !isInterface(t, class) {
					continue
				}
				body := classBody(t, class)
				if body == none {
					continue
				}
				size := members(body)
				if includeStatic {
					if cs := companionObjects(t, class); len(cs) == 1 {
						if b := classBody(t, cs[0]); b != none {
							size += members(b)
						}
					}
				}
				if size > allowed {
					ctx.reportAtName(class, "The interface "+nameOrNull(t, class)+" is too complex. Consider splitting it up.")
				}
			}
		}), nil
	})

	register("CyclomaticComplexMethod", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedComplexity", 14)
		ignoreSingleWhen := cfg.Bool("ignoreSingleWhenExpression", false)
		metric := &cyclomaticConfig{
			ignoreSimpleWhenEntries: cfg.Bool("ignoreSimpleWhenEntries", false),
			ignoreNestingFunctions:  cfg.Bool("ignoreNestingFunctions", false),
			ignoreLocalFunctions:    cfg.Bool("ignoreLocalFunctions", false),
			nestingFunctions:        cfg.StringList("nestingFunctions", defaultNestingFunctions),
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range outermostFunctions(ctx) {
				if ignoreSingleWhen && hasSingleWhenExpression(t, bodyExpression(t, f)) {
					continue
				}
				if c := cyclomaticComplexity(t, f, metric); c > allowed {
					ctx.reportAtName(f, fmt.Sprintf("The function %s appears to be too complex based on Cyclomatic Complexity (complexity: %d). The maximum allowed complexity for methods is set to '%d'",
						nameAsSafeName(t, f), c, allowed))
				}
			}
		}), nil
	})

	register("LabeledExpression", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		var ignored []string
		for _, l := range cfg.StringList("ignoredLabels", nil) {
			ignored = append(ignored, strings.ToLower(strings.TrimSuffix(strings.TrimPrefix(l, "*"), "*")))
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			if !strings.Contains(t.Str(RootNode), "@") {
				return
			}
			// KtExpressionWithLabel kinds.
			for _, kind := range []Kind{RETURN, BREAK, CONTINUE, THIS_EXPRESSION, SUPER_EXPRESSION, LABELED_EXPRESSION} {
				for _, expression := range ctx.Nodes(kind) {
					q := child(t, expression, LABEL_QUALIFIER)
					if q == none {
						continue
					}
					label := child(t, q, LABEL)
					if label == none {
						continue
					}
					labelName, ok := targetLabel(t, expression)
					if !ok {
						continue
					}
					if kind == THIS_EXPRESSION && !isNotReferencingOuterClass(t, expression, labelName) {
						continue
					}
					lower := strings.ToLower(labelName)
					ignoredLabel := false
					for _, l := range ignored {
						if strings.Contains(lower, l) {
							ignoredLabel = true
						}
					}
					if !ignoredLabel {
						ctx.Report(label, "Expression with labels increase complexity and affect maintainability.")
					}
				}
			}
		}), nil
	})

	register("LargeClass", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedLines", 600)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			var classes []NodeID
			for _, k := range classOrObjectKinds {
				classes = append(classes, ctx.Nodes(k)...)
			}
			if len(classes) == 0 {
				return
			}
			sortNodes(classes)
			// Like LongMethod: the cached lines of all descendant classes are subtracted when
			// their sum is positive (suffix sums; descendants are classes[k+1:descEnd]).
			suffix := make([]int64, len(classes)+1)
			lines := make([]int64, len(classes))
			for k := len(classes) - 1; k >= 0; k-- {
				c := classes[k]
				l := ctx.linesOfCode(c)
				end := t.SubtreeEnd(c)
				descEnd := k + 1 + sort.Search(len(classes)-k-1, func(i int) bool { return classes[k+1+i] >= end })
				nested := suffix[k+1] - suffix[descEnd]
				if nested > 0 {
					l -= nested
				}
				lines[k] = l
				suffix[k] = suffix[k+1] + l
			}
			for k, c := range classes {
				if lines[k] > allowed {
					ctx.reportAtName(c, "Class "+nameOrNull(t, c)+" is too large. Consider splitting it into smaller pieces.")
				}
			}
		}), nil
	})

	register("LongMethod", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedLines", 60)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			functions := ctx.Nodes(FUN)
			// detekt caches per function the lines of its body (of the whole function when
			// nested) and, after its subtree, subtracts the cached values of all descendant
			// functions when that sum is positive.
			suffix := make([]int64, len(functions)+1)
			report := make([]int64, len(functions))
			for k := len(functions) - 1; k >= 0; k-- {
				f := functions[k]
				nestedFn := strictParentOfKinds(t, f, FUN) != none
				bodyLines := int64(0)
				if b := bodyExpression(t, f); b != none {
					bodyLines = ctx.linesOfCode(b)
				}
				l := bodyLines
				if nestedFn {
					l = ctx.linesOfCode(f)
				}
				end := t.SubtreeEnd(f)
				descEnd := k + 1 + sort.Search(len(functions)-k-1, func(i int) bool { return functions[k+1+i] >= end })
				nested := suffix[k+1] - suffix[descEnd]
				cache := l
				if nested > 0 {
					cache = l - nested
				}
				suffix[k] = suffix[k+1] + cache
				// postVisit: nested functions are judged by their (unadjusted) body lines.
				report[k] = cache
				if nestedFn {
					report[k] = bodyLines
				}
			}
			for k, f := range functions {
				if report[k] > allowed {
					ctx.reportAtName(f, fmt.Sprintf("The function %s is too long (%d). The maximum length is %d.", nameAsSafeName(t, f), report[k], allowed))
				}
			}
		}), nil
	})

	register("MethodOverloading", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedOverloads", 6)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			// Insertion-ordered counts (Kotlin's mutableMapOf is a LinkedHashMap).
			type counts struct {
				keys []string
				n    map[string]int64
			}
			visit := func(m *counts, function NodeID) {
				n, ok := name(t, function)
				if !ok {
					return
				}
				if c := strictParentOfKinds(t, function, CLASS, ENUM_ENTRY); c != none && t.Kind(c) == ENUM_ENTRY && isOverride(t, function) {
					return
				}
				key := n
				if r := receiverTypeReference(t, function); r != none {
					key = t.Str(r) + "." + n
				}
				if _, seen := m.n[key]; !seen {
					m.keys = append(m.keys, key)
				}
				m.n[key]++
			}
			report := func(m *counts, element, ident NodeID) {
				for _, k := range m.keys {
					if v := m.n[k]; v > allowed {
						ctx.ReportRange(element, t.Start(ident), t.End(ident), fmt.Sprintf("The method '%s' is overloaded %d times.", k, v))
					}
				}
			}
			file := &counts{n: map[string]int64{}}
			for _, f := range childrenOfKind(t, RootNode, FUN) {
				visit(file, f)
			}
			if p := atPackageOrFirstDecl(t); p != none {
				report(file, p, p)
			}
			for _, kind := range classOrObjectKinds {
				for _, class := range ctx.Nodes(kind) {
					body := classBody(t, class)
					if body == none {
						continue
					}
					m := &counts{n: map[string]int64{}}
					for _, f := range childrenOfKind(t, body, FUN) {
						visit(m, f)
					}
					for _, entry := range childrenOfKind(t, body, ENUM_ENTRY) {
						if eb := classBody(t, entry); eb != none {
							for _, f := range childrenOfKind(t, eb, FUN) {
								visit(m, f)
							}
						}
					}
					report(m, class, nameOrSelf(t, class))
				}
			}
		}), nil
	})

	register("NestedBlockDepth", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed := cfg.Int("allowedDepth", 4)
		return ruleFunc(func(ctx *FileContext) {
			for _, f := range outermostFunctions(ctx) {
				if isTooDeep(ctx.Tree, f, allowed) {
					ctx.reportAtName(f, "Function "+nameOrNull(ctx.Tree, f)+" is nested too deeply.")
				}
			}
		}), nil
	})

	register("StringLiteralDuplication", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowedDuplications := cfg.Int("allowedDuplications", 2)
		ignoreAnnotation := cfg.Bool("ignoreAnnotation", true)
		minLength := cfg.Int("allowedWithLengthLessThan", 5)
		ignoreRegex, err := configRegex(meta, cfg, "ignoreStringsRegex", "$^")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			type literal struct {
				count int64
				first NodeID
			}
			var order []string
			literals := map[string]*literal{}
			for _, template := range ctx.Nodes(STRING_TEMPLATE) {
				// visitStringTemplateExpression does not call super: nested templates are skipped.
				if strictParentOfKinds(t, template, STRING_TEMPLATE) != none {
					continue
				}
				text := plainContent(t, template)
				if (ignoreAnnotation && strictParentOfKinds(t, template, ANNOTATION_ENTRY) != none) ||
					int64(UTF16Len(text)) < minLength || ignoreRegex.Matches(text) {
					continue
				}
				l, ok := literals[text]
				if !ok {
					l = &literal{first: template}
					literals[text] = l
					order = append(order, text)
				}
				l.count++
			}
			for _, text := range order {
				if l := literals[text]; l.count > allowedDuplications {
					ctx.Report(l.first, "Multiple occurrences of the same string literal within a single file detected. Prefer extracting the string literal into a property or constant.")
				}
			}
		}), nil
	})

	register("TooManyFunctions", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		perFile := cfg.Int("allowedFunctionsPerFile", 11)
		perClass := cfg.Int("allowedFunctionsPerClass", 11)
		perInterface := cfg.Int("allowedFunctionsPerInterface", 11)
		perObject := cfg.Int("allowedFunctionsPerObject", 11)
		perEnum := cfg.Int("allowedFunctionsPerEnum", 11)
		ignoreDeprecated := cfg.Bool("ignoreDeprecated", false)
		ignorePrivate := cfg.Bool("ignorePrivate", false)
		ignoreInternal := cfg.Bool("ignoreInternal", false)
		ignoreOverridden := cfg.Bool("ignoreOverridden", false)
		ignoreAnnotated := cfg.StringList("ignoreAnnotatedFunctions", nil)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			ignoredFn := func(f NodeID) bool {
				return (ignoreDeprecated && hasAnnotation(t, f, "Deprecated")) || (ignorePrivate && isPrivate(t, f)) ||
					(ignoreInternal && isInternal(t, f)) || (ignoreOverridden && isOverride(t, f)) || hasAnnotation(t, f, ignoreAnnotated...)
			}
			count := func(fs []NodeID) int64 {
				n := int64(0)
				for _, f := range fs {
					if !ignoredFn(f) {
						n++
					}
				}
				return n
			}
			if n := count(childrenOfKind(t, RootNode, FUN)); n > perFile {
				if p := atPackageOrFirstDecl(t); p != none {
					ctx.Report(p, fmt.Sprintf("File '%s' with '%d' functions detected. The maximum allowed functions per file is set to '%d'", path.Base(ctx.Path), n, perFile))
				}
			}
			// visitNamedFunction does not call super: classes inside functions are never visited.
			for _, kind := range []Kind{CLASS, ENUM_ENTRY, OBJECT_DECLARATION} {
				for _, class := range ctx.Nodes(kind) {
					if strictParentOfKinds(t, class, FUN) != none {
						continue
					}
					amount := int64(0)
					if b := classBody(t, class); b != none {
						amount = count(childrenOfKind(t, b, FUN))
					}
					n := nameOrNull(t, class)
					var msg string
					switch {
					case kind == OBJECT_DECLARATION:
						if amount > perObject {
							msg = fmt.Sprintf("Object '%s' with '%d' functions detected. The maximum allowed functions per object is set to '%d'", n, amount, perObject)
						}
					case isInterface(t, class):
						if amount > perInterface {
							msg = fmt.Sprintf("Interface '%s' with '%d' functions detected. The maximum allowed functions per interface is set to '%d'", n, amount, perInterface)
						}
					case isEnum(t, class):
						if amount > perEnum {
							msg = fmt.Sprintf("Enum class '%s' with '%d' functions detected. The maximum allowed functions per enum class is set to '%d'", n, amount, perEnum)
						}
					default:
						if amount > perClass {
							msg = fmt.Sprintf("Class '%s' with '%d' functions detected. The maximum allowed functions per class is set to '%d'", n, amount, perClass)
						}
					}
					if msg != "" {
						ctx.reportAtName(class, msg)
					}
				}
			}
		}), nil
	})
}

// hasSingleWhenExpression is hasSingleWhenExpression(function.bodyExpression).
func hasSingleWhenExpression(t *Tree, body NodeID) bool {
	if body == none {
		return false
	}
	switch t.Kind(body) {
	case BLOCK:
		s := blockStatements(t, body)
		if len(s) != 1 {
			return false
		}
		if t.Kind(s[0]) == WHEN {
			return true
		}
		r := none
		if t.Kind(s[0]) == RETURN {
			r = returnedExpression(t, s[0])
		}
		return r != none && t.Kind(r) == WHEN
	case WHEN:
		return true
	}
	return false
}

// isNotReferencingOuterClass: the label of `this@label` names none of the enclosing classes the
// expression may legitimately refer to.
func isNotReferencingOuterClass(t *Tree, expression NodeID, label string) bool {
	containing := strictParentOfKinds(t, expression, CLASS, ENUM_ENTRY)
	if containing == none {
		return false
	}
	// An inner class may only name itself from an extension function.
	allowed := !hasModifier(t, containing, INNER_KEYWORD)
	if !allowed {
		if f := strictParentOfKinds(t, expression, FUN); f != none && receiverTypeReference(t, f) != none {
			allowed = true
		}
	}
	if n, ok := name(t, containing); allowed && ok && n == label {
		return false
	}
	for c := strictParentOfKinds(t, containing, CLASS, ENUM_ENTRY); c != none; c = strictParentOfKinds(t, c, CLASS, ENUM_ENTRY) {
		if n, ok := name(t, c); ok && n == label {
			return false
		}
	}
	return true
}

var nestedBlockFunctions = []string{"run", "let", "apply", "with", "use", "forEach"}

// isTooDeep is FunctionDepthVisitor(allowedDepth).isTooDeep after visiting function.
func isTooDeep(t *Tree, function NodeID, allowed int64) bool {
	var ends []NodeID
	end := t.SubtreeEnd(function)
	for id := function; id < end; {
		for len(ends) > 0 && ends[len(ends)-1] <= id {
			ends = ends[:len(ends)-1]
		}
		inc := false
		switch t.Kind(id) {
		case IF:
			// `else if` must not count twice: ifs directly in a then/else/body do not increment.
			p := parent(t, id)
			inc = !(p != none && (t.Kind(p) == THEN || t.Kind(p) == ELSE || t.Kind(p) == BODY))
		case FOR, WHILE, DO_WHILE, WHEN, TRY:
			inc = true
		case CALL_EXPRESSION:
			// visitCallExpression only descends into calls of nesting functions.
			if !isUsedForNesting(t, id, nestedBlockFunctions) {
				id = t.SubtreeEnd(id)
				continue
			}
			inc = firstLambdaHasBody(t, id)
		}
		if inc {
			if int64(len(ends))+1 > allowed {
				return true
			}
			ends = append(ends, t.SubtreeEnd(id))
		}
		id++
	}
	return false
}

// plainContent is KtStringTemplateExpression.plainContent: the text between the quotes.
func plainContent(t *Tree, template NodeID) string {
	start := t.Start(template)
	if q := firstChild(t, template); q != none {
		start = t.End(q)
	}
	end := t.End(template)
	if last, ok := t.LastChild(template); ok && t.Kind(last) == CLOSING_QUOTE {
		end = t.Start(last)
	}
	if end < start {
		end = start
	}
	return string(t.Text()[start:end])
}
