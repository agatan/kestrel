package calls

// Overload conflict resolution: a port of ConeCallConflictResolver.kt,
// ConeCompositeConflictResolver.kt, ConeEquivalentCallConflictResolver.kt,
// ConeIntegerOperatorConflictResolver.kt, ConeOverloadConflictResolver.kt,
// JvmPlatformOverloadsConflictResolver.kt, FlatSignature.kt and JvmTypeSpecificityComparator.kt,
// via crates/kestrel_resolve/src/calls/overloads/mod.rs. Not ported yet: eager lambda analysis
// (EagerLambdaAnalysis is not enabled by stable language versions).

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ChooseMaximallySpecificCandidates is ConeCompositeConflictResolver(Equivalent, JvmPlatform,
// IntegerOperator, Overload).chooseMaximallySpecificCandidates(candidates).
func ChooseMaximallySpecificCandidates(h Host, candidates []*Candidate) []*Candidate {
	if len(candidates) <= 1 {
		return candidates
	}
	current := filterOutEquivalentCalls(h, candidates)
	if len(current) > 1 {
		current = jvmPlatformOverloads(h, current)
	}
	if len(current) > 1 {
		// ConeIntegerOperatorConflictResolver
		for _, c := range current {
			if s := c.Symbol(); s.Kind == SymbolCallable && isWrappedIntegerOperator(s.Callable) {
				current = []*Candidate{c}
				break
			}
		}
	}
	if len(current) > 1 {
		current = overloadChoose(h, current)
	}
	return current
}

// ----------------------------------------------------------------------------- equivalent calls

// isFromSource is symbol.fir.moduleData.session.kind == FirSession.Kind.Source.
func isFromSource(c *Candidate) bool {
	s := c.Symbol()
	return s.Kind == SymbolCallable && isInSourceModule(s.Callable)
}

// isInSourceModule: the module data of s is a source session's. Copies made by a scope get the
// use-site session's module data, and every session of ours is a source session; field copies
// keep the base field's.
func isInSourceModule(s sema.CallableSymbol) bool {
	d := s.Data()
	switch d.Origin.Kind {
	case sema.OriginSource, sema.OriginLocal, sema.OriginJavaSource, sema.OriginPlugin:
		return true
	case sema.OriginSynthetic:
		if s.Kind() == sema.CallableField {
			return d.Original == 0 || isInSourceModule(d.Original)
		}
		return true
	}
	return false
}

func topLevelCallableOf(c *Candidate) (sema.CallableSymbol, bool) {
	s := c.Symbol()
	if s.Kind != SymbolCallable || memberscope.ContainingClassLookupTag(s.Callable) != 0 {
		return 0, false
	}
	return s.Callable, true
}

// filterOutEquivalentCalls is ConeEquivalentCallConflictResolver.filterOutEquivalentCalls.
func filterOutEquivalentCalls(h Host, candidates []*Candidate) []*Candidate {
	fromSourceFirst := slices.Clone(candidates)
	slices.SortStableFunc(fromSourceFirst, func(a, b *Candidate) int {
		x, y := isFromSource(a), isFromSource(b)
		switch {
		case x == y:
			return 0
		case x:
			return -1
		}
		return 1
	})
	var result []*Candidate
outer:
	for _, me := range fromSourceFirst {
		if ms, ok := topLevelCallableOf(me); ok {
			for i := 0; i < len(result); {
				other := result[i]
				os, ok := topLevelCallableOf(other)
				if ok && areEquivalentTopLevelCallables(h, ms, os, func() bool {
					return sameMappedArgumentsOrder(me, other)
				}) {
					if hasFlag(os, sema.StatusExpect) && !hasFlag(ms, sema.StatusExpect) {
						result = slices.Delete(result, i, i+1)
						continue
					}
					continue outer
				}
				i++
			}
		}
		result = append(result, me)
	}
	return result
}

// sameMappedArgumentsOrder compares mappedArgumentsOrderRepresentation of two candidates (null
// equals null) without building the representations.
func sameMappedArgumentsOrder(a, b *Candidate) bool {
	na, oka := mappedArgumentsOrderHead(a)
	nb, okb := mappedArgumentsOrderHead(b)
	if !oka || !okb {
		return oka == okb
	}
	ma, mb := a.ArgumentMapping(), b.ArgumentMapping()
	if na != nb || len(ma) != len(mb) {
		return false
	}
	for i := range ma {
		x, y := int(ma[i].Param.Index), int(mb[i].Param.Index)
		if ma[i].Param.IsContext {
			x += na
		}
		if mb[i].Param.IsContext {
			y += nb
		}
		if x != y {
			return false
		}
	}
	return true
}

// mappedArgumentsOrderHead is the first element of mappedArgumentsOrderRepresentation (the
// number of value parameters; false: the representation is null).
func mappedArgumentsOrderHead(c *Candidate) (int, bool) {
	s := c.Symbol()
	if s.Kind != SymbolCallable || !isFunctionSymbol(s.Callable) || !c.ArgumentMappingInitialized() {
		return 0, false
	}
	return len(signatureOf(s.Callable).ValueParameters), true
}

// areEquivalentTopLevelCallables is areEquivalentTopLevelCallables.
func areEquivalentTopLevelCallables(h Host, first, second sema.CallableSymbol, argumentMappingIsEqual func() bool) bool {
	if first.Data().Id != second.Data().Id {
		return false
	}
	m1, m2 := memberscope.ModuleKeyOf(first.Data().Origin), memberscope.ModuleKeyOf(second.Data().Origin)
	// areRedeclarationsEquivalent is false for source modules.
	if m1 == m2 && m1.Kind == memberscope.ModuleSession {
		return false
	}
	if isFunctionSymbol(first) != isFunctionSymbol(second) {
		return false
	}
	if !argumentMappingIsEqual() {
		return false
	}
	ss := h.Session()
	key := [2]sema.CallableSymbol{first, second}
	if v, ok := ss.equivalentCallables.Load(key); ok {
		return v.(bool)
	}
	checker := ss.Scopes.OverrideChecker
	r := false
	switch {
	case first.Kind() == sema.CallableProperty && second.Kind() == sema.CallableProperty:
		r = checker.IsOverriddenPropertyFull(first, second, true) && checker.IsOverriddenPropertyFull(second, first, true)
	case first.Kind() == sema.CallableFunction && second.Kind() == sema.CallableFunction:
		r = checker.IsOverriddenFunctionFull(first, second, true) && checker.IsOverriddenFunctionFull(second, first, true)
	}
	ss.equivalentCallables.Store(key, r)
	return r
}

// ----------------------------------------------------------------------------- JVM

// jvmPlatformOverloads is JvmPlatformOverloadsConflictResolver: Java fields vs Kotlin properties
// of the same name.
func jvmPlatformOverloads(h Host, candidates []*Candidate) []*Candidate {
	x := h.Session().Ctx
	strictlyDerivedFrom := func(this, other sema.ClassId) bool {
		if this == other {
			return false
		}
		a, b := sema.ClassType(this, nil, false), sema.ClassType(other, nil, false)
		return ts.IsSubtypeOfClass(x, x.TypeConstructor(a), x.TypeConstructor(b))
	}
	callableOfKind := func(c *Candidate, k sema.CallableKind) (sema.CallableSymbol, bool) {
		s := c.Symbol()
		return s.Callable, s.Kind == SymbolCallable && s.Callable.Kind() == k
	}
	var result []*Candidate
	for _, me := range candidates {
		keep := true
		if p, ok := callableOfKind(me, sema.CallableProperty); ok {
			if pc := memberscope.ContainingClassLookupTag(memberscope.UnwrapSubstitutionOverrides(p)); pc != 0 {
				keep = !slices.ContainsFunc(candidates, func(o *Candidate) bool {
					f, ok := callableOfKind(o, sema.CallableField)
					if !ok {
						return false
					}
					fc := memberscope.ContainingClassLookupTag(memberscope.UnwrapFakeOverrides(f))
					return fc != 0 && !strictlyDerivedFrom(pc, fc)
				})
			}
		} else if f, ok := callableOfKind(me, sema.CallableField); ok {
			if fc := memberscope.ContainingClassLookupTag(memberscope.UnwrapFakeOverrides(f)); fc != 0 {
				keep = !slices.ContainsFunc(candidates, func(o *Candidate) bool {
					p, ok := callableOfKind(o, sema.CallableProperty)
					if !ok {
						return false
					}
					pc := memberscope.ContainingClassLookupTag(memberscope.UnwrapSubstitutionOverrides(p))
					return pc != 0 && strictlyDerivedFrom(pc, fc)
				})
			}
		}
		if keep {
			result = append(result, me)
		}
	}
	return result
}

// ----------------------------------------------------------------------------- overloads

type discriminationFlags struct {
	lowPrioritySams, adaptationsInPostponedAtoms, generics, sams, suspendConversions, byUnwrappedSmartCastOrigin, unitCoercionInLambdas bool
}

// overloadChoose is ConeOverloadConflictResolver.chooseMaximallySpecificCandidates(candidates).
func overloadChoose(h Host, candidates []*Candidate) []*Candidate {
	return chooseWithGenerics(h, candidates, candidates[0].CallInfo.CallSite.Kind != SiteCallableReference)
}

func chooseWithGenerics(h Host, candidates []*Candidate, discriminateGenerics bool) []*Candidate {
	if len(candidates) == 1 {
		return candidates
	}
	first := candidates[0]
	if first.IsSuccessful() && first.CallInfo.CandidateForCommonInvokeReceiver != nil {
		candidates = chooseCandidatesWithMostSpecificInvokeReceiver(h, candidates)
	}
	filtered := filterOverrides(candidates)
	ss := h.Session()
	noCompatibilityMode := ss.Supports(ts.DisableCompatibilityModeForNewInference)
	return chooseByFlags(h, filtered, discriminationFlags{lowPrioritySams: noCompatibilityMode, adaptationsInPostponedAtoms: noCompatibilityMode,
		generics: discriminateGenerics, sams: true, suspendConversions: true, byUnwrappedSmartCastOrigin: true, unitCoercionInLambdas: ss.Supports(ts.EagerLambdaAnalysis)})
}

func chooseCandidatesWithMostSpecificInvokeReceiver(h Host, candidates []*Candidate) []*Candidate {
	var receivers []*Candidate
	for _, c := range candidates {
		r := c.CallInfo.CandidateForCommonInvokeReceiver
		if r == nil {
			panic(fmt.Sprintf("calls: if one candidate within a group is property+invoke, other should be the same, but %v found", c))
		}
		if !slices.Contains(receivers, r) {
			receivers = append(receivers, r)
		}
	}
	best := chooseWithGenerics(h, receivers, false)
	if len(best) != 1 {
		return candidates
	}
	var out []*Candidate
	for _, c := range candidates {
		if c.CallInfo.CandidateForCommonInvokeReceiver == best[0] {
			out = append(out, c)
		}
	}
	return out
}

// filterOverrides is filterOverrides.
func filterOverrides(candidates []*Candidate) []*Candidate {
	if len(candidates) <= 1 {
		return candidates
	}
	var result []*Candidate
outer:
	for _, me := range candidates {
		for i := 0; i < len(result); {
			if candidateOverrides(me, result[i]) {
				result = slices.Delete(result, i, i+1)
				continue
			} else if candidateOverrides(result[i], me) {
				continue outer
			}
			i++
		}
		result = append(result, me)
	}
	if len(result) == 0 {
		panic("calls: all candidates filtered out")
	}
	return result
}

// candidateOverrides is Candidate.overrides(other).
func candidateOverrides(me, other *Candidate) bool {
	ms, os := me.Symbol(), other.Symbol()
	if ms.Kind != SymbolCallable || os.Kind != SymbolCallable {
		return false
	}
	s := ms.Callable
	otherOriginal := memberscope.UnwrapSubstitutionOverrides(os.Callable)
	if memberscope.UnwrapSubstitutionOverrides(s) == otherOriginal {
		return true
	}
	if me.OriginScope.Kind != OriginTypeScope {
		return false
	}
	var kind memberscope.OverriddenKind
	switch s.Kind() {
	case sema.CallableFunction:
		kind = memberscope.OverriddenFunction
	case sema.CallableProperty:
		kind = memberscope.OverriddenProperty
	default:
		return false
	}
	found := false
	memberscope.ProcessAllOverridden(me.OriginScope.Type, kind, s, func(x sema.CallableSymbol) memberscope.ProcessorAction {
		if memberscope.UnwrapSubstitutionOverrides(x) == otherOriginal {
			found = true
			return memberscope.Stop
		}
		return memberscope.Next
	})
	return found
}

// filterByFlag: nil when the filter does not discriminate.
func filterByFlag(h Host, candidates []*Candidate, filter func(*Candidate) bool, flags discriminationFlags) []*Candidate {
	var filtered []*Candidate
	for _, c := range candidates {
		if filter(c) {
			filtered = append(filtered, c)
		}
	}
	switch n := len(filtered); {
	case n == 1:
		return filtered
	case n == 0 || n == len(candidates):
		return nil
	}
	return chooseByFlags(h, filtered, flags)
}

func usesSamConversionOrSamConstructor(c *Candidate) bool {
	if c.UsesSamConversion() {
		return true
	}
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return false
	}
	o := s.Callable.Data().Origin
	return o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynSamConstructor
}

