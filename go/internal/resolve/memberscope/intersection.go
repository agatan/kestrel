package memberscope

// Port of FirTypeIntersectionScopeContext.kt and FirTypeIntersectionScope.kt via
// scopes/member/intersection.rs.

import (
	"fmt"
	"strings"
	"sync"
	"unsafe"

	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// ResultOfIntersection is FirTypeIntersectionScopeContext.ResultOfIntersection: a single member
// (context nil) or a non-trivial intersection whose chosen symbol (the intersection override)
// is created lazily.
//
// Results stay in the member scope caches for the whole run and most of them are one member of
// one scope, so the common case is 32 bytes: the chosen member with its scope, which is also
// the only overridden member. The rest (several overridden members, an intersection override)
// is in more.
type ResultOfIntersection struct {
	// first is the chosen symbol with ScopeOfChosen (zero for an intersection override).
	first MemberWithBaseScope
	more  *intersectionMore
}

type intersectionMore struct {
	overridden         []MemberWithBaseScope
	context            *TypeIntersectionScopeContext
	mostSpecific       []MemberWithBaseScope
	containsMultipleNS bool
	once               sync.Once
	// chosen is the intersection override once computed (ChosenSymbol).
	chosen sema.CallableSymbol
}

// newResult is a result choosing chosen among overridden (overridden is [chosen]: no more).
func newResult(chosen MemberWithBaseScope, overridden []MemberWithBaseScope) *ResultOfIntersection {
	r := &ResultOfIntersection{first: chosen}
	if len(overridden) != 1 || overridden[0] != chosen {
		r.more = &intersectionMore{overridden: overridden}
	}
	return r
}

// OverriddenMembers are overriddenMembers (not to be modified).
func (r *ResultOfIntersection) OverriddenMembers() []MemberWithBaseScope {
	if r.more != nil {
		return r.more.overridden
	}
	return unsafe.Slice(&r.first, 1)
}

// ScopeOfChosen is the scope of the chosen symbol (nil for an intersection override).
func (r *ResultOfIntersection) ScopeOfChosen() TypeScope { return r.first.BaseScope }

// rawChosen is the chosen symbol as stored: an intersection override's is 0 until
// ChosenSymbol computed it.
func (r *ResultOfIntersection) rawChosen() sema.CallableSymbol {
	if r.more != nil && r.more.context != nil {
		return r.more.chosen
	}
	return r.first.Member
}

// ChosenSymbol is chosenSymbol (the intersection override of a non-trivial result).
func (r *ResultOfIntersection) ChosenSymbol() sema.CallableSymbol {
	if m := r.more; m != nil && m.context != nil {
		m.once.Do(func() {
			m.chosen = m.context.intersectionOverride(m.mostSpecific, m.overridden, m.containsMultipleNS).Member
		})
		return m.chosen
	}
	return r.first.Member
}

// IsIntersectionOverride is isIntersectionOverride().
func (r *ResultOfIntersection) IsIntersectionOverride() bool {
	return r.more != nil && r.more.context != nil
}

// TypeIntersectionScopeContext is FirTypeIntersectionScopeContext.
type TypeIntersectionScopeContext struct {
	ss                    *ScopeSession
	overrideChecker       OverrideChecker
	Scopes                []TypeScope
	dispatchReceiverType  sema.TypeId
	forClassUseSiteScope  bool
	dispatchClassSymbol   sema.ClassSymbol
	isReceiverClassExpect bool
}

// scopeMembers are the members of one scope with that name.
type scopeMembers struct {
	scope   TypeScope
	members []sema.CallableSymbol
}

func NewTypeIntersectionScopeContext(ss *ScopeSession, checker OverrideChecker, scopes []TypeScope, dispatchReceiverType sema.TypeId, forClassUseSiteScope bool) *TypeIntersectionScopeContext {
	c := &TypeIntersectionScopeContext{ss: ss, overrideChecker: checker, Scopes: scopes, dispatchReceiverType: dispatchReceiverType, forClassUseSiteScope: forClassUseSiteScope}
	if l := dispatchReceiverType.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
		if s, ok := RegularClassSymbol(ss.Env, l.ClassId()); ok {
			c.dispatchClassSymbol = s
			c.isReceiverClassExpect = classIsExpect(ss.Env, s)
		}
	}
	return c
}

