package lint

// detekt rules requiring type resolution, part 1 (ports of the Rust rules, see typed_util.go
// for the license).

import (
	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// firstArgumentExpression is the expression of the first value argument of a call.
func firstArgumentExpression(t *Tree, call NodeID) NodeID {
	args := valueArguments(t, call)
	if len(args) == 0 {
		return none
	}
	return argumentExpression(t, args[0])
}

func init() {
	typedSimple("SuspendFunInFinallySection", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		const desc = "Suspend functions should not be called from a 'finally' section without using 'NonCancellable' context as they won't execute if parent coroutine scope is cancelled."
		for _, finally := range ctx.Nodes(FINALLY) {
			for call := range descendantsOfKind(t, finally, CALL_EXPRESSION) {
				c, ok := s.Call(call)
				if !ok || !c.Symbol().Info().Modifiers.IsSuspend {
					continue
				}
				context := none
				for n, ok := call, true; ok && n != finally; n, ok = t.ParentOK(n) {
					if t.Kind(n) != CALL_EXPRESSION {
						continue
					}
					if x, ok := s.Call(n); ok && x.FqName() == "kotlinx.coroutines.withContext" {
						context = n
						break
					}
				}
				protected := false
				if context != none {
					if a := firstArgumentExpression(t, context); a != none {
						if ty, ok := s.ExpressionType(a); ok && ty.IsClass("kotlinx.coroutines.NonCancellable") {
							protected = true
						}
					}
				}
				if !protected {
					target := calleeExpression(t, call)
					if target == none {
						target = call
					}
					ctx.Report(target, desc)
				}
			}
		}
	})

	nonNullCheckCall := func(id, fq, desc string) {
		typedSimple(id, func(ctx *FileContext, s sem.Semantic) {
			t := ctx.Tree
			for _, call := range ctx.Nodes(CALL_EXPRESSION) {
				e := firstArgumentExpression(t, call)
				if e != none && isNonNullCheck(t, e) && isCalling(s, call, fq) {
					ctx.Report(call, desc)
				}
			}
		})
	}
	nonNullCheckCall("UseCheckNotNull", "kotlin.check", "Use checkNotNull() instead of check() for checking not-null.")
	nonNullCheckCall("UseRequireNotNull", "kotlin.require", "Use requireNotNull() instead of require() for checking not-null.")

	typedSimple("SuspendFunWithCoroutineScopeReceiver", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			suspend := modifier(t, f, SUSPEND_KEYWORD)
			if suspend == none {
				continue
			}
			r := receiverTypeReference(t, f)
			if r == none {
				continue
			}
			if ty, ok := s.TypeReference(r); ok && ty.IsSubtypeOf("kotlinx.coroutines.CoroutineScope") {
				ctx.ReportRange(f, t.Start(suspend), t.End(suspend), "`suspend` function uses CoroutineScope as receiver.")
			}
		}
	})

	typedSimple("ExitOutsideMain", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if f := strictParentOfKinds(t, call, FUN); f != none && isMainFunction(t, f) {
				continue
			}
			if isCalling(s, call, "kotlin.system.exitProcess", "java.lang.System.exit", "java.lang.Runtime.exit", "java.lang.Runtime.halt") {
				ctx.Report(call, "Do not directly exit the process outside the `main` function. Throw an exception instead.")
			}
		}
	})

	typedSimple("ErrorUsageWithThrowable", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if !isCalling(s, call, "kotlin.error") {
				continue
			}
			a := firstArgumentExpression(t, call)
			if a == none {
				continue
			}
			if ty, ok := s.ExpressionType(a); ok && (ty.IsSubtypeOf("kotlin.Throwable") || ty.IsSubtypeOf("java.lang.Throwable")) {
				ctx.Report(a, "Passing `Throwable` in `error` method is ambiguous. Use `error(throwable.message ?: \"No error message provided\")` instead.")
			}
		}
	})

	typedSimple("ObjectExtendsThrowable", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, o := range ctx.Nodes(OBJECT_DECLARATION) {
			if parentKind(t, o) == OBJECT_LITERAL {
				continue
			}
			d, ok := s.Declaration(o)
			if !ok {
				continue
			}
			throwable := false
			for _, ty := range d.Supertypes() {
				throwable = throwable || ty.IsSubtypeOf("kotlin.Throwable")
			}
			if throwable {
				n, ok := name(t, o)
				if !ok {
					n = "<no name provided>"
				}
				ctx.Report(o, n+" should be a class instead of an object because it is a subtype of Throwable.")
			}
		}
	})

	typedSimple("UnsafeCast", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, e := range ctx.Nodes(BINARY_WITH_TYPE) {
			if op := operationToken(t, e); op != AS_KEYWORD && op != AS_SAFE {
				continue
			}
			for _, d := range s.DiagnosticsOn(e) {
				if d.Factory != "CAST_NEVER_SUCCEEDS" {
					continue
				}
				left, right := "", ""
				if l := binaryLeft(t, e); l != none {
					left = t.Str(l)
				}
				if r := child(t, e, TYPE_REFERENCE); r != none {
					right = t.Str(r)
				}
				ctx.Report(e, left+" cast to "+right+" cannot succeed.")
				break
			}
		}
	})

	typedSimple("UseCheckOrError", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, throw := range ctx.Nodes(THROW) {
			if p, ok := t.ParentOK(throw); ok && t.Kind(p) == BLOCK && len(blockStatements(t, p)) == 1 && parentKind(t, p) == FUNCTION_LITERAL {
				continue
			}
			if isExceptionOfType(t, throw, "IllegalStateException") && isEmptyOrSingleStringArgument(t, s, throwArguments(t, throw)) {
				ctx.Report(throw, "Use check() or error() instead of throwing an IllegalStateException.")
			}
		}
	})

	typedSimple("UnnecessaryNotNullCheck", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none {
				continue
			}
			a := firstArgumentExpression(t, call)
			if a == none || !isCalling(s, call, "kotlin.requireNotNull", "kotlin.checkNotNull") {
				continue
			}
			if ty, ok := s.ExpressionType(call); ok && ty.CanBeNull() {
				continue
			}
			if ty, ok := s.ExpressionType(a); ok && ty.CanBeNull() {
				continue
			}
			ctx.Report(call, "Using `"+t.Str(callee)+"` on non-null `"+t.Str(a)+"` is unnecessary")
		}
	})

	typedSimple("UseRequire", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, throw := range ctx.Nodes(THROW) {
			if !isExceptionOfType(t, throw, "IllegalArgumentException") {
				continue
			}
			if p, ok := t.ParentOK(throw); ok && t.Kind(p) == BLOCK && len(blockStatements(t, p)) > 1 {
				continue
			}
			if isEnclosedByConditionalStatement(t, throw) && isEmptyOrSingleStringArgument(t, s, throwArguments(t, throw)) {
				ctx.Report(throw, "Use require() instead of throwing an IllegalArgumentException.")
			}
		}
	})

	typedSimple("SuspendFunWithFlowReturnType", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			// visitNamedFunction does not call super: functions nested in functions are not visited.
			if _, ok := t.AncestorOfKind(f, FUN); ok {
				continue
			}
			suspend := modifier(t, f, SUSPEND_KEYWORD)
			if suspend == none {
				continue
			}
			d, ok := s.Declaration(f)
			if !ok {
				continue
			}
			if ty, ok := d.ReturnType(); ok && ty.IsSubtypeOf("kotlinx.coroutines.flow.Flow") {
				ctx.ReportRange(f, t.Start(suspend), t.End(suspend), "`suspend` function returns Coroutines Flow.")
			}
		}
	})
}
