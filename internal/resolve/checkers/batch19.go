package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/explicit_api (kotlinc 2.4.21
// FirExplicitApiDeclarationChecker).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

func declEffectiveVisibility(ctx *Context, s Sym) (effectiveVisibility, bool) {
	switch s.Kind {
	case resolver.DeclClass:
		return classEffectiveVisibility(ctx, s.Class)
	case resolver.DeclCallable:
		return callableEffectiveVisibility(ctx, s.Callable)
	}
	return effectiveVisibility{}, false
}

// explicitApiDeclarationChecker is FirExplicitApiDeclarationChecker.
func explicitApiDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	language := ctx.Language()
	state, returnTypesState := language.ExplicitApiMode, language.ExplicitReturnTypes
	if state == resolver.ExplicitApiDisabled && returnTypesState == resolver.ExplicitApiDisabled {
		return
	}
	source := d.Decl.Source
	real := source.Kind == sema.SrcReal
	if !real && !source.IsDesugared(sema.DPropertyFromParameter) {
		return
	}
	switch d.Decl.Kind.(type) {
	case *hir.ClassDecl, *hir.TypeAliasDecl, *hir.FunctionDecl, *hir.ConstructorDecl, *hir.PropertyDecl, *hir.AccessorDecl, *hir.ValueParameterDecl, *hir.AnonymousFunctionDecl:
	default:
		return
	}
	effective, ok := declEffectiveVisibility(ctx, d.Symbol)
	if !ok {
		return
	}
	if !publicAPI(effective) && !publishedAPI(ctx, d.Symbol) {
		return
	}
	if n := len(ctx.ContainingDeclarations); n > 0 {
		if v, ok := declEffectiveVisibility(ctx, ctx.ContainingDeclarations[n-1].Symbol); ok && !publicAPI(v) {
			return
		}
	}
	if state != resolver.ExplicitApiDisabled {
		checkVisibilityModifier(ctx, state, d, r)
	}
	if real {
		mode := state
		if mode == resolver.ExplicitApiDisabled {
			mode = returnTypesState
		}
		checkExplicitReturnType(mode, d, r)
	}
}

// publicAPI is EffectiveVisibility.publicApi.
func publicAPI(v effectiveVisibility) bool {
	return v.Kind == evPublic || v.Kind == evProtected || v.Kind == evProtectedBound
}

// publishedAPI: the declaration or one of its containing classes is annotated with @PublishedApi.
func publishedAPI(ctx *Context, s Sym) bool {
	id := sema.StandardClassIDs().Annotations.PublishedApi
	has := func(as []sema.AnnotationValue) bool {
		for _, a := range as {
			if a.ClassId == id {
				return true
			}
		}
		return false
	}
	classChain := func(c sema.ClassId) bool {
		for next, ok := c, c != 0; ok; next, ok = next.Outer() {
			class, found := ctx.classLike(next)
			if !found {
				return false
			}
			if as, _ := class.Data().Annotations.Get(); has(as) {
				return true
			}
		}
		return false
	}
	switch s.Kind {
	case resolver.DeclClass:
		return classChain(s.Class.ClassId())
	case resolver.DeclCallable:
		as, _ := s.Callable.Data().Annotations.Get()
		return has(as) || classChain(s.Callable.Data().DispatchClass)
	}
	return false
}

func checkVisibilityModifier(ctx *Context, state resolver.ExplicitApiMode, d *DeclNode, r *Reporter) {
	hasVisibility := false
	if ctx.Tree != nil && !d.Decl.Source.Src.IsNone() {
		if list, ok := firstChildNode(ctx.Tree, syntax.NodeID(d.Decl.Source.Src), func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST }); ok {
			for m, ok := ctx.Tree.FirstChild(list); ok; m, ok = ctx.Tree.NextSibling(m) {
				switch ctx.Tree.Kind(m) {
				case syntax.PUBLIC_KEYWORD, syntax.PRIVATE_KEYWORD, syntax.PROTECTED_KEYWORD, syntax.INTERNAL_KEYWORD:
					hasVisibility = true
				}
			}
		}
	}
	if hasVisibility || explicitVisibilityIsNotRequired(ctx, d) {
		return
	}
	factory := "NO_EXPLICIT_VISIBILITY_IN_API_MODE_WARNING"
	if state == resolver.ExplicitApiStrict {
		factory = "NO_EXPLICIT_VISIBILITY_IN_API_MODE"
	}
	r.Report(d.Decl.Source, factory)
}