func (c *TypeIntersectionScopeContext) env() Env { return c.ss.Env }

type classifierAndSubst struct {
	s     ClassifierSymbol
	subst *Substitutor
}

// processClassifiersByNameWithSubstitution is collectClassifiers: the first scope that has a
// classifier wins per symbol.
func (c *TypeIntersectionScopeContext) processClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	accepted := map[ClassifierSymbol]struct{}{}
	var result []classifierAndSubst
	for _, scope := range c.Scopes {
		var pending []ClassifierSymbol
		scope.ProcessClassifiersByNameWithSubstitution(name, func(s ClassifierSymbol, subst *Substitutor) {
			if _, ok := accepted[s]; !ok {
				pending = append(pending, s)
				result = append(result, classifierAndSubst{s, subst})
			}
		})
		for _, s := range pending {
			accepted[s] = struct{}{}
		}
	}
	for _, r := range result {
		p(r.s, r.subst)
	}
}

// collectMembersGroupedByScope is collectMembersGroupedByScope.
func (c *TypeIntersectionScopeContext) collectMembersGroupedByScope(name sema.Name, kind OverriddenKind) []scopeMembers {
	// One buffer for all scopes; each group is a capped sub-slice of it (a later append that
	// grows the buffer leaves earlier groups on the old array, unchanged).
	var out []scopeMembers
	var ms []sema.CallableSymbol
	add := func(s sema.CallableSymbol) {
		if s.Kind() != sema.CallableConstructor {
			ms = append(ms, s)
		}
	}
	for _, scope := range c.Scopes {
		start := len(ms)
		if kind == OverriddenFunction {
			scope.ProcessFunctionsByName(name, add)
		} else {
			scope.ProcessPropertiesByName(name, add)
		}
		if len(ms) > start {
			out = append(out, scopeMembers{scope, ms[start:len(ms):len(ms)]})
		}
	}
	return out
}

// collectIntersectionResultsForCallables is collectIntersectionResultsForCallables.
func (c *TypeIntersectionScopeContext) collectIntersectionResultsForCallables(name sema.Name, kind OverriddenKind) []*ResultOfIntersection {
	return c.convertGroupedCallablesToIntersectionResults(c.collectMembersGroupedByScope(name, kind))
}

