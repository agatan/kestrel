package typesystem

// Port of crates/kestrel_sema/src/typesystem/checker.rs (AbstractTypeChecker.kt: TypeCheckerState,
// AbstractTypeChecker, AbstractNullabilityChecker, AbstractFlexibilityChecker, and
// ConeTypePreparator.kt of the Kotlin project, Apache License 2.0). TypeCheckerState's open
// methods (overridden by the constraint system) are the Hooks interface; its methods receive
// the whole state, so an implementation can recurse with its overrides active.

import (
	"sync"

	. "github.com/agatan/kestrel/internal/sema"
)

// LowerCapturedTypePolicy is TypeCheckerState.LowerCapturedTypePolicy.
type LowerCapturedTypePolicy uint8

const (
	CheckOnlyLower LowerCapturedTypePolicy = iota
	CheckSubtypeAndLower
	SkipLower
)

// PolicyKind is the TypeCheckerState.SupertypesPolicy variant.
type PolicyKind uint8

const (
	PolicyNone PolicyKind = iota
	PolicyUpperIfFlexible
	PolicyLowerIfFlexible
	// PolicySubstitute is the DoCustomTransform of substitutionSupertypePolicy (a nil
	// Substitutor is ConeSubstitutor.Empty).
	PolicySubstitute
)

type SupertypesPolicy struct {
	Kind        PolicyKind
	Substitutor *ConeSubstitutorByMap
}

// TransformType is SupertypesPolicy.transformType(state, type).
func (p SupertypesPolicy) TransformType(c Context, t TypeId) TypeId {
	switch p.Kind {
	case PolicyUpperIfFlexible:
		return c.UpperBoundIfFlexible(t)
	case PolicyLowerIfFlexible:
		return c.LowerBoundIfFlexible(t)
	case PolicySubstitute:
		lower := c.LowerBoundIfFlexible(t)
		if p.Substitutor != nil {
			return p.Substitutor.SubstituteOrSelf(c, lower)
		}
		return lower
	}
	panic("SupertypesPolicy.None.transformType should not be called")
}

// Hooks are the open members of TypeCheckerState the constraint system overrides.
type Hooks interface {
	// GetLowerCapturedTypePolicy is getLowerCapturedTypePolicy(subType, superType).
	GetLowerCapturedTypePolicy(s *TypeCheckerState, sub, superCaptured TypeId) LowerCapturedTypePolicy
	// AddSubtypeConstraint is addSubtypeConstraint; handled false for null.
	AddSubtypeConstraint(s *TypeCheckerState, sub, sup TypeId, isFromNullabilityConstraint bool) (result, handled bool)
	// RunForEquality is runForEquality(a, b, block).
	RunForEquality(s *TypeCheckerState, a, b TypeId, block func(*TypeCheckerState) bool) bool
	// RunForkingPoint is runForkingPoint { fork { ... } } with count forks.
	RunForkingPoint(s *TypeCheckerState, count int, fork func(*TypeCheckerState, int) bool) bool
	// CustomIsSubtypeOf is customIsSubtypeOf (customSubtypingCallback); handled false for null.
	CustomIsSubtypeOf(s *TypeCheckerState, sub, sup TypeId) (result, handled bool)
}

// NoHooks is the plain TypeCheckerState behavior (embed it to override some members).
type NoHooks struct{}

func (NoHooks) GetLowerCapturedTypePolicy(*TypeCheckerState, TypeId, TypeId) LowerCapturedTypePolicy {
	return CheckSubtypeAndLower
}
func (NoHooks) AddSubtypeConstraint(*TypeCheckerState, TypeId, TypeId, bool) (bool, bool) {
	return false, false
}
func (NoHooks) RunForEquality(s *TypeCheckerState, _, _ TypeId, block func(*TypeCheckerState) bool) bool {
	return block(s)
}

// RunForkingPoint runs the forks in order until one succeeds (ForkPointContext.Default).
func (NoHooks) RunForkingPoint(s *TypeCheckerState, count int, fork func(*TypeCheckerState, int) bool) bool {
	for i := range count {
		if fork(s, i) {
			return true
		}
	}
	return false
}
func (NoHooks) CustomIsSubtypeOf(*TypeCheckerState, TypeId, TypeId) (bool, bool) { return false, false }

// TypeCheckerState is TypeCheckerState: stateful, one per top-level operation.
type TypeCheckerState struct {
	Ctx                         Context
	IsErrorTypeEqualsToAnything bool
	IsStubTypeEqualsToAnything  bool
	// IsDnnTypesEqualToFlexible makes T & Any = T .. T? hold (override matching against Java).
	IsDnnTypesEqualToFlexible bool
	AllowedTypeVariable       bool
	Hooks                     Hooks
	// plainHooks: Hooks is NoHooks; the hot calls then take its behavior without a dynamic call
	// (and without the closures RunForEquality and RunForkingPoint take).
	plainHooks      bool
	argumentsDepth  int
	supertypesDeque []TypeId
	supertypesSet   map[TypeId]struct{}
}