// explicitVisibilityIsNotRequired is explicitVisibilityIsNotRequired.
func explicitVisibilityIsNotRequired(ctx *Context, d *DeclNode) bool {
	switch k := d.Decl.Kind.(type) {
	case *hir.ConstructorDecl:
		if k.IsPrimary {
			return true
		}
	case *hir.AccessorDecl, *hir.ValueParameterDecl, *hir.AnonymousFunctionDecl:
		return true
	case *hir.PropertyDecl:
		if n := len(ctx.ContainingDeclarations); n > 0 {
			c := ctx.ContainingDeclarations[n-1]
			if cd, ok := c.Decl.Kind.(*hir.ClassDecl); ok && !cd.IsAnonymousObject && c.Symbol.Kind == resolver.DeclClass {
				if st, ok := c.Symbol.Class.Data().Status.Get(); (ok && st.Has(sema.StatusData)) || cd.ClassKind == sema.KindAnnotationClass {
					return true
				}
			}
		}
	case *hir.FunctionDecl:
	default:
		return false
	}
	c, ok := d.Callable()
	if !ok {
		return false
	}
	if st, ok := c.Data().Status.Get(); ok && st.Has(sema.StatusOverride) {
		return true
	}
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		return k.IsLocal
	case *hir.PropertyDecl:
		return k.IsLocal
	case *hir.ConstructorDecl:
		return k.IsLocal
	}
	return false
}

// checkExplicitReturnType is checkExplicitReturnType.
func checkExplicitReturnType(state resolver.ExplicitApiMode, d *DeclNode, r *Reporter) {
	var returnType sema.TypeRefId
	switch k := d.Decl.Kind.(type) {
	case *hir.PropertyDecl:
		returnType = k.ReturnType
	case *hir.FunctionDecl:
		if !k.HasExpressionBody {
			return
		}
		returnType = k.ReturnType
	default:
		return
	}
	tr := d.Arena.TypeRef(returnType)
	if _, implicit := tr.Kind.(*hir.ImplicitTypeRef); tr.Source.Kind == sema.SrcReal && !tr.Source.Src.IsNone() && !implicit {
		return
	}
	factory := "NO_EXPLICIT_RETURN_TYPE_IN_API_MODE_WARNING"
	if state == resolver.ExplicitApiStrict {
		factory = "NO_EXPLICIT_RETURN_TYPE_IN_API_MODE"
	}
	r.Report(d.Decl.Source, factory)
}

// ---- crates/kestrel_resolve/src/checkers/expression/java_nullability (kotlinc 2.4.21
// Fir*JavaNullabilityWarningChecker).

func enhancementWarnings(c sema.CallableSymbol) *firjava.EnhancementWarnings {
	if i := firjava.EnhancedMemberInfoOf(c); i != nil {
		return i.Warnings
	}
	return nil
}

func mentionsTypeParameters(t sema.TypeId) bool {
	return ts.Contains(t, func(x sema.TypeId) bool { return x.Kind() == sema.KTypeParameter })
}

// enhancedActual is the warning type of the Java member e calls or reads (0: none).
func enhancedActual(e ExprNode) sema.TypeId {
	e = unwrapSmartcastNode(e)
	c := resolvedCallable(e)
	if c == 0 {
		return 0
	}
	w := enhancementWarnings(c)
	if w == nil || w.ReturnType == 0 || mentionsTypeParameters(w.ReturnType) {
		return 0
	}
	return w.ReturnType
}

// recombineEnhanced is EnhancedForWarningConeSubstitutor on t whose lower bound is enhanced
// for warnings to w.
func recombineEnhanced(c ts.Context, t, w sema.TypeId) sema.TypeId {
	if t.Kind() != sema.KFlexible {
		return w
	}
	upper := t.Value().Upper
	if !w.IsMarkedNullable() {
		upper = c.WithNullability(upper, false)
	}
	return c.ConeFlexibleOrSimpleType(w, upper, false)
}

// explicitTypeArgumentReplacement is the explicit type argument a type was made flexible from
// before 2.4 (ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute with relevantFeature
// DontMakeExplicitNullableJavaTypeArgumentsFlexible; 0: none).
func explicitTypeArgumentReplacement(t sema.TypeId) sema.TypeId {
	if a := t.Attrs(); a != nil && a.ExplicitTypeArgument != 0 && a.Flags&sema.AttrExplicitTypeArgumentFeature != 0 {
		return a.ExplicitTypeArgument
	}
	return 0
}

