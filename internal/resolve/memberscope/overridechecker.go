package memberscope

// Port of FirOverrideChecker, FirIntersectionScopeOverrideChecker,
// PlatformSpecificOverridabilityRules, FirAbstractOverrideChecker, FirStandardOverrideChecker,
// FirOverrideUtils, AbstractFirOverrideScope and the subsumption helpers of declarationUtils.kt
// via scopes/member/override_checker.rs. Java override rules plug in through
// PlatformSpecificOverridabilityRules (Env.PlatformOverridabilityRules), where upstream consults
// session.platformSpecificOverridabilityRules.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// OverrideChecker is FirOverrideChecker.
type OverrideChecker interface {
	IsOverriddenFunction(overrideCandidate, baseDeclaration sema.CallableSymbol) bool
	// IsOverriddenProperty: in Java the candidate can be a function which overrides an accessor.
	IsOverriddenProperty(overrideCandidate, baseDeclaration sema.CallableSymbol) bool
	ChooseIntersectionVisibility(overrides []sema.CallableSymbol, dispatchClass sema.ClassSymbol) sema.Visibility
}

// Decision is an optional boolean of platform rules (DecisionNone: use the standard rules).
type Decision uint8

const (
	DecisionNone Decision = iota
	DecisionFalse
	DecisionTrue
)

func decision(b bool) Decision {
	if b {
		return DecisionTrue
	}
	return DecisionFalse
}

// PlatformSpecificOverridabilityRules is PlatformSpecificOverridabilityRules.
type PlatformSpecificOverridabilityRules interface {
	IsOverriddenFunction(overrideCandidate, baseDeclaration sema.CallableSymbol) Decision
	IsOverriddenProperty(overrideCandidate, baseDeclaration sema.CallableSymbol) Decision
	// ChooseIntersectionVisibility: ok false to use the standard rules.
	ChooseIntersectionVisibility(overrides []sema.CallableSymbol, dispatchClass sema.ClassSymbol) (sema.Visibility, bool)
}

// signature is the resolved signature (TYPES phase) of a callable.
func signature(s sema.CallableSymbol) *sema.Signature {
	sig, ok := s.Data().Signature.Get()
	if !ok || sig == nil {
		panic(fmt.Sprintf("memberscope: signature of %v (%v) is not resolved", s.Data().Id, s.Kind()))
	}
	return sig
}

// buildSubstitutorForOverridesCheck maps the candidate's type parameters to the base's (nil when
// the numbers of type parameters differ).
func buildSubstitutorForOverridesCheck(candidate, base sema.CallableSymbol) *Substitutor {
	ct, bt := candidate.Data().TypeParameters, base.Data().TypeParameters
	if len(ct) != len(bt) {
		return nil
	}
	if len(bt) == 0 {
		return EmptySubstitutor
	}
	m := make([]ts.ParamSubstitution, len(ct))
	for i := range ct {
		m[i] = ts.ParamSubstitution{Param: ct[i], Type: sema.TypeParameterType(bt[i], false)}
	}
	return SubstitutorByMap(m, false)
}

// StandardOverrideChecker is FirStandardOverrideChecker.
type StandardOverrideChecker struct{ env Env }

func (c *StandardOverrideChecker) isEqualConeTypes(candidate, base sema.TypeId, s *Substitutor) bool {
	ctx := typeContext(c.env)
	sc, sb := s.SubstituteOrSelf(ctx, candidate), s.SubstituteOrSelf(ctx, base)
	return ts.EqualTypesCtx(ctx, sc, sb, false, allowDnnTypeOverridingFlexibleType(c.env.LanguageVersion()))
}

// IsEqualTypes is isEqualTypes(candidateTypeRef, baseTypeRef, substitutor).
func (c *StandardOverrideChecker) IsEqualTypes(candidate, base sema.TypeId, s *Substitutor) bool {
	if candidate.Kind() == sema.KError && base.Kind() == sema.KError {
		// maybeEqualErrorTypes: unresolved user types with the same qualifier.
		a, b := candidate.Data().Error(), base.Data().Error()
		return a.Tag == sema.ErrUnresolvedType && b.Tag == sema.ErrUnresolvedType && a.Text == b.Text
	}
	return c.isEqualConeTypes(candidate, base, s)
}