// NewTypeCheckerState is ConeInferenceContext.newTypeCheckerState (FIR always allows type
// variables).
func NewTypeCheckerState(c Context, errorTypesEqualToAnything, stubTypesEqualToAnything, dnnTypesEqualToFlexible bool, hooks Hooks) *TypeCheckerState {
	return &TypeCheckerState{Ctx: c, IsErrorTypeEqualsToAnything: errorTypesEqualToAnything, IsStubTypeEqualsToAnything: stubTypesEqualToAnything,
		IsDnnTypesEqualToFlexible: dnnTypesEqualToFlexible, AllowedTypeVariable: true, Hooks: hooks, plainHooks: isNoHooks(hooks)}
}

func isNoHooks(h Hooks) bool {
	_, ok := h.(NoHooks)
	return ok
}

// RefineType is refineType (AbstractTypeRefiner.Default: identity).
func (s *TypeCheckerState) RefineType(t TypeId) TypeId { return t }

// PrepareType is prepareType (ConeTypePreparator.prepareType).
func (s *TypeCheckerState) PrepareType(t TypeId) TypeId { return PrepareType(s.Ctx, t) }

func (s *TypeCheckerState) runWithArgumentsSettings(subArgument TypeId, f func(*TypeCheckerState) bool) bool {
	if s.argumentsDepth > 100 {
		panic("Arguments depth is too high. Some related argument: " + RenderType(subArgument))
	}
	s.argumentsDepth++
	r := f(s)
	s.argumentsDepth--
	return r
}

// AnySupertype is anySupertype(start, predicate, supertypesPolicy): breadth first.
func (s *TypeCheckerState) AnySupertype(start TypeId, predicate func(TypeId) bool, policyOf func(TypeId) SupertypesPolicy) bool {
	if predicate(start) {
		return true
	}
	// initialize(): the buffers are reused; take them so that nested checker calls made by
	// the policy get their own.
	deque, visited := s.supertypesDeque[:0], s.supertypesSet
	s.supertypesDeque, s.supertypesSet = nil, nil
	if visited == nil {
		visited = map[TypeId]struct{}{}
	}
	c := s.Ctx
	deque = append(deque, start)
	found := false
outer:
	for head := 0; head < len(deque); head++ {
		current := deque[head]
		if _, ok := visited[current]; ok {
			continue
		}
		visited[current] = struct{}{}
		policy := policyOf(current)
		if policy.Kind == PolicyNone {
			continue
		}
		for _, supertype := range c.Supertypes(c.TypeConstructorRigid(current)) {
			n := policy.TransformType(c, supertype)
			if predicate(n) {
				found = true
				break outer
			}
			deque = append(deque, n)
		}
	}
	clear(visited)
	s.supertypesDeque, s.supertypesSet = deque[:0], visited
	return found
}

// IsAllowedTypeVariable is isAllowedTypeVariable(type).
func (s *TypeCheckerState) IsAllowedTypeVariable(t TypeId) bool {
	return s.AllowedTypeVariable && s.Ctx.IsTypeVariableType(t)
}

// PrepareType is ConeTypePreparator.prepareType.
func PrepareType(c Context, t TypeId) TypeId {
	if k := t.Kind(); k == KFlexible || k == KDynamic {
		return c.MapTypesOrSelf(t, true, func(b TypeId) (TypeId, bool) { return prepareRigid(c, b), true })
	}
	return prepareRigid(c, t)
}

func prepareRigid(c Context, t TypeId) TypeId {
	if t.IsDirect() {
		return t
	}
	d := t.Data()
	switch d.Kind {
	case KClass:
		return c.FullyExpandedType(t)
	case KDefinitelyNotNull:
		return DefinitelyNotNullType(prepareRigid(c, d.Lower))
	}
	return t
}

// ClearTypeFromUnnecessaryAttributes is ConeTypePreparator.clearTypeFromUnnecessaryAttributes
// (dropEnhancedNullability).
func ClearTypeFromUnnecessaryAttributes(c Context, t TypeId) TypeId {
	return dropEnhancedNullability(c, t)
}

func dropEnhancedNullability(c Context, t TypeId) TypeId {
	d := t.Value()
	switch d.Kind {
	case KFlexible:
		l, u := dropEnhancedNullability(c, d.Lower), dropEnhancedNullability(c, d.Upper)
		if l == d.Lower && u == d.Upper {
			return t
		}
		if IsRawFlexible(t) {
			return NewRaw(l, u)
		}
		return NewFlexible(l, u)
	case KIntersection:
		n := make([]TypeId, len(d.Types()))
		same := true
		for i, x := range d.Types() {
			n[i] = dropEnhancedNullability(c, x)
			same = same && n[i] == x
		}
		if same {
			return t
		}
		ub := d.Upper
		if ub != 0 {
			ub = dropEnhancedNullability(c, ub)
		}
		return NewIntersection(n, ub)
	case KCaptured:
		cd := d.Constructor.Data()
		lower := cd.LowerType
		if lower != 0 {
			lower = dropEnhancedNullability(c, lower)
		}
		proj := dropProjection(c, cd.Projection)
		result := t
		if lower != cd.LowerType || proj != cd.Projection {
			cc := AllocCapturedConstructor(proj, lower, cd.CaptureStatus, 0)
			nd := d.Spec()
			nd.Constructor = cc
			result = Intern(nd)
		}
		return dropEnhancedNullabilityRigid(c, result)
	}
	return dropEnhancedNullabilityRigid(c, t)
}

