package typesystem

// Port of crates/kestrel_sema/src/typesystem/approximator.rs (AbstractTypeApproximator.kt,
// TypeApproximatorConfiguration.kt and ConeTypeApproximator.kt of the Kotlin project, Apache
// License 2.0). K1-only parts are omitted.

import (
	"strconv"
	"sync"

	. "github.com/agatan/kestrel/internal/sema"
)

// IntersectionStrategy is TypeApproximatorConfiguration.IntersectionStrategy (K2 values).
type IntersectionStrategy uint8

const (
	IntersectionAllowed IntersectionStrategy = iota
	IntersectionToCommonSupertype
)

// ConfKind is a TypeApproximatorConfiguration FIR uses.
type ConfKind uint8

const (
	ConfLocalDeclaration ConfKind = iota
	// ConfPublicDeclaration: SaveAnonymousTypes (false, false), ApproximateAnonymousTypes
	// (false, true), ApproximateLocalAndAnonymousTypes (true, true).
	ConfPublicDeclaration
	ConfIncorporation
	// ConfStubTypesAwareIncorporation is VariableReadinessCalculator's incorporation
	// configuration with stubTypesEqualToAnything = false.
	ConfStubTypesAwareIncorporation
	ConfSubtypeCapturedTypesApproximation
	ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType
	ConfInternalTypesApproximation
	ConfFinalApproximationAfterResolutionAndInference
	ConfIntermediateApproximationToSupertypeAfterCompletionInK2
	ConfTypeArgumentApproximationAfterCompletionInK2
	ConfFrontendToBackendTypesApproximation
)

// Conf is a TypeApproximatorConfiguration (comparable: a cache key).
type Conf struct {
	Kind                  ConfKind
	ApproximateLocalTypes bool   // ConfPublicDeclaration
	ApproximateAnonymous  bool   // ConfPublicDeclaration
	ExpectedTypeForILT    TypeId // ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType
}

var (
	SaveAnonymousTypes                = Conf{Kind: ConfPublicDeclaration}
	ApproximateAnonymousTypes         = Conf{Kind: ConfPublicDeclaration, ApproximateAnonymous: true}
	ApproximateLocalAndAnonymousTypes = Conf{Kind: ConfPublicDeclaration, ApproximateLocalTypes: true, ApproximateAnonymous: true}
)

// capturedTypesAndILTApproximation is AbstractCapturedTypesAndILTApproximation's
// approximatedCapturedStatus (hasStatus false: null); ok false when not of that kind.
func (c Conf) capturedTypesAndILTApproximation() (status CaptureStatus, hasStatus, ok bool) {
	switch c.Kind {
	case ConfIncorporation, ConfStubTypesAwareIncorporation:
		return CaptureForIncorporation, true, true
	case ConfSubtypeCapturedTypesApproximation:
		return CaptureForSubtyping, true, true
	case ConfInternalTypesApproximation, ConfFinalApproximationAfterResolutionAndInference:
		return CaptureFromExpression, true, true
	case ConfIntermediateApproximationToSupertypeAfterCompletionInK2, ConfTypeArgumentApproximationAfterCompletionInK2:
		return 0, false, true
	}
	return 0, false, false
}

// IsCapturedTypesAndILTApproximation is `this is AbstractCapturedTypesAndILTApproximation`.
func (c Conf) IsCapturedTypesAndILTApproximation() bool {
	_, _, ok := c.capturedTypesAndILTApproximation()
	return ok
}

// approximateAllFlexible: false for every FIR configuration.
func (c Conf) approximateAllFlexible() bool { return false }
func (c Conf) ApproximateFlexible() bool    { return c.approximateAllFlexible() }
func (c Conf) ApproximateDynamic() bool     { return c.approximateAllFlexible() }
func (c Conf) ApproximateRawTypes() bool    { return c.approximateAllFlexible() }

func (c Conf) ApproximateErrorTypes() bool {
	switch c.Kind {
	case ConfLocalDeclaration, ConfPublicDeclaration, ConfFrontendToBackendTypesApproximation:
		return false
	}
	return !c.IsCapturedTypesAndILTApproximation()
}

func (c Conf) StubTypesEqualToAnything() bool { return c.Kind != ConfStubTypesAwareIncorporation }

func (c Conf) ApproximateIntegerLiteralConstantTypes() bool {
	switch c.Kind {
	case ConfLocalDeclaration, ConfPublicDeclaration, ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType, ConfInternalTypesApproximation,
		ConfFinalApproximationAfterResolutionAndInference, ConfIntermediateApproximationToSupertypeAfterCompletionInK2,
		ConfTypeArgumentApproximationAfterCompletionInK2, ConfFrontendToBackendTypesApproximation:
		return true
	}
	return false
}

func (c Conf) ApproximateIntegerConstantOperatorTypes() bool {
	switch c.Kind {
	case ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType, ConfInternalTypesApproximation, ConfFinalApproximationAfterResolutionAndInference,
		ConfIntermediateApproximationToSupertypeAfterCompletionInK2, ConfTypeArgumentApproximationAfterCompletionInK2, ConfFrontendToBackendTypesApproximation:
		return true
	}
	return false
}

func (c Conf) ExpectedTypeForIntegerLiteralType() TypeId {
	if c.Kind == ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType {
		return c.ExpectedTypeForILT
	}
	return 0
}

func (c Conf) IntersectionStrategy() IntersectionStrategy {
	if c.Kind == ConfLocalDeclaration || c.IsCapturedTypesAndILTApproximation() {
		return IntersectionAllowed
	}
	return IntersectionToCommonSupertype
}

