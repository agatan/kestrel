package lint

// The detekt potential-bugs rules without type resolution: ports of
// crates/kestrel_lint/src/rules/detekt/potential_bugs, themselves ports of
// detekt-rules-potential-bugs (Copyright detekt contributors, Apache License 2.0). Modified:
// translated to Rust, then to Go.

import (
	"strconv"

	. "github.com/agatan/kestrel/internal/syntax"
)

// classOrObjectKinds are the KtClassOrObject kinds (KtEnumEntry is a KtClass).
var classOrObjectKinds = []Kind{CLASS, OBJECT_DECLARATION, ENUM_ENTRY}

func isClassOrObject(k Kind) bool { return k == CLASS || k == OBJECT_DECLARATION || k == ENUM_ENTRY }

var constantKinds = NewKindSet(NULL, BOOLEAN_CONSTANT, FLOAT_CONSTANT, CHARACTER_CONSTANT, INTEGER_CONSTANT)

// superNames is psiUtil KtClassOrObject.getSuperNames(): referenced names of user-typed supertypes.
func superNames(t *Tree, class NodeID) []string {
	var out []string
	for _, e := range superTypeListEntries(t, class) {
		tr := superTypeEntryTypeReference(t, e)
		if tr == none {
			continue
		}
		if te := typeElement(t, tr); te != none && t.Kind(te) == USER_TYPE {
			if n, ok := userTypeReferencedName(t, te); ok {
				out = append(out, n)
			}
		}
	}
	return out
}

// findFunctionByName is psiUtil KtClassOrObject.findFunctionByName(name).
func findFunctionByName(t *Tree, class NodeID, fname string) NodeID {
	for _, d := range bodyDeclarations(t, class) {
		if n, ok := name(t, d); t.Kind(d) == FUN && ok && n == fname {
			return d
		}
	}
	return none
}

func isIncrementOrDecrement(t *Tree, e NodeID) bool {
	if t.Kind(e) != POSTFIX_EXPRESSION {
		return false
	}
	op := operationToken(t, e)
	return op == PLUSPLUS || op == MINUSMINUS
}

