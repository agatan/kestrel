package checkers

// Ports of crates/kestrel_resolve/src/checkers/expression/{equality, cast_operators,
// java_generic_variance} (kotlinc 2.4.21 FirEqualityCompatibilityChecker,
// FirCastOperatorsChecker, FirJavaGenericVarianceViolationTypeChecker).

import (
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

type equalityApplicability uint8

const (
	eqApplicable equalityApplicability = iota
	eqGenerallyInapplicable
	eqInapplicableAsEnums
	eqInapplicableAsIdentityLess
)

// equalityCompatibilityChecker is FirEqualityCompatibilityChecker.
func equalityCompatibilityChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Equality)
	if !ok {
		return
	}
	l, ok1 := toArgumentInfo(ctx, e.at(k.Left))
	rt, ok2 := toArgumentInfo(ctx, e.at(k.Right))
	if !ok1 || !ok2 {
		return
	}
	checkSenselessness(ctx, l.smartCastType, rt.smartCastType, k.Op, e, r)
	anySmartCast := l.isSmartCast() || rt.isSmartCast()
	lo, ro := toTypeInfo(ctx, l.originalType), toTypeInfo(ctx, rt.originalType)
	if a := checkEqualityApplicability(ctx, k.Op, &lo, &ro); a != eqApplicable {
		missedByK1 := isCaseMissedByK1Intersector(&lo, &ro) && isCaseMissedByAdditionalK1IncompatibleEnumsCheck(ctx, l.originalType, rt.originalType)
		replicateK1 := !supports(ctx, FeatureReportErrorsForComparisonOperators)
		reportEqualityInapplicability(ctx, e, a, k.Op, missedByK1 && replicateK1, &lo, &ro, l.userType, rt.userType, r)
		return
	}
	if !anySmartCast {
		return
	}
	ls, rs := toTypeInfo(ctx, l.smartCastType), toTypeInfo(ctx, rt.smartCastType)
	if a := checkEqualityApplicability(ctx, k.Op, &ls, &rs); a != eqApplicable {
		reportEqualityInapplicability(ctx, e, a, k.Op, true, &ls, &rs, l.userType, rt.userType, r)
	}
}

func checkEqualityApplicability(ctx *Context, op hir.EqualityOperator, l, r *typeInfo) equalityApplicability {
	switch op {
	case hir.OpEq, hir.OpNotEq:
		if (l.isBuiltin || r.isBuiltin || l.isInlineValue || r.isInlineValue) && shouldReportAsPerRules1(ctx, l, r) {
			return equalityInapplicabilityFor(l, r)
		}
		return eqApplicable
	}
	oneIsNotNull := !ts.IsMarkedOrFlexiblyNullable(l.ty) || !ts.IsMarkedOrFlexiblyNullable(r.ty)
	switch {
	case ts.IsNullableNothing(l.ty) || ts.IsNullableNothing(r.ty):
		return eqApplicable
	case l.isIdentityLess() || r.isIdentityLess():
		return eqInapplicableAsIdentityLess
	case oneIsNotNull && shouldReportAsPerRules1(ctx, l, r):
		return equalityInapplicabilityFor(l, r)
	}
	return eqApplicable
}

func equalityInapplicabilityFor(l, r *typeInfo) equalityApplicability {
	if isCaseMissedByK1Intersector(l, r) && (l.isEnumClass || r.isEnumClass) {
		return eqInapplicableAsEnums
	}
	return eqGenerallyInapplicable
}

func equalityOperatorText(op hir.EqualityOperator) string {
	switch op {
	case hir.OpEq:
		return "=="
	case hir.OpNotEq:
		return "!="
	case hir.OpIdentity:
		return "==="
	}
	return "!=="
}

