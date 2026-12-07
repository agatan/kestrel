package lint

// The detekt performance rules without type resolution and coroutines' GlobalCoroutineUsage:
// ports of crates/kestrel_lint/src/rules/detekt/{performance,coroutines}, themselves ports of
// detekt-rules-performance and detekt-rules-coroutines (Copyright detekt contributors, Apache
// License 2.0). Modified: translated to Rust, then to Go.

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// qualifiedReceiverOfSelector is KtSimpleNameExpression.getReceiverExpression() of a callee: the
// receiver of the qualified expression whose selector is call.
func qualifiedReceiverOfSelector(t *Tree, call NodeID) NodeID {
	q := parent(t, call)
	if q == none || (t.Kind(q) != DOT_QUALIFIED_EXPRESSION && t.Kind(q) != SAFE_ACCESS_EXPRESSION) {
		return none
	}
	if r := receiverExpression(t, q); r != call {
		return r
	}
	return none
}

func isRangeOperator(t *Tree, expr NodeID) bool {
	op := none
	switch t.Kind(expr) {
	case BINARY_EXPRESSION:
		op = operationReference(t, expr)
	case DOT_QUALIFIED_EXPRESSION:
		if s := selectorExpression(t, expr); s != none && t.Kind(s) == CALL_EXPRESSION {
			op = calleeExpression(t, s)
		}
	}
	if op == none {
		return false
	}
	switch t.Str(op) {
	case "..", "rangeTo", "downTo", "until", "..<":
		return true
	}
	return false
}

func isRangeOperatorsChainCall(t *Tree, expr NodeID) bool {
	for {
		if isRangeOperator(t, expr) {
			return true
		}
		next := none
		switch t.Kind(expr) {
		case BINARY_EXPRESSION:
			next = binaryLeft(t, expr)
		case DOT_QUALIFIED_EXPRESSION:
			next = receiverExpression(t, expr)
		}
		if next == none {
			return false
		}
		expr = deparenthesize(t, next)
	}
}

// arrayDefaultPatterns is arrayTypeDefaultPatterns: lambda results equal to the default value.
var arrayDefaultPatterns = map[string][]string{
	"IntArray":     {"0", "0.toInt()"},
	"UIntArray":    {"0u", "0.toUInt()"},
	"FloatArray":   {"0F", "0.0F", "0f", "0.0f", "0.toFloat()"},
	"LongArray":    {"0L", "0l", "0.toLong()"},
	"ULongArray":   {"0uL", "0.toULong()"},
	"ShortArray":   {"0.toShort()", "0"},
	"UShortArray":  {"0.toUShort()", "0"},
	"BooleanArray": {"false"},
	"ByteArray":    {"0.toByte()", "0"},
	"UByteArray":   {"0.toUByte()", "0u"},
	"DoubleArray":  {"0.0", "0.toDouble()"},
	"CharArray":    {`'\u0000'`, "'\x00'", "0.toChar()"},
}

