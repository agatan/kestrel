package typesystem

// Port of crates/kestrel_sema/src/typesystem/common_supertype.rs (NewCommonSuperTypeCalculator.kt
// and ConeInferenceContext.commonSuperTypeOrNull of the Kotlin project, Apache License 2.0).

import (
	"strings"

	. "github.com/agatan/kestrel/internal/sema"
)

// CommonSuperTypeOrNull is ConeInferenceContext.commonSuperTypeOrNull(types).
func CommonSuperTypeOrNull(c Context, types []TypeId) (TypeId, bool) {
	switch len(types) {
	case 0:
		return 0, false
	case 1:
		return types[0], true
	}
	return CommonSuperType(c, types), true
}

// CommonSuperType is NewCommonSuperTypeCalculator.commonSuperType(types).
func CommonSuperType(c Context, types []TypeId) TypeId {
	// One element: no computation (it would mess up attributes).
	if len(types) == 1 {
		return types[0]
	}
	maxDepth := 0
	for _, t := range types {
		maxDepth = max(maxDepth, c.TypeDepth(t))
	}
	r := commonSuperTypeAt(c, types, -maxDepth, true)
	a := c.UnionTypeAttributes(types)
	return c.ReplaceCustomAttributes(r, &a)
}

func commonSuperTypeAt(c Context, types []TypeId, depth int, isTopLevelType bool) TypeId {
	if len(types) == 0 {
		panic("Empty collection for input")
	}
	if len(types) == 1 {
		return types[0]
	}
	thereIsFlexible := false
	lowers := make([]TypeId, 0, len(types))
	for _, it := range types {
		lower, _, ok := FlexibleBounds(it)
		if !ok {
			if c.IsCapturedDynamic(it) {
				return it
			}
			lowers = append(lowers, it)
			continue
		}
		if c.IsDynamic(it) {
			return it
		}
		// Raw types are allowed here and become flexible types.
		thereIsFlexible = true
		lowers = append(lowers, lower)
	}
	stateEq := c.NewTypeCheckerState(false, true)
	stateNotEq := c.NewTypeCheckerState(false, false)
	lowerSuper := commonSuperTypeForSimpleTypes(c, lowers, depth, stateEq, stateNotEq)
	if !thereIsFlexible {
		return lowerSuper
	}
	uppers := make([]TypeId, len(types))
	for i, t := range types {
		uppers[i] = c.UpperBoundIfFlexible(t)
	}
	upperSuper := commonSuperTypeForSimpleTypes(c, uppers, depth, stateEq, stateNotEq)
	if !isTopLevelType {
		var nonStub []TypeId
		for _, it := range types {
			if !isTypeVariableForCst(c, c.LowerBoundIfFlexible(it)) && !isTypeVariableForCst(c, c.UpperBoundIfFlexible(it)) {
				nonStub = append(nonStub, it)
			}
		}
		for _, potential := range nonStub {
			all := true
			for _, it := range nonStub {
				if !EqualTypesCtx(c, it, potential, true, false) {
					all = false
					break
				}
			}
			if all {
				// TODO upstream: merge the flexibilities of type arguments instead.
				return potential
			}
		}
	}
	return c.CreateFlexibleType(lowerSuper, upperSuper)
}

func renderList(types []TypeId) string {
	parts := make([]string, len(types))
	for i, t := range types {
		parts[i] = RenderType(t)
	}
	return "[" + strings.Join(parts, ", ") + "]"
}

func commonSuperTypeForSimpleTypes(c Context, types []TypeId, depth int, stateEq, stateNotEq *TypeCheckerState) TypeId {
	for _, t := range types {
		if c.IsError(t) {
			return c.CreateErrorType("CST("+renderList(types), 0)
		}
	}
	// i.e. the result type also should be marked nullable
	allNotNull := true
	for _, it := range types {
		if !(isTypeVariableForCst(c, it) || isNotNullStubTypeForBuilderInference(c, it) || IsSubtypeOfAny(stateEq, it)) {
			allNotNull = false
			break
		}
	}
	notNull := types
	if !allNotNull {
		notNull = make([]TypeId, len(types))
		for i, t := range types {
			notNull[i] = c.WithNullabilityRigid(t, false)
		}
	}
	cst := commonSuperTypeForNotNullTypes(c, notNull, depth, stateEq, stateNotEq)
	if allNotNull {
		return cst
	}
	if r, ok := refineNullabilityForUndefinedNullability(c, types, cst); ok {
		return r
	}
	return c.WithNullabilityRigid(cst, true)
}