func init() {
	simple("EqualsAlwaysReturnsTrueOrFalse", func(ctx *FileContext) {
		t := ctx.Tree
		returnsBooleanConstant := func(function NodeID) bool {
			body := bodyExpression(t, function)
			if body == none {
				return false
			}
			if constantKinds.Contains(t.Kind(body)) {
				return t.Kind(body) == BOOLEAN_CONSTANT
			}
			// isSingleReturnWithBooleanConstant
			all := ctx.nodesIn(RETURN, body)
			inBlock := func(r NodeID) bool {
				p := parent(t, r)
				return p != none && (p == body || (t.Kind(p) == ANNOTATED_EXPRESSION && parent(t, p) == body))
			}
			inBlockCount, first := 0, none
			for _, r := range all {
				if inBlock(r) {
					inBlockCount++
					if first == none {
						first = r
					}
				}
			}
			if first == none {
				return false
			}
			lastValid := returnedExpression(t, first)
			if lastValid == none || t.Kind(lastValid) != BOOLEAN_CONSTANT {
				return false
			}
			if len(all) == inBlockCount {
				return true
			}
			for _, r := range all {
				e := returnedExpression(t, r)
				if e == none || t.Str(e) != t.Str(lastValid) {
					return false
				}
			}
			return true
		}
		for _, f := range ctx.Nodes(FUN) {
			if isEqualsFunction(t, f) && returnsBooleanConstant(f) {
				ctx.reportAtName(f, "This equals function always returns the same result regardless of the input parameters.")
			}
		}
	})

	simple("EqualsWithHashCodeExist", func(ctx *FileContext) {
		t := ctx.Tree
		// detekt's visitor descends neither into named functions nor into data classes; every
		// other equals/hashCode function marks the innermost enclosing class or object.
		type owner struct {
			id             NodeID
			equals, hashes bool
		}
		var owners []owner
		for _, f := range ctx.Nodes(FUN) {
			isEq, isHash := isEqualsFunction(t, f), isHashCodeFunction(t, f)
			if !(isEq || isHash) || isTopLevel(t, f) {
				continue
			}
			o, visited := none, true
			for a := range ancestors(t, f) {
				k := t.Kind(a)
				if k == FUN || (k == CLASS && isData(t, a)) {
					visited = false
					break
				}
				if o == none && isClassOrObject(k) {
					o = a
				}
			}
			if !visited || o == none {
				continue
			}
			found := false
			for i := range owners {
				if owners[i].id == o {
					owners[i].equals = owners[i].equals || isEq
					owners[i].hashes = owners[i].hashes || isHash
					found = true
				}
			}
			if !found {
				owners = append(owners, owner{o, isEq, isHash})
			}
		}
		for _, o := range owners {
			if o.equals != o.hashes {
				ctx.reportAtName(o.id, "A class should always override hashCode when overriding equals and the other way around.")
			}
		}
	})

	simple("ExplicitGarbageCollectionCall", func(ctx *FileContext) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			c := calleeExpression(t, call)
			if c == none || t.Kind(c) != REFERENCE_EXPRESSION || (t.Str(c) != "gc" && t.Str(c) != "runFinalization") {
				continue
			}
			r := qualifiedReceiverOfSelector(t, call)
			if r == none {
				continue
			}
			if text := t.Str(r); text == "System" || text == "Runtime.getRuntime()" {
				ctx.Report(call, "An explicit call to the Garbage Collector as in "+text+" should not be made.")
			}
		}
	})

	simple("InvalidRange", func(ctx *FileContext) {
		t := ctx.Tree
		intConstant := func(e NodeID) (int64, bool) {
			if e == none || !constantKinds.Contains(t.Kind(e)) {
				return 0, false
			}
			i, err := strconv.ParseInt(t.Str(e), 10, 32)
			return i, err == nil
		}
		for _, bin := range ctx.Nodes(BINARY_EXPRESSION) {
			lower, ok1 := intConstant(binaryLeft(t, bin))
			upper, ok2 := intConstant(binaryRight(t, bin))
			op := operationReference(t, bin)
			if !ok1 || !ok2 || op == none {
				continue
			}
			invalid := false
			switch t.Str(op) {
			case "..":
				invalid = lower > upper
			case "downTo":
				invalid = lower < upper
			case "until", "..<":
				invalid = lower >= upper
			}
			if invalid {
				ctx.Report(bin, "This loop will never be executed due to its expression.")
			}
		}
	})

	simple("IteratorHasNextCallsNextMethod", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range classOrObjectKinds {
			for _, class := range ctx.Nodes(kind) {
				if !contains(superNames(t, class), "Iterator") {
					continue
				}
				hasNext := findFunctionByName(t, class, "hasNext")
				if hasNext == none {
					continue
				}
				for _, c := range ctx.nodesIn(CALL_EXPRESSION, hasNext) {
					if callee := calleeExpression(t, c); callee != none && t.Str(callee) == "next" {
						ctx.reportAtName(class, "Calling hasNext() on an Iterator should have no side-effects. Calling next() is a side effect.")
						break
					}
				}
			}
		}
	})

	simple("IteratorNotThrowingNoSuchElementException", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range classOrObjectKinds {
			for _, class := range ctx.Nodes(kind) {
				if !contains(superNames(t, class), "Iterator") {
					continue
				}
				next := findFunctionByName(t, class, "next")
				if next == none {
					continue
				}
				throws := false
				for _, throw := range ctx.nodesIn(THROW, next) {
					if e := firstExpressionChild(t, throw); e != none && t.Kind(e) == CALL_EXPRESSION {
						if c := calleeExpression(t, e); c != none && t.Str(c) == "NoSuchElementException" {
							throws = true
							break
						}
					}
				}
				if !throws {
					ctx.reportAtName(class, "This implementation of Iterator does not correctly implement the next() method as "+
						"it doesn't throw a NoSuchElementException when no elements remain in the Iterator.")
				}
			}
		}
	})

	register("LateinitUsage", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignore, err := configRegex(meta, cfg, "ignoreOnClassesPattern", "")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, property := range ctx.Nodes(PROPERTY) {
				if !hasModifier(t, property, LATEINIT_KEYWORD) {
					continue
				}
				// containingClass(): the closest enclosing KtClass (not objects).
				if c := strictParentOfKinds(t, property, CLASS, ENUM_ENTRY); c != none {
					if n, ok := name(t, c); ok && ignore.Matches(n) {
						continue
					}
				}
				ctx.Report(property, "Usages of lateinit should be avoided.")
			}
		}), nil
	})

	simple("MissingPackageDeclaration", func(ctx *FileContext) {
		t := ctx.Tree
		// packageDirective?.text.isNullOrBlank()
		if pd := child(t, RootNode, PACKAGE_DIRECTIVE); pd == none || isBlank(t.Str(pd)) {
			ctx.Report(RootNode, "The file does not contain a package declaration.")
		}
	})

	simple("UnconditionalJumpStatementInLoop", func(ctx *FileContext) {
		t := ctx.Tree
		for _, kind := range []Kind{FOR, WHILE, DO_WHILE} {
			for _, loop := range ctx.Nodes(kind) {
				label, hasLabel := "", false
				if p := parent(t, loop); p != none && t.Kind(p) == LABELED_EXPRESSION {
					label, hasLabel = targetLabel(t, p)
				}
				if hasJumpStatements(t, loop, label, hasLabel) {
					ctx.Report(loop, "This loop contains an unconditional jump expression which essentially renders it useless as it will "+
						"exit the loop during the first iteration.")
				}
			}
		}
	})

	simple("UselessPostfixExpression", uselessPostfixExpression)

	simple("WrongEqualsTypeParameter", func(ctx *FileContext) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			if nameOf(t, f) != "equals" || isTopLevel(t, f) || len(valueParameters(t, f)) != 1 || hasCorrectEqualsParameter(t, f) {
				continue
			}
			// detekt's visitor descends neither into interfaces nor into named functions.
			visited := true
			for a := range ancestors(t, f) {
				if t.Kind(a) == FUN || (t.Kind(a) == CLASS && isInterface(t, a)) {
					visited = false
					break
				}
			}
			if visited {
				ctx.reportAtName(f, "equals() methods should only take one parameter of type Any?.")
			}
		}
	})
}