// convertGroupedCallablesToIntersectionResults is convertGroupedCallablesToIntersectionResults.
func (c *TypeIntersectionScopeContext) convertGroupedCallablesToIntersectionResults(byScope []scopeMembers) []*ResultOfIntersection {
	if len(byScope) == 0 {
		return nil
	}
	if len(byScope) == 1 {
		// One allocation for all results, each with its member inline.
		members, scope := byScope[0].members, byScope[0].scope
		results := make([]ResultOfIntersection, len(members))
		out := make([]*ResultOfIntersection, len(members))
		for i, m := range members {
			results[i].first = MemberWithBaseScope{m, scope}
			out[i] = &results[i]
		}
		return out
	}
	var all []MemberWithBaseScope
	seen := map[sema.CallableSymbol]struct{}{}
	for _, sm := range byScope {
		for _, m := range sm.members {
			if _, ok := seen[m]; !ok {
				seen[m] = struct{}{}
				all = append(all, MemberWithBaseScope{m, sm.scope})
			}
		}
	}
	var result []*ResultOfIntersection
	for len(all) > 1 {
		overrider := maxByVisibility(all)
		var groupWithInvisible []MemberWithBaseScope
		groupWithInvisible, all = extractBothWaysOverridable(overrider, all, c.overrideChecker)
		var visible []MemberWithBaseScope
		for _, m := range groupWithInvisible {
			if c.isVisible(m) {
				visible = append(visible, m)
			}
		}
		group := visible
		if len(group) == 0 {
			group = groupWithInvisible
		}
		// Since this can be called during STATUS phase, the return types come from
		// ReturnTypeCalculatorForFullBodyResolve.Status.
		mostSpecific := c.selectMostSpecificMembers(group)
		var nonTrivial bool
		if c.forClassUseSiteScope {
			// A non-trivial intersection override when the base methods come from different
			// scopes, even if one of them is more specific than the others.
			distinct := map[sema.CallableSymbol]struct{}{}
			for _, m := range group {
				distinct[UnwrapSubstitutionOverrides(m.Member)] = struct{}{}
			}
			nonTrivial = len(group) > 1 && len(distinct) > 1
		} else {
			// A non-trivial intersection override when return types should be intersected.
			nonTrivial = len(mostSpecific) > 1
		}
		if nonTrivial {
			src := mostSpecific
			if c.forClassUseSiteScope {
				src = group
			}
			result = append(result, &ResultOfIntersection{more: &intersectionMore{context: c, mostSpecific: mostSpecific, overridden: group,
				containsMultipleNS: len(GetNonSubsumedNonPhantomOverriddenSymbols(src)) > 1}})
		} else {
			result = append(result, newResult(mostSpecific[0], group))
		}
	}
	if len(all) > 0 {
		result = append(result, newResult(all[0], all))
	}
	return result
}

type memberWithReturnType struct {
	m     MemberWithBaseScope
	rt    sema.TypeId
	hasRT bool
}

// selectMostSpecificMembers is selectMostSpecificMembers.
func (c *TypeIntersectionScopeContext) selectMostSpecificMembers(overridables []MemberWithBaseScope) []MemberWithBaseScope {
	if len(overridables) == 0 {
		panic("memberscope: should have at least one overridable symbol")
	}
	if len(overridables) == 1 {
		return overridables
	}
	var maximums []memberWithReturnType
	for _, candidate := range overridables {
		rt, ok := TryCalculateReturnTypeForStatus(c.env(), candidate.Member)
		w := memberWithReturnType{candidate, rt, ok}
		// 1. Remove those members that are less specific than the current one;
		// 2. Add this member if none of the existing ones are more or equally specific.
		skip := false
		kept := maximums[:0:0]
		for _, m := range maximums {
			r, ok := c.compareTo(m, w)
			if ok && r >= 0 {
				skip = true
			}
			if !(ok && r < 0) {
				kept = append(kept, m)
			}
		}
		maximums = kept
		if !skip {
			maximums = append(maximums, w)
		}
	}
	out := make([]MemberWithBaseScope, len(maximums))
	for i, m := range maximums {
		out[i] = m.m
	}
	return out
}

func mergePreference(preferA, preferB bool, previous int) (int, bool) {
	switch {
	case preferA == preferB:
		return previous, true
	case preferA && previous >= 0:
		return 1, true
	case preferB && previous <= 0:
		return -1, true
	}
	return 0, false
}