func reportEqualityInapplicability(ctx *Context, e *ExprNode, a equalityApplicability, op hir.EqualityOperator, forceWarning bool, l, r *typeInfo, lUser, rUser sema.TypeId, rep *Reporter) {
	rr := resolver.NewTypeRenderer([]sema.TypeId{lUser, rUser})
	lt, rt := rr.Render(lUser), rr.Render(rUser)
	source := e.Expr.Source
	reportErrors := supports(ctx, FeatureReportErrorsForComparisonOperators)
	switch a {
	case eqInapplicableAsIdentityLess:
		bothPrimitives := l.isNotNullPrimitive() && r.isNotNullPrimitive()
		sameTypes := l.ty.ClassId() == r.ty.ClassId()
		relax := (l.isPrimitive || r.isPrimitive) && areRelated(ctx, l, r) && !reportErrors
		boxing := func(a, b *typeInfo) bool {
			return a.isNotNullPrimitive() && !b.isNotNullPrimitive() && isSubtypeOf(ctx, a.ty, b.ty)
		}
		name := "FORBIDDEN_IDENTITY_EQUALS"
		switch {
		case sameTypes && bothPrimitives:
			name = "DEPRECATED_IDENTITY_EQUALS"
		case boxing(l, r) || boxing(r, l):
			name = "IMPLICIT_BOXING_IN_IDENTITY_EQUALS"
		case forceWarning || relax:
			name = "FORBIDDEN_IDENTITY_EQUALS_WARNING"
		}
		rep.Report(source, name, lt, rt)
	case eqInapplicableAsEnums:
		bothNullableEnums := l.isNullableEnum() && r.isNullableEnum()
		intersections := l.ty.Kind() == sema.KIntersection || r.ty.Kind() == sema.KIntersection
		relax := (bothNullableEnums || intersections) && !reportErrors
		name := "INCOMPATIBLE_ENUM_COMPARISON_ERROR"
		if forceWarning || relax {
			name = "INCOMPATIBLE_ENUM_COMPARISON"
		}
		rep.Report(source, name, lt, rt)
	case eqGenerallyInapplicable:
		if !source.IsReal() {
			name := "INCOMPATIBLE_TYPES"
			if forceWarning {
				name = "INCOMPATIBLE_TYPES_WARNING"
			}
			rep.Report(source, name, lt, rt)
			return
		}
		name := "EQUALITY_NOT_APPLICABLE"
		if forceWarning {
			name = "EQUALITY_NOT_APPLICABLE_WARNING"
		}
		rep.Report(source, name, equalityOperatorText(op), lt, rt)
	default:
		panic("checkers: applicable comparisons are not reported")
	}
}

// checkSenselessness is checkSenselessness.
func checkSenselessness(ctx *Context, l, r sema.TypeId, op hir.EqualityOperator, e *ExprNode, rep *Reporter) {
	var ty sema.TypeId
	switch {
	case ts.IsNullableNothing(r):
		ty = l
	case ts.IsNullableNothing(l):
		ty = r
	default:
		return
	}
	if ty.IsError() {
		return
	}
	positive := op == hir.OpEq || op == hir.OpIdentity
	var compareResult bool
	switch {
	case ts.IsNullableNothing(ty):
		compareResult = positive
	case !ctx.Types().IsNullableType(ty):
		compareResult = !positive
	default:
		return
	}
	src := e.Expr.Source.Src
	isBinary := !src.IsNone() && ctx.Tree != nil && ctx.Tree.Kind(syntax.NodeID(src)) == syntax.BINARY_EXPRESSION
	if !isBinary && ty == l && !compareResult {
		rep.Report(e.Expr.Source, "SENSELESS_NULL_IN_WHEN")
	} else {
		rep.Report(e.Expr.Source, "SENSELESS_COMPARISON", strconv.FormatBool(compareResult))
	}
}

type castApplicability uint8

const (
	castApplicable castApplicability = iota
	castImpossibleCast
	castImpossibleIsCheck
	castUselessCast
	castUselessIsCheck
	castErased
)

// castOperatorsChecker is FirCastOperatorsChecker.
func castOperatorsChecker(ctx *Context, e *ExprNode, rep *Reporter) {
	k, ok := e.Expr.Kind.(*hir.TypeOperatorCall)
	if !ok {
		return
	}
	conversionType := e.Arena.TypeRef(k.TypeRef).Ty
	if conversionType == 0 {
		return
	}
	l, ok := toArgumentInfo(ctx, e.at(k.Argument))
	if !ok {
		return
	}
	r := finalApproximationOrSelf(ctx, fullyExpanded(ctx, conversionType))
	if r.Kind() == sema.KDynamic {
		rep.Report(e.Arena.TypeRef(k.TypeRef).Source, "DYNAMIC_NOT_ALLOWED")
	}
	rUserType := finalApproximationOrSelf(ctx, conversionType)
	isSmartCast := l.isSmartCast()
	lo, ri := toTypeInfo(ctx, l.originalType), toTypeInfo(ctx, r)
	switch a := checkGeneralApplicability(ctx, e, k.Op, &lo, &ri); {
	case a == castApplicable:
	case (a == castErased || a == castUselessCast) && isSmartCast:
	default:
		reportCastInapplicability(ctx, e, k.Op, k.TypeRef, a, &l, r, rUserType, false, rep)
		return
	}
	if !isSmartCast {
		return
	}
	ls := toTypeInfo(ctx, l.smartCastType)
	if a := checkGeneralApplicability(ctx, e, k.Op, &ls, &ri); a != castApplicable {
		reportCastInapplicability(ctx, e, k.Op, k.TypeRef, a, &l, r, rUserType, true, rep)
	}
}