func chooseByFlags(h Host, candidates []*Candidate, flags discriminationFlags) []*Candidate {
	if flags.lowPrioritySams {
		f := flags
		f.lowPrioritySams = false
		if r := filterByFlag(h, candidates, func(c *Candidate) bool { return !shouldHaveLowPriorityDueToSam(h, c) }, f); r != nil {
			return r
		}
	}
	if flags.adaptationsInPostponedAtoms {
		f := flags
		f.adaptationsInPostponedAtoms = false
		if r := filterByFlag(h, candidates, func(c *Candidate) bool { return !hasPostponedAtomWithAdaptation(c) }, f); r != nil {
			return r
		}
	}
	if flags.unitCoercionInLambdas {
		f := flags
		f.unitCoercionInLambdas = false
		if r := filterByFlag(h, candidates, func(c *Candidate) bool { return !c.UsesCoercionToUnitInLambda }, f); r != nil {
			return r
		}
	}
	if c := findMaximallySpecificCall(h, candidates, false, false); c != nil {
		return []*Candidate{c}
	}
	if flags.generics {
		if c := findMaximallySpecificCall(h, candidates, true, false); c != nil {
			return []*Candidate{c}
		}
	}
	if flags.sams {
		f := flags
		f.sams = false
		if r := filterByFlag(h, candidates, func(c *Candidate) bool { return !usesSamConversionOrSamConstructor(c) }, f); r != nil {
			return r
		}
	}
	if flags.suspendConversions {
		f := flags
		f.suspendConversions = false
		if r := filterByFlag(h, candidates, func(c *Candidate) bool { return !c.UsesFunctionKindConversion() }, f); r != nil {
			return r
		}
	}
	if flags.byUnwrappedSmartCastOrigin {
		f := flags
		f.byUnwrappedSmartCastOrigin = false
		if r := filterByFlag(h, candidates, func(c *Candidate) bool { return !c.IsFromOriginalTypeInPresenceOfSmartCast }, f); r != nil {
			return r
		}
	}
	if slices.ContainsFunc(candidates, usesSamConversionOrSamConstructor) {
		if c := findMaximallySpecificCall(h, candidates, false, true); c != nil {
			return []*Candidate{c}
		}
	}
	return candidates
}

