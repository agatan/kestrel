package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/jumps and
// declaration/ambiguous_anonymous_type (kotlinc 2.4.21 FirLoopJumpChecker,
// FirReturnSyntaxAndLabelChecker, FirImplicitNothingReturnTypeChecker,
// FirAmbiguousAnonymousTypeChecker).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

func isInlineLambda(d *hir.Decl) bool {
	f, ok := d.Kind.(*hir.AnonymousFunctionDecl)
	return ok && f.Resolved != nil && f.Resolved.InlineStatus == hir.InlineStatusInline
}

// isFunctionBoundary: an anonymous function, function, constructor, accessor or class.
func isFunctionBoundary(d *hir.Decl) bool {
	switch d.Kind.(type) {
	case *hir.AnonymousFunctionDecl, *hir.FunctionDecl, *hir.ConstructorDecl, *hir.AccessorDecl, *hir.ClassDecl:
		return true
	}
	return false
}

// loopJumpChecker is FirLoopJumpChecker.
func loopJumpChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var target hir.LoopTarget
	switch k := e.Expr.Kind.(type) {
	case *hir.Break:
		target = k.Target
	case *hir.Continue:
		target = k.Target
	default:
		return
	}
	if target.Kind == hir.LoopTargetError {
		var factory string
		switch target.Diagnostic {
		case hir.DiagJumpOutsideLoop:
			factory = "BREAK_OR_CONTINUE_OUTSIDE_A_LOOP"
		case hir.DiagNotLoopLabel:
			factory = "NOT_A_LOOP_LABEL"
		case hir.DiagUnresolvedLabel:
			factory = "UNRESOLVED_LABEL"
		default:
			return
		}
		r.Report(e.Expr.Source, factory)
		return
	}
	source := e.Arena.Expr(target.Loop).Source
	if source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	start := ctx.Tree.Start(syntax.NodeID(source.Src))
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		d := ctx.ContainingDeclarations[i]
		if d.Arena.Body != e.Arena.Body || d.Decl.Source.Src.IsNone() || ctx.Tree.Start(syntax.NodeID(d.Decl.Source.Src)) <= start {
			continue
		}
		if isInlineLambda(d.Decl) {
			continue
		}
		if isFunctionBoundary(d.Decl) {
			r.Report(e.Expr.Source, "BREAK_OR_CONTINUE_JUMPS_ACROSS_FUNCTION_BOUNDARY")
			return
		}
	}
}

func isReturnForbiddingContainer(d *hir.Decl) bool {
	switch d.Kind.(type) {
	case *hir.PropertyDecl, *hir.ValueParameterDecl:
		return true
	}
	return isFunctionBoundary(d)
}

// returnSyntaxChecker is FirReturnSyntaxAndLabelChecker.
func returnSyntaxChecker(ctx *Context, e *ExprNode, r *Reporter) {
	ret, ok := e.Expr.Kind.(*hir.Return)
	if !ok || !e.Expr.Source.IsReal() {
		return
	}
	if ret.Target.Kind == hir.ReturnError {
		var factory string
		switch ret.Target.Diagnostic {
		case hir.DiagReturnNotAllowed:
			allowed := false
			for _, d := range ctx.ContainingDeclarations {
				allowed = allowed || isReturnForbiddingContainer(d.Decl)
			}
			if !allowed {
				return
			}
			factory = "RETURN_NOT_ALLOWED"
		case hir.DiagNotAFunctionLabel:
			factory = "NOT_A_FUNCTION_LABEL"
		case hir.DiagUnresolvedLabel:
			factory = "UNRESOLVED_LABEL"
		default:
			return
		}
		r.Report(e.Expr.Source, factory)
		return
	}
	target := ret.Target.Function
	edgeCase := false
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		d := ctx.ContainingDeclarations[i]
		isTarget := false
		if target.IsFile {
			isTarget = d.Arena.IsFile() && d.Id == target.Id
		} else {
			isTarget = !d.Arena.IsFile() && d.Arena.Body == e.Arena.Body && d.Id == target.Id
		}
		if isTarget {
			expressionBody, explicit := false, true
			switch k := d.Decl.Kind.(type) {
			case *hir.FunctionDecl:
				expressionBody, explicit = k.HasExpressionBody, !isImplicitTypeRef(d.Arena.TypeRef(k.ReturnType))
			case *hir.AnonymousFunctionDecl:
				expressionBody, explicit = k.HasExpressionBody, !isImplicitTypeRef(d.Arena.TypeRef(k.ReturnType))
			case *hir.AccessorDecl:
				expressionBody, explicit = k.HasExpressionBody, !isImplicitTypeRef(d.Arena.TypeRef(k.ReturnType))
			}
			if !expressionBody {
				return
			}
			allowExplicit := supports(ctx, FeatureAllowReturnInExpressionBodyWithExplicitType)
			forbidEdgeCases := supports(ctx, FeatureForbidReturnInExpressionBodyWithoutExplicitTypeEdgeCases)
			if (allowExplicit || edgeCase) && explicit {
				if allowExplicit {
					for _, id := range ctx.containingExprs {
						parent := e.Arena.Expr(id)
						if pr, ok := parent.Kind.(*hir.Return); ok && parent.Source.IsDesugared(sema.DImplicitReturnFromExpressionBody) && pr.Result == e.Id {
							r.Report(e.Expr.Source, "REDUNDANT_RETURN")
							break
						}
					}
				}
				return
			}
			var factory string
			switch {
			case allowExplicit && edgeCase && !forbidEdgeCases:
				factory = "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_WARNING"
			case allowExplicit:
				factory = "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_AND_IMPLICIT_TYPE"
			case edgeCase:
				return
			default:
				factory = "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY"
			}
			r.Report(e.Expr.Source, factory)
			return
		}
		forbidden := false
		if isInlineLambda(d.Decl) {
			edgeCase = true
		} else if p, ok := d.Decl.Kind.(*hir.PropertyDecl); ok && p.IsLocal {
			edgeCase = true
		} else {
			forbidden = isReturnForbiddingContainer(d.Decl)
		}
		if forbidden {
			r.Report(e.Expr.Source, "RETURN_NOT_ALLOWED")
			return
		}
	}
}

