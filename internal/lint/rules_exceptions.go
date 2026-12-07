package lint

// The detekt exceptions rule set (rules without type resolution): ports of
// crates/kestrel_lint/src/rules/detekt/exceptions, themselves ports of detekt-rules-exceptions
// (dev/detekt/rules/exceptions/*.kt, Copyright detekt contributors, Apache License 2.0).
// Modified: translated to Rust, then to Go.

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// catchParameter is KtCatchClause.catchParameter: the single parameter of the clause.
func catchParameter(t *Tree, catch NodeID) NodeID {
	list := child(t, catch, VALUE_PARAMETER_LIST)
	if list == none {
		return none
	}
	ps := childrenOfKind(t, list, VALUE_PARAMETER)
	if len(ps) != 1 {
		return none
	}
	return ps[0]
}

func catchBody(t *Tree, catch NodeID) NodeID        { return firstExpressionChild(t, catch) }
func thrownExpression(t *Tree, throw NodeID) NodeID { return firstExpressionChild(t, throw) }

// isAllowedExceptionName is detekt's KtCatchClause.isAllowedExceptionName(regex).
func isAllowedExceptionName(t *Tree, catch NodeID, r *JavaRegex) bool {
	p := catchParameter(t, catch)
	if p == none {
		return false
	}
	n, ok := name(t, p)
	return ok && r.Matches(n)
}

// optName is the name of id as (name, present); id may be none.
func optName(t *Tree, id NodeID) (string, bool) {
	if id == none {
		return "", false
	}
	return name(t, id)
}

const (
	exceptionRaisedDescription = "This method is not expected to throw exceptions. This can cause weird behavior."
	notImplementedDescription  = "The NotImplementedDeclaration should only be used when a method stub is necessary. " +
		"This defers the development of the functionality of this function. " +
		"Hence, the `NotImplementedDeclaration` should only serve as a temporary declaration. " +
		"Before releasing, this type of declaration should be removed."
	printStackTraceDescription       = "Do not print a stack trace. These debug statements should be removed or replaced with a logger."
	rethrowDescription               = "Do not rethrow a caught exception of the same type."
	swallowedDescription             = "The caught exception is swallowed. The original exception could be lost."
	throwingFromFinallyDescription   = "Do not throw an exception within a finally statement. This can discard exceptions and is confusing."
	throwingInMainDescription        = "The main method should not throw an exception."
	withoutMessageOrCauseDescription = "A call to the default constructor of an exception was detected. " +
		"Instead one of the constructor overloads should be called. " +
		"This allows to provide more meaningful exceptions."
	newInstanceOfSameDescription = "Avoid catch blocks that rethrow a caught exception wrapped inside a new instance of the same exception."
	tooGenericCaughtDescription  = "The caught exception is too generic. Prefer catching specific exceptions to the case that is currently handled."
)