func (c Conf) ApproximateIntersectionTypesInContravariantPositions() bool {
	switch c.Kind {
	case ConfLocalDeclaration, ConfPublicDeclaration, ConfInternalTypesApproximation, ConfFinalApproximationAfterResolutionAndInference,
		ConfIntermediateApproximationToSupertypeAfterCompletionInK2, ConfTypeArgumentApproximationAfterCompletionInK2, ConfFrontendToBackendTypesApproximation:
		return true
	}
	return false
}

func (c Conf) approximateLocalTypes() bool {
	return c.Kind == ConfPublicDeclaration && c.ApproximateLocalTypes
}
func (c Conf) approximateAnonymous() bool {
	return c.Kind == ConfPublicDeclaration && c.ApproximateAnonymous
}

// shouldApproximateLocalType: no FIR configuration overrides it.
func (c Conf) shouldApproximateLocalType(Context, TypeId) bool { return true }

func (c Conf) convertToNonRawVersionAfterApproximationInK2() bool {
	return c.Kind == ConfFinalApproximationAfterResolutionAndInference || c.Kind == ConfIntermediateApproximationToSupertypeAfterCompletionInK2
}

// ShouldApproximateTypeVariableBasedType is shouldApproximateTypeVariableBasedType(marker, isK2).
func (c Conf) ShouldApproximateTypeVariableBasedType(TypeVarId) bool {
	return !(c.Kind == ConfLocalDeclaration || c.Kind == ConfPublicDeclaration || c.IsCapturedTypesAndILTApproximation())
}

// ShouldApproximateCapturedType is shouldApproximateCapturedType(ctx, type).
func (c Conf) ShouldApproximateCapturedType(ctx Context, captured TypeId) bool {
	cc, ok := ctx.AsCapturedType(captured)
	if !ok {
		panic("captured type expected: " + RenderType(captured))
	}
	switch c.Kind {
	case ConfIntermediateApproximationToSupertypeAfterCompletionInK2:
		// Only captured types with a raw supertype (K1 compatibility).
		return ctx.CaptureStatus(cc) == CaptureFromExpression && ctx.HasRawSuperTypeRecursive(cc)
	case ConfIncorporation, ConfStubTypesAwareIncorporation:
		base := func(x CapturedConstructorId) bool { return ctx.CaptureStatus(x) == CaptureForIncorporation }
		if base(cc) {
			return true
		}
		// isK2
		return ctx.Contains(captured, func(nested TypeId) bool {
			d := nested.Value()
			return d.Kind == KCaptured && base(d.Constructor)
		})
	}
	status, has, ok := c.capturedTypesAndILTApproximation()
	if !ok {
		return true
	}
	return has && ctx.CaptureStatus(cc) == status
}

type approxResult struct {
	t  TypeId
	ok bool
}

// ApproximatorCache is AbstractTypeApproximator.Cache (per configuration).
type ApproximatorCache struct {
	resultsForSupertype, resultsForSubtype map[TypeId]approxResult
	// Captured types with recursive bounds and recursive local types are the known sources
	// of approximation cycles.
	beingApproximatedToSupertype map[TypeId]struct{}
	// beingApproximatedToSubtype: assertions only.
	beingApproximatedToSubtype map[TypeId]struct{}
}

func NewApproximatorCache() *ApproximatorCache {
	return &ApproximatorCache{map[TypeId]approxResult{}, map[TypeId]approxResult{}, map[TypeId]struct{}{}, map[TypeId]struct{}{}}
}

// MergeFrom is Cache.plusAssign(other).
func (cache *ApproximatorCache) MergeFrom(other *ApproximatorCache) {
	for k, v := range other.resultsForSupertype {
		cache.resultsForSupertype[k] = v
	}
	for k, v := range other.resultsForSubtype {
		cache.resultsForSubtype[k] = v
	}
	if len(other.beingApproximatedToSupertype) > 0 || len(other.beingApproximatedToSubtype) > 0 {
		panic("Combination of caches/Constraint storages is not expected to happen during type approximation")
	}
}

// ApproximatorCaches is TypeApproximatorCachesPerConfiguration.
type ApproximatorCaches map[Conf]*ApproximatorCache

// cacheForIncorporationMaxSize is CACHE_FOR_INCORPORATION_MAX_SIZE (only without
// CapturedTypeApproximationReworked).
const cacheForIncorporationMaxSize = 500

// Approximator is ConeTypeApproximator (AbstractTypeApproximator over the cone context).
type Approximator struct {
	c                                 Context
	capturedTypeApproximationReworked bool
	mu                                sync.Mutex
	incorporationToSuper              map[TypeId]approxResult
	incorporationToSub                map[TypeId]approxResult
}

func NewApproximator(c Context) *Approximator {
	return &Approximator{c: c, capturedTypeApproximationReworked: c.Supports(CapturedTypeApproximationReworked),
		incorporationToSuper: map[TypeId]approxResult{}, incorporationToSub: map[TypeId]approxResult{}}
}

// ApproximateToSuperType is ConeTypeApproximator.approximateToSuperType(type, conf): false
// means the type itself is the result. type <: result.
func (a *Approximator) ApproximateToSuperType(t TypeId, conf Conf) (TypeId, bool) {
	if a.fastPathSkipApproximation(t, conf) {
		return 0, false
	}
	return a.ApproximateToSuperTypeWithCaches(t, conf, nil)
}