func refineNullabilityForUndefinedNullability(c Context, types []TypeId, cst TypeId) (TypeId, bool) {
	if !c.CanHaveUndefinedNullability(cst) {
		return 0, false
	}
	tc := c.TypeConstructorRigid(cst)
	for _, it := range types {
		if !HasPathByNotMarkedNullableNodesCtx(c, it, tc) {
			return 0, false
		}
	}
	return cst, true
}

// uniquify makes a representative sample: (A, B, A) -> (A, B).
func uniquify(c Context, types []TypeId, stateNotEq *TypeCheckerState) []TypeId {
	var unique []TypeId
	for _, t := range types {
		isNew := true
		for _, it := range unique {
			equalModuloFlexibility := EqualTypes(stateNotEq, it, t) && !c.IsIntegerLiteralTypeConstructor(c.TypeConstructorRigid(it))
			if equalModuloFlexibility && !HasDifferentFlexibilityAtDepth(c, []TypeId{it, t}) {
				isNew = false
				break
			}
		}
		if isNew {
			unique = append(unique, t)
		}
	}
	return unique
}

// filterSupertypes keeps the strong supertypes only (A0 for A iff A != A0 && A <: A0).
func filterSupertypes(c Context, list []TypeId, stateNotEq *TypeCheckerState) []TypeId {
	supertypes := append([]TypeId(nil), list...)
	for i := 0; i < len(supertypes); {
		sub := supertypes[i]
		isSubtype := false
		for j, sup := range supertypes {
			if j != i && IsSubtypeOf(stateNotEq, sub, sup) && !HasDifferentFlexibilityAtDepth(c, []TypeId{sub, sup}) {
				isSubtype = true
				break
			}
		}
		if isSubtype {
			supertypes = append(supertypes[:i], supertypes[i+1:]...)
		} else {
			i++
		}
	}
	return supertypes
}

func commonSuperTypeForNotNullTypes(c Context, types []TypeId, depth int, stateEq, stateNotEq *TypeCheckerState) TypeId {
	if len(types) == 1 {
		return types[0]
	}
	var nonTypeVariables []TypeId
	for _, it := range types {
		if !isTypeVariableForCst(c, it) {
			nonTypeVariables = append(nonTypeVariables, it)
		}
	}
	if len(nonTypeVariables) == 0 {
		panic("There should be at least one non-stub type to compute common supertype but there are: " + renderList(types))
	}
	// Builder inference stub types do not exist in K2 (PCLA): the partition is always empty.
	unique := uniquify(c, nonTypeVariables, stateNotEq)
	if len(unique) == 1 {
		return unique[0]
	}
	explicit := filterSupertypes(c, unique, stateNotEq)
	if len(explicit) == 1 {
		return explicit[0]
	}
	if e, ok := findErrorTypeInSupertypes(c, explicit, stateEq); ok {
		return e
	}
	if r, ok := c.FindCommonIntegerLiteralTypesSuperType(explicit); ok {
		return r
	}
	return findSuperTypeConstructorsAndIntersectResult(c, explicit, depth, stateEq)
}

// isTypeVariableForCst is RigidTypeMarker.isTypeVariable() (isStubTypeForVariableInSubtypingOrCaptured).
func isTypeVariableForCst(c Context, t TypeId) bool {
	return c.IsStubTypeForVariableInSubtyping(t) || isCapturedTypeVariable(c, t)
}

func isNotNullStubTypeForBuilderInference(c Context, t TypeId) bool {
	return c.IsStubTypeForBuilderInference(t) && !c.IsMarkedNullable(t)
}