// compareTo is MemberWithBaseScopeAndReturnType.compareTo (ok false: unorderable).
func (c *TypeIntersectionScopeContext) compareTo(a, b memberWithReturnType) (int, bool) {
	env := c.env()
	ctx := typeContext(env)
	as, bs := a.m.Member, b.m.Member
	ast, bst := Status(as), Status(bs)
	byVisibility, _ := CompareVisibilities(ast.Visibility, bst.Visibility)
	subst := buildSubstitutorForOverridesCheck(as, bs)
	if subst == nil || !a.hasRT || !b.hasRT {
		return 0, false
	}
	art := subst.SubstituteOrSelf(ctx, a.rt)
	brt := b.rt
	// dnnTypesEqualToFlexible = false: see the upstream comment.
	state := ctx.NewTypeCheckerState(false, false)
	aSubB := ts.IsSubtypeOf(state, art, brt)
	bSubA := ts.IsSubtypeOf(state, brt, art)
	var result int
	switch {
	case aSubB && bSubA:
		// One of them may be flexible: the inflexible one is more specific.
		r, ok := mergePreference(!art.IsFlexible(), !brt.IsFlexible(), byVisibility)
		if !ok {
			return 0, false
		}
		result = r
	case aSubB && byVisibility >= 0:
		result = 1
	case bSubA && byVisibility <= 0:
		result = -1
	default:
		// Unorderable by types, or visibility disagrees.
		return 0, false
	}
	switch {
	case isFunction(as):
		if !isFunction(bs) {
			panic(fmt.Sprintf("memberscope: b is %v", bs.Kind()))
		}
		// StrictEquals (equality bound types) is not enabled by default.
	case isVariable(as):
		if !isVariable(bs) {
			panic(fmt.Sprintf("memberscope: b is %v", bs.Kind()))
		}
		// vars are more specific than vals, so a var and a strictly more specific type are
		// unorderable.
		aVar, bVar := ast.Has(sema.StatusIsVar), bst.Has(sema.StatusIsVar)
		if (aVar && !aSubB) || (bVar && !bSubA) {
			return 0, false
		}
		hasField := func(s sema.CallableSymbol) bool {
			return s.Kind() == sema.CallableProperty && ExplicitBackingFieldOf(env, s) != 0
		}
		r, ok := mergePreference(hasField(as), hasField(bs), result)
		if !ok {
			return 0, false
		}
		if result, ok = mergePreference(aVar, bVar, r); !ok {
			return 0, false
		}
	default:
		panic(fmt.Sprintf("memberscope: unexpected callable %v", as.Kind()))
	}
	if result != 0 {
		return result, true
	}
	if UnwrapSubstitutionOverrides(as) == UnwrapSubstitutionOverrides(bs) {
		at, bt := c.containingClassLookupTagOfBase(as), c.containingClassLookupTagOfBase(bs)
		if at == bt {
			return 0, true
		}
		if at != 0 && bt != 0 {
			if ts.IsSubtypeOfClass(ctx, ts.ClassConstructor(at), ts.ClassConstructor(bt)) {
				return 1, true
			}
			return -1, true
		}
	}
	return 0, true
}

// containingClassLookupTagOfBase: for a substitution override created for this very dispatch
// receiver, the class of its original.
func (c *TypeIntersectionScopeContext) containingClassLookupTagOfBase(s sema.CallableSymbol) sema.ClassId {
	tag := ContainingClassLookupTag(s)
	var receiverTag sema.ClassId
	if l := c.dispatchReceiverType.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
		receiverTag = l.ClassId()
	}
	if o, ok := OriginalForSubstitutionOverride(s); ok && tag != 0 && tag == receiverTag {
		return ContainingClassLookupTag(o)
	}
	return tag
}

// isVisible: package-private and private members can be hidden.
func (c *TypeIntersectionScopeContext) isVisible(m MemberWithBaseScope) bool {
	if c.dispatchClassSymbol == 0 {
		return true
	}
	return IsVisibleForOverriding(c.env(), ModuleKeyOf(c.dispatchClassSymbol.Data().Origin), c.dispatchClassSymbol.ClassId().Package(), m.Member)
}

type typeAndSymbol struct {
	t sema.TypeId
	s sema.CallableSymbol
}

// getIntersectionOverrideIfComputed is getIntersectionOverrideIfComputed.
func (c *TypeIntersectionScopeContext) getIntersectionOverrideIfComputed(s sema.CallableSymbol) (MemberWithBaseScope, bool) {
	return c.ss.intersectionOverrides.get(typeAndSymbol{c.dispatchReceiverType, s})
}

