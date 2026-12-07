package checkers

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

func init() {
	JVM.Expressions.QualifiedAccessExpression = append(JVM.Expressions.QualifiedAccessExpression, jvmInlineTargetQualifiedAccessChecker)
}

// jvmInlineTargetQualifiedAccessChecker is FirJvmInlineTargetQualifiedAccessChecker: an inline
// callable of a class file compiled for a newer JVM target than the module's cannot be inlined.
func jvmInlineTargetQualifiedAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callable := resolvedCallable(*e)
	if callable == 0 || callable.Data().Origin.IsSource() {
		return
	}
	isInline := false
	switch callable.Kind() {
	case sema.CallableFunction:
		isInline = ovStatus(callable).Has(sema.StatusInline)
	case sema.CallableProperty:
		accessors, ok := callable.Data().Accessors.Get()
		if !ok {
			return
		}
		accessor := accessors.Getter
		if n := len(ctx.containingExprs); n >= 2 {
			if a, ok := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(*hir.Assignment); ok && a.LValue == e.Id {
				accessor = accessors.Setter
			}
		}
		isInline = accessor != 0 && ovStatus(accessor).Has(sema.StatusInline)
	}
	if !isInline {
		return
	}
	current := ctx.Language().JvmTargetMajor
	if current == 0 {
		return
	}
	var container *library.ContainerSource
	if owner := memberscope.ContainingClassLookupTag(callable); owner != 0 {
		class, ok := ctx.classLike(owner)
		if !ok {
			return
		}
		x := library.ClassExtrasOf(class)
		if x == nil {
			return
		}
		container = x.Container
	} else if x := library.CallableExtrasOf(memberscope.UnwrapFakeOverrides(callable)); x != nil {
		container = x.Container
	}
	if container == nil || container.ClassVersion == 0 {
		return
	}
	if current < container.ClassVersion {
		source := e.Expr.Source
		if callee, _, _, ok := calleeAndResolvedOf(e.Expr.Kind); ok {
			if s := calleeSourceOf(callee); !s.Src.IsNone() {
				source = s
			}
		}
		r.Report(source, "INLINE_FROM_HIGHER_PLATFORM", resolver.JvmTargetDescription(container.ClassVersion), resolver.JvmTargetDescription(current))
	}
}
