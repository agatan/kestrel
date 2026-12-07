package checkers

// Port of crates/kestrel_resolve/src/checkers/type_compat and canHaveSubtypesAccordingToK1 of its
// helpers (kotlinc 2.4.21 FirTypeCompatibilityHelpers.kt, FirCastDiagnosticsHelpers.kt,
// collectUpperBounds of TypeUtils.kt).

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// typeInfo is TypeInfo.
type typeInfo struct {
	ty, notNullType, directType  sema.TypeId
	isEnumClass, isPrimitive     bool
	isBuiltin, isInlineValue     bool
	isAnnotationClass            bool
	isDataClassOrObject, isFinal bool
	isClass                      bool
	canHaveSubtypesAccordingToK1 bool
}

func (t *typeInfo) isValueClass() bool   { return t.isInlineValue }
func (t *typeInfo) isNullableEnum() bool { return t.isEnumClass && ts.IsMarkedOrFlexiblyNullable(t.ty) }
func (t *typeInfo) isIdentityLess() bool { return t.isPrimitive || t.isValueClass() }
func (t *typeInfo) isNotNullPrimitive() bool {
	return t.isPrimitive && !ts.IsMarkedOrFlexiblyNullable(t.ty)
}

// collectTypeUpperBounds is collectUpperBounds: the class-like upper bounds of a type.
func collectTypeUpperBounds(ctx *Context, t sema.TypeId) []sema.TypeId {
	var out, seen []sema.TypeId
	c := ctx.Types()
	var collect func(t sema.TypeId)
	collect = func(t sema.TypeId) {
		if slices.Contains(seen, t) {
			return
		}
		seen = append(seen, t)
		d := t.Value()
		switch d.Kind {
		case sema.KError:
		case sema.KClass:
			if !slices.Contains(out, t) {
				out = append(out, t)
			}
		case sema.KTypeParameter:
			for _, b := range c.GetUpperBounds(d.Param) {
				collect(c.WithNullability(b, c.IsNullableType(b) || d.Nullable))
			}
		case sema.KTypeVariable:
			if p := d.Var.Data().OriginalTypeParameter; p != 0 {
				for _, b := range c.GetUpperBounds(p) {
					collect(b)
				}
			}
		case sema.KDefinitelyNotNull:
			collect(d.Lower)
		case sema.KIntersection:
			for _, x := range d.Types() {
				collect(x)
			}
		case sema.KFlexible, sema.KDynamic:
			collect(d.Upper)
		case sema.KCaptured:
			for _, x := range d.Constructor.Supertypes() {
				collect(x)
			}
		case sema.KIntegerLiteral:
			if a := finalApproximationOrSelf(ctx, t); a != t {
				collect(a)
			}
		default:
			panic(fmt.Sprintf("checkers: %v should not reach collectUpperBounds", t))
		}
	}
	collect(t)
	return out
}

// toTypeInfo is ConeKotlinType.toTypeInfo(session).
func toTypeInfo(ctx *Context, t sema.TypeId) typeInfo {
	c := ctx.Types()
	raw := collectTypeUpperBounds(ctx, t)
	bounds := make([]sema.TypeId, len(raw))
	for i, b := range raw {
		bounds[i] = ts.ReplaceArgumentsWithStarProjections(b)
	}
	ty := ts.Standard().NullableAny
	if len(bounds) > 0 {
		ty = fullyExpanded(ctx, c.IntersectTypes(bounds))
	}
	info := typeInfo{ty: ty, notNullType: c.WithNullability(ty, false), directType: t}
	ids := sema.StandardClassIDs()
	for _, b := range bounds {
		if id := b.ClassId(); id != 0 && ids.IsPrimitiveType(id) {
			info.isPrimitive = true
		}
		s, ok := classSymbol(ctx, b)
		if !ok {
			continue
		}
		kind, hasKind := ctx.R.ClassKind(s)
		status := ctx.R.ClassStatus(s)
		isEnum := hasKind && kind == sema.KindEnumClass
		isClass := !hasKind || kind != sema.KindInterface
		info.isEnumClass = info.isEnumClass || isEnum
		info.isBuiltin = info.isBuiltin || ids.IsPrimitiveType(s.ClassId()) || s.ClassId() == ids.String || isEnum
		info.isInlineValue = info.isInlineValue || status.Has(sema.StatusValueClass)
		info.isAnnotationClass = info.isAnnotationClass || (hasKind && kind == sema.KindAnnotationClass)
		info.isDataClassOrObject = info.isDataClassOrObject || status.Has(sema.StatusData)
		info.isFinal = info.isFinal || (isClass && status.Modality == sema.Final)
		info.isClass = info.isClass || isClass
	}
	info.canHaveSubtypesAccordingToK1 = canHaveSubtypesAccordingToK1(ctx, c.WithNullability(t, false))
	return info
}