// implicitNothingChecker is FirImplicitNothingReturnTypeChecker / FirImplicitNothingPropertyTypeChecker.
func implicitNothingChecker(ctx *Context, d *DeclNode, r *Reporter) {
	var typeRef sema.TypeRefId
	var implicitFactory, abbreviatedFactory string
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		typeRef, implicitFactory, abbreviatedFactory = k.ReturnType, "IMPLICIT_NOTHING_RETURN_TYPE", "ABBREVIATED_NOTHING_RETURN_TYPE"
	case *hir.PropertyDecl:
		if k.IsLocal {
			return
		}
		typeRef, implicitFactory, abbreviatedFactory = k.ReturnType, "IMPLICIT_NOTHING_PROPERTY_TYPE", "ABBREVIATED_NOTHING_PROPERTY_TYPE"
	default:
		return
	}
	if d.Decl.Modifiers.Has(hir.ModOverride) {
		return
	}
	c, ok := d.Callable()
	if !ok {
		return
	}
	t, ok := c.Data().ReturnType.Get()
	if !ok || !ts.IsNothing(fullyExpanded(ctx, t)) {
		return
	}
	if isImplicitTypeRef(d.Arena.TypeRef(typeRef)) {
		r.Report(d.Decl.Source, implicitFactory)
	} else if a := t.Attrs(); a != nil && a.Abbreviation != 0 {
		r.Report(d.Decl.Source, abbreviatedFactory)
	}
}

// ambiguousAnonymousTypeChecker is FirAmbiguousAnonymousTypeChecker.
func ambiguousAnonymousTypeChecker(ctx *Context, d *DeclNode, r *Reporter) {
	var returnType sema.TypeRefId
	var isLocal bool
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		returnType, isLocal = k.ReturnType, k.IsLocal
	case *hir.PropertyDecl:
		returnType, isLocal = k.ReturnType, k.IsLocal
	default:
		return
	}
	if d.Arena.TypeRef(returnType).Source.IsReal() || isLocal {
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return
	}
	containerVisibility := sema.Public
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := ctx.ContainingDeclarations[i]
		if c.Decl == d.Decl {
			continue
		}
		containerVisibility = sema.LocalVisibility
		if c.Symbol.Kind == resolver.DeclClass {
			class := c.Symbol.Class
			if class.Data().Like.Tag == sema.LikeClass && !class.ClassId().IsLocal() {
				if s, ok := class.Data().Status.Get(); ok {
					containerVisibility = s.Visibility
				}
			}
		}
		break
	}
	visibility := status.Visibility
	if containerVisibility == sema.LocalVisibility {
		visibility = sema.LocalVisibility
	}
	approximated := false
	switch visibility {
	case sema.Public, sema.Protected, sema.Internal:
		approximated = true
	case sema.Private:
		approximated = status.Has(sema.StatusInline)
	}
	if !approximated {
		return
	}
	var ty sema.TypeId
	var source sema.Source
	switch k := d.Decl.Kind.(type) {
	case *hir.PropertyDecl:
		if k.Initializer != nil {
			if root, ok := codeRoot(ctx, d.Arena, *k.Initializer); ok {
				ty = root.Expr.Ty
			}
		}
		if ty != 0 {
			source = d.Decl.Source
			break
		}
		source = sema.SourceNone
		var body *hir.Code
		if k.Getter != 0 {
			g := d.Arena.Decl(k.Getter)
			source = g.Source
			if a, ok := g.Kind.(*hir.AccessorDecl); ok && (a.HasExpressionBody || k.Delegate != nil) {
				body = a.Body
			}
		}
		if k.Delegate != nil {
			source = d.Decl.Source
		}
		if body != nil {
			ty = singleExpressionType(ctx, d, *body)
		}
	case *hir.FunctionDecl:
		if !k.HasExpressionBody {
			return
		}
		source = d.Decl.Source
		if k.Body != nil {
			ty = singleExpressionType(ctx, d, *k.Body)
		}
	}
	if ty != 0 {
		checkAnonymousTypeAndArguments(ctx, ty, source, r)
	}
}

func singleExpressionType(ctx *Context, d *DeclNode, code hir.Code) sema.TypeId {
	root, ok := codeRoot(ctx, d.Arena, code)
	if !ok {
		return 0
	}
	b, ok := root.Expr.Kind.(*hir.Block)
	if !ok || len(b.Statements) != 1 || b.Statements[0].IsDecl {
		return 0
	}
	ret, ok := root.Arena.Expr(b.Statements[0].Expr).Kind.(*hir.Return)
	if !ok {
		return 0
	}
	return root.Arena.Expr(ret.Result).Ty
}

func checkAnonymousTypeAndArguments(ctx *Context, t sema.TypeId, at sema.Source, r *Reporter) {
	if l := t.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
		if c, ok := ctx.classLike(l.ClassId()); ok && c.Data().Like.Tag == sema.LikeAnonymousObject && len(ctx.R.Supertypes(c)) > 1 {
			r.Report(at, "AMBIGUOUS_ANONYMOUS_TYPE_INFERRED", "")
		}
	}
	for _, a := range t.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok {
			checkAnonymousTypeAndArguments(ctx, x, at, r)
		}
	}
}