func hasPostponedAtomWithAdaptation(c *Candidate) bool {
	for _, a := range c.PostponedAtoms {
		if a.Kind != PostponedResolvedCallableReference || a.ResultingReference == nil {
			continue
		}
		// FirNamedReferenceWithCandidate, a FirErrorReferenceWithCandidate included.
		if r := a.ResultingReference; (r.Kind == RefWithCandidate || r.Kind == RefError) && r.Candidate.CallableReferenceAdaptation() != nil {
			return true
		}
	}
	return false
}

// signatureType is a (resultType, originalTypeIfWasConverted) pair (0: none).
type signatureType struct{ result, original sema.TypeId }

// flatSignature is FlatSignature<Candidate>.
type flatSignature struct {
	origin               *Candidate
	typeParameters       []sema.TypeParamId
	hasExtensionReceiver bool
	hasVarargs           bool
	numDefaults          int
	valueParameterTypes  []signatureType
}

func findMaximallySpecificCall(h Host, candidates []*Candidate, discriminateGenerics, useOriginalSamTypes bool) *Candidate {
	if len(candidates) <= 1 {
		if len(candidates) == 0 {
			return nil
		}
		return candidates[0]
	}
	signatures := make([]flatSignature, len(candidates))
	for i, c := range candidates {
		signatures[i] = createFlatSignature(h, c)
	}
	var best []*flatSignature
	for i := range signatures {
		ok := true
		for j := range signatures {
			if i != j && !compareCallsByUsedArguments(h, &signatures[i], &signatures[j], discriminateGenerics, useOriginalSamTypes) {
				ok = false
				break
			}
		}
		if ok {
			best = append(best, &signatures[i])
		}
	}
	if r := exactMaxWith(best); r != nil {
		return r.origin
	}
	return nil
}