// isExplicitTypeArgumentMadeFlexibleSynthetically is isExplicitTypeArgumentMadeFlexibleSynthetically.
func isExplicitTypeArgumentMadeFlexibleSynthetically(t sema.TypeId) bool {
	return explicitTypeArgumentReplacement(t.LowerBoundIfFlexible()) != 0
}

// explicitTypeArgumentSubstitutor is the part of EnhancedForWarningConeSubstitutor(
// useExplicitTypeArgumentIfMadeFlexibleSyntheticallyWithFeature =
// DontMakeExplicitNullableJavaTypeArgumentsFlexible) for explicit type arguments (the
// enhancements of Java members are applied by recombineEnhanced).
var explicitTypeArgumentSubstitutor = ts.NewFuncSubstitutor(func(self ts.Substitutor, c ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	if t.Kind() == sema.KFlexible {
		d := t.Value()
		if ts.IsTrivialFlexible(t) && explicitTypeArgumentReplacement(d.Lower) == 0 && explicitTypeArgumentReplacement(d.Upper) == 0 {
			return 0, false
		}
		lower, lok := self.SubstituteOrNull(c, d.Lower)
		upper, uok := self.SubstituteOrNull(c, d.Upper)
		if !lok && !uok {
			return 0, false
		}
		if !lok {
			lower = d.Lower
		}
		if !uok {
			upper = d.Upper
		}
		return c.ConeFlexibleOrSimpleType(lower, upper, false), true
	}
	if r := explicitTypeArgumentReplacement(t); r != 0 {
		return ts.SubstituteOrSelf(self, c, r), true
	}
	return 0, false
})

// checkEnhancedTypeMismatch is checkExpressionForEnhancedTypeMismatch (0: none).
func checkEnhancedTypeMismatch(ctx *Context, e ExprNode, expected, expectedEnhanced sema.TypeId, r *Reporter) {
	actual := e.Expr.Ty
	if expected == 0 || actual == 0 || actual.IsError() || expected.IsError() {
		return
	}
	c := ctx.Types()
	// getEnhancedTypesForComparison: the types enhanced for warnings, or no check when neither
	// side changes.
	ea := enhancedActual(e)
	a, x := actual, expected
	changed := false
	if ea != 0 {
		a, changed = recombineEnhanced(c, actual, ea), true
	}
	if expectedEnhanced != 0 {
		x, changed = recombineEnhanced(c, expected, expectedEnhanced), true
	}
	if t, ok := explicitTypeArgumentSubstitutor.SubstituteOrNull(c, a); ok {
		a, changed = t, true
	}
	if t, ok := explicitTypeArgumentSubstitutor.SubstituteOrNull(c, x); ok {
		x, changed = t, true
	}
	if !changed {
		return
	}
	if !isSubtypeOf(ctx, a, x) && isSubtypeOf(ctx, actual, expected) {
		factory := "TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS"
		if isExplicitTypeArgumentMadeFlexibleSynthetically(actual) || isExplicitTypeArgumentMadeFlexibleSynthetically(expected) {
			factory = "NULLABILITY_MISMATCH_BASED_ON_EXPLICIT_TYPE_ARGUMENTS_FOR_JAVA"
		}
		rr := resolver.NewTypeRenderer([]sema.TypeId{a, x})
		r.Report(e.Expr.Source, factory, rr.Render(a), rr.Render(x), explicitTypeArgumentSuffix(actual, expected))
	}
}

// explicitTypeArgumentSuffix is buildSuffix for the explicit type argument case (the
// enhancement-for-warning deprecations are not modeled: "").
func explicitTypeArgumentSuffix(actual, expected sema.TypeId) string {
	if isExplicitTypeArgumentMadeFlexibleSynthetically(actual) || isExplicitTypeArgumentMadeFlexibleSynthetically(expected) {
		return deprecationWarningSuffix(ts.DontMakeExplicitNullableJavaTypeArgumentsFlexible)
	}
	return ""
}

