package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/throw_catch.rs: FirThrowExpressionTypeChecker
// and FirCatchParameterChecker (kotlinc 2.4.21).

import (
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

func throwableType() sema.TypeId {
	return sema.ClassType(sema.StandardClassIDs().Throwable, nil, false)
}

// isSubtypeOf is AbstractTypeChecker.isSubtypeOf in the use-site session (stub types equal to
// anything).
func isSubtypeOf(ctx *Context, sub, sup sema.TypeId) bool {
	return ts.IsSubtypeOfCtx(ctx.Types(), sub, sup, true)
}

// isTypeMismatchDueToNullability is isTypeMismatchDueToNullability(expected, actual).
func isTypeMismatchDueToNullability(ctx *Context, expected, actual sema.TypeId) bool {
	c := ctx.Types()
	return c.IsSubtypeOfTypes(actual, c.WithNullability(expected, true), false) || c.IsSubtypeOfTypes(c.WithNullability(actual, false), expected, false)
}

// throwExpressionTypeChecker is FirThrowExpressionTypeChecker.
func throwExpressionTypeChecker(ctx *Context, e *ExprNode, r *Reporter) {
	t, ok := e.Expr.Kind.(*hir.Throw)
	if !ok {
		return
	}
	exception := e.at(t.Exception)
	actual := exception.Expr.Ty
	if actual == 0 {
		return
	}
	expected := throwableType()
	if isSubtypeOf(ctx, actual, expected) {
		return
	}
	source := exception.Expr.Source
	if source.Src.IsNone() {
		source = e.Expr.Source
	}
	texts := resolver.RenderTypes(expected, actual)
	r.Report(source, "TYPE_MISMATCH", texts[0], texts[1], strconv.FormatBool(isTypeMismatchDueToNullability(ctx, expected, actual)))
}

// catchParameterChecker is FirCatchParameterChecker.
func catchParameterChecker(ctx *Context, e *ExprNode, r *Reporter) {
	t, ok := e.Expr.Kind.(*hir.Try)
	if !ok || ctx.Tree == nil {
		return
	}
	for _, c := range t.Catches {
		parameter := e.Arena.Decl(c.Parameter)
		source := parameter.Source
		if source.Src.IsNone() {
			continue
		}
		node := syntax.NodeID(source.Src)
		// defaultValueForParameter: the expression after `=`.
		if _, ok := ctx.Tree.FindChild(node, syntax.EQ); ok {
			r.Report(source, "CATCH_PARAMETER_WITH_DEFAULT_VALUE")
		}
		for k, ok := ctx.Tree.FirstChild(node); ok; k, ok = ctx.Tree.NextSibling(k) {
			switch ctx.Tree.Kind(k) {
			case syntax.VAL_KEYWORD:
				r.Report(source, "VAL_OR_VAR_ON_CATCH_PARAMETER", "val")
			case syntax.VAR_KEYWORD:
				r.Report(source, "VAL_OR_VAR_ON_CATCH_PARAMETER", "var")
			default:
				continue
			}
			break
		}
		if _, ok := parameter.Kind.(*hir.PropertyDecl); !ok {
			continue
		}
		s := ctx.SymbolOf(e.Arena, c.Parameter)
		if s.Kind != resolver.DeclCallable {
			continue
		}
		ty, ok := s.Callable.Data().ReturnType.Get()
		if !ok {
			continue
		}
		param := sema.TypeParamId(0)
		switch ty.Kind() {
		case sema.KTypeParameter:
			param = ty.Value().Param
		case sema.KDefinitelyNotNull:
			if o := ty.Value().Lower; o.Kind() == sema.KTypeParameter {
				param = o.Value().Param
			}
		}
		if param != 0 && !param.Data().IsReified {
			r.Report(source, "TYPE_PARAMETER_IN_CATCH_CLAUSE")
		}
		expected := throwableType()
		// isProhibitedNothing: Nothing is a subtype of Throwable, and prohibited.
		if !isSubtypeOf(ctx, ty, expected) || ts.IsNothing(ty) {
			r.Report(source, "THROWABLE_TYPE_MISMATCH", renderType(ty), strconv.FormatBool(isTypeMismatchDueToNullability(ctx, ty, expected)))
		}
	}
}