func isCapturedTypeVariable(c Context, t TypeId) bool {
	cc, ok := c.AsCapturedTypeUnwrappingDnn(t)
	if !ok {
		return false
	}
	p := c.Projection(cc)
	if p.Kind == ProjStar {
		return false
	}
	r, ok := c.AsRigidType(p.Type)
	return ok && c.IsStubTypeForVariableInSubtyping(r)
}

func findErrorTypeInSupertypes(c Context, types []TypeId, stateEq *TypeCheckerState) (TypeId, bool) {
	for _, t := range types {
		// TypeConstructorMarker.isError() is always false for cone types.
		for _, x := range collectAllSupertypes(c, t, stateEq) {
			if c.IsErrorConstructor(x) {
				return c.ToErrorType(x), true
			}
		}
	}
	return 0, false
}

func findSuperTypeConstructorsAndIntersectResult(c Context, types []TypeId, depth int, stateEq *TypeCheckerState) TypeId {
	constructors := allCommonSuperTypeConstructors(c, types, stateEq)
	supertypes := make([]TypeId, len(constructors))
	for i, it := range constructors {
		supertypes[i] = superTypeWithGivenConstructor(c, types, it, depth)
	}
	return c.IntersectTypes(supertypes)
}

func containsConstructor(cs []TypeConstructor, tc TypeConstructor) bool {
	for _, x := range cs {
		if x == tc {
			return true
		}
	}
	return false
}

// allCommonSuperTypeConstructors: a captured type C has no subtypes besides itself, so its
// lower type cannot help here.
func allCommonSuperTypeConstructors(c Context, types []TypeId, stateEq *TypeCheckerState) []TypeConstructor {
	result := collectAllSupertypes(c, types[0], stateEq)
	// Keep the super constructors of the first type present in those of all other types.
	for _, t := range types[1:] {
		other := collectAllSupertypes(c, t, stateEq)
		kept := result[:0]
		for _, x := range result {
			if containsConstructor(other, x) {
				kept = append(kept, x)
			}
		}
		result = kept
	}
	// Drop the constructors that have subtypes among the result: they are less precise.
	var out []TypeConstructor
	for _, target := range result {
		lessPrecise := false
		for _, other := range result {
			if other == target {
				continue
			}
			for _, it := range c.Supertypes(other) {
				if c.TypeConstructor(it) == target {
					lessPrecise = true
					break
				}
			}
			if lessPrecise {
				break
			}
		}
		if !lessPrecise {
			out = append(out, target)
		}
	}
	return out
}

// collectAllSupertypes is collectAllSupertypes (an insertion-ordered set).
func collectAllSupertypes(c Context, t TypeId, stateEq *TypeCheckerState) []TypeConstructor {
	var set []TypeConstructor
	stateEq.AnySupertype(t, func(it TypeId) bool {
		if tc := c.TypeConstructorRigid(it); !containsConstructor(set, tc) {
			set = append(set, tc)
		}
		return false
	}, func(TypeId) SupertypesPolicy { return SupertypesPolicy{Kind: PolicyLowerIfFlexible} })
	return set
}