func (c *StandardOverrideChecker) isEqualBound(overrideBound, baseBound sema.TypeId, overrideTp, baseTp sema.TypeParamId, s *Substitutor) bool {
	ctx := typeContext(c.env)
	so, sb := s.SubstituteOrSelf(ctx, overrideBound), s.SubstituteOrSelf(ctx, baseBound)
	if ts.EqualTypesCtx(ctx, so, sb, false, false) {
		return true
	}
	anyO, anyB := false, false
	for _, b := range overrideTp.Bounds() {
		if c.isEqualConeTypes(b, sb, s) {
			anyO = true
			break
		}
	}
	for _, b := range baseTp.Bounds() {
		if c.isEqualConeTypes(b, so, s) {
			anyB = true
			break
		}
	}
	return anyO && anyB
}

func (c *StandardOverrideChecker) isCompatibleTypeParameters(o, b sema.TypeParamId, s *Substitutor) bool {
	if o == b {
		return true
	}
	ob, bb := o.Bounds(), b.Bounds()
	if len(ob) != len(bb) {
		return false
	}
	for i := range ob {
		if !c.isEqualBound(ob[i], bb[i], o, b, s) {
			return false
		}
	}
	return true
}

// BuildTypeParametersSubstitutorIfCompatible is buildTypeParametersSubstitutorIfCompatible (nil:
// incompatible).
func (c *StandardOverrideChecker) BuildTypeParametersSubstitutorIfCompatible(candidate, base sema.CallableSymbol, checkReifiednessIsSame bool) *Substitutor {
	s := buildSubstitutorForOverridesCheck(candidate, base)
	if s == nil {
		return nil
	}
	ct, bt := candidate.Data().TypeParameters, base.Data().TypeParameters
	for i := range ct {
		if !c.isCompatibleTypeParameters(ct[i], bt[i], s) || (checkReifiednessIsSame && ct[i].Data().IsReified != bt[i].Data().IsReified) {
			return nil
		}
	}
	return s
}

func (c *StandardOverrideChecker) isEqualReceiverTypes(candidate, base sema.TypeId, s *Substitutor) bool {
	if candidate != 0 && base != 0 {
		return c.IsEqualTypes(candidate, base, s)
	}
	return candidate == 0 && base == 0
}

// IsOverriddenFunctionFull is isOverriddenFunction(overrideCandidate, baseDeclaration,
// ignoreVisibility).
func (c *StandardOverrideChecker) IsOverriddenFunctionFull(candidate, base sema.CallableSymbol, ignoreVisibility bool) bool {
	cs, bs := signature(candidate), signature(base)
	if len(cs.ValueParameters) != len(bs.ValueParameters) {
		return false
	}
	// isHiddenToOvercomeSignatureClash (a renamed charAt copy next to a declared get; fake
	// overrides copy the attribute of their original).
	if IsHiddenToOvercomeSignatureClash(UnwrapFakeOverrides(base)) {
		return false
	}
	s := c.BuildTypeParametersSubstitutorIfCompatible(candidate, base, false)
	if s == nil || !c.commonCallableChecks(candidate, base, s, ignoreVisibility) {
		return false
	}
	for i := range cs.ValueParameters {
		if !c.IsEqualTypes(cs.ValueParameters[i].Type, bs.ValueParameters[i].Type, s) {
			return false
		}
	}
	return true
}

// IsOverriddenPropertyFull is isOverriddenProperty(overrideCandidate, baseDeclaration,
// ignoreVisibility).
func (c *StandardOverrideChecker) IsOverriddenPropertyFull(candidate, base sema.CallableSymbol, ignoreVisibility bool) bool {
	// overrideCandidate !is FirProperty; FirSyntheticProperty is one.
	if k := candidate.Kind(); k != sema.CallableProperty && k != sema.CallableSyntheticProperty {
		return false
	}
	s := c.BuildTypeParametersSubstitutorIfCompatible(candidate, base, false)
	return s != nil && c.commonCallableChecks(candidate, base, s, ignoreVisibility)
}