func dropEnhancedNullabilityRigid(c Context, t TypeId) TypeId {
	x := WithAttributes(t, RemoveFlags(ptr(Attributes(t)), AttrEnhancedNullability))
	return WithArgumentsBy(x, func(p Projection) Projection { return dropProjection(c, p) })
}

func dropProjection(c Context, p Projection) Projection {
	if p.Kind == ProjStar {
		return p
	}
	return ReplaceProjectionType(p, dropEnhancedNullability(c, p.Type))
}

// IsSubtypeOfCtx is AbstractTypeChecker.isSubtypeOf(context, subType, superType,
// stubTypesEqualToAnything): a fresh state with error types equal to anything.
func IsSubtypeOfCtx(c Context, sub, sup TypeId, stubTypesEqualToAnything bool) bool {
	if sub == sup {
		return true
	}
	s := acquireState(c, true, stubTypesEqualToAnything, false)
	r := IsSubtypeOf(s, sub, sup)
	releaseState(s)
	return r
}

// EqualTypesCtx is AbstractTypeChecker.equalTypes(context, a, b, stubTypesEqualToAnything,
// dnnTypesEqualToFlexible).
func EqualTypesCtx(c Context, a, b TypeId, stubTypesEqualToAnything, dnnTypesEqualToFlexible bool) bool {
	if a == b {
		return true
	}
	s := acquireState(c, false, stubTypesEqualToAnything, dnnTypesEqualToFlexible)
	r := EqualTypes(s, a, b)
	releaseState(s)
	return r
}

// statePool holds the TypeCheckerStates of the context-level checks (a state does not outlive
// the check it is made for; its supertype buffers are reused).
var statePool = sync.Pool{New: func() any { return new(TypeCheckerState) }}

func acquireState(c Context, errorTypesEqualToAnything, stubTypesEqualToAnything, dnnTypesEqualToFlexible bool) *TypeCheckerState {
	s := statePool.Get().(*TypeCheckerState)
	deque, set := s.supertypesDeque, s.supertypesSet
	*s = TypeCheckerState{Ctx: c, IsErrorTypeEqualsToAnything: errorTypesEqualToAnything, IsStubTypeEqualsToAnything: stubTypesEqualToAnything,
		IsDnnTypesEqualToFlexible: dnnTypesEqualToFlexible, AllowedTypeVariable: true, Hooks: NoHooks{}, plainHooks: true, supertypesDeque: deque[:0], supertypesSet: set}
	return s
}

func releaseState(s *TypeCheckerState) {
	s.Ctx, s.Hooks, s.plainHooks = Context{}, nil, false
	statePool.Put(s)
}

// IsSubtypeOfClass is isSubtypeOfClass(typeConstructor, superConstructor): class types
// ignoring their arguments.
func IsSubtypeOfClass(c Context, tc, superConstructor TypeConstructor) bool {
	if tc == superConstructor {
		return true
	}
	for _, s := range c.Supertypes(tc) {
		if IsSubtypeOfClass(c, c.TypeConstructor(s), superConstructor) {
			return true
		}
	}
	return false
}

// IsSubtypeOf is AbstractTypeChecker.isSubtypeOf(state, subType, superType).
func IsSubtypeOf(s *TypeCheckerState, sub, sup TypeId) bool {
	return IsSubtypeOfFull(s, sub, sup, false)
}

// IsSubtypeOfFull is isSubtypeOf(state, subType, superType, isFromNullabilityConstraint).
func IsSubtypeOfFull(s *TypeCheckerState, sub, sup TypeId, isFromNullabilityConstraint bool) bool {
	if sub == sup {
		return true
	}
	if !s.plainHooks {
		if r, ok := s.Hooks.CustomIsSubtypeOf(s, sub, sup); ok {
			return r
		}
	}
	return completeIsSubTypeOf(s, sub, sup, isFromNullabilityConstraint)
}

// EqualTypes is AbstractTypeChecker.equalTypes(state, a, b).
func EqualTypes(s *TypeCheckerState, a, b TypeId) bool {
	c := s.Ctx
	if a == b {
		return true
	}
	if isCommonDenotableType(c, a) && isCommonDenotableType(c, b) {
		ra, rb := s.PrepareType(s.RefineType(a)), s.PrepareType(s.RefineType(b))
		simpleA := c.LowerBoundIfFlexible(ra)
		if !c.AreEqualTypeConstructors(c.TypeConstructor(ra), c.TypeConstructor(rb)) {
			return false
		}
		if c.ArgumentsCount(simpleA) == 0 {
			if c.HasFlexibleNullability(ra) || c.HasFlexibleNullability(rb) {
				return true
			}
			return c.IsMarkedNullable(simpleA) == c.IsMarkedNullable(c.LowerBoundIfFlexible(rb))
		}
	}
	if s.plainHooks {
		return IsSubtypeOf(s, a, b) && IsSubtypeOf(s, b, a)
	}
	return s.Hooks.RunForEquality(s, a, b, func(s *TypeCheckerState) bool { return IsSubtypeOf(s, a, b) && IsSubtypeOf(s, b, a) })
}

