package typesystem

// Port of crates/kestrel_sema/src/typesystem/capturing.rs (the capturing functions of
// compiler/fir/semantics.api .../TypeUtils.kt and ConeFlexibleTypeBoundsChecker.kt of the
// Kotlin project, Apache License 2.0).

import . "github.com/agatan/kestrel/internal/sema"

// AreTypesMayBeLowerAndUpperBoundsOfSameFlexibleTypeByMutability is
// ConeFlexibleTypeBoundsChecker.areTypesMayBeLowerAndUpperBoundsOfSameFlexibleTypeByMutability.
func AreTypesMayBeLowerAndUpperBoundsOfSameFlexibleTypeByMutability(a, b TypeId) bool {
	id := ClassIdOfType(a)
	if id == 0 {
		return false
	}
	cs := &StandardClassIDs().Collections
	pair, ok := cs.BaseCollectionToMutableEquivalent[id]
	if !ok {
		pair, ok = cs.MutableCollectionToBaseCollection[id]
	}
	return ok && pair == ClassIdOfType(b)
}

// GetBaseBoundFqNameByMutability is ConeFlexibleTypeBoundsChecker.getBaseBoundFqNameByMutability.
func GetBaseBoundFqNameByMutability(a TypeId) (ClassId, bool) {
	id := ClassIdOfType(a)
	if id == 0 {
		return 0, false
	}
	cs := &StandardClassIDs().Collections
	if _, ok := cs.BaseCollectionToMutableEquivalent[id]; ok {
		return id, true
	}
	b, ok := cs.MutableCollectionToBaseCollection[id]
	return b, ok
}

// capturedArguments is CapturedArguments.
type capturedArguments struct {
	args         []Projection
	originalType TypeId
}

func (ca *capturedArguments) isSuitableForType(c Context, t TypeId) bool {
	orig := ca.originalType.TypeArguments()
	for i, a := range t.TypeArguments() {
		if i >= len(orig) || a != orig[i] {
			return false
		}
	}
	return c.TypeConstructor(ca.originalType) == c.TypeConstructor(t) ||
		AreTypesMayBeLowerAndUpperBoundsOfSameFlexibleTypeByMutability(ca.originalType, t)
}

// CaptureFromArguments is captureFromArguments(type, status) (captureFromArgumentsInternal).
func (c Context) CaptureFromArguments(t TypeId, status CaptureStatus) (TypeId, bool) {
	args, ok := c.CaptureArguments(t, status)
	if !ok {
		return 0, false
	}
	return WithArguments(t, args), true
}

// CaptureFromArgumentsOrSelf is captureFromArguments(type, status) ?: type.
func (c Context) CaptureFromArgumentsOrSelf(t TypeId, status CaptureStatus) TypeId {
	if r, ok := c.CaptureFromArguments(t, status); ok {
		return r
	}
	return t
}

