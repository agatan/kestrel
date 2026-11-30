package checkers

// Port of crates/ktrs_resolve/src/checkers/helpers.rs.

import (
	"github.com/agatan/ktrs/go/internal/sema"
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
