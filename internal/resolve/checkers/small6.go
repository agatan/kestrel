package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/fun_interface,
// expression/{type_parameter_access,nullability} and types/function_type_parameters (kotlinc
// 2.4.21 checkers of the same names).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// sourceInFile is the source of a declaration of this file (false: elsewhere).
func sourceInFile(ctx *Context, o sema.Origin) (sema.Source, bool) {
	if o.Kind == sema.OriginSource && o.File == ctx.File.Id {
		return ctx.File.Arena.Decl(o.Decl).Source, true
	}
	return sema.Source{}, false
}

// funInterfaceDeclarationChecker is FirFunInterfaceDeclarationChecker.
func funInterfaceDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject {
		return
	}
	class, ok := d.Class()
	if !ok || k.ClassKind != sema.KindInterface || !ctx.R.ClassStatus(class).Has(sema.StatusFunInterface) || k.IsLocal {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	source := d.Decl.Source
	names := make([]sema.Name, 0)
	for n := range scope.CallableNames() {
		names = append(names, n)
	}
	slices.SortFunc(names, func(a, b sema.Name) int { return strings.Compare(a.String(), b.String()) })
	isAbstract := func(s sema.CallableSymbol) bool { return memberscope.Status(s).Modality == sema.Abstract }
	inClass := func(s sema.CallableSymbol) bool { return memberscope.ContainingClassLookupTag(s) == class.ClassId() }
	var abstractFunction sema.CallableSymbol
	for _, name := range names {
		scope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) {
			if f.Kind() == sema.CallableFunction && isAbstract(f) {
				if abstractFunction == 0 {
					abstractFunction = f
				} else {
					r.Report(source, "FUN_INTERFACE_WRONG_COUNT_OF_ABSTRACT_MEMBERS")
				}
			}
		})
		scope.ProcessPropertiesByName(name, func(p sema.CallableSymbol) {
			if p.Kind() != sema.CallableProperty || !isAbstract(p) {
				return
			}
			at, ok := source, true
			if inClass(p) {
				at, ok = sourceInFile(ctx, p.Data().Origin)
			}
			if ok {
				r.Report(at, "FUN_INTERFACE_CANNOT_HAVE_ABSTRACT_PROPERTIES")
			}
		})
	}
	if abstractFunction == 0 {
		r.Report(source, "FUN_INTERFACE_WRONG_COUNT_OF_ABSTRACT_MEMBERS")
		return
	}
	inFunInterface := inClass(abstractFunction)
	ownSource := func(s sema.CallableSymbol) (sema.Source, bool) {
		if !inFunInterface {
			return source, true
		}
		if s == 0 {
			return sema.Source{}, false
		}
		return sourceInFile(ctx, s.Data().Origin)
	}
	if len(abstractFunction.Data().TypeParameters) > 0 {
		if at, ok := ownSource(abstractFunction); ok {
			r.Report(at, "FUN_INTERFACE_ABSTRACT_METHOD_WITH_TYPE_PARAMETERS")
		}
	}
	sig := SignatureOfCallable(abstractFunction)
	if sig == nil {
		return
	}
	for _, p := range sig.ValueParameters {
		if p.HasDefault {
			if at, ok := ownSource(p.Symbol); ok {
				r.Report(at, "FUN_INTERFACE_ABSTRACT_METHOD_WITH_DEFAULT_VALUE")
			}
		}
	}
}

// errorCallee is the callee of a qualified access, call or callable reference when it is
// resolved with an error (its cone diagnostic and source).
func errorCallee(e ExprNode) (hir.ConeDiagnosticId, sema.Source, bool) {
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.Call:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	default:
		return 0, sema.Source{}, false
	}
	switch callee.Kind {
	case hir.RefResolvedError:
		if callee.ResolvedError != nil {
			return callee.ResolvedError.Diagnostic, callee.ResolvedError.Source, true
		}
	case hir.RefConeError:
		return callee.ConeDiagnostic, callee.Source, true
	}
	return 0, sema.Source{}, false
}

func typeParameterInQualifiedAccess(ctx *Context, e ExprNode) (sema.TypeParamId, bool) {
	d, _, ok := errorCallee(e)
	if !ok || e.Arena.IsFile() {
		return 0, false
	}
	c := ctx.Bodies.Cone(e.Arena.Body, d)
	if c == nil || c.Kind != body.ConeTypeParameterInQualifiedAccessKind {
		return 0, false
	}
	return c.Param, true
}

func explicitReceiverOf(kind hir.ExprKind) (sema.ExprId, bool) {
	switch k := kind.(type) {
	case *hir.QualifiedAccess:
		return k.ExplicitReceiver, true
	case *hir.Call:
		return k.ExplicitReceiver, true
	case *hir.CallableReference:
		return k.ExplicitReceiver, true
	}
	return 0, false
}