func exactMaxWith(list []*flatSignature) *flatSignature {
	var result *flatSignature
	for _, c := range list {
		if result == nil || equallyOrMoreSpecificShape(c, result) {
			result = c
		}
	}
	if result == nil {
		return nil
	}
	for _, c := range list {
		if c != result && equallyOrMoreSpecificShape(c, result) {
			return nil
		}
	}
	return result
}

// equallyOrMoreSpecificShape is checkExpectAndEquallyOrMoreSpecificShape.
func equallyOrMoreSpecificShape(call1, call2 *flatSignature) bool {
	if call1.hasVarargs && !call2.hasVarargs {
		return false
	}
	if !call1.hasVarargs && call2.hasVarargs {
		return true
	}
	return call1.numDefaults <= call2.numDefaults
}

func compareCallsByUsedArguments(h Host, call1, call2 *flatSignature, discriminateGenerics, useOriginalSamTypes bool) bool {
	if discriminateGenerics {
		g1, g2 := len(call1.typeParameters) != 0, len(call2.typeParameters) != 0
		if !g1 && g2 {
			return true
		}
		if g1 {
			return false
		}
	}
	return isSignatureEquallyOrMoreSpecific(h, call1, call2, useOriginalSamTypes)
}

// isSignatureEquallyOrMoreSpecific is SimpleConstraintSystem.isSignatureEquallyOrMoreSpecific
// with SpecificityComparisonWithNumerics and JvmTypeSpecificityComparator.
func isSignatureEquallyOrMoreSpecific(h Host, specific, general *flatSignature, useOriginalSamTypes bool) bool {
	if specific.hasExtensionReceiver != general.hasExtensionReceiver || len(specific.valueParameterTypes) != len(general.valueParameterTypes) {
		return false
	}
	x := h.Session().Ctx
	// registerTypeVariables(general.typeParameters) (ConeSimpleConstraintSystemImpl). Without
	// type parameters the system is never read: it is not created.
	var sub ts.Substitutor
	var cs *inference.System
	if len(general.typeParameters) != 0 {
		cs = h.Session().Inference.NewSystem(h.Arena().inference())
		m := make([]ts.ParamSubstitution, len(general.typeParameters))
		for i, p := range general.typeParameters {
			v := inference.ComparisonTypeVariable(p)
			cs.RegisterVariable(v)
			m[i] = ts.ParamSubstitution{Param: p, Type: sema.TypeVariableType(v, false)}
		}
		sub = plainSubstitutor(m)
		for _, e := range m {
			for _, b := range x.GetUpperBounds(e.Param) {
				cs.AddSubtypeConstraint(e.Type, ts.SubstituteOrSelf(sub, x, b), inference.Position(inference.PosSimpleConstraintSystem))
			}
		}
	} else {
		sub = memberscope.EmptySubstitutor
	}
	check := func(original bool) bool {
		for i, s := range specific.valueParameterTypes {
			g := general.valueParameterTypes[i]
			st, gt := s.result, g.result
			if original {
				st, gt = s.original, g.original
			}
			if st == 0 || gt == 0 {
				continue
			}
			if isLessSpecific(h, cs, general.typeParameters, sub, st, gt) {
				return false
			}
		}
		return true
	}
	return check(false) && (!useOriginalSamTypes || check(true))
}