func init() {
	register("ExceptionRaisedInUnexpectedLocation", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		methodNames := cfg.StringList("methodNames", []string{"equals", "finalize", "hashCode", "toString"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				n, ok := name(t, f)
				if !ok || !contains(methodNames, n) {
					continue
				}
				if b := bodyExpression(t, f); b != none && len(ctx.nodesIn(THROW, b)) > 0 {
					ctx.reportAtName(f, exceptionRaisedDescription)
				}
			}
		}), nil
	})

	simple("NotImplementedDeclaration", func(ctx *FileContext) {
		t := ctx.Tree
		for _, throw := range ctx.Nodes(THROW) {
			if e := thrownExpression(t, throw); e != none {
				if c := calleeExpressionIfAny(t, e); c != none && t.Str(c) == "NotImplementedError" {
					ctx.Report(throw, notImplementedDescription)
				}
			}
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if c := calleeExpression(t, call); c != none && t.Str(c) == "TODO" && len(valueArguments(t, call)) <= 1 {
				ctx.Report(call, notImplementedDescription)
			}
		}
	})

	simple("PrintStackTrace", func(ctx *FileContext) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			// getCallNameExpression()?.getReceiverExpression(): the receiver of the qualified
			// expression the call is the selector of.
			c := calleeExpression(t, call)
			isDumpStack := c != none && t.Kind(c) == REFERENCE_EXPRESSION && t.Str(c) == "dumpStack"
			if !isDumpStack {
				continue
			}
			if q := parent(t, call); q != none && (t.Kind(q) == DOT_QUALIFIED_EXPRESSION || t.Kind(q) == SAFE_ACCESS_EXPRESSION) {
				if r := receiverExpression(t, q); r != none && r != call && t.Str(r) == "Thread" {
					ctx.Report(call, printStackTraceDescription)
				}
			}
		}
		for _, catch := range ctx.Nodes(CATCH) {
			body := catchBody(t, catch)
			if body == none {
				continue
			}
			paramName, hasName := optName(t, catchParameter(t, catch))
			for _, reference := range ctx.nodesIn(REFERENCE_EXPRESSION, body) {
				// nextSibling?.nextSibling (siblings include tokens: `e` `.` `printStackTrace()`).
				printsStackTrace := false
				if s := nextSibling(t, reference); s != none {
					if m := nextSibling(t, s); m != none {
						printsStackTrace = t.Kind(m) == CALL_EXPRESSION && strings.HasPrefix(t.Str(m), "printStackTrace(")
					}
				}
				if hasName && t.Str(reference) == paramName && printsStackTrace {
					ctx.Report(reference, printStackTraceDescription)
				}
			}
		}
	})

	simple("RethrowCaughtException", func(ctx *FileContext) {
		t := ctx.Tree
		// The throw expression of a catch clause whose body starts with `throw <parameter>`.
		violating := func(catch NodeID) NodeID {
			exceptionName, hasName := optName(t, catchParameter(t, catch))
			body := catchBody(t, catch)
			if body == none {
				return none
			}
			// catchBody?.children?.firstOrNull(): PSI getChildren() skips tokens and comments.
			first := none
			for c := range children(t, body) {
				if !t.Kind(c).IsToken() {
					first = c
					break
				}
			}
			if first == none || t.Kind(first) != THROW {
				return none
			}
			e := thrownExpression(t, first)
			if (e != none) == hasName && (e == none || t.Str(e) == exceptionName) {
				return first
			}
			return none
		}
		var violations []NodeID
		for _, try := range ctx.Nodes(TRY) {
			violations = violations[:0]
			for _, c := range childrenOfKind(t, try, CATCH) {
				violations = append(violations, violating(c))
			}
			// takeLastWhile { it != null }: only the trailing run of violating clauses.
			for i := len(violations) - 1; i >= 0 && violations[i] != none; i-- {
				ctx.Report(violations[i], rethrowDescription)
			}
		}
	})

	register("SwallowedException", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		var ignored []string
		for _, e := range cfg.StringList("ignoredExceptionTypes", []string{"InterruptedException", "MalformedURLException", "NumberFormatException", "ParseException"}) {
			ignored = append(ignored, strings.TrimSuffix(strings.TrimPrefix(e, "*"), "*"))
		}
		allowed, err := configRegex(meta, cfg, "allowedExceptionNameRegex", "_|(ignore|expected).*")
		if err != nil {
			return nil, err
		}
		return &swallowedException{ignored: ignored, allowed: allowed}, nil
	})

	simple("ThrowingExceptionFromFinally", func(ctx *FileContext) {
		// Like detekt, a throw inside nested finally blocks is reported once per enclosing finally.
		for _, finally := range ctx.Nodes(FINALLY) {
			if block := child(ctx.Tree, finally, BLOCK); block != none {
				for _, throw := range ctx.nodesIn(THROW, block) {
					ctx.Report(throw, throwingFromFinallyDescription)
				}
			}
		}
	})

	simple("ThrowingExceptionInMain", func(ctx *FileContext) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			if isMainFunction(t, f) {
				if b := bodyExpression(t, f); b != none && len(ctx.nodesIn(THROW, b)) > 0 {
					ctx.reportAtName(f, throwingInMainDescription)
				}
			}
		}
	})

	register("ThrowingExceptionsWithoutMessageOrCause", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		exceptions := cfg.StringList("exceptions", []string{"ArrayIndexOutOfBoundsException", "Exception", "IllegalArgumentException",
			"IllegalMonitorStateException", "IllegalStateException", "IndexOutOfBoundsException", "NullPointerException",
			"RuntimeException", "Throwable"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, call := range ctx.Nodes(CALL_EXPRESSION) {
				if c := calleeExpression(t, call); c != none && contains(exceptions, t.Str(c)) && len(valueArguments(t, call)) == 0 {
					ctx.Report(call, withoutMessageOrCauseDescription)
				}
			}
		}), nil
	})

	simple("ThrowingNewInstanceOfSameException", func(ctx *FileContext) {
		t := ctx.Tree
		for _, catch := range ctx.Nodes(CATCH) {
			body := catchBody(t, catch)
			if body == none {
				continue
			}
			param := catchParameter(t, catch)
			paramName, hasName := optName(t, param)
			typeRef := none
			if param != none {
				typeRef = typeReference(t, param)
			}
			for _, throw := range ctx.nodesIn(THROW, body) {
				call := thrownExpression(t, throw)
				if call == none || t.Kind(call) != CALL_EXPRESSION {
					continue
				}
				c := calleeExpression(t, call)
				sameType := (c == none && typeRef == none) || (c != none && typeRef != none && t.Str(c) == t.Str(typeRef))
				args := valueArguments(t, call)
				if sameType && len(args) == 1 && hasName && t.Str(args[0]) == paramName {
					ctx.Report(throw, newInstanceOfSameDescription)
					break
				}
			}
		}
	})

	register("TooGenericExceptionCaught", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		names := cfg.StringList("exceptionNames", []string{"ArrayIndexOutOfBoundsException", "Error", "Exception",
			"IllegalMonitorStateException", "IndexOutOfBoundsException", "NullPointerException", "RuntimeException", "Throwable"})
		allowed, err := configRegex(meta, cfg, "allowedExceptionNameRegex", "_|(ignore|expected).*")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, catch := range ctx.Nodes(CATCH) {
				param := catchParameter(t, catch)
				if param == none {
					continue
				}
				tr := typeReference(t, param)
				if tr != none && contains(names, t.Str(tr)) && !isAllowedExceptionName(t, catch, allowed) {
					ctx.Report(param, tooGenericCaughtDescription)
				}
			}
		}), nil
	})

	register("TooGenericExceptionThrown", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		names := cfg.StringList("exceptionNames", []string{"Error", "Exception", "RuntimeException", "Throwable"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, throw := range ctx.Nodes(THROW) {
				e := thrownExpression(t, throw)
				if e == none {
					continue
				}
				if r := referenceExpression(t, e); r != none && contains(names, t.Str(r)) {
					ctx.Report(throw, t.Str(r)+" is a too generic Exception. Prefer throwing specific exceptions that indicate a specific error case.")
				}
			}
		}), nil
	})
}