// ApproximateToSubType is ConeTypeApproximator.approximateToSubType(type, conf). result <: type.
func (a *Approximator) ApproximateToSubType(t TypeId, conf Conf) (TypeId, bool) {
	if a.fastPathSkipApproximation(t, conf) {
		return 0, false
	}
	return a.ApproximateToSubTypeWithCaches(t, conf, nil)
}

// ApproximateToSuperTypeInInference is AbstractTypeApproximator.approximateToSuperType(type,
// conf) as the inference code calls it: through the base method, so never with
// fastPathSkipApproximation (e.g. Comparable<String & Int> becomes Comparable<*> when a type
// variable is fixed).
func (a *Approximator) ApproximateToSuperTypeInInference(t TypeId, conf Conf) (TypeId, bool) {
	return a.ApproximateToSuperTypeWithCaches(t, conf, nil)
}

// ApproximateToSubTypeInInference: see ApproximateToSuperTypeInInference.
func (a *Approximator) ApproximateToSubTypeInInference(t TypeId, conf Conf) (TypeId, bool) {
	return a.ApproximateToSubTypeWithCaches(t, conf, nil)
}

func cacheOf(caches ApproximatorCaches, conf Conf) *ApproximatorCache {
	if caches == nil {
		return NewApproximatorCache()
	}
	cache, ok := caches[conf]
	if !ok {
		cache = NewApproximatorCache()
		caches[conf] = cache
	}
	return cache
}

// ApproximateToSuperTypeWithCaches is approximateToSuperType(type, conf, caches).
func (a *Approximator) ApproximateToSuperTypeWithCaches(t TypeId, conf Conf, caches ApproximatorCaches) (TypeId, bool) {
	return a.toSuper(t, -a.c.TypeDepthForApproximation(t), conf, cacheOf(caches, conf))
}

// ApproximateToSubTypeWithCaches is approximateToSubType(type, conf, caches).
func (a *Approximator) ApproximateToSubTypeWithCaches(t TypeId, conf Conf, caches ApproximatorCaches) (TypeId, bool) {
	return a.toSub(t, -a.c.TypeDepthForApproximation(t), conf, cacheOf(caches, conf))
}

// ClearCache is clearCache().
func (a *Approximator) ClearCache() {
	a.mu.Lock()
	clear(a.incorporationToSub)
	clear(a.incorporationToSuper)
	a.mu.Unlock()
}

// fastPathSkipApproximation is ConeTypeApproximator.fastPathSkipApproximation.
func (a *Approximator) fastPathSkipApproximation(t TypeId, conf Conf) bool {
	c := a.c
	if IsClassLike(t) && len(t.TypeArguments()) == 0 {
		if tc := c.TypeConstructorRigid(t); !c.IsLocalType(tc) && !c.IsAnonymous(tc) {
			return true
		}
	}
	if !c.Supports(AvoidApproximationOfRecursiveCapturedTypesWithNoReason) {
		return false
	}
	// A configuration designed to approximate more than ILT/captured types does so.
	if !conf.IsCapturedTypesAndILTApproximation() {
		return false
	}
	return !c.Contains(t, func(x TypeId) bool {
		switch x.Kind() {
		case KIntegerLiteral:
			return true
		case KCaptured:
			return conf.ShouldApproximateCapturedType(c, x)
		}
		return false
	})
}

// checkExceptionalCases: handled true short-circuits with (r, ok).
func (a *Approximator) checkExceptionalCases(t TypeId, depth int, toSuper bool, conf Conf) (r TypeId, ok, handled bool) {
	if a.c.IsError(t) {
		if !conf.ApproximateErrorTypes() {
			return 0, false, true
		}
		return a.defaultResult(t, toSuper), true, true
	}
	// Limiting the approximation depth is obsolete.
	if !a.capturedTypeApproximationReworked && depth > 3 {
		return a.defaultResult(t, toSuper), true, true
	}
	return 0, false, false
}

func (a *Approximator) cachedValue(t TypeId, toSuper bool, conf Conf, approximate func() (TypeId, bool)) (TypeId, bool) {
	if a.capturedTypeApproximationReworked || conf != (Conf{Kind: ConfIncorporation}) {
		return approximate()
	}
	m := a.incorporationToSub
	if toSuper {
		m = a.incorporationToSuper
	}
	a.mu.Lock()
	if len(m) > cacheForIncorporationMaxSize {
		a.mu.Unlock()
		return approximate()
	}
	if r, ok := m[t]; ok {
		a.mu.Unlock()
		return r.t, r.ok
	}
	a.mu.Unlock()
	r, ok := approximate()
	a.mu.Lock()
	defer a.mu.Unlock()
	if old, exists := m[t]; exists {
		return old.t, old.ok
	}
	m[t] = approxResult{r, ok}
	return r, ok
}

func (a *Approximator) toSuper(t TypeId, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	if r, ok, handled := a.checkExceptionalCases(t, depth, true, conf); handled {
		return r, ok
	}
	return a.cachedValue(t, true, conf, func() (TypeId, bool) { return a.approximateTo(PrepareType(a.c, t), true, depth, conf, cache) })
}

func (a *Approximator) toSub(t TypeId, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	if r, ok, handled := a.checkExceptionalCases(t, depth, false, conf); handled {
		return r, ok
	}
	return a.cachedValue(t, false, conf, func() (TypeId, bool) { return a.approximateTo(PrepareType(a.c, t), false, depth, conf, cache) })
}

