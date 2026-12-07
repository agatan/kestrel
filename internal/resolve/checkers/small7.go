package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/{delegated_property,
// outer_class_arguments} (FirDelegatedPropertyChecker, FirOuterClassArgumentsRequiredChecker of
// kotlinc 2.4.21).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// delegatedPropertyChecker is FirDelegatedPropertyChecker.
func delegatedPropertyChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.Delegate == nil {
		return
	}
	delegate, ok := codeRoot(ctx, d.Arena, *p.Delegate)
	if !ok || delegate.Expr.Ty == 0 || delegate.Expr.Ty.IsError() {
		return
	}
	delegateType := delegate.Expr.Ty
	source := delegate.Expr.Source
	c, ok := d.Callable()
	if !ok {
		return
	}
	propertyType, ok := c.Data().ReturnType.Get()
	if !ok {
		return
	}
	for _, acc := range []struct {
		id    sema.DeclId
		isGet bool
	}{{p.Getter, true}, {p.Setter, false}} {
		if acc.id == 0 {
			continue
		}
		a, ok := d.Arena.Decl(acc.id).Kind.(*hir.AccessorDecl)
		if !ok || a.Body == nil {
			continue
		}
		root, ok := codeRoot(ctx, d.Arena, *a.Body)
		if !ok || root.Arena.IsFile() {
			continue
		}
		var calls []sema.ExprId
		stack := []sema.ExprId{root.Id}
		for len(stack) > 0 {
			e := stack[len(stack)-1]
			stack = stack[:len(stack)-1]
			kind := root.Arena.Expr(e).Kind
			if _, isCall := kind.(*hir.Call); isCall {
				calls = append(calls, e)
			} else {
				body.ForEachChild(kind, func(x sema.ExprId) { stack = append(stack, x) })
			}
		}
		for _, e := range calls {
			call := root.at(e)
			k := call.Expr.Kind.(*hir.Call)
			var diagnostic hir.ConeDiagnosticId
			var errSource sema.Source
			hasError := false
			switch k.Callee.Kind {
			case hir.RefConeError:
				diagnostic, errSource, hasError = k.Callee.ConeDiagnostic, k.Callee.Source, true
			case hir.RefWithCandidate:
				if k.Callee.ConeDiagnostic != 0 {
					diagnostic, errSource, hasError = k.Callee.ConeDiagnostic, k.Callee.Source, true
				}
			case hir.RefResolvedError:
				if k.Callee.ResolvedError != nil {
					diagnostic, errSource, hasError = k.Callee.ResolvedError.Diagnostic, k.Callee.ResolvedError.Source, true
				}
			}
			var delegateError *body.DelegateCallError
			if hasError && body.IsDelegatedPropertyAccessor(errSource) {
				if cd := ctx.Bodies.Cone(root.Arena.Body, diagnostic); cd != nil && cd.Kind == body.ConeCall && cd.Call != nil {
					delegateError = cd.Call.Delegate
				}
			}
			switch {
			case delegateError != nil:
				renderer := resolver.ShortTypeRenderer()
				args := make([]string, len(k.Arguments))
				for i, x := range k.Arguments {
					args[i] = "???"
					if t := root.Arena.Expr(x.Expr).Ty; t != 0 {
						args[i] = renderer.Render(t)
					}
				}
				name := "setValue"
				if acc.isGet {
					name = "getValue"
				}
				signature := name + "(" + strings.Join(args, ", ") + ")"
				switch delegateError.Kind {
				case body.DelegateMissing:
					description := "delegate for var (read-write property)"
					if acc.isGet {
						description = "delegate"
					}
					r.Report(source, "DELEGATE_SPECIAL_FUNCTION_MISSING", signature, renderType(delegateType), description)
				case body.DelegateAmbiguity:
					r.Report(source, "DELEGATE_SPECIAL_FUNCTION_AMBIGUITY", signature, delegateError.Candidates)
				case body.DelegateNoneApplicable:
					r.Report(source, "DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE", signature, delegateError.Candidates)
				}
			case acc.isGet && !resolvesToVariable(&k.Callee):
				rt := call.Expr.Ty
				if rt == 0 {
					continue
				}
				if !isSubtypeOf(ctx, rt, propertyType) {
					texts := resolver.RenderTypes(propertyType, rt)
					r.Report(source, "DELEGATE_SPECIAL_FUNCTION_RETURN_TYPE_MISMATCH", "getValue", texts[0], texts[1])
				}
			}
		}
	}
}