func (c *StandardOverrideChecker) commonCallableChecks(candidate, base sema.CallableSymbol, s *Substitutor, ignoreVisibility bool) bool {
	if !ignoreVisibility && isPrivate(Status(base).Visibility) {
		return false
	}
	cs, bs := signature(candidate), signature(base)
	if len(cs.ContextParameters) != len(bs.ContextParameters) || !c.isEqualReceiverTypes(cs.Receiver, bs.Receiver, s) {
		return false
	}
	for i := range cs.ContextParameters {
		if !c.IsEqualTypes(cs.ContextParameters[i].Type, bs.ContextParameters[i].Type, s) {
			return false
		}
	}
	return true
}

func (c *StandardOverrideChecker) IsOverriddenFunction(candidate, base sema.CallableSymbol) bool {
	return c.IsOverriddenFunctionFull(candidate, base, false)
}
func (c *StandardOverrideChecker) IsOverriddenProperty(candidate, base sema.CallableSymbol) bool {
	return c.IsOverriddenPropertyFull(candidate, base, false)
}
func (c *StandardOverrideChecker) ChooseIntersectionVisibility(overrides []sema.CallableSymbol, _ sema.ClassSymbol) sema.Visibility {
	if v, ok := chooseIntersectionVisibilityOrNull(overrides); ok {
		return v
	}
	return sema.UnknownVisibility
}

// IntersectionScopeOverrideChecker is FirIntersectionScopeOverrideChecker: the standard rules,
// except where platform rules decide.
type IntersectionScopeOverrideChecker struct {
	env      Env
	standard *StandardOverrideChecker
	// jvmRules are JavaOverridabilityRules, used when the environment registers none.
	jvmRules *JavaOverridabilityRules
}

func (c *IntersectionScopeOverrideChecker) platformRules() PlatformSpecificOverridabilityRules {
	if r := c.env.PlatformOverridabilityRules(); r != nil {
		return r
	}
	return c.jvmRules
}

func (c *IntersectionScopeOverrideChecker) IsOverriddenFunction(candidate, base sema.CallableSymbol) bool {
	if d := c.platformRules().IsOverriddenFunction(candidate, base); d != DecisionNone {
		return d == DecisionTrue
	}
	return c.standard.IsOverriddenFunction(candidate, base)
}
func (c *IntersectionScopeOverrideChecker) IsOverriddenProperty(candidate, base sema.CallableSymbol) bool {
	if d := c.platformRules().IsOverriddenProperty(candidate, base); d != DecisionNone {
		return d == DecisionTrue
	}
	return c.standard.IsOverriddenProperty(candidate, base)
}
func (c *IntersectionScopeOverrideChecker) ChooseIntersectionVisibility(overrides []sema.CallableSymbol, dispatchClass sema.ClassSymbol) sema.Visibility {
	if v, ok := c.platformRules().ChooseIntersectionVisibility(overrides, dispatchClass); ok {
		return v
	}
	return c.standard.ChooseIntersectionVisibility(overrides, dispatchClass)
}

func isPropertyKind(k sema.CallableKind) bool {
	return k == sema.CallableProperty || k == sema.CallableSyntheticProperty
}

// similarFunctionsOrBothProperties is FirOverrideChecker.similarFunctionsOrBothProperties.
func similarFunctionsOrBothProperties(checker OverrideChecker, candidate, base sema.CallableSymbol) bool {
	switch k := candidate.Kind(); {
	case k == sema.CallableFunction:
		switch {
		case base.Kind() == sema.CallableFunction:
			return checker.IsOverriddenFunction(candidate, base)
		case isPropertyKind(base.Kind()):
			return checker.IsOverriddenProperty(candidate, base)
		}
		return false
	case k == sema.CallableConstructor:
		return false
	case isPropertyKind(k):
		return isPropertyKind(base.Kind()) && checker.IsOverriddenProperty(candidate, base)
	case k == sema.CallableField:
		return base.Kind() == sema.CallableField
	}
	panic(fmt.Sprintf("memberscope: unknown fir callable type %v (%v vs %v)", candidate.Kind(), candidate.Data().Id, base.Data().Id))
}

// isAbstractAccordingToRawStatus (statuses of overridden members are resolved by then).
func isAbstractAccordingToRawStatus(s sema.CallableSymbol) bool {
	return Status(s).Modality == sema.Abstract
}