func init() {
	simple("ForEachOnRange", func(ctx *FileContext) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			c := calleeExpression(t, call)
			if c == none || t.Kind(c) != REFERENCE_EXPRESSION || t.Str(c) != "forEach" {
				continue
			}
			receiver := qualifiedReceiverOfSelector(t, call)
			if receiver == none {
				continue
			}
			if e := deparenthesize(t, receiver); isRangeOperatorsChainCall(t, e) {
				ctx.Report(e, "Using the forEach method on ranges has a heavy performance cost. Prefer using simple for loops.")
			}
		}
	})

	simple("UnnecessaryInitOnArray", func(ctx *FileContext) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none || t.Kind(callee) != REFERENCE_EXPRESSION {
				continue
			}
			patterns, ok := arrayDefaultPatterns[unquote(t.Str(callee))]
			if !ok {
				continue
			}
			lambda := none
			for _, a := range valueArguments(t, call) {
				if e := argumentExpression(t, a); e != none && t.Kind(e) == LAMBDA_EXPRESSION {
					lambda = e
					break
				}
			}
			if lambda == none {
				continue
			}
			body := bodyExpression(t, lambda)
			if body == none {
				continue
			}
			statements := blockStatements(t, body)
			// More than one statement is considered to have side effects.
			if len(statements) > 1 {
				continue
			}
			returned := body
			if len(statements) == 1 {
				returned = statements[0]
			}
			if contains(patterns, strings.TrimSpace(t.Str(returned))) {
				ctx.Report(call, "Unnecessary lambda builder returning default value. Use constructor without lambda.")
			}
		}
	})

	simple("UnnecessaryTemporaryInstantiation", func(ctx *FileContext) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			// visitCallExpression does not call super: calls nested in another call are never visited.
			if strictParentOfKinds(t, call, CALL_EXPRESSION) != none {
				continue
			}
			c := calleeExpression(t, call)
			if c == none {
				continue
			}
			switch t.Str(c) {
			case "Boolean", "Byte", "Short", "Integer", "Long", "Float", "Double":
			default:
				continue
			}
			// nextSibling?.nextSibling?.text == "toString()" (raw siblings: `.` then the selector).
			if s := nextSibling(t, call); s != none {
				if s2 := nextSibling(t, s); s2 != none && t.Str(s2) == "toString()" {
					ctx.Report(call, "Avoid temporary objects when converting primitive types to `String`.")
				}
			}
		}
	})

	simple("UnnecessaryTypeCasting", func(ctx *FileContext) {
		t := ctx.Tree
		isNull := func(e NodeID) bool { return e != none && t.Str(e) == "null" }
		for _, cast := range ctx.Nodes(BINARY_WITH_TYPE) {
			if operationToken(t, cast) != AS_SAFE {
				continue
			}
			// `x as? T != null` / `null != x as? T`.
			p := parent(t, cast)
			if p == none || t.Kind(p) != BINARY_EXPRESSION || operationToken(t, p) != EXCLEQ {
				continue
			}
			if !isNull(binaryRight(t, p)) && !isNull(binaryLeft(t, p)) {
				continue
			}
			if op := operationReference(t, cast); op != none {
				ctx.Report(op, "Unnecessary type casting, which can cause perf issues. Use type checking instead.")
			}
		}
	})

	simple("UnnecessaryPartOfBinaryExpression", func(ctx *FileContext) {
		t := ctx.Tree
		var stack, operands []NodeID
		seen := map[string]bool{}
		for _, bin := range ctx.Nodes(BINARY_EXPRESSION) {
			operator := operationToken(t, bin)
			if operator != OROR && operator != ANDAND {
				continue
			}
			// Only the outermost expression of a chain of the same operator is checked.
			if p := parent(t, bin); p != none && t.Kind(p) == BINARY_EXPRESSION && operationToken(t, p) == operator {
				continue
			}
			operands, stack = operands[:0], append(stack[:0], bin)
			for len(stack) > 0 {
				e := stack[len(stack)-1]
				stack = stack[:len(stack)-1]
				if t.Kind(e) == BINARY_EXPRESSION && operationToken(t, e) == operator {
					if l := binaryLeft(t, e); l != none {
						stack = append(stack, l)
					}
					if r := binaryRight(t, e); r != none {
						stack = append(stack, r)
					}
				} else {
					operands = append(operands, e)
				}
			}
			clear(seen)
			duplicate := false
			for _, e := range operands {
				// Operand texts without whitespace (Java `\s`).
				text := strings.Map(func(r rune) rune {
					switch r {
					case ' ', '\t', '\n', '\v', '\f', '\r':
						return -1
					}
					return r
				}, t.Str(e))
				if seen[text] {
					duplicate = true
					break
				}
				seen[text] = true
			}
			if duplicate {
				ctx.Report(bin, "Detects unnecessary checks in binary expressions.")
			}
		}
	})

	simple("GlobalCoroutineUsage", func(ctx *FileContext) {
		t := ctx.Tree
		for _, q := range ctx.Nodes(DOT_QUALIFIED_EXPRESSION) {
			r := receiverExpression(t, q)
			if r == none || t.Str(r) != "GlobalScope" {
				continue
			}
			if c := calleeExpressionIfAny(t, q); c != none && (t.Str(c) == "launch" || t.Str(c) == "async") {
				ctx.Report(q, "This use of GlobalScope should be replaced by `CoroutineScope` or `coroutineScope`.")
			}
		}
	})
}