// intersectionOverride is FirIntersectionOverrideStorage.getOrCompute.
func (c *TypeIntersectionScopeContext) intersectionOverride(mostSpecific, overridden []MemberWithBaseScope, containsMultipleNonSubsumed bool) MemberWithBaseScope {
	return c.ss.intersectionOverrides.getOrInsertWith(typeAndSymbol{c.dispatchReceiverType, mostSpecific[0].Member}, func() MemberWithBaseScope {
		return c.createIntersectionOverride(mostSpecific, overridden, containsMultipleNonSubsumed)
	})
}

func members(ms []MemberWithBaseScope) []sema.CallableSymbol {
	out := make([]sema.CallableSymbol, len(ms))
	for i, m := range ms {
		out[i] = m.Member
	}
	return out
}

// createIntersectionOverride is createIntersectionOverride.
func (c *TypeIntersectionScopeContext) createIntersectionOverride(mostSpecific, extracted []MemberWithBaseScope, containsMultipleNonSubsumed bool) MemberWithBaseScope {
	var flattened []MemberWithBaseScope
	for _, m := range extracted {
		flattened = append(flattened, flattenIntersectionsRecursively(m)...)
	}
	newModality := c.chooseIntersectionOverrideModality(nonSubsumed(flattened))
	nsnp := members(GetNonSubsumedNonPhantomOverriddenSymbols(extracted))
	newVisibility := c.overrideChecker.ChooseIntersectionVisibility(nsnp, c.dispatchClassSymbol)
	ms := members(mostSpecific)
	ex := members(extracted)
	key := mostSpecific[0]
	var m sema.CallableSymbol
	switch key.Member.Kind() {
	case sema.CallableFunction:
		m = c.createIntersectionOverrideFunction(ms, ex, newModality, newVisibility, containsMultipleNonSubsumed)
	case sema.CallableProperty, sema.CallableSyntheticProperty:
		m = c.createIntersectionOverrideVariable(ms, ex, nsnp, true, newModality, newVisibility, containsMultipleNonSubsumed)
	case sema.CallableField:
		if c.forClassUseSiteScope {
			panic(fmt.Sprintf("memberscope: can not create intersection override in class scope for field %v", key.Member.Data().Id))
		}
		m = c.createIntersectionOverrideVariable(ms, ex, nil, false, newModality, newVisibility, containsMultipleNonSubsumed)
	default:
		panic(fmt.Sprintf("memberscope: unsupported symbol type for creating intersection overrides: %v", key.Member.Kind()))
	}
	return MemberWithBaseScope{m, key.BaseScope}
}

// chooseIntersectionOverrideModality is chooseIntersectionOverrideModality (nil: the default
// modality of the copy).
func (c *TypeIntersectionScopeContext) chooseIntersectionOverrideModality(extracted []MemberWithBaseScope) *sema.Modality {
	hasOpen, hasAbstract := false, false
	for _, m := range extracted {
		switch Status(m.Member).Modality {
		case sema.Final:
			f := sema.Final
			return &f
		case sema.Sealed:
			// Members should not be sealed (WRONG_MODIFIER_TARGET); keep the default.
			return nil
		case sema.Open:
			hasOpen = true
		case sema.Abstract:
			hasAbstract = true
		}
	}
	if hasAbstract && !hasOpen {
		a := sema.Abstract
		return &a
	}
	if !hasAbstract && hasOpen {
		o := sema.Open
		return &o
	}
	// Upstream calls extractedOverridden.first(); an empty list (possible in erroneous
	// hierarchies) keeps the default modality instead of failing.
	if len(extracted) == 0 {
		return nil
	}
	kind, ok := OverriddenKindOf(extracted[0].Member)
	if !ok {
		panic(fmt.Sprintf("memberscope: unexpected callable kind %v", extracted[0].Member.Kind()))
	}
	var real []MemberWithBaseScope
	for _, m := range extracted {
		real = append(real, realOverridden(m.Member, m.BaseScope, kind)...)
	}
	// minOf { modality } with the enum order FINAL < SEALED < OPEN < ABSTRACT.
	var best *sema.Modality
	for _, m := range filterOutOverridden(real, kind) {
		mod := Status(m.Member).Modality
		if best == nil || ModalityOrder(mod) < ModalityOrder(*best) {
			best = &mod
		}
	}
	return best
}