// chooseIntersectionVisibilityOrNull is chooseIntersectionVisibilityOrNull.
func chooseIntersectionVisibilityOrNull(nonSubsumed []sema.CallableSymbol) (sema.Visibility, bool) {
	cloneable := sema.StandardClassIDs().Cloneable
	var nonAbstract []sema.CallableSymbol
	for _, s := range nonSubsumed {
		// Kotlin's Cloneable interface contains phantom protected open fun clone().
		d := s.Data()
		if isAbstractAccordingToRawStatus(s) || (d.Id.Name == sema.KnownClone && d.Id.Class == cloneable) {
			continue
		}
		nonAbstract = append(nonAbstract, s)
	}
	if len(nonAbstract) == 0 {
		return findMaxVisibilityOrNull(nonSubsumed)
	}
	var vs []sema.Visibility
	for _, s := range nonAbstract {
		if v := Status(s).Visibility; !containsValue(vs, v) {
			vs = append(vs, v)
		}
	}
	if len(vs) == 1 {
		return vs[0], true
	}
	return 0, false
}

// findMaxVisibilityOrNull is findMaxVisibilityOrNull.
func findMaxVisibilityOrNull(extracted []sema.CallableSymbol) (sema.Visibility, bool) {
	maxV := sema.Private
	for _, s := range extracted {
		v := Status(s).Visibility
		c, ok := CompareVisibilities(v, maxV)
		if !ok {
			return 0, false
		}
		if c > 0 {
			maxV = v
		}
	}
	return maxV, true
}

func containsValue[T comparable](s []T, v T) bool {
	for _, x := range s {
		if x == v {
			return true
		}
	}
	return false
}

// overrides: f overrides gMember.
func overrides(f MemberWithBaseScope, kind OverriddenKind, gMember sema.CallableSymbol) bool {
	result := false
	ProcessAllOverridden(f.BaseScope, kind, f.Member, func(o sema.CallableSymbol) ProcessorAction {
		if o == gMember {
			result = true
			return Stop
		}
		return Next
	})
	return result
}

// filterOutOverridden is filterOutOverridden.
func filterOutOverridden(extracted []MemberWithBaseScope, kind OverriddenKind) []MemberWithBaseScope {
	var out []MemberWithBaseScope
	for i, o1 := range extracted {
		overridden := false
		for j, o2 := range extracted {
			if i != j && overrides(o2, kind, o1.Member) {
				overridden = true
				break
			}
		}
		if !overridden {
			out = append(out, o1)
		}
	}
	return out
}

// nonSubsumed is nonSubsumed(): members not overridden by another member of the collection.
func nonSubsumed(members []MemberWithBaseScope) []MemberWithBaseScope {
	base := map[sema.CallableSymbol]struct{}{}
	for _, m := range members {
		unwrapped := UnwrapSubstitutionOverrides(m.Member)
		if kind, ok := OverriddenKindOf(m.Member); ok {
			ProcessAllOverridden(m.BaseScope, kind, m.Member, func(it sema.CallableSymbol) ProcessorAction {
				if s := UnwrapSubstitutionOverrides(it); s != unwrapped {
					base[s] = struct{}{}
				}
				return Next
			})
		}
	}
	var out []MemberWithBaseScope
	for _, m := range members {
		if _, ok := base[UnwrapSubstitutionOverrides(m.Member)]; !ok {
			out = append(out, m)
		}
	}
	return out
}

// flattenIntersectionsRecursively is flattenIntersectionsRecursively().
func flattenIntersectionsRecursively(m MemberWithBaseScope) []MemberWithBaseScope {
	if !IsIntersectionOverride(UnwrapSubstitutionOverrides(m.Member)) {
		return []MemberWithBaseScope{m}
	}
	var out []MemberWithBaseScope
	for _, d := range GetDirectOverriddenMembersWithBaseScope(m.BaseScope, m.Member) {
		out = append(out, flattenIntersectionsRecursively(d)...)
	}
	return out
}