// finalApproximationOrSelf is finalApproximationOrSelf.
func finalApproximationOrSelf(ctx *Context, t sema.TypeId) sema.TypeId {
	if ctx.approximator == nil {
		ctx.approximator = ts.NewApproximator(ctx.Types())
	}
	if a, ok := ctx.approximator.ApproximateToSuperType(t, ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference}); ok {
		return a
	}
	return t
}

// argumentInfo is ArgumentInfo.
type argumentInfo struct {
	argument                              ExprNode
	userType, originalType, smartCastType sema.TypeId
}

func (a *argumentInfo) isSmartCast() bool {
	_, ok := a.argument.Expr.Kind.(*hir.SmartCast)
	return ok
}

// toArgumentInfo is FirExpression.toArgumentInfo() (false: no type).
func toArgumentInfo(ctx *Context, e ExprNode) (argumentInfo, bool) {
	stable := e
	if k, ok := e.Expr.Kind.(*hir.SmartCast); ok && k.Stability != hir.StableValue {
		stable = e.at(k.Original)
	}
	if stable.Expr.Ty == 0 {
		return argumentInfo{}, false
	}
	userType := finalApproximationOrSelf(ctx, stable.Expr.Ty)
	mostOriginal := stable
	for {
		k, ok := mostOriginal.Expr.Kind.(*hir.SmartCast)
		if !ok {
			break
		}
		mostOriginal = mostOriginal.at(k.Original)
	}
	if mostOriginal.Expr.Ty == 0 {
		return argumentInfo{}, false
	}
	originalType := finalApproximationOrSelf(ctx, fullyExpanded(ctx, mostOriginal.Expr.Ty))
	return argumentInfo{stable, userType, originalType, fullyExpanded(ctx, userType)}, true
}

// counterpartType is getCounterpartRelativelyToPlatform.
func counterpartType(t sema.TypeId) (sema.TypeId, bool) {
	d := t.Value()
	if d.Kind != sema.KClass {
		return 0, false
	}
	m := firjava.JavaToKotlin()
	other, ok := m.MapJavaToKotlin(d.Class.FqName())
	if !ok {
		if other, ok = m.MapKotlinToJava(d.Class.FqName()); !ok {
			return 0, false
		}
	}
	return sema.ClassTypeWithAttrs(other, t.TypeArguments(), d.Nullable, t.Attrs()), true
}

func infoIsSubtypeOf(ctx *Context, a, b *typeInfo) bool {
	if isSubtypeOf(ctx, a.notNullType, b.notNullType) {
		return true
	}
	c, ok := counterpartType(b.notNullType)
	return ok && isSubtypeOf(ctx, a.notNullType, c)
}

func areUnrelated(ctx *Context, a, b *typeInfo) bool {
	return !infoIsSubtypeOf(ctx, a, b) && !infoIsSubtypeOf(ctx, b, a)
}

func areRelated(ctx *Context, a, b *typeInfo) bool { return !areUnrelated(ctx, a, b) }