// typeParameterInQualifiedAccessChecker is FirTypeParameterInQualifiedAccessChecker.
func typeParameterInQualifiedAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	render := func(p sema.TypeParamId) string {
		return resolver.RenderSym(ctx.R, ctx.Session, resolver.TypeParameterSym(p))
	}
	explicit, ok := explicitReceiverOf(e.Expr.Kind)
	if !ok {
		return
	}
	if explicit != 0 {
		receiver := e.at(explicit)
		p, found := sema.TypeParamId(0), false
		if rr, ok := receiver.Expr.Kind.(*hir.ResolvedReifiedParameterReference); ok {
			p, found = rr.Param, true
		} else {
			p, found = typeParameterInQualifiedAccess(ctx, receiver)
		}
		if found {
			if _, isRef := e.Expr.Kind.(*hir.CallableReference); isRef {
				r.Report(e.Expr.Source, "CALLABLE_REFERENCE_LHS_NOT_A_CLASS")
			} else {
				r.Report(receiver.Expr.Source, "TYPE_PARAMETER_ON_LHS_OF_DOT", render(p))
			}
		}
	}
	if c := ctx.containingExprs; len(c) >= 2 {
		if g, ok := e.Arena.Expr(c[len(c)-2]).Kind.(*hir.GetClass); ok && g.Argument == e.Id {
			return
		}
	}
	if n := len(ctx.callsOrAssignments); n > 0 && ctx.callsOrAssignments[n-1].Body == e.Arena.Body {
		if rcv, ok := explicitReceiverOf(e.Arena.Expr(ctx.callsOrAssignments[n-1].Expr).Kind); ok && rcv != 0 && rcv == e.Id {
			return
		}
	}
	p, ok := typeParameterInQualifiedAccess(ctx, *e)
	if !ok {
		return
	}
	if _, source, ok := errorCallee(*e); ok {
		r.Report(source, "TYPE_PARAMETER_IS_NOT_AN_EXPRESSION", render(p))
	}
}

// functionTypeParametersChecker is FirFunctionTypeParametersSyntaxChecker.
func functionTypeParametersChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	f, ok := t.TypeRef.Kind.(*hir.FunctionTypeRef)
	if !ok || ctx.Tree == nil {
		return
	}
	tree := ctx.Tree
	sourceOf := func(n syntax.NodeID) sema.Source { return sema.RealSource(sema.Src(n)) }
	for _, p := range f.Parameters {
		if p.Source.Src.IsNone() || !p.Source.IsReal() {
			continue
		}
		node := syntax.NodeID(p.Source.Src)
		if tree.Kind(node) != syntax.VALUE_PARAMETER {
			continue
		}
		afterEq := false
		for c, ok := tree.FirstChild(node); ok; c, ok = tree.NextSibling(c) {
			k := tree.Kind(c)
			if k == syntax.EQ {
				afterEq = true
			} else if afterEq && !k.IsTrivia() {
				r.Report(sourceOf(c), "UNSUPPORTED", "Function type parameters cannot have default values.")
				break
			}
		}
		if list, ok := tree.FindChild(node, syntax.MODIFIER_LIST); ok {
			var children []syntax.NodeID
			for c, ok := tree.FirstChild(list); ok; c, ok = tree.NextSibling(c) {
				if !tree.Kind(c).IsTrivia() {
					children = append(children, c)
				}
			}
			for _, c := range children {
				if k := tree.Kind(c); k != syntax.ANNOTATION_ENTRY && k != syntax.ANNOTATION {
					r.Report(sourceOf(c), "UNSUPPORTED", "Function type parameters cannot have modifiers.")
				}
			}
			for _, c := range children {
				if tree.Kind(c) == syntax.ANNOTATION_ENTRY {
					r.Report(sourceOf(c), "UNSUPPORTED", "Function type parameters cannot have annotations.")
				}
			}
		}
		for c, ok := tree.FirstChild(node); ok; c, ok = tree.NextSibling(c) {
			if k := tree.Kind(c); k == syntax.VAL_KEYWORD || k == syntax.VAR_KEYWORD {
				r.Report(sourceOf(c), "UNSUPPORTED", "Function type parameters cannot be 'val' or 'var'.")
				break
			}
		}
	}
	annotatedName := func(id sema.TypeRefId) (sema.Name, bool) {
		for _, a := range t.Arena.TypeRef(id).Annotations {
			class := AnnotationClass(ctx, t.Arena, a)
			if class == 0 || class.Kind() != sema.KClass || class.ClassId() != sema.ParseClassId("kotlin/ParameterName") {
				continue
			}
			source := t.Arena.Expr(a).Source
			if source.Src.IsNone() {
				continue
			}
			text := tree.Str(syntax.NodeID(source.Src))
			start := strings.IndexByte(text, '"')
			if start < 0 {
				continue
			}
			end := strings.IndexByte(text[start+1:], '"')
			if end < 0 {
				continue
			}
			return sema.NewName(text[start+1 : start+1+end]), true
		}
		return 0, false
	}
	type seenName struct {
		name  sema.Name
		count int
	}
	var seen []seenName
	for _, p := range f.Parameters {
		name, ok := p.Name, p.Name != 0
		if !ok {
			name, ok = annotatedName(p.TypeRef)
		}
		if !ok {
			continue
		}
		found := false
		for i := range seen {
			if seen[i].name == name {
				seen[i].count++
				found = true
				break
			}
		}
		if !found {
			seen = append(seen, seenName{name, 1})
		}
	}
	for _, s := range seen {
		if s.count >= 2 {
			r.Report(t.TypeRef.Source, "DUPLICATE_PARAMETER_NAME_IN_FUNCTION_TYPE")
		}
	}
}