func (a *Approximator) direction(t TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	if toSuper {
		return a.toSuper(t, depth, conf, cache)
	}
	return a.toSub(t, depth, conf, cache)
}

func or(t TypeId, ok bool, def TypeId) TypeId {
	if ok {
		return t
	}
	return def
}

// approximateTo is approximateTo(type: KotlinTypeMarker, bound, approximateTo, depth).
func (a *Approximator) approximateTo(t TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	lower, upper, flexible := FlexibleBounds(t)
	if !flexible {
		return a.approximateRigid(t, toSuper, depth, conf, cache)
	}
	bound := lower
	if toSuper {
		bound = upper
	}
	if c.IsDynamic(t) {
		return bound, conf.ApproximateDynamic()
	}
	if c.IsRawType(t) {
		return bound, conf.ApproximateRawTypes()
	}
	if conf.ApproximateFlexible() {
		r, ok := a.approximateRigid(bound, toSuper, depth, conf, cache)
		return or(r, ok, bound), true
	}
	// inputType = L_1..U_1, resultType = L_2..U_2, inputType <: resultType: U_1 <: U_2 and
	// L_1 <: L_2.
	lr, okL := a.approximateRigid(lower, toSuper, depth, conf, cache)
	if c.IsTriviallyFlexible(t) {
		if !okL {
			return 0, false
		}
		return c.CreateTrivialFlexibleTypeOrSelf(lr), true
	}
	var ur TypeId
	var okU bool
	if !c.IsRawType(t) && !a.shouldApproximateUpperBoundSeparately(lower, upper, conf) {
		// Same type constructors: the upper bound is not approximated (an optimization).
		if okL {
			ur, okU = c.WithNullability(lr, c.IsMarkedNullable(upper)), true
		}
	} else {
		ur, okU = a.approximateRigid(upper, toSuper, depth, conf, cache)
	}
	if !okL && !okU {
		return 0, false
	}
	// C <: L..U implies C <: L; U_1 <: U_2.lower .. U_2.upper only gives U_1 <: U_2.upper.
	nl, nu := lower, upper
	if okL {
		nl = c.LowerBoundIfFlexible(lr)
	}
	if okU {
		nu = c.UpperBoundIfFlexible(ur)
	}
	return c.CreateFlexibleType(nl, nu), true
}

func (a *Approximator) shouldApproximateUpperBoundSeparately(lower, upper TypeId, conf Conf) bool {
	c := a.c
	utc := c.TypeConstructorRigid(upper)
	if c.TypeConstructorRigid(lower) != utc {
		return true
	}
	// Flexible arrays Array<X>..Array<out X>? captured to Array<X>..Array<Captured(out X)>?:
	// upstream checks that argument 0 is a captured type.
	if !c.IsArrayConstructor(utc) {
		return false
	}
	arg, ok := c.GetArgumentOrNull(upper, 0)
	return ok && arg.Kind == ProjInvariant && arg.Type.Kind() == KCaptured && conf.ShouldApproximateCapturedType(c, arg.Type)
}

func (a *Approximator) requiresLocalOrAnonymousApproximation(t TypeId, tc TypeConstructor, conf Conf) bool {
	c := a.c
	return (conf.approximateLocalTypes() && conf.shouldApproximateLocalType(c, t) && c.IsLocalType(tc)) ||
		(conf.approximateAnonymous() && c.IsAnonymous(tc))
}

func (a *Approximator) approximateLocalTypes(t TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	if !toSuper || (!conf.approximateLocalTypes() && !conf.approximateAnonymous()) {
		return 0, false
	}
	if !a.requiresLocalOrAnonymousApproximation(t, c.TypeConstructorRigid(t), conf) {
		return 0, false
	}
	state := c.NewTypeCheckerState(false, false)
	// isK2: breadth first for a non-local, non-anonymous supertype other than Any; else Any.
	var result TypeId
	found := false
	visited := map[TypeId]struct{}{}
	queue := []TypeId{t}
	for head := 0; head < len(queue); head++ {
		cur := queue[head]
		if _, ok := visited[cur]; ok {
			continue
		}
		visited[cur] = struct{}{}
		ctc := c.TypeConstructorRigid(cur)
		if !a.requiresLocalOrAnonymousApproximation(cur, ctc, conf) {
			result, found = c.WithNullabilityRigid(cur, c.IsMarkedNullable(t)), true
			break
		}
		for _, s := range c.Supertypes(ctc) {
			for _, f := range FindCorrespondingSupertypes(state, t, c.TypeConstructor(s)) {
				if !c.IsAnyConstructor(c.TypeConstructorRigid(f)) {
					queue = append(queue, f)
				}
			}
		}
	}
	if !found {
		result = c.WithNullabilityRigid(c.AnyType(), c.IsMarkedNullable(t))
	}
	// The checker captures projections in the supertype, which may leave a public type with
	// a captured (from subtyping) argument: approximate again.
	cache.beingApproximatedToSupertype[t] = struct{}{}
	if r, ok := a.approximateRigid(result, true, depth, conf, cache); ok && c.IsRigidType(r) {
		result = r
	}
	delete(cache.beingApproximatedToSupertype, t)
	return result, true
}

// isIntersectionTypeEffectivelyNothing: a component is a primitive number type.
func (a *Approximator) isIntersectionTypeEffectivelyNothing(tc TypeConstructor) bool {
	c := a.c
	for _, it := range c.Supertypes(tc) {
		if !c.IsMarkedNullable(it) && c.IsSignedOrUnsignedNumberType(it) {
			return true
		}
	}
	return false
}

