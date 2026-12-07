package checkers

// Port of the small checkers of crates/kestrel_resolve/src/checkers:
// declaration/{anonymous_function_type_parameters,property_from_parameter,mixed_functional_types},
// expression/{trim_margin,projections_on_non_class_type_argument,division_by_zero,
// recursive_problem} and types/definitely_not_nullable (kotlinc 2.4.21 checkers of the same
// names).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// anonymousFunctionTypeParametersChecker is FirAnonymousFunctionTypeParametersChecker.
func anonymousFunctionTypeParametersChecker(_ *Context, d *DeclNode, r *Reporter) {
	if f, ok := d.Decl.Kind.(*hir.AnonymousFunctionDecl); ok && len(f.TypeParameters) > 0 {
		r.Report(d.Decl.Source, "TYPE_PARAMETERS_NOT_ALLOWED")
	}
}

// propertyFromParameterChecker is FirPropertyFromParameterChecker.
func propertyFromParameterChecker(_ *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.FromParameter == 0 || !d.Decl.Source.IsDesugared(sema.DPropertyFromParameter) {
		return
	}
	if d.Decl.Modifiers.Has(hir.ModAbstract) {
		r.Report(d.Decl.Source, "ABSTRACT_PROPERTY_IN_PRIMARY_CONSTRUCTOR_PARAMETERS")
	}
}

// resolvedCallee is the resolved callable callee of a call (0: none).
func resolvedCallee(k *hir.Call) sema.CallableSymbol {
	if k.Callee.Kind == hir.RefResolvedNamed && k.Callee.ResolvedSymbol.Kind == hir.SymCallable {
		return k.Callee.ResolvedSymbol.Callable
	}
	return 0
}

// trimMarginBlankPrefixChecker is FirTrimMarginBlankPrefixChecker.
func trimMarginBlankPrefixChecker(_ *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok {
		return
	}
	callee := resolvedCallee(k)
	if callee == 0 {
		return
	}
	id := memberscope.OriginalOrSelf(callee).Data().Id
	if id.Name.String() != "trimMargin" || id.Package.String() != "kotlin.text" || id.Class != 0 || len(k.Arguments) != 1 {
		return
	}
	l, ok := e.Arena.Expr(k.Arguments[0].Expr).Kind.(*hir.Literal)
	if ok && l.Value.Kind == hir.ValString && strings.TrimSpace(l.Value.S) == "" {
		r.Report(e.Expr.Source, "TRIM_MARGIN_BLANK_PREFIX")
	}
}

// projectionsOnNonClassTypeArgumentChecker is FirProjectionsOnNonClassTypeArgumentChecker.
func projectionsOnNonClassTypeArgumentChecker(_ *Context, e *ExprNode, r *Reporter) {
	var args []hir.TypeProjectionRef
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		args = k.TypeArguments
	case *hir.Call:
		args = k.TypeArguments
	case *hir.CallableReference:
		args = k.TypeArguments
	default:
		return
	}
	for _, a := range args {
		switch a.Kind {
		case hir.ProjStar:
			r.Report(a.Source, "PROJECTION_ON_NON_CLASS_TYPE_ARGUMENT")
		case hir.ProjIn, hir.ProjOut:
			r.ReportStrategy(a.Source, "PROJECTION_ON_NON_CLASS_TYPE_ARGUMENT", resolver.StrategyVarianceModifier)
		}
	}
}

// divisionByZeroChecker is FirDivisionByZeroChecker.
func divisionByZeroChecker(_ *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || len(k.Arguments) != 1 {
		return
	}
	callee := resolvedCallee(k)
	if callee == 0 {
		return
	}
	l, ok := e.Arena.Expr(k.Arguments[0].Expr).Kind.(*hir.Literal)
	if !ok {
		return
	}
	zero := false
	switch l.Value.Kind {
	case hir.ValInteger:
		zero = l.Value.I == 0
	case hir.ValFloat, hir.ValDouble:
		zero = l.Value.F == 0
	}
	if !zero {
		return
	}
	if id := callee.Data().Id; id.Name.String() == "div" && id.Package.String() == "kotlin" {
		r.Report(e.Expr.Source, "DIVISION_BY_ZERO")
	}
}