func completeIsSubTypeOf(s *TypeCheckerState, sub, sup TypeId, isFromNullabilityConstraint bool) bool {
	c := s.Ctx
	ps, pp := s.PrepareType(s.RefineType(sub)), s.PrepareType(s.RefineType(sup))
	// With this flag (true for override matching), T .. T? <: T & Any is true.
	if s.IsDnnTypesEqualToFlexible && c.IsFlexible(ps) && c.IsDefinitelyNotNullType(pp) {
		rigid, _ := c.AsRigidType(pp)
		return completeIsSubTypeOf(s, c.LowerBound(ps), c.OriginalIfDefinitelyNotNullable(rigid), isFromNullabilityConstraint)
	}
	// The prepared types are expanded already: their bounds need no further expansion.
	if r, ok := checkSubtypeForSpecialCases(s, ps.LowerBoundIfFlexible(), pp.UpperBoundIfFlexible()); ok {
		if !s.plainHooks {
			s.Hooks.AddSubtypeConstraint(s, ps, pp, isFromNullabilityConstraint)
		}
		return r
	}
	// Constraints are added with flexible types, else the system never answers a flexible type.
	if !s.plainHooks {
		if r, ok := s.Hooks.AddSubtypeConstraint(s, ps, pp, isFromNullabilityConstraint); ok {
			return r
		}
	}
	return isSubtypeOfForSingleClassifierType(s, ps.LowerBoundIfFlexible(), pp.UpperBoundIfFlexible())
}

func checkSubtypeForIntegerLiteralType(s *TypeCheckerState, sub, sup TypeId) (bool, bool) {
	c := s.Ctx
	if !c.IsIntegerLiteralType(sub) && !c.IsIntegerLiteralType(sup) {
		return false, false
	}
	isTypeInIntegerLiteralType := func(ilt, t TypeId, checkSupertypes bool) bool {
		for _, p := range c.PossibleIntegerTypes(ilt) {
			if c.TypeConstructor(p) == c.TypeConstructorRigid(t) || (checkSupertypes && IsSubtypeOf(s, t, p)) {
				return true
			}
		}
		return false
	}
	isIntegerLiteralTypeInIntersectionComponents := func(t TypeId) bool {
		tc := c.TypeConstructorRigid(t)
		if !c.IsIntersection(tc) {
			return false
		}
		for _, x := range c.Supertypes(tc) {
			if r, ok := c.AsRigidType(x); ok && c.IsIntegerLiteralType(r) {
				return true
			}
		}
		return false
	}
	isCaptured := func(t TypeId) bool {
		cc, ok := c.AsCapturedType(t)
		if !ok {
			return false
		}
		p := c.Projection(cc)
		return p.Kind != ProjStar && c.IsIntegerLiteralType(c.UpperBoundIfFlexible(p.Type))
	}
	isOrCaptured := func(t TypeId) bool { return c.IsIntegerLiteralType(t) || isCaptured(t) }
	switch {
	case isOrCaptured(sub) && isOrCaptured(sup):
		return true, true
	case c.IsIntegerLiteralType(sub):
		if isTypeInIntegerLiteralType(sub, sup, false) {
			return true, true
		}
	case c.IsIntegerLiteralType(sup):
		// { Int & String } <: IntegerLiteralTypes: intersection components are checked too.
		if isIntegerLiteralTypeInIntersectionComponents(sub) || isTypeInIntegerLiteralType(sup, sub, true) {
			return true, true
		}
	}
	return false, false
}

func hasNothingSupertype(s *TypeCheckerState, t TypeId) bool {
	c := s.Ctx
	tc := c.TypeConstructorRigid(t)
	if c.IsClassTypeConstructor(tc) {
		return c.IsNothingConstructor(tc)
	}
	return s.AnySupertype(t, func(x TypeId) bool { return c.IsNothingConstructor(c.TypeConstructorRigid(x)) }, func(x TypeId) SupertypesPolicy {
		if c.IsClassType(x) {
			return SupertypesPolicy{Kind: PolicyNone}
		}
		return SupertypesPolicy{Kind: PolicyLowerIfFlexible}
	})
}