func (a *Approximator) approximateIntersectionType(t TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	tc := c.TypeConstructorRigid(t)
	supertypes := c.Supertypes(tc)
	if len(supertypes) == 0 {
		panic("Supertypes for intersection type should not be empty: " + RenderType(t))
	}
	ub := c.GetUpperBoundForApproximationOfIntersectionType(t)
	if toSuper && conf.IntersectionStrategy() == IntersectionToCommonSupertype && ub != 0 {
		r, ok := a.toSuper(ub, depth, conf, cache)
		return or(r, ok, ub), true
	}
	approximated := false
	types := make([]TypeId, len(supertypes))
	for i, it := range supertypes {
		n, ok := a.direction(it, toSuper, depth, conf, cache)
		types[i] = or(n, ok, it)
		approximated = approximated || ok
	}
	// ALLOWED: A <: A', B <: B' => A & B <: A' & B'. Else only Nothing is a subtype of an
	// intersection.
	var base TypeId
	if conf.IntersectionStrategy() == IntersectionAllowed {
		if !approximated {
			return 0, false
		}
		base = a.intersectTypes(types, ub, toSuper, depth, conf, cache)
	} else {
		if !toSuper {
			return a.defaultResult(t, false), true
		}
		r := CommonSuperType(c, types)
		n, ok := a.toSuper(r, depth, conf, cache)
		base = or(n, ok, r)
	}
	if c.IsMarkedNullable(t) {
		return c.WithNullability(base, true), true
	}
	return base, true
}

func (a *Approximator) intersectTypes(types []TypeId, ub TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) TypeId {
	c := a.c
	it := c.IntersectTypes(types)
	if ub == 0 {
		return it
	}
	alt, ok := a.direction(ub, toSuper, depth, conf, cache)
	return c.CreateTypeWithUpperBoundForIntersectionResult(it, or(alt, ok, ub))
}

func (a *Approximator) approximateCapturedType(captured TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	computed, being := cache.resultsForSubtype, cache.beingApproximatedToSubtype
	if toSuper {
		computed, being = cache.resultsForSupertype, cache.beingApproximatedToSupertype
	}
	if r, ok := computed[captured]; ok {
		return r.t, r.ok
	}
	if a.capturedTypeApproximationReworked {
		if _, ok := being[captured]; ok {
			return a.c.CreateErrorType("Captured types loop should be handled at approximateParametrizedType", captured), true
		}
		being[captured] = struct{}{}
	}
	r, ok := a.doApproximateCapturedType(captured, toSuper, depth, conf, cache)
	if !a.capturedTypeApproximationReworked {
		return r, ok
	}
	delete(being, captured)
	// Only FROM_EXPRESSION results are worth storing.
	if cc, _ := a.c.AsCapturedType(captured); a.c.CaptureStatus(cc) != CaptureFromExpression {
		return r, ok
	}
	computed[captured] = approxResult{r, ok}
	return r, ok
}

func (a *Approximator) doApproximateCapturedType(captured TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	cc, _ := c.AsCapturedType(captured)
	supertypes := c.Supertypes(TypeConstructor{Kind: TCCaptured, Captured: cc})
	var baseSuper TypeId
	switch len(supertypes) {
	case 0:
		baseSuper = c.NullableAnyType() // C = in Int: the supertype of C and C? is Any?
	case 1:
		baseSuper = a.replaceRecursionWithStarProjection(supertypes[0], captured)
	default:
		// KClass<Cap<out A!>> (supertypes Any and A..A?) becomes KClass<out A!>, closer to K1.
		if p := c.Projection(cc); p.Kind != ProjStar {
			baseSuper = p.Type
		} else {
			replaced := make([]TypeId, len(supertypes))
			for i, s := range supertypes {
				replaced[i] = a.replaceRecursionWithStarProjection(s, captured)
			}
			baseSuper = c.IntersectTypes(replaced)
		}
	}
	baseSub := c.LowerType(cc)
	if baseSub == 0 {
		baseSub = c.NothingType()
	}
	var supR, subR TypeId
	var supOK, subOK, haveSup, haveSub bool
	if !conf.ShouldApproximateCapturedType(c, captured) {
		// Bounds with unauthorized types cannot stay as is, and a new captured type has unclear
		// meaning: approximate (KT-65228).
		if a.capturedTypeApproximationReworked {
			return 0, false
		}
		supR, supOK = a.toSuper(baseSuper, depth, conf, cache)
		subR, subOK = a.toSub(baseSub, depth, conf, cache)
		haveSup, haveSub = true, true
		if !supOK && !subOK {
			return 0, false
		}
	}
	var base TypeId
	if toSuper {
		if !haveSup {
			supR, supOK = a.toSuper(baseSuper, depth, conf, cache)
		}
		base = or(supR, supOK, baseSuper)
	} else {
		if !haveSub {
			subR, subOK = a.toSub(baseSub, depth, conf, cache)
		}
		base = or(subR, subOK, baseSub)
	}
	// C = in Int, Int <: C => Int? <: C?; C = out Number, C <: Number => C? <: Number?
	r := base
	if c.IsMarkedNullable(captured) {
		r = c.WithNullability(base, true)
	}
	// K1 compatibility: captured types with RAW supertypes approximate to non-raw types.
	if conf.convertToNonRawVersionAfterApproximationInK2() && c.IsRawType(r) {
		r = c.ConvertToNonRaw(r)
	}
	return r, true
}

