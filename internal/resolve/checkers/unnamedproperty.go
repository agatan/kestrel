package checkers

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

var (
	underscoreForUnusedVar = sema.NewName("<unused var>")
	javaLangVoid           = sema.ParseClassId("java/lang/Void")
)

// unnamedPropertyChecker is FirUnnamedPropertyChecker: a `val _` local variable (or an unnamed
// destructuring entry).
func unnamedPropertyChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || d.Decl.Name != underscoreForUnusedVar {
		return
	}
	isDesugaredComponentCall := nodeKindIs(ctx, d.Decl.Source, syntax.DESTRUCTURING_DECLARATION_ENTRY)
	if p.IsVar && !isDesugaredComponentCall {
		r.Report(d.Decl.Source, "UNNAMED_VAR_PROPERTY")
	}
	if p.Delegate != nil {
		r.Report(d.Arena.Expr(p.Delegate.Root).Source, "UNNAMED_DELEGATED_PROPERTY")
	}
	if !isDesugaredComponentCall && !p.IsCatchParameter && !supports(ctx, FeatureUnnamedLocalVariables) {
		// positioningStrategy = NAME_IDENTIFIER.
		source := d.Decl.Source
		if ctx.Tree != nil && !source.Src.IsNone() {
			if id, ok := ctx.Tree.FindChild(syntax.NodeID(source.Src), syntax.IDENTIFIER); ok {
				source = sema.RealSource(sema.Src(id))
			}
		}
		r.Report(source, "UNSUPPORTED_FEATURE", featureUnsupportedMessage(FeatureUnnamedLocalVariables))
	}
	if p.Initializer == nil && p.Delegate == nil && !p.IsCatchParameter {
		r.Report(d.Decl.Source, "MUST_BE_INITIALIZED")
	}
	if isDesugaredComponentCall {
		return
	}
	if _, implicit := d.Arena.TypeRef(p.ReturnType).Kind.(*hir.ImplicitTypeRef); !implicit {
		return
	}
	c, ok := d.Callable()
	if !ok {
		return
	}
	t, ok := c.Data().ReturnType.Get()
	if !ok {
		return
	}
	t = fullyExpanded(ctx, t)
	if t.Kind() == sema.KClass && !t.IsMarkedNullable() && (t.ClassId() == sema.StandardClassIDs().Unit || t.ClassId() == javaLangVoid) {
		r.Report(d.Decl.Source, "UNNAMED_PROPERTY_WITH_IMPLICIT_IGNORABLE_TYPE", renderType(t))
	}
}