func (c *TypeIntersectionScopeContext) callableIdFor(key sema.CallableSymbol) sema.CallableId {
	var class sema.ClassId
	if l := c.dispatchReceiverType.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
		class = l.ClassId()
	}
	if class == 0 {
		class = ContainingClassLookupTag(key)
	}
	if class == 0 {
		panic(fmt.Sprintf("memberscope: intersection override of %v without a containing class", key.Data().Id))
	}
	return sema.MemberCallableId(class, key.Name())
}

func (c *TypeIntersectionScopeContext) deferredReturnTypeCalculationOrNull(mostSpecific []sema.CallableSymbol) *DeferredReturnType {
	for _, s := range mostSpecific {
		if _, ok := s.Data().ReturnType.Get(); !ok {
			return &DeferredReturnType{MostSpecific: mostSpecific}
		}
	}
	return nil
}

func (c *TypeIntersectionScopeContext) intersectReturnTypes(overrides []sema.CallableSymbol) sema.TypeId {
	t, _ := IntersectReturnTypes(c.env(), overrides, func(s sema.CallableSymbol) (sema.TypeId, bool) { return s.Data().ReturnType.Get() })
	return t
}

func (c *TypeIntersectionScopeContext) baseSpec(key sema.CallableSymbol, intersections []sema.CallableSymbol, m *sema.Modality, v sema.Visibility, cmns bool) *CopySpec {
	spec := NewCopySpec(sema.SynIntersectionOverride, c.callableIdFor(key), key)
	spec.DispatchReceiverType = c.dispatchReceiverType
	spec.IsExpect = c.isReceiverClassExpect || Status(key).Has(sema.StatusExpect)
	spec.NewModality = m
	spec.NewVisibility = &v
	spec.Intersections = intersections
	spec.ContainsMultipleNonSubsumed = cmns
	return spec
}

func (c *TypeIntersectionScopeContext) createIntersectionOverrideFunction(mostSpecific, overrides []sema.CallableSymbol, m *sema.Modality, v sema.Visibility, cmns bool) sema.CallableSymbol {
	key := mostSpecific[0]
	spec := c.baseSpec(key, overrides, m, v, cmns)
	deferred := c.deferredReturnTypeCalculationOrNull(mostSpecific)
	if !c.forClassUseSiteScope && deferred == nil {
		spec.NewReturnType = c.intersectReturnTypes(mostSpecific)
	}
	spec.DeferredReturnType = deferred
	return CreateCopyForFunction(c.env(), key, spec)
}