// replaceRecursionWithStarProjection is replaceRecursionWithStarProjection.
func (a *Approximator) replaceRecursionWithStarProjection(t, captured TypeId) TypeId {
	// Recursion is handled by approximateParametrizedType.
	if a.capturedTypeApproximationReworked {
		return t
	}
	c := a.c
	unwrap := func(p Projection) (TypeId, bool) {
		if p.Kind == ProjStar {
			return 0, false
		}
		x := c.LowerBoundIfFlexible(p.Type)
		if _, ok := c.AsCapturedTypeUnwrappingDnn(x); ok {
			return c.OriginalIfDefinitelyNotNullable(x), true
		}
		return 0, false
	}
	hit := false
	for _, p := range t.TypeArguments() {
		if u, ok := unwrap(p); ok && u == captured {
			hit = true
			break
		}
	}
	if !hit {
		return t
	}
	return c.ReplaceArgumentsBy(t, func(p Projection) Projection {
		if u, ok := unwrap(p); ok && u == captured {
			return StarProjection
		}
		return p
	})
}

// approximateRigid is approximateTo(type: RigidTypeMarker, toSuper, depth).
func (a *Approximator) approximateRigid(t TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	if c.ArgumentsCount(t) != 0 {
		return a.approximateParametrizedType(t, toSuper, depth+1, conf, cache)
	}
	if original, ok := c.AsDefinitelyNotNullType(t); ok {
		return a.approximateDefinitelyNotNullType(original, toSuper, depth, conf, cache)
	}
	tc := c.TypeConstructorRigid(t)
	switch {
	case c.IsCapturedTypeConstructor(tc):
		return a.approximateCapturedType(t, toSuper, depth, conf, cache)
	case c.IsIntersection(tc):
		return a.approximateIntersectionType(t, toSuper, depth, conf, cache)
	case tc.Kind == TCTypeVariable:
		if !conf.ShouldApproximateTypeVariableBasedType(tc.Var) {
			return 0, false
		}
		return a.defaultResult(t, toSuper), true
	case c.IsIntegerLiteralConstantTypeConstructor(tc):
		if !conf.ApproximateIntegerLiteralConstantTypes() {
			return 0, false
		}
		// expectedTypeForIntegerLiteralType is only for top-level (possibly flexible) ILTs.
		if conf.ExpectedTypeForIntegerLiteralType() != 0 && depth > 0 {
			panic("expected type for a nested integer literal type")
		}
		return c.WithNullability(c.GetApproximatedIntegerLiteralType(tc, conf.ExpectedTypeForIntegerLiteralType()), c.IsMarkedNullable(t)), true
	case c.IsIntegerConstantOperatorTypeConstructor(tc):
		if !conf.ApproximateIntegerConstantOperatorTypes() {
			return 0, false
		}
		if conf.ExpectedTypeForIntegerLiteralType() != 0 && depth > 0 {
			panic("expected type for a nested integer literal type")
		}
		return c.WithNullability(c.GetApproximatedIntegerLiteralType(tc, conf.ExpectedTypeForIntegerLiteralType()), c.IsMarkedNullable(t)), true
	}
	return a.approximateLocalTypes(t, toSuper, depth, conf, cache) // simple classifier type
}

func (a *Approximator) approximateDefinitelyNotNullType(original TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	approximated, ok := a.direction(original, toSuper, depth, conf, cache)
	erased := c.WithNullabilityRigid(original, false)
	// T!! becomes T if T is already not null (it has not-null upper bounds).
	if c.IsTypeParameterTypeConstructor(c.TypeConstructorRigid(original)) && !c.IsNullableType(erased) {
		return erased, true
	}
	if !ok {
		return 0, false
	}
	return c.MakeDefinitelyNotNullOrNotNull(approximated, true), true
}

func isApproximateDirectionToSuper(v Variance, toSuper bool) bool {
	switch v {
	case Out:
		return toSuper
	case In:
		return !toSuper
	}
	panic("Incorrect variance Invariant")
}