func superTypeWithGivenConstructor(c Context, types []TypeId, tc TypeConstructor, depth int) TypeId {
	if c.ParametersCount(tc) == 0 {
		return cstCreateSimpleType(c, tc, nil, false)
	}
	state := c.NewTypeCheckerState(false, true)
	// A <: List<Int>, A <: List<Double>, B <: List<String>: the less accurate
	// CS(List<Int>, List<Double>, List<String>).
	var corresponding []TypeId
	for _, it := range types {
		corresponding = append(corresponding, FindCorrespondingSupertypes(state, it, tc)...)
	}
	n := c.ParametersCount(tc)
	args := make([]Projection, 0, n)
	for index := range n {
		parameter := c.GetParameter(tc, index)
		thereIsStar := false
		var projections []Projection
		for _, it := range corresponding {
			fromSupertype, ok := c.GetArgumentOrNull(it, index)
			if !ok {
				continue
			}
			// Uncapture the FOR_SUBTYPING captured types of findCorrespondingSupertypes.
			ta := uncaptureFromSubtyping(c, fromSupertype)
			switch {
			case ta.Kind == ProjStar:
				thereIsStar = true
			case c.IsStubTypeForVariableInSubtyping(c.LowerBoundIfFlexible(ta.Type)):
			default:
				projections = append(projections, ta)
			}
		}
		// Folds recursive types like Inv<Inv<*>> into Inv<*>.
		collapse := func(a Projection) Projection {
			if a.Kind == ProjStar {
				return a
			}
			at, ok := c.AsRigidType(a.Type)
			if !ok {
				return a
			}
			if v, _ := a.Variance(); v == Out && c.TypeConstructorRigid(at) == tc && c.GetArgument(at, index).Kind == ProjStar {
				return c.CreateStarProjection()
			}
			return a
		}
		var arg Projection
		if thereIsStar || len(projections) == 0 || checkRecursion(c, types, projections, parameter) {
			arg = c.CreateStarProjection()
		} else {
			arg = collapse(calculateArgument(c, parameter, projections, depth))
		}
		args = append(args, arg)
	}
	isExtensionFunction := true
	for _, t := range types {
		if !c.IsExtensionFunction(t) {
			isExtensionFunction = false
			break
		}
	}
	return cstCreateSimpleType(c, tc, args, isExtensionFunction)
}

func cstCreateSimpleType(c Context, tc TypeConstructor, args []Projection, isExtensionFunction bool) TypeId {
	if tc.Kind == TCError {
		// A class-like error lookup tag yields a class-like (error) type.
		return c.ToErrorType(tc)
	}
	return c.CreateSimpleType(tc, args, false, isExtensionFunction, 0, nil)
}

func uncaptureFromSubtyping(c Context, a Projection) Projection {
	if a.Kind == ProjStar {
		return a
	}
	r, ok := c.AsRigidType(a.Type)
	if !ok {
		return a
	}
	cc, ok := c.AsCapturedTypeUnwrappingDnn(r)
	if !ok || c.CaptureStatus(cc) != CaptureForSubtyping {
		return a
	}
	return c.Projection(cc)
}

// checkRecursion detects recursion in type arguments (self types like
// `interface Some<T : Some<T>>`, KT-38544).
func checkRecursion(c Context, originalTypes []TypeId, argumentsForParameter []Projection, parameter TypeParamId) bool {
	if c.ParameterVariance(parameter) == In {
		return false // arguments for contravariant parameters are intersected: no recursion
	}
	var originalSet []TypeId
	for _, t := range originalTypes {
		if x := c.OriginalIfDefinitelyNotNullable(t); !containsType(originalSet, x) {
			originalSet = append(originalSet, x)
		}
	}
	var argumentSet []TypeId
	for _, a := range argumentsForParameter {
		// No star projections: superTypeWithGivenConstructor checked.
		if a.Kind == ProjStar {
			panic("star projection")
		}
		if x := c.OriginalIfDefinitelyNotNullable(c.LowerBoundIfFlexible(a.Type)); !containsType(argumentSet, x) {
			argumentSet = append(argumentSet, x)
		}
	}
	if len(originalSet) != len(argumentSet) {
		return false
	}
	// Only needed for captured star projections in argument types.
	var constructorSet []TypeConstructor
	haveConstructorSet := false
	for _, at := range argumentSet {
		if containsType(originalSet, at) {
			continue
		}
		found := false
		supers, _ := supertypesIfCapturedStarProjection(c, at)
		for _, st := range supers {
			if !haveConstructorSet {
				constructorSet, haveConstructorSet = typeConstructorsWithExpandedStarProjections(c, originalSet), true
			}
			if !containsConstructor(constructorSet, c.TypeConstructorRigid(c.LowerBoundIfFlexible(st))) {
				return false
			}
			found = true
		}
		if !found {
			return false
		}
	}
	return true
}