func isSubtypeOfForSingleClassifierType(s *TypeCheckerState, sub, sup TypeId) bool {
	c := s.Ctx
	if !IsPossibleSubtype(s, sub, sup) {
		return false
	}
	if r, ok := checkSubtypeForIntegerLiteralType(s, sub, sup); ok {
		if !s.plainHooks {
			s.Hooks.AddSubtypeConstraint(s, sub, sup, false)
		}
		return r
	}
	superConstructor := c.TypeConstructorRigid(sup)
	if c.AreEqualTypeConstructors(c.TypeConstructorRigid(sub), superConstructor) && c.ParametersCount(superConstructor) == 0 {
		return true
	}
	if c.IsAnyConstructor(superConstructor) {
		return true
	}
	if c.IsNonErrorConstructor(superConstructor) {
		return s.AnySupertype(sub, func(x TypeId) bool {
			tc := c.TypeConstructorRigid(x)
			return c.IsClassTypeConstructor(tc) && !c.IsAnyConstructor(tc) && !c.IsRichErrorConstructor(tc) && !c.IsRichErrorClass(tc)
		}, func(TypeId) SupertypesPolicy { return SupertypesPolicy{Kind: PolicyLowerIfFlexible} })
	}
	same := filterOutEquivalentSupertypesWithSameConstructor(s, FindCorrespondingSupertypes(s, sub, superConstructor))
	switch len(same) {
	case 0:
		return hasNothingSupertype(s, sub) // todo Nothing & Array<Number> <: Array<String>
	case 1:
		return IsSubtypeForSameConstructor(s, same[0].TypeArguments(), sup)
	}
	// At least 2 supertypes with the same constructor: rare.
	if isSubtypeForSameConstructorWithIntersectedTypeArguments(s, sub, sup, superConstructor, same) {
		return true
	}
	if s.plainHooks {
		for i := range same {
			if IsSubtypeForSameConstructor(s, same[i].TypeArguments(), sup) {
				return true
			}
		}
		return false
	}
	return s.Hooks.RunForkingPoint(s, len(same), func(s *TypeCheckerState, i int) bool {
		return IsSubtypeForSameConstructor(s, same[i].TypeArguments(), sup)
	})
}

func containsType(ts []TypeId, t TypeId) bool {
	for _, x := range ts {
		if x == t {
			return true
		}
	}
	return false
}

func filterOutEquivalentSupertypesWithSameConstructor(s *TypeCheckerState, corresponding []TypeId) []TypeId {
	c := s.Ctx
	prepare := func(t TypeId) TypeId {
		if r, ok := c.AsRigidType(s.PrepareType(t)); ok {
			return r
		}
		return t
	}
	if len(corresponding) <= 1 {
		if len(corresponding) == 1 {
			if p := prepare(corresponding[0]); p != corresponding[0] {
				return []TypeId{p}
			}
		}
		return corresponding[:len(corresponding):len(corresponding)] // unchanged (callers only read it)
	}
	// Filter out equivalent types to avoid unnecessary forking.
	var without []TypeId
	for _, t := range corresponding {
		if p := prepare(t); !containsType(without, p) {
			without = append(without, p)
		}
	}
	if len(without) == 1 {
		return without
	}
	// Drop EnhancedNullability duplicates: keep the first of Generic<T> / Generic<@EnhancedNullability T>.
	var result, cleanedSet []TypeId
	for _, st := range without {
		if cl := ClearTypeFromUnnecessaryAttributes(c, st); !containsType(cleanedSet, cl) {
			cleanedSet = append(cleanedSet, cl)
			result = append(result, st)
		}
	}
	return result
}

func isSubtypeForSameConstructorWithIntersectedTypeArguments(s *TypeCheckerState, sub, sup TypeId, superConstructor TypeConstructor, same []TypeId) bool {
	c := s.Ctx
	n := c.ParametersCount(superConstructor)
	args := make([]Projection, 0, n)
	for index := range n {
		if c.ParameterVariance(c.GetParameter(superConstructor, index)) != Out {
			return false
		}
		all := make([]TypeId, len(same))
		for i, it := range same {
			p, ok := c.GetArgumentOrNull(it, index)
			if !ok || p.Kind != ProjInvariant {
				panic("Incorrect type: " + RenderType(it) + ", subType: " + RenderType(sub) + ", superType: " + RenderType(sup))
			}
			all[i] = p.Type
		}
		args = append(args, InvariantOf(c.IntersectTypes(all)))
	}
	return IsSubtypeForSameConstructor(s, args, sup)
}

func isTypeVariableAgainstStarProjectionForSelfType(c Context, subArgumentType, superArgumentType TypeId, selfConstructor TypeConstructor) bool {
	simple, ok := c.AsRigidType(subArgumentType)
	if !ok {
		return false
	}
	cc, ok := c.AsCapturedType(simple)
	if !ok || c.Projection(cc).Kind != ProjStar {
		return false
	}
	// Only 'for subtyping' captured types are approximated before adding constraints.
	if c.CaptureStatus(cc) != CaptureForSubtyping {
		return false
	}
	tc := c.TypeConstructor(superArgumentType)
	if tc.Kind != TCTypeVariable {
		return false
	}
	p := c.TypeVariableTypeParameter(tc.Var)
	return p != 0 && c.HasRecursiveBounds(p, &selfConstructor)
}