func checkGeneralApplicability(ctx *Context, e *ExprNode, op hir.TypeOperator, l, r *typeInfo) castApplicability {
	switch op {
	case hir.OpIs, hir.OpNotIs:
		if a := checkCastErased(ctx, l, r); a != castApplicable {
			return a
		}
		return checkAnyApplicability(ctx, e, op, l, r, castImpossibleIsCheck, castUselessIsCheck)
	}
	nullableNothingWithNotNull := (!ts.IsMarkedOrFlexiblyNullable(l.ty) && ts.IsNullableNothing(r.ty)) || (ts.IsNullableNothing(l.ty) && !ts.IsMarkedOrFlexiblyNullable(r.ty))
	switch {
	case ts.IsNothing(l.ty):
		return castApplicable
	case ts.IsNothing(r.ty):
		return castImpossibleCast
	case nullableNothingWithNotNull:
		if op == hir.OpSafeAs {
			return castUselessCast
		}
		return castImpossibleCast
	}
	if a := checkAnyApplicability(ctx, e, op, l, r, castImpossibleCast, castUselessCast); a != castApplicable {
		return a
	}
	return checkCastErased(ctx, l, r)
}

func checkCastErased(ctx *Context, l, r *typeInfo) castApplicability {
	allowedInContract := ctx.IsContractBody && supports(ctx, FeatureAllowCheckForErasedTypesInContracts)
	if !allowedInContract && isCastErased(ctx, l.directType, r.directType) {
		return castErased
	}
	return castApplicable
}

func checkAnyApplicability(ctx *Context, e *ExprNode, op hir.TypeOperator, l, r *typeInfo, impossible, useless castApplicability) castApplicability {
	switch {
	case isRefinementUseless(ctx, e, op, l.directType.UpperBoundIfFlexible(), r.directType):
		return useless
	case shouldReportAsPerRules1(ctx, l, r):
		return impossible
	}
	return castApplicable
}

// isRefinementUseless is isRefinementUseless.
func isRefinementUseless(ctx *Context, e *ExprNode, op hir.TypeOperator, lhs, target sema.TypeId) bool {
	if lhs.IsError() || target.IsError() {
		return false
	}
	k, ok := e.Expr.Kind.(*hir.TypeOperatorCall)
	if !ok {
		return false
	}
	switch op {
	case hir.OpAs, hir.OpSafeAs:
		arg := e.at(k.Argument)
		if _, ok := arg.Expr.Kind.(*hir.Call); ok {
			if f := resolvedCallable(arg); f != 0 && isFunctionForExpectTypeFromCastFeature(f) {
				return false
			}
		}
		refined := target
		if op == hir.OpSafeAs && ts.IsMarkedOrFlexiblyNullable(lhs) {
			refined = ctx.Types().WithNullability(target, true)
		}
		return ts.EqualTypesCtx(ctx.Types(), lhs, refined, false, false)
	}
	return isUpcast(ctx, lhs, target)
}

// isFunctionForExpectTypeFromCastFeature is FirFunctionSymbol.isFunctionForExpectTypeFromCastFeature.
func isFunctionForExpectTypeFromCastFeature(f sema.CallableSymbol) bool {
	d := f.Data()
	if len(d.TypeParameters) != 1 {
		return false
	}
	param := d.TypeParameters[0]
	ret, ok := d.ReturnType.Get()
	if !ok {
		return false
	}
	isParam := func(t sema.TypeId) bool {
		l := t.LowerBoundIfFlexible()
		return l.Kind() == sema.KTypeParameter && l.Value().Param == param
	}
	if !isParam(ret) {
		return false
	}
	mentions := func(t sema.TypeId) bool { return ts.Contains(t, isParam) }
	sig, ok := d.Signature.Get()
	if !ok || sig == nil {
		return false
	}
	for _, p := range sig.ValueParameters {
		if mentions(p.Type) {
			return false
		}
	}
	if sig.Receiver != 0 && mentions(sig.Receiver) {
		return false
	}
	for _, p := range sig.ContextParameters {
		if mentions(p.Type) {
			return false
		}
	}
	return true
}