// shouldReportAsPerRules1 is shouldReportAsPerRules1.
func shouldReportAsPerRules1(ctx *Context, l, r *typeInfo) bool {
	oneIsFinal := l.isFinal || r.isFinal
	bothConcrete := l.ty.Kind() == sema.KClass && r.ty.Kind() == sema.KClass
	if oneIsFinal || (bothConcrete && l.isClass && r.isClass) {
		return areUnrelated(ctx, l, r)
	}
	return false
}

func isCaseMissedByK1Intersector(a, b *typeInfo) bool {
	return a.canHaveSubtypesAccordingToK1 && b.canHaveSubtypesAccordingToK1
}

// isCaseMissedByAdditionalK1IncompatibleEnumsCheck is isCaseMissedByAdditionalK1IncompatibleEnumsCheck.
func isCaseMissedByAdditionalK1IncompatibleEnumsCheck(ctx *Context, a, b sema.TypeId) bool {
	isEnum := func(t sema.TypeId) bool {
		s, ok := classSymbol(ctx, t)
		if !ok {
			return false
		}
		k, ok := ctx.R.ClassKind(s)
		return ok && k == sema.KindEnumClass
	}
	isClass := func(t sema.TypeId) bool { _, ok := classSymbol(ctx, t); return ok }
	isNothing := func(t sema.TypeId) bool { return t.ClassId() == sema.StandardClassIDs().Nothing }
	switch {
	case !isEnum(a) && !isEnum(b):
		return true
	case ts.IsMarkedOrFlexiblyNullable(a) && ts.IsMarkedOrFlexiblyNullable(b):
		return true
	case isNothing(a) || isNothing(b):
		return true
	}
	return !isClass(a) || !isClass(b)
}

func isNonReifiedTypeParameter(t sema.TypeId) bool {
	d := t.Value()
	return d.Kind == sema.KTypeParameter && !d.Param.Data().IsReified
}

// isUpcast is isUpcast.
func isUpcast(ctx *Context, candidate, target sema.TypeId) bool {
	return ts.IsSubtypeOfCtx(ctx.Types(), candidate, target, false)
}

// isCastErased is isCastErased(supertype, subtype).
func isCastErased(ctx *Context, supertype, subtype sema.TypeId) bool {
	c := ctx.Types()
	nonReified := isNonReifiedTypeParameter(subtype)
	upcast := isUpcast(ctx, supertype, subtype)
	if nonReified && !upcast {
		canBeNull := c.CanBeNull(subtype, false)
		nullableToDnn := !canBeNull && c.WithNullability(supertype, false) == subtype
		if !nullableToDnn {
			return true
		}
	}
	if (!supertype.IsError() && supertype.IsMarkedNullable()) || (!subtype.IsError() && subtype.IsMarkedNullable()) {
		return isCastErased(ctx, c.WithNullability(supertype, false), c.WithNullability(subtype, false))
	}
	if upcast {
		return false
	}
	if nonReified {
		return true
	}
	if subtype.Kind() == sema.KTypeParameter {
		return false
	}
	class, ok := classSymbol(ctx, subtype)
	if !ok || class.Data().Like.Tag == sema.LikeAnonymousObject {
		return true
	}
	if class.ClassId().IsLocal() {
		var outer []sema.ClassSymbol
		for x, ok := class, true; ok; x, ok = ctx.R.ContainingClass(ctx.Session, x) {
			outer = append(outer, x)
		}
		for _, p := range class.Data().TypeParameters {
			o, ok := p.Data().Owner.Get()
			if !ok || o.Kind != sema.OwnerClass || !slices.Contains(outer, o.Class) {
				return true
			}
		}
	}
	known := findStaticallyKnownSubtype(ctx, supertype, class)
	return !ts.IsSubtypeOf(ts.NewTypeCheckerState(c, true, false, false, ts.NoHooks{}), known, subtype)
}