// IsSubtypeForSameConstructor is isSubtypeForSameConstructor(capturedSubArguments, superType).
func IsSubtypeForSameConstructor(s *TypeCheckerState, capturedSubArguments []Projection, sup TypeId) bool {
	c := s.Ctx
	superTC := c.TypeConstructorRigid(sup)
	// Classes from different modules may have different numbers of type parameters.
	n := c.ParametersCount(superTC)
	if len(capturedSubArguments) != n || len(capturedSubArguments) != c.ArgumentsCount(sup) {
		return false
	}
	for index := range n {
		superProjection := c.GetArgument(sup, index)
		if superProjection.Kind == ProjStar {
			continue // A<B> <: A<*>
		}
		superArgumentType := superProjection.Type
		subArgument := capturedSubArguments[index]
		if subArgument.Kind == ProjStar {
			panic("Incorrect sub argument: star projection")
		}
		subArgumentType := subArgument.Type
		variance, ok := EffectiveVariance(c.ParameterVariance(c.GetParameter(superTC, index)), c.ProjectionVariance(superProjection))
		if !ok {
			return s.IsErrorTypeEqualsToAnything
		}
		if variance == Invariant && (isTypeVariableAgainstStarProjectionForSelfType(c, subArgumentType, superArgumentType, superTC) ||
			isTypeVariableAgainstStarProjectionForSelfType(c, superArgumentType, subArgumentType, superTC)) {
			continue
		}
		correct := s.runWithArgumentsSettings(subArgumentType, func(s *TypeCheckerState) bool {
			switch variance {
			case Invariant:
				return EqualTypes(s, subArgumentType, superArgumentType)
			case Out:
				return IsSubtypeOf(s, subArgumentType, superArgumentType)
			}
			return IsSubtypeOf(s, superArgumentType, subArgumentType)
		})
		if !correct {
			return false
		}
	}
	return true
}

func isStubTypeSubtypeOfAnother(c Context, a, b TypeId) bool {
	if c.TypeConstructorRigid(a) != c.TypeConstructorRigid(b) {
		return false
	}
	if !c.IsDefinitelyNotNullType(a) && c.IsDefinitelyNotNullType(b) {
		return false
	}
	if c.IsMarkedNullable(a) && !c.IsMarkedNullable(b) {
		return false
	}
	return true // A!! == B!!, A? == B? or A == B
}

func checkSubtypeForSpecialCases(s *TypeCheckerState, sub, sup TypeId) (bool, bool) {
	c := s.Ctx
	if c.IsError(sub) || c.IsError(sup) {
		if s.IsErrorTypeEqualsToAnything {
			return true, true
		}
		if c.IsMarkedNullable(sub) && !c.IsMarkedNullable(sup) {
			return false, true
		}
		a, b := sub, sup
		if !c.IsError(sub) {
			a = c.WithNullabilityRigid(sub, false)
		}
		if !c.IsError(sup) {
			b = c.WithNullabilityRigid(sup, false)
		}
		return StrictEqualTypes(c, a, b), true
	}
	if c.IsStubTypeForBuilderInference(sub) && c.IsStubTypeForBuilderInference(sup) {
		return isStubTypeSubtypeOfAnother(c, sub, sup) || s.IsStubTypeEqualsToAnything, true
	}
	if c.IsStubType(sub) || c.IsStubType(sup) {
		return s.IsStubTypeEqualsToAnything, true
	}
	// superType might be a definitely notNull type (see KT-42824).
	if cc, ok := c.AsCapturedTypeUnwrappingDnn(sup); ok {
		if lower := c.LowerType(cc); lower != 0 {
			// Foo? <: Captured<in Foo>?: check against the nullable lower type (KT-42825).
			nullableLower := lower
			if c.IsMarkedNullable(sup) {
				nullableLower = c.WithNullability(lower, true)
			} else if c.IsDefinitelyNotNullType(sup) {
				nullableLower = c.MakeDefinitelyNotNullOrNotNull(lower, false)
			}
			superCaptured := c.OriginalIfDefinitelyNotNullable(sup)
			policy := CheckSubtypeAndLower
			if !s.plainHooks {
				policy = s.Hooks.GetLowerCapturedTypePolicy(s, sub, superCaptured)
			}
			switch policy {
			case CheckOnlyLower:
				return IsSubtypeOf(s, sub, nullableLower), true
			case CheckSubtypeAndLower:
				if IsSubtypeOf(s, sub, nullableLower) {
					return true, true
				}
			}
		}
	}
	superTC := c.TypeConstructorRigid(sup)
	if c.IsIntersection(superTC) {
		for _, x := range c.Supertypes(superTC) {
			if !IsSubtypeOf(s, sub, x) {
				return false, true
			}
		}
		return true, true
	}
	// Union types (rich errors) are not modeled: isUnion() is always false.
	subTC := c.TypeConstructorRigid(sub)
	// CapturedType(out Bar) <: Foo<CapturedType(out Bar)> is handled separately here.
	allCaptured := func() bool {
		for _, x := range c.Supertypes(subTC) {
			if x.Kind() != KCaptured {
				return false
			}
		}
		return true
	}
	if sub.Kind() == KCaptured || (c.IsIntersection(subTC) && allCaptured()) {
		if tp, ok := getTypeParameterForArgumentInBaseIfItEqualToTarget(c, sup, sub); ok {
			self := c.TypeConstructorRigid(sup)
			if c.HasRecursiveBounds(tp, &self) {
				return true, true
			}
		}
	}
	return false, false
}