// qualifiedAccessJavaNullabilityWarningChecker is FirQualifiedAccessJavaNullabilityWarningChecker.
func qualifiedAccessJavaNullabilityWarningChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Resolved == nil || !k.Resolved.HasArgumentMapping {
		return
	}
	callee := resolvedCallable(*e)
	if callee == 0 {
		return
	}
	sig, ok := callee.Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	warnings := enhancementWarnings(callee)
	for _, m := range k.Resolved.ArgumentMapping {
		arg := e.at(m.Expr)
		if f, ok := arg.Expr.Kind.(*hir.AnonymousFunctionExpr); ok {
			if d, ok := arg.Arena.Decl(f.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && d.IsLambda {
				continue
			}
		}
		if int(m.Parameter) >= len(sig.ValueParameters) {
			continue
		}
		var expectedEnhanced sema.TypeId
		if warnings != nil && int(m.Parameter) < len(warnings.ValueParameters) {
			if t := warnings.ValueParameters[m.Parameter]; t != 0 && !mentionsTypeParameters(t) {
				expectedEnhanced = t
			}
		}
		expected := sig.ValueParameters[m.Parameter].Type
		if mentionsTypeParameters(expected) {
			expected = 0
		}
		checkEnhancedTypeMismatch(ctx, arg, expected, expectedEnhanced, r)
	}
}

// throwJavaNullabilityWarningChecker is FirThrowJavaNullabilityWarningChecker.
func throwJavaNullabilityWarningChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if k, ok := e.Expr.Kind.(*hir.Throw); ok {
		checkEnhancedTypeMismatch(ctx, e.at(k.Exception), sema.ClassType(sema.StandardClassIDs().Throwable, nil, false), 0, r)
	}
}

// assignmentJavaNullabilityWarningChecker is FirAssignmentJavaNullabilityWarningChecker.
func assignmentJavaNullabilityWarningChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if k, ok := e.Expr.Kind.(*hir.Assignment); ok {
		checkEnhancedTypeMismatch(ctx, e.at(k.RValue), e.Arena.Expr(k.LValue).Ty, 0, r)
	}
}

// conditionJavaNullabilityWarningChecker checks conditions (checkConditionForEnhancedTypeMismatch).
func conditionJavaNullabilityWarningChecker(ctx *Context, e *ExprNode, r *Reporter) {
	boolean := ts.Standard().Boolean
	switch k := e.Expr.Kind.(type) {
	case *hir.BooleanOperator:
		checkEnhancedTypeMismatch(ctx, e.at(k.Left), boolean, 0, r)
		checkEnhancedTypeMismatch(ctx, e.at(k.Right), boolean, 0, r)
	case *hir.While:
		checkEnhancedTypeMismatch(ctx, e.at(k.Condition), boolean, 0, r)
	case *hir.DoWhile:
		checkEnhancedTypeMismatch(ctx, e.at(k.Condition), boolean, 0, r)
	case *hir.When:
		for _, b := range k.Branches {
			c := e.at(b.Condition)
			if _, isElse := c.Expr.Kind.(*hir.ElseIfTrue); !isElse {
				checkEnhancedTypeMismatch(ctx, c, boolean, 0, r)
			}
		}
	}
}

// returnJavaNullabilityWarningChecker is FirReturnJavaNullabilityWarningChecker.
func returnJavaNullabilityWarningChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Return)
	if !ok || k.Target.Kind == hir.ReturnError {
		return
	}
	ref := k.Target.Function
	arena := e.Arena
	if ref.IsFile {
		arena = Arena{A: &ctx.File.Arena}
	}
	var expected sema.TypeId
	if f, ok := arena.Decl(ref.Id).Kind.(*hir.AnonymousFunctionDecl); ok {
		if f.Resolved != nil {
			if args := f.Resolved.FunctionType.TypeArguments(); len(args) > 0 {
				expected, _ = args[len(args)-1].TypeOrNone()
			}
		}
	} else if s := ctx.SymbolOf(arena, ref.Id); s.Kind == resolver.DeclCallable {
		expected, _ = s.Callable.Data().ReturnType.Get()
	}
	checkEnhancedTypeMismatch(ctx, e.at(k.Result), expected, 0, r)
}

// propertyJavaNullabilityWarningChecker is FirPropertyJavaNullabilityWarningChecker.
func propertyJavaNullabilityWarningChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || !d.Arena.TypeRef(p.ReturnType).Source.IsReal() || p.Initializer == nil {
		return
	}
	init, ok := codeRoot(ctx, d.Arena, *p.Initializer)
	if !ok {
		return
	}
	var expected sema.TypeId
	if c, ok := d.Callable(); ok {
		expected, _ = c.Data().ReturnType.Get()
	}
	if expected == 0 {
		expected = d.Arena.TypeRef(p.ReturnType).Ty
	}
	checkEnhancedTypeMismatch(ctx, init, expected, 0, r)
}