// isLessSpecific is FlatSignatureComparisonState.isLessSpecific.
func isLessSpecific(h Host, cs *inference.System, typeParameters []sema.TypeParamId, sub ts.Substitutor, specific, general sema.TypeId) bool {
	x := h.Session().Ctx
	if isDefinitelyLessSpecific(h, specific, general) {
		return true
	}
	depends := len(typeParameters) != 0 && ts.Contains(general, func(t sema.TypeId) bool {
		return t.Kind() == sema.KTypeParameter && slices.Contains(typeParameters, t.Value().Param)
	})
	if !depends {
		// AbstractTypeChecker.isSubtypeOf(cs.context, specificType, generalType): error types and
		// stub types are equal to anything.
		return !ts.IsSubtypeOfCtx(x, specific, general, true) && !isNonSubtypeEquallyOrMoreSpecific(h, specific, general)
	}
	substituted := ts.SubstituteOrSelf(sub, x, general)
	prepared := ts.PrepareType(x, specific)
	captured := prepared
	if c, ok := x.CaptureFromExpression(prepared); ok {
		captured = c
	}
	cs.AddSubtypeConstraint(captured, substituted, inference.Position(inference.PosSimpleConstraintSystem))
	return cs.HasContradiction()
}

// isDefinitelyLessSpecific is JvmTypeSpecificityComparator.isDefinitelyLessSpecific: of the Java
// overloads foo(int) and foo(Integer) a call foo(1) takes the primitive one.
func isDefinitelyLessSpecific(h Host, specific, general sema.TypeId) bool {
	x := h.Session().Ctx
	// isDefinitelyLessSpecificForFlexibleSpecific: specific is a flexible primitive and general a
	// not-nullable primitive.
	if specific.Kind() == sema.KFlexible && general.Kind() != sema.KFlexible && ts.IsPrimitive(general) && ts.IsPrimitive(specific.LowerBoundIfFlexible()) {
		return true
	}
	if !h.Session().Supports(ts.OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers) {
		return false
	}
	// isDefinitelyLessSpecificForSameEnhancedNotNullable: general is int and specific the same
	// class not mapped to the primitive.
	primitiveInJava := func(t sema.TypeId) bool {
		return t.Kind() != sema.KFlexible && !x.IsNullableType(t) && !x.HasEnhancedNullability(t) && ts.IsPrimitive(t)
	}
	return primitiveInJava(general) && x.TypeConstructor(specific) == x.TypeConstructor(general) && !primitiveInJava(specific)
}