// unnecessarySafeCallChecker is FirUnnecessarySafeCallChecker.
func unnecessarySafeCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.SafeCall)
	if !ok {
		return
	}
	receiver := e.at(k.Receiver)
	if receiver.Expr.Ty == 0 {
		return
	}
	rt := fullyExpanded(ctx, receiver.Expr.Ty)
	if src := receiver.Expr.Source.Src; !src.IsNone() && ctx.Tree != nil && ctx.Tree.Kind(syntax.NodeID(src)) == syntax.SUPER_EXPRESSION {
		r.Report(e.Expr.Source, "UNEXPECTED_SAFE_CALL")
		return
	}
	if k.Kind == hir.NullSafe && !ctx.Types().CanBeNull(rt, false) && supports(ctx, FeatureEnableDfaWarningsInK2) {
		r.Report(e.Expr.Source, "UNNECESSARY_SAFE_CALL", renderType(rt))
	}
}

func unwrapSmartcastNode(e ExprNode) ExprNode {
	for {
		sc, ok := e.Expr.Kind.(*hir.SmartCast)
		if !ok {
			return e
		}
		e = e.at(sc.Original)
	}
}

// notNullAssertionChecker is FirNotNullAssertionChecker.
func notNullAssertionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.CheckNotNull)
	if !ok {
		return
	}
	argument := e.at(k.Argument)
	without := unwrapSmartcastNode(argument)
	switch w := without.Expr.Kind.(type) {
	case *hir.AnonymousFunctionExpr:
		if f, ok := without.Arena.Decl(w.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && f.IsLambda {
			r.Report(e.Expr.Source, "NOT_NULL_ASSERTION_ON_LAMBDA_EXPRESSION")
			return
		}
	case *hir.CallableReference:
		r.Report(e.Expr.Source, "NOT_NULL_ASSERTION_ON_CALLABLE_REFERENCE")
		return
	}
	resolved := argument.Expr.Ty
	if resolved == 0 {
		return
	}
	if _, isQualifier := without.Expr.Kind.(*hir.ResolvedQualifierExpr); isQualifier && ts.IsUnit(resolved) {
		return
	}
	t := fullyExpanded(ctx, resolved)
	if !ctx.Types().CanBeNull(t, false) && supports(ctx, FeatureEnableDfaWarningsInK2) {
		r.Report(e.Expr.Source, "UNNECESSARY_NOT_NULL_ASSERTION", renderType(t))
	}
}

// uselessElvisChecker is FirUselessElvisChecker.
func uselessElvisChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Elvis)
	if !ok || e.Expr.Ty == 0 || e.Expr.Ty.IsError() {
		return
	}
	dfaWarnings := supports(ctx, FeatureEnableDfaWarningsInK2)
	lhs := e.at(k.Lhs)
	if isNullLiteral(lhs) {
		if dfaWarnings {
			r.Report(e.Expr.Source, "USELESS_ELVIS_LEFT_IS_NULL")
		}
		return
	}
	lt := lhs.Expr.Ty
	if lt == 0 || lt.IsError() {
		return
	}
	if !ctx.Types().CanBeNull(lt, false) {
		if dfaWarnings {
			r.Report(e.Expr.Source, "USELESS_ELVIS", renderType(lt))
		}
		return
	}
	if isNullLiteral(e.at(k.Rhs)) && dfaWarnings {
		r.Report(e.Expr.Source, "USELESS_ELVIS_RIGHT_IS_NULL")
	}
}
