package checkers

// Port of crates/kestrel_resolve/src/checkers/helpers.rs.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

func fullyExpanded(ctx *Context, t sema.TypeId) sema.TypeId { return ctx.Types().FullyExpandedType(t) }

// classSymbol is the class (not alias) of a type's fully expanded lower bound.
func classSymbol(ctx *Context, t sema.TypeId) (sema.ClassSymbol, bool) {
	l := fullyExpanded(ctx, t).LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return 0, false
	}
	s, ok := ctx.R.ClassLike(ctx.Session, l.ClassId())
	if !ok || s.Data().Like.Tag == sema.LikeTypeAlias {
		return 0, false
	}
	return s, true
}

// supports is supportsFeature of the use-site session (explicit -XXLanguage settings first).
func supports(ctx *Context, f Feature) bool {
	l := ctx.Language()
	if on, ok := l.ExplicitFeatures[f.Name]; ok {
		return on
	}
	return f.HasSince && f.Since.AtMost(l.LanguageVersion)
}

// resolvedCallable is calleeReference.toResolvedCallableSymbol() of a call-like expression
// (through smart casts; 0: none).
func resolvedCallable(e ExprNode) sema.CallableSymbol {
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.Call:
		callee = &k.Callee
	case *hir.ComponentCall:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	case *hir.DelegatedConstructorCall:
		callee = &k.Callee
	case *hir.SmartCast:
		return resolvedCallable(e.at(k.Original))
	default:
		return 0
	}
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind == hir.SymCallable {
			return callee.ResolvedSymbol.Callable
		}
	case hir.RefResolvedError:
		if callee.ResolvedError != nil && callee.ResolvedError.Symbol.Kind == hir.SymCallable {
			return callee.ResolvedError.Symbol.Callable
		}
	}
	return 0
}

// isNullLiteral: the expression is the `null` literal.
func isNullLiteral(e ExprNode) bool {
	l, ok := e.Expr.Kind.(*hir.Literal)
	return ok && l.Kind == hir.LitNull
}

// at is another node of the same arena.
func (e ExprNode) at(id sema.ExprId) ExprNode { return newExprNode(e.Arena, id) }