// isBlank is Kotlin's isBlank (whitespace by Character.isWhitespace).
func isBlank(s string) bool {
	for _, r := range s {
		if !isKotlinWhitespace(r) {
			return false
		}
	}
	return true
}

// isKotlinWhitespace is Char.isWhitespace(): Character.isWhitespace or a space separator.
func isKotlinWhitespace(r rune) bool {
	switch r {
	case ' ', '\t', '\n', '\v', '\f', '\r', 0x1c, 0x1d, 0x1e, 0x1f, 0x85, 0xa0, 0x1680, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000:
		return true
	}
	return r >= 0x2000 && r <= 0x200a
}

// isJumpStatement: a break, a continue, or a return that is neither `return x ?: break|continue`
// nor preceded by a sibling containing a jump statement.
func isJumpStatement(t *Tree, e NodeID) bool {
	switch t.Kind(e) {
	case BREAK, CONTINUE:
		return true
	case RETURN:
		return !isFollowedByElvisJump(t, e) && !isAfterConditionalJumpStatement(t, e)
	}
	return false
}

func isFollowedByElvisJump(t *Tree, ret NodeID) bool {
	r := returnedExpression(t, ret)
	if r == none || t.Kind(r) != BINARY_EXPRESSION || operationToken(t, r) != ELVIS {
		return false
	}
	right := binaryRight(t, r)
	return right != none && (t.Kind(right) == BREAK || t.Kind(right) == CONTINUE)
}