func (a *Approximator) approximateParametrizedType(t TypeId, toSuper bool, depth int, conf Conf, cache *ApproximatorCache) (TypeId, bool) {
	c := a.c
	tc := c.TypeConstructorRigid(t)
	if c.ParametersCount(tc) != c.ArgumentsCount(t) {
		if !conf.ApproximateErrorTypes() {
			return c.CreateErrorType("Inconsistent type: "+RenderType(t)+" (parameters.size = "+strconv.Itoa(c.ParametersCount(tc))+
				", arguments.size = "+strconv.Itoa(c.ArgumentsCount(t))+")", t), true
		}
		return a.defaultResult(t, toSuper), true
	}
	n := c.ArgumentsCount(t)
	newArgs := make([]Projection, n)
	set := make([]bool, n)
	for index := range n {
		parameter := c.GetParameter(tc, index)
		argument := c.GetArgument(t, index)
		if argument.Kind == ProjStar {
			continue
		}
		argumentType := argument.Type
		ev, ok := EffectiveVariance(c.ParameterVariance(parameter), c.ProjectionVariance(argument))
		if !ok {
			return a.createApproximatedResultForInconsistentArgumentVariance(t, parameter, argument, index, toSuper, conf), true
		}
		simple := UnwrapToSimpleTypeUsingLowerBound(argumentType)
		captured, isCaptured := TypeId(0), false
		if _, ok := c.AsCapturedType(simple); ok {
			captured, isCaptured = simple, true
		}
		// approximateToSuperTypeWithRecursionPrevention: proceed false continues the loop.
		toSuperWithRecursionPrevention := func() (r TypeId, ok, proceed bool) {
			if a.capturedTypeApproximationReworked {
				if _, being := cache.beingApproximatedToSupertype[simple]; being {
					if (isCaptured && conf.ShouldApproximateCapturedType(c, captured)) ||
						a.requiresLocalOrAnonymousApproximation(simple, c.TypeConstructor(simple), conf) {
						newArgs[index], set[index] = StarProjection, true
					}
					// else: the argument type stays as is
					return 0, false, false
				}
			}
			x, ok := a.toSuper(argumentType, depth, conf, cache)
			if ok {
				x = a.makeApproximatedFlexibleNotNullIfUpperBoundNotNull(x, argumentType, parameter, conf)
			}
			return x, ok, true
		}
		var subR TypeId
		var subOK, haveSub bool
		toSubOnce := func() (TypeId, bool) {
			if !haveSub {
				subR, subOK = a.toSub(argumentType, depth, conf, cache)
				haveSub = true
			}
			return subR, subOK
		}
		if a.shouldApproximateStarBasedCapturedTypeArgumentAsItsProjection(captured, isCaptured, parameter, ev, toSuper, conf) {
			cc, _ := c.AsCapturedType(captured)
			newArgs[index], set[index] = c.Projection(cc), true
			continue
		}
		switch ev {
		case Out, In:
			if a.shouldApproximateIntersectionContravariantlyPlacedArgumentTypeToStar(argumentType, ev, conf) {
				newArgs[index], set[index] = StarProjection, true
				continue
			}
			// Out<Foo> <: Out<superType(Foo)>, In<Foo> <: In<subType(Foo)>
			var approximated TypeId
			if isApproximateDirectionToSuper(ev, toSuper) {
				r, ok, proceed := toSuperWithRecursionPrevention()
				if !proceed || !ok {
					continue
				}
				approximated = r
			} else {
				r, ok := toSubOnce()
				if !ok {
					continue
				}
				approximated = r
			}
			switch {
			case a.useStarProjectionInCaseIntersectionApproximatedWithUpperBoundViolation(ev, parameter, argumentType, approximated, conf):
				newArgs[index] = StarProjection
			case c.ParameterVariance(parameter) == Invariant:
				newArgs[index] = c.CreateTypeArgument(approximated, ev)
			default:
				newArgs[index] = InvariantOf(approximated)
			}
			set[index] = true
		case Invariant:
			if !toSuper {
				// Inv<Foo> cannot be approximated to a subtype.
				sub, ok := toSubOnce()
				if !ok {
					continue
				}
				// Inv<Foo!> is a supertype of Inv<Foo?>
				if !EqualTypesCtx(c, argumentType, sub, conf.StubTypesEqualToAnything(), false) {
					return a.defaultResult(t, toSuper), true
				}
				// also Captured(out Nothing) = Nothing
				newArgs[index], set[index] = InvariantOf(sub), true
				continue
			}
			// Inv<C>, C = Captured(in Int): Inv<in Int> (Inv<C> <: Inv<in Int> as Int <: C).
			if c.IsCapturedTypeConstructor(c.TypeConstructor(argumentType)) {
				sub, ok := a.toSub(argumentType, depth, conf, cache)
				if !ok {
					continue
				}
				if a.shouldUseSubTypeForCapturedArgument(sub, argumentType, depth, conf, cache) {
					newArgs[index], set[index] = c.CreateTypeArgument(sub, In), true
					continue
				}
			}
			// null: the type can stay as is
			sup, ok, proceed := toSuperWithRecursionPrevention()
			if !proceed || !ok {
				continue
			}
			trivialSuper := a.isTrivialSuper(sup)
			var sub TypeId
			var okSub bool
			if trivialSuper {
				sub, okSub = toSubOnce()
			}
			switch {
			case trivialSuper && !okSub:
				continue // seems like this is never null
			case trivialSuper && !a.isTrivialSub(sub):
				// Inv<In<C>>, C = Captured(in Int): Inv<out In<Int>> and Inv<in In<Any?>> are both
				// possible; choose the former.
				newArgs[index] = c.CreateTypeArgument(sub, In)
			case EqualTypesCtx(c, argumentType, sup, conf.StubTypesEqualToAnything(), false):
				newArgs[index] = InvariantOf(sup)
			default:
				newArgs[index] = c.CreateTypeArgument(sup, Out)
			}
			set[index] = true
		}
	}
	anySet := false
	for _, s := range set {
		anySet = anySet || s
	}
	if !anySet {
		return a.approximateLocalTypes(t, toSuper, depth, conf, cache)
	}
	list := make([]Projection, n)
	for i := range n {
		if set[i] {
			list[i] = newArgs[i]
		} else {
			list[i] = c.GetArgument(t, i)
		}
	}
	approximated := c.ReplaceArguments(t, list)
	r, ok := a.approximateLocalTypes(approximated, toSuper, depth, conf, cache)
	return or(r, ok, approximated), true
}

func (a *Approximator) useStarProjectionInCaseIntersectionApproximatedWithUpperBoundViolation(ev Variance, parameter TypeParamId, argumentType, approximated TypeId, conf Conf) bool {
	c := a.c
	if conf.IntersectionStrategy() == IntersectionAllowed || ev != Out || !c.IsIntersection(c.TypeConstructor(argumentType)) {
		return false
	}
	for i := range c.UpperBoundCount(parameter) {
		if !IsSubtypeOfCtx(c, approximated, c.GetUpperBound(parameter, i), true) {
			return true
		}
	}
	return false
}