// flattenPhantomIntersectionsRecursively is flattenPhantomIntersectionsRecursively().
func flattenPhantomIntersectionsRecursively(m MemberWithBaseScope) []MemberWithBaseScope {
	s := UnwrapSubstitutionOverrides(m.Member)
	if !IsIntersectionOverride(s) || containsMultipleNonSubsumed(s) {
		return []MemberWithBaseScope{m}
	}
	var out []MemberWithBaseScope
	for _, d := range GetDirectOverriddenMembersWithBaseScope(m.BaseScope, m.Member) {
		out = append(out, flattenPhantomIntersectionsRecursively(d)...)
	}
	return out
}

// containsMultipleNonSubsumed is FirIntersectionCallableSymbol.containsMultipleNonSubsumed.
func containsMultipleNonSubsumed(io sema.CallableSymbol) bool {
	e := CopyExtrasOf(io)
	return e != nil && e.ContainsMultipleNonSubsumed
}

func distinctByUnwrapped(ms []MemberWithBaseScope) []MemberWithBaseScope {
	seen := map[sema.CallableSymbol]struct{}{}
	var out []MemberWithBaseScope
	for _, m := range ms {
		u := UnwrapSubstitutionOverrides(m.Member)
		if _, ok := seen[u]; !ok {
			seen[u] = struct{}{}
			out = append(out, m)
		}
	}
	return out
}

// GetNonSubsumedNonPhantomOverriddenSymbols is getNonSubsumedNonPhantomOverriddenSymbols().
func GetNonSubsumedNonPhantomOverriddenSymbols(members []MemberWithBaseScope) []MemberWithBaseScope {
	// It's crucial that only phantom intersection overrides are unwrapped.
	var flat []MemberWithBaseScope
	for _, m := range members {
		flat = append(flat, flattenPhantomIntersectionsRecursively(m)...)
	}
	return distinctByUnwrapped(nonSubsumed(flat))
}

// IsTrivialIntersection is isTrivialIntersection(): one non-subsumed member among the direct
// overridden members.
func IsTrivialIntersection(m MemberWithBaseScope) bool {
	distinct := map[sema.CallableSymbol]struct{}{}
	for _, o := range nonSubsumed(GetDirectOverriddenMembersWithBaseScope(m.BaseScope, m.Member)) {
		distinct[UnwrapSubstitutionOverrides(o.Member)] = struct{}{}
	}
	return len(distinct) == 1
}

// GetNonSubsumedOverriddenSymbols is getNonSubsumedOverriddenSymbols() of a member with its scope.
func GetNonSubsumedOverriddenSymbols(m MemberWithBaseScope) []sema.CallableSymbol {
	var out []sema.CallableSymbol
	for _, x := range distinctByUnwrapped(nonSubsumed(flattenIntersectionsRecursively(m))) {
		out = append(out, x.Member)
	}
	return out
}

// IsMethodOfAny is isMethodOfAny: equals(Any?), hashCode() or toString() member.
func IsMethodOfAny(env Env, s sema.CallableSymbol) bool {
	return IsToString(env, s) || IsHashCode(env, s) || IsEquals(env, s)
}

func memberWithoutReceivers(env Env, s sema.CallableSymbol) *sema.Signature {
	if s.Kind() != sema.CallableFunction {
		return nil
	}
	sig := signature(s)
	if len(sig.ContextParameters) > 0 || sig.Receiver != 0 || DispatchReceiverType(env, s) == 0 {
		return nil
	}
	return sig
}

// IsEquals is isEquals(session).
func IsEquals(env Env, s sema.CallableSymbol) bool {
	if s.Name() != sema.KnownEquals {
		return false
	}
	sig := memberWithoutReceivers(env, s)
	if sig == nil || len(sig.ValueParameters) != 1 {
		return false
	}
	t := typeContext(env).FullyExpandedType(sig.ValueParameters[0].Type)
	return t.Kind() == sema.KClass && t.Value().Nullable && t.ClassId() == sema.StandardClassIDs().Any
}

// IsHashCode is isHashCode().
func IsHashCode(env Env, s sema.CallableSymbol) bool {
	sig := memberWithoutReceivers(env, s)
	return s.Name() == sema.KnownHashCode && sig != nil && len(sig.ValueParameters) == 0
}

// IsToString is isToString().
func IsToString(env Env, s sema.CallableSymbol) bool {
	sig := memberWithoutReceivers(env, s)
	return s.Name() == sema.KnownToString && sig != nil && len(sig.ValueParameters) == 0
}