func isAfterConditionalJumpStatement(t *Tree, e NodeID) bool {
	for s := prevSibling(t, e); s != none; s = prevSibling(t, s) {
		if isJumpStatement(t, s) {
			return true
		}
		for d, end := s+1, t.SubtreeEnd(s); d < end; d++ {
			if isJumpStatement(t, d) {
				return true
			}
		}
	}
	return false
}

func hasJumpStatements(t *Tree, loop NodeID, label string, hasLabel bool) bool {
	body := loopBody(t, loop)
	if body == none {
		return false
	}
	if t.Kind(body) != BLOCK {
		return isJumpStatement(t, body)
	}
	// body.children: PSI getChildren() skips tokens and comments.
	for c := range children(t, body) {
		if t.Kind(c).IsToken() {
			continue
		}
		if hasLabel {
			// The first continue (preorder, c included) must not target this loop.
			for d, end := c, t.SubtreeEnd(c); d < end; d++ {
				if t.Kind(d) == CONTINUE {
					if l, ok := targetLabel(t, d); ok && l == label {
						return false
					}
					break
				}
			}
		}
		if isJumpStatement(t, c) {
			return true
		}
	}
	return false
}

// uselessPostfixExpression replays detekt's visit in preorder: the visitor does not descend into
// return and binary expressions, and its `properties` (of the last visited class) are replaced
// on every visited class and never restored.
func uselessPostfixExpression(ctx *FileContext) {
	t := ctx.Tree
	var events []NodeID
	for _, k := range []Kind{CLASS, ENUM_ENTRY, RETURN, BINARY_EXPRESSION} {
		events = append(events, ctx.Nodes(k)...)
	}
	sortNodes(events)
	var properties []string
	skipUntil := NodeID(0)
	report := func(p NodeID) {
		ctx.Report(p, "The result of the postfix expression: "+t.Str(p)+" will not be used and is therefore useless.")
	}
	for _, e := range events {
		if e < skipUntil {
			continue
		}
		switch t.Kind(e) {
		case CLASS, ENUM_ENTRY:
			properties = properties[:0]
			for _, d := range bodyDeclarations(t, e) {
				if t.Kind(d) == PROPERTY {
					if n, ok := name(t, d); ok {
						properties = append(properties, n)
					}
				}
			}
			for _, p := range valueParameters(t, e) {
				if hasValOrVar(t, p) {
					if n, ok := name(t, p); ok {
						properties = append(properties, n)
					}
				}
			}
		case RETURN:
			skipUntil = t.SubtreeEnd(e)
			returned := returnedExpression(t, e)
			if returned == none {
				continue
			}
			shouldBeReported := func(postfix NodeID) bool {
				receiver, hasReceiver := "", false
				if b := unaryBase(t, postfix); b != none {
					receiver, hasReceiver = t.Str(b), true
				}
				if f := parentOrSelfOfKinds(t, postfix, FUN); f != none {
					for _, p := range ctx.nodesIn(PROPERTY, f) {
						n, ok := name(t, p)
						if ok == hasReceiver && n == receiver {
							return true
						}
					}
					return false
				}
				return !hasReceiver || !contains(properties, receiver)
			}
			if isIncrementOrDecrement(t, returned) && shouldBeReported(returned) {
				report(returned)
			}
			for c := range children(t, returned) {
				if isIncrementOrDecrement(t, c) && shouldBeReported(c) {
					report(c)
				}
			}
		default:
			skipUntil = t.SubtreeEnd(e)
			l := binaryLeft(t, e)
			right := binaryRight(t, e)
			if right == none {
				continue
			}
			// leftIdentifierText == postfixExpression.firstChild?.text
			check := func(p NodeID) bool {
				fc := firstChild(t, p)
				return l != none && fc != none && t.Str(fc) == t.Str(l)
			}
			if isIncrementOrDecrement(t, right) && check(right) {
				report(right)
			}
			for c := range children(t, right) {
				if isIncrementOrDecrement(t, c) && check(c) {
					report(c)
				}
			}
		}
	}
}