// findStaticallyKnownSubtype is findStaticallyKnownSubtype.
func findStaticallyKnownSubtype(ctx *Context, supertype sema.TypeId, subClass sema.ClassSymbol) sema.TypeId {
	if supertype.Kind() == sema.KClass && supertype.ClassId() == subClass.ClassId() {
		return supertype
	}
	c := ctx.Types()
	params := subClass.Data().TypeParameters
	args := make([]sema.Projection, len(params))
	for i, p := range params {
		args[i] = sema.Projection{Kind: sema.ProjInvariant, Type: sema.TypeParameterType(p, false)}
	}
	withVariables := sema.ClassType(subClass.ClassId(), args, false)
	normalized := []sema.TypeId{supertype}
	if supertype.Kind() == sema.KIntersection {
		normalized = supertype.Data().Types()
	}
	result := map[sema.TypeParamId]sema.TypeId{}
	for _, n := range normalized {
		state := ts.NewTypeCheckerState(c, false, false, false, ts.NoHooks{})
		corresponding := ts.FindCorrespondingSupertypes(state, withVariables, c.TypeConstructor(n))
		substitution := map[sema.TypeParamId]sema.Projection{}
		if len(corresponding) > 0 {
			inv := func(t sema.TypeId) sema.Projection { return sema.Projection{Kind: sema.ProjInvariant, Type: t} }
			if !body.DoUnify(c, inv(supertype), inv(corresponding[0]), params, substitution) {
				clear(substitution)
			}
		}
		for _, p := range params {
			v, ok := substitution[p]
			if !ok {
				continue
			}
			if v.Kind == sema.ProjStar {
				result[p] = stubTypeForSubtyping()
			} else {
				result[p] = v.Type
			}
		}
	}
	var subst []ts.ParamSubstitution
	for _, p := range params {
		if t, ok := result[p]; ok {
			subst = append(subst, ts.ParamSubstitution{Param: p, Type: t})
		}
	}
	return ts.CreateSubstitutorByMap(subst, false).SubstituteOrSelf(c, withVariables)
}

// stubTypeForSubtyping is ConeStubTypeForTypeVariableInSubtyping(ConeTypeVariable(""), isMarkedNullable = true).
func stubTypeForSubtyping() sema.TypeId {
	return sema.StubType(sema.AllocTypeVar(sema.NewName(""), 0, sema.TypeVarPlain), true, true)
}

// canHaveSubtypesAccordingToK1 is ConeKotlinType.canHaveSubtypesAccordingToK1(session).
func canHaveSubtypesAccordingToK1(ctx *Context, t sema.TypeId) bool {
	expanded := fullyExpanded(ctx, t)
	if expanded.IsMarkedNullable() {
		return true
	}
	class, ok := classSymbol(ctx, expanded)
	if !ok {
		return true
	}
	status := ctx.R.ClassStatus(class)
	if k, ok := ctx.R.ClassKind(class); (ok && k == sema.KindEnumClass) || status.Has(sema.StatusExpect) || status.Modality != sema.Final {
		return true
	}
	params := class.Data().TypeParameters
	for i, p := range expanded.TypeArguments() {
		if i >= len(params) {
			break
		}
		param := params[i]
		if p.Kind == sema.ProjStar {
			return true
		}
		argument := p.Type
		pv := param.Data().Variance
		var can bool
		switch {
		case p.Kind == sema.ProjOut || ((p.Kind == sema.ProjInvariant || p.Kind == sema.ProjConflicting) && pv == sema.Out):
			can = canHaveSubtypesAccordingToK1(ctx, argument)
		case p.Kind == sema.ProjIn || pv == sema.In:
			can = hasSupertypesBelowParameterBounds(ctx, argument, param)
		default:
			can = canHaveSubtypesAccordingToK1(ctx, argument) || hasSupertypesBelowParameterBounds(ctx, argument, param)
		}
		if can {
			return true
		}
	}
	return false
}

func hasSupertypesBelowParameterBounds(ctx *Context, t sema.TypeId, param sema.TypeParamId) bool {
	for _, b := range ctx.Types().GetUpperBounds(param) {
		if t != b && isSubtypeOf(ctx, t, b) {
			return true
		}
	}
	return false
}