func collectAllSupertypesWithGivenTypeConstructor(s *TypeCheckerState, sub TypeId, superConstructor TypeConstructor) []TypeId {
	c := s.Ctx
	if r, ok := c.FastCorrespondingSupertypes(sub, superConstructor); ok {
		return r
	}
	if !c.IsClassTypeConstructor(superConstructor) && c.IsClassType(sub) {
		return nil
	}
	if c.IsCommonFinalClassConstructor(superConstructor) {
		if c.AreEqualTypeConstructors(c.TypeConstructorRigid(sub), superConstructor) {
			return []TypeId{c.CaptureFromArgumentsOrSelf(sub, CaptureForSubtyping)}
		}
		return nil
	}
	var result []TypeId
	s.AnySupertype(sub, func(TypeId) bool { return false }, func(it TypeId) SupertypesPolicy {
		current := c.CaptureFromArgumentsOrSelf(it, CaptureForSubtyping)
		switch {
		case c.AreEqualTypeConstructors(c.TypeConstructorRigid(current), superConstructor):
			result = append(result, current)
			return SupertypesPolicy{Kind: PolicyNone}
		case c.ArgumentsCount(current) == 0:
			return SupertypesPolicy{Kind: PolicyLowerIfFlexible}
		}
		return c.SubstitutionSupertypePolicy(current)
	})
	return result
}

func collectAndFilter(s *TypeCheckerState, classType TypeId, tc TypeConstructor) []TypeId {
	return selectOnlyPureKotlinSupertypes(s.Ctx, collectAllSupertypesWithGivenTypeConstructor(s, classType, tc))
}

// FindCorrespondingSupertypes is findCorrespondingSupertypes(state, subType, superConstructor)
// (nullability is expected to be checked already).
func FindCorrespondingSupertypes(s *TypeCheckerState, sub TypeId, superConstructor TypeConstructor) []TypeId {
	c := s.Ctx
	if c.IsClassType(sub) {
		return collectAndFilter(s, sub, superConstructor)
	}
	// i.e. superType is not a classType
	if !c.IsClassTypeConstructor(superConstructor) && !c.IsIntegerLiteralTypeConstructor(superConstructor) {
		return collectAllSupertypesWithGivenTypeConstructor(s, sub, superConstructor)
	}
	var classTypeSupertypes []TypeId
	s.AnySupertype(sub, func(TypeId) bool { return false }, func(it TypeId) SupertypesPolicy {
		if c.IsClassType(it) {
			classTypeSupertypes = append(classTypeSupertypes, it)
			return SupertypesPolicy{Kind: PolicyNone}
		}
		return SupertypesPolicy{Kind: PolicyLowerIfFlexible}
	})
	var result []TypeId
	for _, t := range classTypeSupertypes {
		result = append(result, collectAndFilter(s, t, superConstructor)...)
	}
	return result
}

// EffectiveVariance is effectiveVariance(declared, useSite); false for In composed with Out.
func EffectiveVariance(declared, useSite Variance) (Variance, bool) {
	if declared == Invariant {
		return useSite, true
	}
	if useSite == Invariant || declared == useSite {
		return declared, true
	}
	return 0, false
}

func isCommonDenotableType(c Context, t TypeId) bool {
	return c.IsDenotable(c.TypeConstructor(t)) && !c.IsDynamic(t) && !c.IsDefinitelyNotNullType(t) && !c.IsFlexibleWithDifferentTypeConstructors(t)
}

func getTypeParameterForArgumentInBaseIfItEqualToTarget(c Context, base, target TypeId) (TypeParamId, bool) {
	for i := range c.ArgumentsCount(base) {
		a := c.GetArgument(base, i)
		if a.Kind == ProjStar {
			continue
		}
		ta := a.Type
		bothCaptured := c.IsCapturedType(c.LowerBoundIfFlexible(ta)) && c.IsCapturedType(c.LowerBoundIfFlexible(target))
		if ta == target || (bothCaptured && c.TypeConstructor(ta) == c.TypeConstructor(target)) {
			return c.GetParameter(c.TypeConstructor(base), i), true
		}
		if p, ok := getTypeParameterForArgumentInBaseIfItEqualToTarget(c, ta, target); ok {
			return p, true
		}
	}
	return 0, false
}

// selectOnlyPureKotlinSupertypes prefers the paths without flexible type arguments.
func selectOnlyPureKotlinSupertypes(c Context, supertypes []TypeId) []TypeId {
	if len(supertypes) < 2 {
		return supertypes
	}
	var pure []TypeId
	for _, it := range supertypes {
		ok := true
		for _, a := range it.TypeArguments() {
			if a.Kind != ProjStar && c.IsFlexible(a.Type) {
				ok = false
				break
			}
		}
		if ok {
			pure = append(pure, it)
		}
	}
	if len(pure) > 0 {
		return pure
	}
	return supertypes
}