// definitelyNotNullableChecker is FirDefinitelyNotNullableChecker.
func definitelyNotNullableChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	k, ok := t.TypeRef.Kind.(*hir.IntersectionTypeRef)
	if !ok {
		return
	}
	if k.Nullable {
		r.Report(t.TypeRef.Source, "NULLABLE_ON_DEFINITELY_NOT_NULLABLE")
	}
	valid := true
	// isLeftValidForDefinitelyNotNullable: a type parameter type that is not marked nullable and
	// can be null. A nested intersection (`List<String & Any> & Any`, `F & (Any & String)`) has no
	// resolved type here: its left component is invalid unless it names a type parameter in
	// scope (whose bounds are then not known: not reported).
	if t.Ty == 0 {
		valid = leftMayNameTypeParameter(ctx, t.Arena, k.Left)
	}
	if t.Ty != 0 {
		switch t.Ty.Kind() {
		case sema.KDefinitelyNotNull:
			o := t.Ty.Value().Lower
			valid = o.Kind() == sema.KTypeParameter && !o.IsMarkedNullable() && ctx.Types().CanBeNull(o, false)
		case sema.KError:
			e := t.Ty.Data().Error()
			valid = !(e.Tag == sema.ErrOther && e.Text == "forbidden intersection")
		}
	}
	if !valid {
		r.Report(t.Arena.TypeRef(k.Left).Source, "INCORRECT_LEFT_COMPONENT_OF_INTERSECTION")
	}
}

// recursiveProblemChecker is FirRecursiveProblemChecker.
func recursiveProblemChecker(_ *Context, e *ExprNode, r *Reporter) {
	if !e.Expr.Source.IsReal() {
		return
	}
	switch e.Expr.Kind.(type) {
	case *hir.Assignment, *hir.AugmentedAssignment, *hir.IndexedAccessAugmentedAssignment, *hir.While, *hir.DoWhile:
		return
	}
	if e.Expr.Ty != 0 && hasRecursion(e.Expr.Ty) {
		r.Report(e.Expr.Source, "TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM")
	}
}

func hasRecursion(t sema.TypeId) bool {
	switch t.Kind() {
	case sema.KError:
		return t.Data().Error().Tag == sema.ErrRecursionInImplicitTypes
	case sema.KClass:
		for _, a := range t.TypeArguments() {
			if x, ok := a.TypeOrNone(); ok && hasRecursion(x) {
				return true
			}
		}
	}
	return false
}

// mixedFunctionalTypesInSupertypesChecker is FirMixedFunctionalTypesInSupertypesChecker.
func mixedFunctionalTypesInSupertypesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.ClassDecl); !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	function, suspend := false, false
	visited := []sema.ClassSymbol{class}
	stack := []sema.ClassSymbol{class}
	tc := ctx.Types()
	for len(stack) > 0 {
		c := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		for _, t := range ctx.R.Supertypes(c) {
			t = tc.FullyExpandedType(t)
			if k, ok := tc.FunctionTypeKind(t); ok {
				switch k.NonReflectKind() {
				case sema.FunctionKind:
					function = true
				case sema.SuspendFunctionKind:
					suspend = true
				}
			}
			if t.Kind() == sema.KClass {
				if s, ok := ctx.classLike(t.ClassId()); ok && !slices.Contains(visited, s) {
					visited = append(visited, s)
					stack = append(stack, s)
				}
			}
		}
	}
	if function && suspend {
		r.Report(d.Decl.Source, "MIXING_SUSPEND_AND_NON_SUSPEND_SUPERTYPES")
	}
}

// leftMayNameTypeParameter: the type ref is a plain non-nullable name of a type parameter of a
// containing declaration.
func leftMayNameTypeParameter(ctx *Context, a Arena, id sema.TypeRefId) bool {
	u, ok := a.TypeRef(id).Kind.(*hir.UserTypeRef)
	if !ok || u.Nullable || len(u.Qualifier) != 1 || len(u.Qualifier[0].TypeArguments) != 0 {
		return false
	}
	name := u.Qualifier[0].Name
	for _, c := range ctx.ContainingDeclarations {
		var params []sema.DeclId
		switch k := c.Decl.Kind.(type) {
		case *hir.FunctionDecl:
			params = k.TypeParameters
		case *hir.ClassDecl:
			params = k.TypeParameters
		case *hir.PropertyDecl:
			params = k.TypeParameters
		case *hir.TypeAliasDecl:
			params = k.TypeParameters
		}
		for _, p := range params {
			if c.Arena.Decl(p).Name == name {
				return true
			}
		}
	}
	return false
}