// CaptureArguments is captureArguments(type, status): the new arguments are all invariant.
func (c Context) CaptureArguments(t TypeId, status CaptureStatus) ([]Projection, bool) {
	args := t.TypeArguments()
	n := len(args)
	if n == 0 {
		return nil, false
	}
	tc := c.TypeConstructor(t)
	if n != c.ParametersCount(tc) {
		return nil, false
	}
	allInvariant := true
	for _, a := range args {
		if v, ok := a.Variance(); !ok || v != Invariant {
			allInvariant = false
			break
		}
	}
	if allInvariant {
		return nil, false
	}
	isInvariant := func(a Projection) bool { v, ok := a.Variance(); return ok && v == Invariant }
	newArgs := make([]TypeId, n)
	for i, a := range args {
		if isInvariant(a) {
			newArgs[i] = a.Type
			continue
		}
		lower := TypeId(0)
		if a.Kind == ProjIn {
			lower = a.Type
		}
		// The supertypes are initialized below.
		newArgs[i] = NewCapturedType(a, lower, status, c.GetParameter(tc, i))
	}
	subst := make([]ParamSubstitution, n)
	for i := range n {
		subst[i] = ParamSubstitution{c.GetParameter(tc, i), newArgs[i]}
	}
	substitutor := CreateSubstitutorByMap(subst, false)
	for i, old := range args {
		if isInvariant(old) {
			continue
		}
		var upper []TypeId
		for _, bound := range c.GetUpperBounds(c.GetParameter(tc, i)) {
			if b := substitutor.SubstituteOrSelf(c, bound); !containsType(upper, b) {
				upper = append(upper, b)
			}
		}
		if old.Kind == ProjOut && !containsType(upper, old.Type) {
			upper = append(upper, old.Type)
		}
		supertypes := upper
		if status == CaptureFromExpression {
			// Intersecting the bounds and the projection type eliminates "redundant" supertypes;
			// only for FROM_EXPRESSION, against infinite loops with recursive types.
			x := IntersectTypes(c, upper, 0)
			if d := x.Value(); d.Kind == KIntersection {
				supertypes = append([]TypeId(nil), d.Types()...)
			} else {
				supertypes = []TypeId{x}
			}
		}
		cc, _ := c.AsCapturedType(newArgs[i])
		cc.InitSupertypes(supertypes)
	}
	out := make([]Projection, n)
	for i, x := range newArgs {
		out[i] = InvariantOf(x)
	}
	return out, true
}

// CaptureFromExpression is captureFromExpression(type) (captureFromExpressionInternal).
func (c Context) CaptureFromExpression(t TypeId) (TypeId, bool) {
	d := t.Value()
	switch d.Kind {
	case KCaptured:
		return c.captureCapturedType(t)
	case KDefinitelyNotNull:
		x, ok := c.CaptureFromExpression(d.Lower)
		if !ok {
			return 0, false
		}
		return c.MakeConeTypeDefinitelyNotNullOrNotNull(x, false, false), true
	case KFlexible, KDynamic:
		switch UnwrapToSimpleTypeUsingLowerBound(t).Kind() {
		case KCaptured:
			return c.MapTypesOrNull(t, false, c.CaptureFromExpression)
		case KClass, KError, KTypeParameter, KIntersection:
			by, ok := c.captureArgumentsForIntersectionType(t)
			if !ok {
				return 0, false
			}
			// Null if nothing was captured for either bound.
			failed := false
			r, ok := c.MapTypesOrNull(t, false, func(b TypeId) (TypeId, bool) {
				x, ok := c.replaceArgumentsWithCapturedArgumentsByIntersectionComponents(by, b)
				if !ok {
					failed = true
				}
				return x, ok
			})
			if failed {
				return 0, false
			}
			return r, ok
		}
		// None of these types have arguments that could be captured.
		return 0, false
	case KIntersection:
		by, ok := c.captureArgumentsForIntersectionType(t)
		if !ok {
			return 0, false
		}
		return c.replaceArgumentsWithCapturedArgumentsByIntersectionComponents(by, t)
	}
	return c.CaptureFromArguments(t, CaptureFromExpression)
}

func findCorrespondingCapturedArgumentsForType(c Context, by []capturedArguments, t TypeId) ([]Projection, bool) {
	for i := range by {
		if by[i].isSuitableForType(c, t) {
			return by[i].args, true
		}
	}
	return nil, false
}

func (c Context) replaceArgumentsWithCapturedArgumentsByIntersectionComponents(by []capturedArguments, t TypeId) (TypeId, bool) {
	d := t.Value()
	if d.Kind != KIntersection {
		args, ok := findCorrespondingCapturedArgumentsForType(c, by, t)
		if !ok {
			return 0, false
		}
		return WithArguments(t, args), true
	}
	changed := false
	components := make([]TypeId, len(d.Types()))
	for i, comp := range d.Types() {
		components[i] = comp
		if args, ok := findCorrespondingCapturedArgumentsForType(c, by, comp); ok {
			changed = true
			components[i] = WithArguments(comp, args)
		}
	}
	ub := d.Upper
	if !c.Supports(FixesForIntersectionTypesIn25) {
		ub = 0
	}
	var ubArgs []Projection
	okUB := false
	if ub != 0 {
		ubArgs, okUB = findCorrespondingCapturedArgumentsForType(c, by, ub)
	}
	if !changed && !okUB {
		return 0, false
	}
	if okUB {
		ub = WithArguments(ub, ubArgs)
	}
	nullable := c.CanBeNull(t, true)
	return c.WithNullability(IntersectTypes(c, components, ub), nullable), true
}