// isNonSubtypeEquallyOrMoreSpecific is SpecificityComparisonWithNumerics.isNonSubtypeEquallyOrMoreSpecific.
func isNonSubtypeEquallyOrMoreSpecific(h Host, specific, general sema.TypeId) bool {
	sl, gu := specific.LowerBoundIfFlexible(), general.UpperBoundIfFlexible()
	if sl.Kind() != sema.KClass || gu.Kind() != sema.KClass {
		return false
	}
	s, g := sl.ClassId(), gu.ClassId()
	ids := sema.StandardClassIDs()
	ss := h.Session()
	signed := !ids.IsUnsignedType(s)
	if ss.Supports(ts.CorrectSpecificityCheckForSignedAndUnsigned) {
		signed = s == ids.Int || s == ids.Long || s == ids.Short || s == ids.Byte
	}
	switch {
	case signed && ids.IsUnsignedType(g):
		return true
	case s == ids.Int:
		return g == ids.Long || g == ids.Short || g == ids.Byte
	case s == ids.Short && g == ids.Byte:
		return true
	case s == ids.UInt:
		return g == ids.ULong || g == ids.UShort || g == ids.UByte
	case s == ids.UShort && g == ids.UByte:
		return true
	case s == ids.Double && g == ids.Float:
		return true
	}
	if ss.Supports(ts.DiscriminateSuspendInOverloadResolution) {
		sk, sok := sema.FunctionTypeKindOf(s)
		gk, gok := sema.FunctionTypeKindOf(g)
		return sok && gok && sk == sema.FunctionKind && gk == sema.SuspendFunctionKind
	}
	return false
}