// IsPossibleSubtype is AbstractNullabilityChecker.isPossibleSubtype (nullability only).
func IsPossibleSubtype(s *TypeCheckerState, sub, sup TypeId) bool {
	c := s.Ctx
	switch {
	case c.IsMarkedNullable(sup), c.IsDefinitelyNotNullType(sub):
		return true
	case HasNotNullSupertype(s, sub, SupertypesPolicy{Kind: PolicyLowerIfFlexible}):
		return true
	case c.IsDefinitelyNotNullType(sup):
		return false
	case HasNotNullSupertype(s, sup, SupertypesPolicy{Kind: PolicyUpperIfFlexible}):
		return false
	case c.IsClassType(sub):
		// classType cannot have special type in supertype list
		return false
	}
	return HasPathByNotMarkedNullableNodes(s, sub, c.TypeConstructorRigid(sup))
}

// IsSubtypeOfAnyCtx is AbstractNullabilityChecker.isSubtypeOfAny(context, type).
func IsSubtypeOfAnyCtx(c Context, t TypeId) bool {
	s := acquireState(c, false, true, false)
	r := IsSubtypeOfAny(s, t)
	releaseState(s)
	return r
}

// IsSubtypeOfAny is AbstractNullabilityChecker.isSubtypeOfAny(state, type).
func IsSubtypeOfAny(s *TypeCheckerState, t TypeId) bool {
	return HasNotNullSupertype(s, s.Ctx.LowerBoundIfFlexible(t), SupertypesPolicy{Kind: PolicyLowerIfFlexible})
}

// HasNotNullSupertype is TypeCheckerState.hasNotNullSupertype(type, supertypesPolicy).
func HasNotNullSupertype(s *TypeCheckerState, t TypeId, policy SupertypesPolicy) bool {
	c := s.Ctx
	return s.AnySupertype(t, func(it TypeId) bool {
		return (c.IsClassType(it) && !c.IsMarkedNullable(it)) || c.IsDefinitelyNotNullType(it)
	}, func(it TypeId) SupertypesPolicy {
		if c.IsMarkedNullable(it) {
			return SupertypesPolicy{Kind: PolicyNone}
		}
		return policy
	})
}

// HasPathByNotMarkedNullableNodes is hasPathByNotMarkedNullableNodes(state, start, end).
func HasPathByNotMarkedNullableNodes(s *TypeCheckerState, start TypeId, end TypeConstructor) bool {
	c := s.Ctx
	stubEq := s.IsStubTypeEqualsToAnything
	return s.AnySupertype(start, func(it TypeId) bool { return isApplicableAsEndNode(c, stubEq, it, end) }, func(it TypeId) SupertypesPolicy {
		if c.IsMarkedNullable(it) {
			return SupertypesPolicy{Kind: PolicyNone}
		}
		return SupertypesPolicy{Kind: PolicyLowerIfFlexible}
	})
}

// HasPathByNotMarkedNullableNodesCtx is TypeCheckerProviderContext.hasPathByNotMarkedNullableNodes.
func HasPathByNotMarkedNullableNodesCtx(c Context, start TypeId, end TypeConstructor) bool {
	return HasPathByNotMarkedNullableNodes(c.NewTypeCheckerState(false, true), start, end)
}

func isApplicableAsEndNode(c Context, stubTypesEqualToAnything bool, t TypeId, end TypeConstructor) bool {
	if c.IsNothingMarker(t) {
		return true
	}
	if c.IsMarkedNullable(t) {
		return false
	}
	if stubTypesEqualToAnything && c.IsStubType(t) {
		return true
	}
	return c.AreEqualTypeConstructors(c.TypeConstructorRigid(t), end)
}

// HasDifferentFlexibilityAtDepth is AbstractFlexibilityChecker.hasDifferentFlexibilityAtDepth.
func HasDifferentFlexibilityAtDepth(c Context, types []TypeId) bool {
	if len(types) == 0 {
		return false
	}
	if hasDifferentFlexibility(c, types) {
		return true
	}
	for i := range c.ArgumentsCount(types[0]) {
		var args []TypeId
		for _, it := range types {
			if c.ArgumentsCount(it) > i {
				if a := c.GetArgument(it, i); a.Kind != ProjStar {
					args = append(args, a.Type)
				}
			}
		}
		if HasDifferentFlexibilityAtDepth(c, args) {
			return true
		}
	}
	return false
}

func hasDifferentFlexibility(c Context, types []TypeId) bool {
	first := types[0]
	allSame, allFlex, noneFlex := true, true, true
	for _, t := range types {
		allSame = allSame && t == first
		f := c.IsFlexible(t)
		allFlex = allFlex && f
		noneFlex = noneFlex && !f
	}
	return !allSame && !allFlex && !noneFlex
}