// createIntersectionOverrideVariable is createIntersectionOverrideProperty /
// createIntersectionOverrideField.
func (c *TypeIntersectionScopeContext) createIntersectionOverrideVariable(mostSpecific, overrides, nonSubsumedNonPhantom []sema.CallableSymbol, isProperty bool,
	m *sema.Modality, v sema.Visibility, cmns bool) sema.CallableSymbol {
	// Picking a var avoids VAR_OVERRIDDEN_BY_VAL reported for intersection overrides.
	key := mostSpecific[0]
	anyVar := false
	for _, s := range mostSpecific {
		if Status(s).Has(sema.StatusIsVar) {
			anyVar = true
		}
	}
	for _, s := range mostSpecific {
		if s.Kind() == sema.CallableProperty && Status(s).Has(sema.StatusIsVar) {
			key = s
			break
		}
	}
	spec := c.baseSpec(key, overrides, m, v, cmns)
	deferred := c.deferredReturnTypeCalculationOrNull(mostSpecific)
	if !c.forClassUseSiteScope && !anyVar && deferred == nil {
		spec.NewReturnType = c.intersectReturnTypes(mostSpecific)
	}
	spec.DeferredReturnType = deferred
	if !isProperty {
		spec.MarkAsOverride = false
		return CreateCopyForField(c.env(), key, spec)
	}
	// Only setters' visibilities are calculated: getters have their property's.
	var setters []sema.CallableSymbol
	for _, s := range nonSubsumedNonPhantom {
		if s.Kind() != sema.CallableProperty {
			continue
		}
		if a, ok := UnwrapSubstitutionOverrides(s).Data().Accessors.Get(); ok && a.Setter != 0 {
			setters = append(setters, a.Setter)
		}
	}
	sv := c.overrideChecker.ChooseIntersectionVisibility(setters, c.dispatchClassSymbol)
	spec.NewSetterVisibility = &sv
	// Picking a property with an explicit backing field preserves the field-related smart casts.
	for _, s := range mostSpecific {
		if f := ExplicitBackingFieldOf(c.env(), s); f != 0 {
			spec.BaseBackingField = f
			if t, ok := f.Data().ReturnType.Get(); ok {
				spec.ExplicitBackingFieldReturnType = t
			}
			break
		}
	}
	return CreateCopyForProperty(c.env(), key, spec)
}

// ModalityOrder is the order of Modality entries upstream (FINAL, SEALED, OPEN, ABSTRACT).
func ModalityOrder(m sema.Modality) int {
	switch m {
	case sema.Final:
		return 0
	case sema.Sealed:
		return 1
	case sema.Open:
		return 2
	}
	return 3
}

// realOverridden is realOverridden / collectRealOverridden: the non-fake overridden declarations.
func realOverridden(s sema.CallableSymbol, scope TypeScope, kind OverriddenKind) []MemberWithBaseScope {
	var result []MemberWithBaseScope
	visited := map[scopeSymbol]struct{}{}
	var collect func(s sema.CallableSymbol, scope TypeScope)
	collect = func(s sema.CallableSymbol, scope TypeScope) {
		k := scopeSymbol{scope, s}
		if _, ok := visited[k]; ok {
			return
		}
		visited[k] = struct{}{}
		if !IsFromSupertypes(s) {
			m := MemberWithBaseScope{s, scope}
			if !containsValue(result, m) {
				result = append(result, m)
			}
			return
		}
		ProcessDirectOverriddenWithBaseScope(scope, kind, s, func(o sema.CallableSymbol, base TypeScope) ProcessorAction {
			collect(o, base)
			return Next
		})
	}
	collect(s, scope)
	return result
}

// maxByVisibility is maxByVisibility.
func maxByVisibility(ms []MemberWithBaseScope) MemberWithBaseScope {
	m := ms[0]
	for _, c := range ms[1:] {
		if r, ok := CompareVisibilities(Status(m.Member).Visibility, Status(c.Member).Visibility); ok && r < 0 {
			m = c
		}
	}
	return m
}

// extractBothWaysOverridable removes the overrider and every member it is similar to from
// members: the group and the remaining members.
func extractBothWaysOverridable(overrider MemberWithBaseScope, ms []MemberWithBaseScope, checker OverrideChecker) ([]MemberWithBaseScope, []MemberWithBaseScope) {
	result := []MemberWithBaseScope{overrider}
	var rest []MemberWithBaseScope
	for _, next := range ms {
		switch {
		case next == overrider:
		case similarFunctionsOrBothProperties(checker, overrider.Member, next.Member):
			result = append(result, next)
		default:
			rest = append(rest, next)
		}
	}
	return result, rest
}

// ----------------------------------------------------------------------------- the scope