// captureCapturedType is ConeCapturedType.captureCapturedType().
func (c Context) captureCapturedType(t TypeId) (TypeId, bool) {
	d := t.Value()
	cd := d.Constructor.Data()
	proj, okProj := cd.Projection, false
	if cd.Projection.Kind != ProjStar {
		if x, ok := c.CaptureFromExpression(cd.Projection.Type); ok {
			proj, okProj = WrapProjection(cd.Projection, x), true
		}
	}
	var supers []TypeId
	hasSupers := d.Constructor.HasSupertypes()
	sameSupers := true
	if hasSupers {
		old := d.Constructor.Supertypes()
		supers = make([]TypeId, len(old))
		for i, x := range old {
			supers[i] = x
			if n, ok := c.CaptureFromExpression(x); ok {
				supers[i] = n
				sameSupers = sameSupers && n == x
			}
		}
	}
	lower, okLower := cd.LowerType, false
	if cd.LowerType != 0 {
		if x, ok := c.CaptureFromExpression(cd.LowerType); ok {
			lower, okLower = x, true
		}
	}
	if !okProj && !okLower && sameSupers {
		return 0, false
	}
	cc := AllocCapturedConstructor(proj, lower, cd.CaptureStatus, cd.TypeParameter)
	if hasSupers {
		cc.InitSupertypes(supers)
	}
	nd := d.Spec()
	nd.Constructor = cc
	return Intern(nd), true
}

type captureKey struct {
	base     ClassId
	hasBase  bool
	tc       TypeConstructor
	argsFrom TypeId // the type whose arguments are compared
}

// captureArgumentsForIntersectionType is captureArgumentsForIntersectionType().
func (c Context) captureArgumentsForIntersectionType(t TypeId) ([]capturedArguments, bool) {
	typesToCapture := func(x TypeId) []TypeId {
		if d := x.Value(); d.Kind == KIntersection {
			return d.Types()
		}
		return []TypeId{x}
	}
	var filtered []TypeId
	if lower, upper, ok := FlexibleBounds(t); ok {
		all := append(append([]TypeId(nil), typesToCapture(lower)...), typesToCapture(upper)...)
		// distinctBy { (baseBoundByMutability ?: typeConstructor) to typeArguments }
		var keys []captureKey
		for _, x := range all {
			k := captureKey{argsFrom: x}
			if b, ok := GetBaseBoundFqNameByMutability(x); ok {
				k.base, k.hasBase = b, true
			} else {
				k.tc = c.TypeConstructor(x)
			}
			dup := false
			for _, o := range keys {
				if o.hasBase == k.hasBase && o.base == k.base && o.tc == k.tc && projectionsEqual(o.argsFrom.TypeArguments(), x.TypeArguments()) {
					dup = true
					break
				}
			}
			if !dup {
				keys = append(keys, k)
				filtered = append(filtered, x)
			}
		}
	} else if d := t.Value(); d.Kind == KIntersection {
		filtered = append(filtered, d.Types()...)
		if d.Upper != 0 {
			filtered = append(filtered, d.Upper)
		}
	} else {
		panic("Should not be here")
	}
	var result []capturedArguments
	for _, x := range filtered {
		if args, ok := c.CaptureArguments(x, CaptureFromExpression); ok {
			result = append(result, capturedArguments{args, x})
		}
	}
	return result, len(result) > 0
}