// shouldApproximateStarBasedCapturedTypeArgumentAsItsProjection: Captured(*) may become a star
// projection (List<*> is clearer than List<out Any?>).
func (a *Approximator) shouldApproximateStarBasedCapturedTypeArgumentAsItsProjection(captured TypeId, isCaptured bool, parameter TypeParamId, ev Variance, toSuper bool, conf Conf) bool {
	c := a.c
	if !isCaptured {
		return false
	}
	cc, _ := c.AsCapturedType(captured)
	if c.Projection(cc).Kind != ProjStar {
		return false
	}
	// SomeClass<Captured(*)> cannot be approximated to the subtype SomeClass<*>.
	if !toSuper {
		return false
	}
	// The captured type is left as is.
	if !conf.ShouldApproximateCapturedType(c, captured) {
		return false
	}
	// In<Captured(*)> is nicer as In<*> than In<Nothing>.
	if a.capturedTypeApproximationReworked && (c.LowerType(cc) == 0 || a.isTrivialSub(c.LowerType(cc))) && c.ParameterVariance(parameter) == In {
		return true
	}
	// class A<T : CharSequence>, C1 = Captured(*) from A<*>: List<C1> becomes
	// List<out CharSequence>, not List<*>.
	if c.CapturedTypeParameter(cc) != parameter {
		return false
	}
	if ev == Out || ev == Invariant {
		return true
	}
	return a.capturedTypeApproximationReworked
}

func (a *Approximator) shouldApproximateIntersectionContravariantlyPlacedArgumentTypeToStar(argumentType TypeId, ev Variance, conf Conf) bool {
	c := a.c
	tc := c.TypeConstructor(argumentType)
	return conf.ApproximateIntersectionTypesInContravariantPositions() && ev == In && c.IsIntersection(tc) && a.isIntersectionTypeEffectivelyNothing(tc)
}

func variancePtrDebug(v Variance, ok bool) string {
	if !ok {
		return "None"
	}
	return "Some(" + v.String() + ")"
}

func (a *Approximator) createApproximatedResultForInconsistentArgumentVariance(t TypeId, parameter TypeParamId, argument Projection, index int, toSuper bool, conf Conf) TypeId {
	if conf.ApproximateErrorTypes() {
		return a.defaultResult(t, toSuper)
	}
	v, ok := argument.Variance()
	return a.c.CreateErrorType("Inconsistent type: "+RenderType(t)+" ("+strconv.Itoa(index)+" parameter has declared variance: "+
		a.c.ParameterVariance(parameter).String()+", but argument variance is "+variancePtrDebug(v, ok)+")", t)
}

func (a *Approximator) makeApproximatedFlexibleNotNullIfUpperBoundNotNull(t, nonApproximated TypeId, parameter TypeParamId, conf Conf) TypeId {
	c := a.c
	if !conf.ApproximateFlexible() {
		return t
	}
	if a.isFlexibleOrCapturedWithFlexibleSuperTypes(nonApproximated) {
		for _, b := range c.GetUpperBounds(parameter) {
			if !c.IsNullableType(b) {
				return c.WithNullability(t, false)
			}
		}
	}
	return t
}

func (a *Approximator) isFlexibleOrCapturedWithFlexibleSuperTypes(t TypeId) bool {
	c := a.c
	if c.HasFlexibleNullability(t) {
		return true
	}
	r, ok := c.AsRigidType(t)
	if !ok {
		return false
	}
	cc, ok := c.AsCapturedTypeUnwrappingDnn(r)
	if !ok {
		return false
	}
	for _, s := range c.Supertypes(TypeConstructor{Kind: TCCaptured, Captured: cc}) {
		if !c.HasFlexibleNullability(s) {
			return false
		}
	}
	return true
}

func (a *Approximator) shouldUseSubTypeForCapturedArgument(sub, capturedArgument TypeId, depth int, conf Conf, cache *ApproximatorCache) bool {
	c := a.c
	if a.isTrivialSub(sub) {
		return false
	}
	// Not Nothing?: the lower bound is non-trivial.
	if !c.IsNullableNothingMarker(c.LowerBoundIfFlexible(sub)) {
		return true
	}
	// Nothing?: trivial only if the nullability came from the captured type itself.
	if !c.IsMarkedNullable(capturedArgument) {
		return true
	}
	nn, ok := a.toSub(c.WithNullability(capturedArgument, false), depth, conf, cache)
	if !ok {
		panic("Not-marked-nullable version of captured type approximation should also return not-null")
	}
	return !a.isTrivialSub(nn)
}

func (a *Approximator) defaultResult(t TypeId, toSuper bool) TypeId {
	c := a.c
	switch {
	case toSuper:
		return c.NullableAnyType()
	case IsSimple(t) && c.IsMarkedNullable(t):
		return c.NullableNothingType()
	}
	return c.NothingType()
}

// isTrivialSuper: Any? or Any!.
func (a *Approximator) isTrivialSuper(t TypeId) bool {
	return a.c.IsNullableAnyMarker(a.c.UpperBoundIfFlexible(t))
}

// isTrivialSub: Nothing or Nothing!.
func (a *Approximator) isTrivialSub(t TypeId) bool {
	return a.c.IsNothingMarker(a.c.LowerBoundIfFlexible(t))
}