// TypeIntersectionScope is FirTypeIntersectionScope.
type TypeIntersectionScope struct {
	baseScope
	context         *TypeIntersectionScopeContext
	callableNames   NameSet
	classifierNames NameSet
	functions       smallMap[sema.Name, []*ResultOfIntersection]
	properties      smallMap[sema.Name, []*ResultOfIntersection]
}

// PrepareIntersectionScope is prepareIntersectionScope.
func PrepareIntersectionScope(ss *ScopeSession, checker OverrideChecker, scopes []TypeScope, dispatchReceiverType sema.TypeId) TypeScope {
	switch len(scopes) {
	case 0:
		return EmptyTypeScope
	case 1:
		return scopes[0]
	}
	s := &TypeIntersectionScope{context: NewTypeIntersectionScopeContext(ss, checker, scopes, dispatchReceiverType, false), callableNames: NameSet{}, classifierNames: NameSet{}}
	for _, x := range scopes {
		for n := range x.CallableNames() {
			s.callableNames[n] = struct{}{}
		}
		for n := range x.ClassifierNames() {
			s.classifierNames[n] = struct{}{}
		}
	}
	return s
}

func (s *TypeIntersectionScope) entry(name sema.Name, kind OverriddenKind) []*ResultOfIntersection {
	m := &s.functions
	if kind == OverriddenProperty {
		m = &s.properties
	}
	return m.getOrInsertWith(name, func() []*ResultOfIntersection { return s.context.collectIntersectionResultsForCallables(name, kind) })
}

// directOverriddenSymbols is getDirectOverriddenSymbols: results recorded for the symbol, plus
// those of its intersection override when computed.
func (s *TypeIntersectionScope) directOverriddenSymbols(sym sema.CallableSymbol, kind OverriddenKind) []MemberWithBaseScope {
	m := &s.functions
	if kind == OverriddenProperty {
		m = &s.properties
	}
	var out []MemberWithBaseScope
	lookup := func(x sema.CallableSymbol) {
		if rs, ok := m.get(x.Name()); ok {
			for _, r := range rs {
				if r.ChosenSymbol() == x {
					out = append(out, r.OverriddenMembers()...)
				}
			}
		}
	}
	lookup(sym)
	if io, ok := s.context.getIntersectionOverrideIfComputed(sym); ok {
		lookup(io.Member)
	}
	return out
}

func (s *TypeIntersectionScope) processDirectOverridden(sym sema.CallableSymbol, kind OverriddenKind, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	for _, m := range s.directOverriddenSymbols(sym, kind) {
		if m.Member == sym {
			if ProcessDirectOverriddenWithBaseScope(m.BaseScope, kind, sym, p).stop() {
				return Stop
			}
		} else if p(m.Member, m.BaseScope).stop() {
			return Stop
		}
	}
	return Next
}

func (s *TypeIntersectionScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	// Important optimization: avoid creating cache keys for names that are definitely absent.
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	for _, r := range s.entry(name, OverriddenFunction) {
		p(r.ChosenSymbol())
	}
}

func (s *TypeIntersectionScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	for _, r := range s.entry(name, OverriddenProperty) {
		p(r.ChosenSymbol())
	}
}

func (s *TypeIntersectionScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	if _, ok := s.classifierNames[name]; !ok {
		return
	}
	s.context.processClassifiersByNameWithSubstitution(name, p)
}

func (s *TypeIntersectionScope) CallableNames() NameSet   { return s.callableNames }
func (s *TypeIntersectionScope) ClassifierNames() NameSet { return s.classifierNames }
func (s *TypeIntersectionScope) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenFunction, p)
}
func (s *TypeIntersectionScope) ProcessDirectOverriddenPropertiesWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenProperty, p)
}
func (s *TypeIntersectionScope) Describe() string {
	ds := make([]string, len(s.context.Scopes))
	for i, x := range s.context.Scopes {
		ds[i] = x.Describe()
	}
	return "Intersection of [" + strings.Join(ds, ", ") + "]"
}