func reportCastInapplicability(ctx *Context, e *ExprNode, op hir.TypeOperator, typeRef sema.TypeRefId, a castApplicability, l *argumentInfo, r, rUserType sema.TypeId, forceWarning bool, rep *Reporter) {
	c := ctx.Types()
	bothNullable := c.CanBeNull(l.smartCastType, false) && c.CanBeNull(r, false)
	dfaWarnings := supports(ctx, FeatureEnableDfaWarningsInK2)
	source := e.Expr.Source
	switch a {
	case castImpossibleCast:
		if !dfaWarnings {
			return
		}
		switch {
		case bothNullable:
			name := "UNSAFE_CAST_RELYING_ON_NULL"
			if op == hir.OpSafeAs {
				name = "SAFE_CAST_RELYING_ON_NULL"
			}
			rep.Report(source, name)
		case isClassLikePrimitiveNumber(l.userType) && isClassLikePrimitiveNumber(r):
			rep.Report(source, "NUMERIC_CAST_NEVER_SUCCEEDS_BUT_CAN_BE_REPLACED_WITH_TO_CALL", renderType(r))
		default:
			rep.Report(source, "CAST_NEVER_SUCCEEDS")
		}
	case castUselessCast:
		if !dfaWarnings {
			return
		}
		if hasIntegerLiteralTypeAmbiguity(l.argument) {
			rep.Report(source, "INTEGER_LITERAL_CAST_INSTEAD_OF_TO_CALL", renderType(r))
		} else {
			rep.Report(source, "USELESS_CAST")
		}
	case castImpossibleIsCheck:
		if forceWarning && ctx.Settings.CompilerBefore(2, 4, 0) {
			rep.Report(source, "USELESS_IS_CHECK", strconv.FormatBool(op != hir.OpIs))
			return
		}
		isAlwaysTrue := op != hir.OpIs
		value := isAlwaysTrue
		base := "IMPOSSIBLE_IS_CHECK"
		if bothNullable {
			value, base = !isAlwaysTrue, "IMPOSSIBLE_IS_CHECK_RELYING_ON_NULL"
		}
		var chosen *resolver.Factory
		if forceWarning {
			chosen = resolver.FactoryNamed(base + "_WARNING")
		} else {
			chosen = resolver.ChooseDeprecationFactory(base, ctx.Language())
		}
		rep.Report(source, chosen.Name, strconv.FormatBool(value))
	case castUselessIsCheck:
		if !isLastBranchOfExhaustiveWhen(ctx, e, l) {
			rep.Report(source, "USELESS_IS_CHECK", strconv.FormatBool(op == hir.OpIs))
		}
	case castErased:
		if op == hir.OpAs || op == hir.OpSafeAs {
			rr := resolver.NewTypeRenderer([]sema.TypeId{l.userType, rUserType})
			rep.Report(source, "UNCHECKED_CAST", rr.Render(l.userType), rr.Render(rUserType))
		} else {
			rep.Report(e.Arena.TypeRef(typeRef).Source, "CANNOT_CHECK_FOR_ERASED", renderType(rUserType))
		}
	default:
		panic("checkers: applicable casts are not reported")
	}
}

func isClassLikePrimitiveNumber(t sema.TypeId) bool {
	return t.Kind() == sema.KClass && ts.IsPrimitiveNumberOrUnsignedNumberType(t)
}

// isLastBranchOfExhaustiveWhen: the check is the condition of the last branch of an exhaustive
// when with more than one branch.
func isLastBranchOfExhaustiveWhen(ctx *Context, e *ExprNode, l *argumentInfo) bool {
	n := len(ctx.containingExprs)
	if n < 2 {
		return false
	}
	w, ok := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(*hir.When)
	if !ok || w.Exhaustiveness == nil || !w.Exhaustiveness.IsExhaustive() || len(w.Branches) == 0 {
		return false
	}
	if w.Branches[len(w.Branches)-1].Condition != e.Id {
		return false
	}
	if t := l.argument.Expr.Ty; t != 0 && ts.IsNothing(t) {
		return false
	}
	return len(w.Branches) > 1
}