func typeConstructorsWithExpandedStarProjections(c Context, types []TypeId) []TypeConstructor {
	var r []TypeConstructor
	for _, t := range types {
		if isCapturedStarProjection(c, t) {
			supers, _ := supertypesIfCapturedStarProjection(c, t)
			for _, st := range supers {
				r = append(r, c.TypeConstructorRigid(c.LowerBoundIfFlexible(st)))
			}
		} else {
			r = append(r, c.TypeConstructorRigid(t))
		}
	}
	return r
}

func isCapturedStarProjection(c Context, t TypeId) bool {
	cc, ok := c.AsCapturedType(t)
	return ok && c.Projection(cc).Kind == ProjStar
}

func supertypesIfCapturedStarProjection(c Context, t TypeId) ([]TypeId, bool) {
	cc, ok := c.AsCapturedType(t)
	if !ok || c.Projection(cc).Kind != ProjStar {
		return nil, false
	}
	return c.Supertypes(TypeConstructor{Kind: TCCaptured, Captured: cc}), true
}

// calculateArgument is calculateArgument (no star projections in the arguments).
func calculateArgument(c Context, parameter TypeParamId, arguments []Projection, depth int) Projection {
	if depth > 0 {
		return c.CreateStarProjection()
	}
	pv := c.ParameterVariance(parameter)
	isKind := func(a Projection, v Variance) bool { x, ok := a.Variance(); return ok && x == v }
	// Inv<A>, Inv<A> = Inv<A>
	if pv == Invariant {
		allInv := true
		for _, a := range arguments {
			if !isKind(a, Invariant) {
				allInv = false
				break
			}
		}
		if allInv {
			first := arguments[0]
			same := true
			for _, a := range arguments {
				if a.Type != first.Type {
					same = false
					break
				}
			}
			if same {
				return first
			}
		}
	}
	var asOut bool
	if pv != Invariant {
		asOut = pv == Out
	} else {
		thereIsOut, thereIsIn := false, false
		for _, a := range arguments {
			thereIsOut = thereIsOut || isKind(a, Out)
			thereIsIn = thereIsIn || isKind(a, In)
		}
		if thereIsOut {
			if thereIsIn {
				// CS(Inv<out X>, Inv<in Y>) = Inv<*>
				return c.CreateStarProjection()
			}
			asOut = true
		} else {
			asOut = !thereIsIn
		}
	}
	// CS(Out<X>, Out<Y>) = Out<CS(X, Y)>; CS(In<X>, In<Y>) = In<X & Y>;
	// CS(Inv<X>, Inv<Y>) = Inv<X> if X == Y (stub types not equal), Inv<CS(X, Y)> if
	// CS(X, Y) == X == Y with stub types equal (ImprovedVarianceInCst), Inv<out CS(X, Y)> else.
	types := make([]TypeId, len(arguments))
	for i, a := range arguments {
		types[i] = a.Type
	}
	if !asOut {
		t := c.IntersectTypes(types)
		if pv != Invariant {
			return InvariantOf(t)
		}
		return c.CreateTypeArgument(t, In)
	}
	if pv != Invariant {
		return InvariantOf(commonSuperTypeAt(c, types, depth+1, false))
	}
	for _, potential := range arguments {
		all := true
		for _, it := range arguments {
			if !EqualTypesCtx(c, it.Type, potential.Type, false, false) {
				all = false
				break
			}
		}
		if all {
			thereIsNotInv := false
			for _, a := range arguments {
				if !isKind(a, Invariant) {
					thereIsNotInv = true
					break
				}
			}
			if thereIsNotInv {
				return c.CreateTypeArgument(potential.Type, Out)
			}
			return c.CreateTypeArgument(potential.Type, Invariant)
		}
	}
	cst := commonSuperTypeAt(c, types, depth+1, false)
	variance := Out
	if c.SupportsImprovedVarianceInCst() {
		allEq := true
		for _, it := range types {
			if !EqualTypesCtx(c, it, cst, true, false) {
				allEq = false
				break
			}
		}
		if allEq {
			variance = Invariant
		}
	}
	return c.CreateTypeArgument(cst, variance)
}