func resolvesToVariable(callee *hir.Reference) bool {
	return callee.Kind == hir.RefResolvedNamed && callee.ResolvedSymbol.Kind == hir.SymCallable && callee.ResolvedSymbol.Callable.Kind() != sema.CallableFunction
}

// outerClassArgumentsRequiredChecker is FirOuterClassArgumentsRequiredChecker.
func outerClassArgumentsRequiredChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	supertypes, ok := class.Data().Supertypes.Get()
	if !ok || len(supertypes) != len(k.SuperTypes) {
		return
	}
	for i, tr := range k.SuperTypes {
		checkOuterClassArguments(ctx, d, class, tr, supertypes[i], r)
	}
}

func checkOuterClassArguments(ctx *Context, d *DeclNode, class sema.ClassSymbol, typeRef sema.TypeRefId, ty sema.TypeId, r *Reporter) {
	tr := d.Arena.TypeRef(typeRef)
	if ty.IsError() {
		return
	}
	if a := ty.Attrs(); a != nil && a.Abbreviation != 0 {
		ty = a.Abbreviation
	}
	u, ok := tr.Kind.(*hir.UserTypeRef)
	if !ok {
		return
	}
	written := 0
	for _, p := range u.Qualifier {
		written += len(p.TypeArguments)
	}
	if ty.Kind() == sema.KClass {
		if symbol, ok := ctx.classLike(ty.ClassId()); ok && symbol.Data().Like.Tag == sema.LikeClass {
			params := symbol.Data().TypeParameters
			if written < len(params) {
				for _, parameter := range params[written:] {
					if !isValidTypeParameterFromOuterDeclaration(ctx, parameter, class, nil) {
						if owner, ok := parameter.Data().Owner.Get(); ok && owner.Kind == sema.OwnerClass {
							r.Report(tr.Source, "OUTER_CLASS_ARGUMENTS_REQUIRED", resolver.OuterClassArgumentsRequired(owner.Class))
						}
						break
					}
				}
			}
		}
	}
	if len(u.Qualifier) == 0 {
		return
	}
	last := u.Qualifier[len(u.Qualifier)-1]
	arguments := ty.TypeArguments()
	if written != len(last.TypeArguments) || len(last.TypeArguments) > len(arguments) {
		return
	}
	for i, w := range last.TypeArguments {
		switch w.Kind {
		case hir.ProjInvariant, hir.ProjIn, hir.ProjOut:
			if resolved, ok := arguments[i].TypeOrNone(); ok {
				checkOuterClassArguments(ctx, d, class, w.TypeRef, resolved, r)
			}
		}
	}
}

func isValidTypeParameterFromOuterDeclaration(ctx *Context, parameter sema.TypeParamId, c sema.ClassSymbol, visited *[]sema.ClassSymbol) bool {
	if visited == nil {
		visited = &[]sema.ClassSymbol{}
	}
	if slices.Contains(*visited, c) {
		return false
	}
	*visited = append(*visited, c)
	if slices.Contains(c.Data().TypeParameters, parameter) {
		return true
	}
	supertypes, ok := c.Data().Supertypes.Get()
	if !ok {
		return true
	}
	for _, s := range supertypes {
		if s.Kind() != sema.KClass {
			return true
		}
		if sc, ok := classSymbol(ctx, s); ok && isValidTypeParameterFromOuterDeclaration(ctx, parameter, sc, visited) {
			return true
		}
	}
	return false
}