// javaGenericVarianceViolationTypeChecker is FirJavaGenericVarianceViolationTypeChecker.
func javaGenericVarianceViolationTypeChecker(ctx *Context, e *ExprNode, rep *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Resolved == nil {
		return
	}
	callee := resolvedCallable(*e)
	if callee == 0 || (callee.Kind() != sema.CallableFunction && callee.Kind() != sema.CallableConstructor) || !calls.IsJavaOrEnhancement(callee) {
		return
	}
	if !k.Resolved.HasArgumentMapping {
		return
	}
	sig, ok := callee.Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	params := calls.TypeParametersOf(callee, ctx.classLike)
	var subst []ts.ParamSubstitution
	for i, p := range params {
		if i >= len(k.Resolved.TypeArguments) {
			break
		}
		if t, ok := k.Resolved.TypeArguments[i].TypeOrNone(); ok {
			subst = append(subst, ts.ParamSubstitution{Param: p, Type: t})
		}
	}
	substitutor := ts.CreateSubstitutorByMap(subst, false)
	c := ctx.Types()
	for _, m := range k.Resolved.ArgumentMapping {
		if int(m.Parameter) >= len(sig.ValueParameters) {
			continue
		}
		expected := substitutor.SubstituteOrSelf(c, sig.ValueParameters[m.Parameter].Type)
		if expected.Kind() != sema.KFlexible {
			continue
		}
		lower, upper := expected.Value().Lower, expected.Value().Upper
		if len(lower.TypeArguments()) == 0 {
			continue
		}
		if a := lower.Attrs(); a != nil && a.Flags&sema.AttrRaw != 0 {
			continue
		}
		argument := e.at(m.Expr)
		argumentType := argument.Expr.Ty
		if argumentType == 0 {
			continue
		}
		if c.TypeConstructor(lower) == c.TypeConstructor(upper) {
			continue
		}
		if !ts.IsSubtypeOfClass(c, c.TypeConstructor(argumentType), c.TypeConstructor(lower)) {
			continue
		}
		withoutOut := removeOutProjection(ctx, finalApproximationOrSelf(ctx, argumentType), true)
		lowerWithoutCapturing := finalApproximationOrSelf(ctx, lower)
		if !ts.IsSubtypeOfCtx(c, withoutOut, c.WithNullability(lowerWithoutCapturing, true), false) {
			rr := resolver.NewTypeRenderer([]sema.TypeId{expected, argumentType})
			rep.Report(argument.Expr.Source, "JAVA_TYPE_MISMATCH", rr.Render(expected), rr.Render(argumentType))
		}
	}
}

// removeOutProjection is removeOutProjection.
func removeOutProjection(ctx *Context, t sema.TypeId, isCovariant bool) sema.TypeId {
	c := ctx.Types()
	d := t.Value()
	switch d.Kind {
	case sema.KFlexible:
		return c.MapTypesOrSelf(t, false, func(b sema.TypeId) (sema.TypeId, bool) { return removeOutProjection(ctx, b, isCovariant), true })
	case sema.KDefinitelyNotNull:
		return c.MakeDefinitelyNotNullOrNotNull(removeOutProjection(ctx, d.Lower, isCovariant), true)
	case sema.KIntersection:
		types := d.Types()
		mapped := make([]sema.TypeId, len(types))
		for i, x := range types {
			mapped[i] = removeOutProjection(ctx, x, isCovariant)
		}
		return c.IntersectTypes(mapped)
	case sema.KClass:
		args := t.TypeArguments()
		out := make([]sema.Projection, len(args))
		for i, a := range args {
			switch {
			case a.Kind == sema.ProjOut && isCovariant:
				out[i] = sema.Projection{Kind: sema.ProjInvariant, Type: a.Type}
			case a.Kind == sema.ProjIn:
				out[i] = sema.Projection{Kind: sema.ProjIn, Type: removeOutProjection(ctx, a.Type, !isCovariant)}
			case a.Kind == sema.ProjStar && isCovariant:
				out[i] = sema.Projection{Kind: sema.ProjInvariant, Type: c.NullableAnyType()}
			default:
				out[i] = a
			}
		}
		return ts.WithArguments(t, out)
	}
	return t
}