func prepareSignatureType(h Host, c *Candidate, t sema.TypeId) sema.TypeId {
	x := h.Session().Ctx
	expanded := x.FullyExpandedType(t)
	if !c.UsedOuterCS() {
		return expanded
	}
	return ts.SubstituteOrSelf(c.System().BuildNotFixedVariablesToStubTypesSubstitutor(), x, expanded)
}

// createFlatSignature is createFlatSignature(call).
func createFlatSignature(h Host, call *Candidate) flatSignature {
	switch s := call.Symbol(); s.Kind {
	case SymbolCallable:
		f := s.Callable
		function := isFunctionSymbol(f)
		if !function && !isVariableSymbol(f) {
			return flatSignature{origin: call}
		}
		sig := signatureOf(f)
		fs := flatSignature{origin: call, typeParameters: candidateTypeParameters(h, call), hasExtensionReceiver: f.Kind() != sema.CallableConstructor && sig.Receiver != 0,
			valueParameterTypes: computeSignatureTypes(h, call, f)}
		if function {
			fs.hasVarargs = slices.ContainsFunc(sig.ValueParameters, func(p sema.ValueParam) bool { return p.VarargElement != 0 })
			fs.numDefaults = call.NumDefaults
		}
		return fs
	case SymbolClass:
		return flatSignature{origin: call, typeParameters: s.Class.Data().TypeParameters}
	}
	return flatSignature{origin: call}
}

// computeSignatureTypes is computeSignatureTypes(call, called).
func computeSignatureTypes(h Host, call *Candidate, called sema.CallableSymbol) []signatureType {
	var result []signatureType
	sig := signatureOf(called)
	if called.Kind() != sema.CallableConstructor && sig.Receiver != 0 {
		result = append(result, signatureType{result: prepareSignatureType(h, call, sig.Receiver)})
	}
	if t := call.ResultingTypeForCallableReference(); t != 0 {
		args := t.TypeArguments()
		for _, a := range args[:max(len(args)-1, 0)] {
			ty := ts.RemoveTypeVariableTypesToTypeParameters(h.Session().Ctx, prepareSignatureType(h, call, functionArgType(a)))
			result = append(result, signatureType{result: ty})
		}
		return result
	}
	if !call.ArgumentMappingInitialized() {
		return result
	}
	for _, ap := range call.ArgumentMapping() {
		p := ap.Param.Get(sig)
		t := p.Type
		if p.VarargElement != 0 && ap.Argument.Wrapper == nil {
			t = p.VarargElement
		}
		argumentType := prepareSignatureType(h, call, t)
		var sam sema.TypeId
		if ap.Argument.Expr.Kind == AtomExprBody {
			for _, s := range call.SamConversionInfosOfArguments() {
				if s.Expr == ap.Argument.Expr.Expr {
					sam = s.Info.FunctionType
					break
				}
			}
		}
		if sam == 0 {
			result = append(result, signatureType{result: argumentType})
		} else {
			result = append(result, signatureType{result: sam, original: argumentType})
		}
	}
	return result
}