// referenceExpression is psiUtil KtElement.referenceExpression(): the callee of a call, or the
// expression itself, if it is a KtReferenceExpression.
func referenceExpression(t *Tree, expr NodeID) NodeID {
	e := expr
	if t.Kind(expr) == CALL_EXPRESSION {
		if e = calleeExpression(t, expr); e == none {
			return none
		}
	}
	switch t.Kind(e) {
	case REFERENCE_EXPRESSION, OPERATION_REFERENCE, LABEL, ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION, CALL_EXPRESSION,
		ARRAY_ACCESS_EXPRESSION, COLLECTION_LITERAL_EXPRESSION:
		return e
	}
	return none
}

type swallowedException struct {
	ignored []string
	allowed *JavaRegex
}

func (r *swallowedException) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, catch := range ctx.Nodes(CATCH) {
		param := catchParameter(t, catch)
		if param == none {
			continue
		}
		if tr := typeReference(t, param); tr != none {
			et := strings.ToLower(t.Str(tr))
			ignored := false
			for _, i := range r.ignored {
				// Kotlin String.contains(other, ignoreCase = true).
				if strings.Contains(et, strings.ToLower(i)) {
					ignored = true
					break
				}
			}
			if ignored {
				continue
			}
		}
		body := catchBody(t, catch)
		paramName, hasName := name(t, param)
		if (r.unused(ctx, body, paramName, hasName) || r.swallowed(ctx, body, paramName, hasName)) && !isAllowedExceptionName(t, catch, r.allowed) {
			ctx.Report(param, swallowedDescription)
		}
	}
}

func (r *swallowedException) unused(ctx *FileContext, body NodeID, paramName string, hasName bool) bool {
	if body == none {
		return true
	}
	for _, ref := range ctx.nodesIn(REFERENCE_EXPRESSION, body) {
		text := ctx.Tree.Str(ref)
		if contains(r.ignored, text) || (hasName && text == paramName) {
			return false
		}
	}
	return true
}

// swallowed: a throw in the catch body references the exception only through qualified
// expressions like `e.message` (directly or via a local variable), losing the exception.
func (r *swallowedException) swallowed(ctx *FileContext, body NodeID, paramName string, hasName bool) bool {
	t := ctx.Tree
	if body == none {
		return false
	}
	for _, throw := range ctx.nodesIn(THROW, body) {
		thrown := thrownExpression(t, throw)
		if thrown == none {
			continue
		}
		any, all := false, true
		for _, reference := range ctx.nodesIn(REFERENCE_EXPRESSION, thrown) {
			text := t.Str(reference)
			found := none
			if hasName && text == paramName {
				// getQualifiedExpressionForReceiverOrThis()
				found = reference
				if p := parent(t, reference); p != none && (t.Kind(p) == DOT_QUALIFIED_EXPRESSION || t.Kind(p) == SAFE_ACCESS_EXPRESSION) && receiverExpression(t, p) == reference {
					found = p
				}
			} else {
				found = findReferenceInVariable(ctx, reference, paramName, hasName, text, body)
			}
			if found == none {
				continue
			}
			any = true
			p := parent(t, found)
			if !(t.Kind(found) == DOT_QUALIFIED_EXPRESSION && (p == none || t.Kind(p) != THROW)) {
				all = false
			}
		}
		if any && all {
			return true
		}
	}
	return false
}

// findReferenceInVariable is the initializer of the first local property named variableName in
// the blocks enclosing reference (innermost first, up to the catch body), if it is
// `<referenceName>` or a qualified expression with receiver `<referenceName>`.
func findReferenceInVariable(ctx *FileContext, reference NodeID, referenceName string, hasName bool, variableName string, catchBody NodeID) NodeID {
	t := ctx.Tree
	block := strictParentOfKinds(t, reference, BLOCK)
	for block != none {
		found := none
		for _, p := range ctx.nodesIn(PROPERTY, block) {
			if n, ok := name(t, p); ok && n == variableName {
				if init := initializer(t, p); init != none && hasName {
					if t.Kind(init) == DOT_QUALIFIED_EXPRESSION {
						if rcv := receiverExpression(t, init); rcv != none && t.Str(rcv) == referenceName {
							found = init
						}
					} else if t.Str(init) == referenceName {
						found = init
					}
				}
				break
			}
		}
		if found != none || block == catchBody {
			return found
		}
		block = strictParentOfKinds(t, block, BLOCK)
	}
	return none
}
