package memberscope

// Port of FirClassSubstitutionScope (with its FirSubstitutionOverrideStorage) via
// scopes/member/substitution.rs. Substitution overrides are cached per scope (= per
// substitution scope key, as upstream's storage is keyed by the scope key) and per original.

import (
	"fmt"

	"github.com/agatan/ktrs/go/internal/resolve/library"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// ClassSubstitutionScope is FirClassSubstitutionScope.
type ClassSubstitutionScope struct {
	baseScope
	ss                                        *ScopeSession
	useSiteMemberScope                        TypeScope
	Substitutor                               *Substitutor
	dispatchReceiverTypeForSubstitutedMembers sema.TypeId
	skipPrivateMembers                        bool
	makeExpect                                bool
	derivedClass                              sema.ClassId
	origin                                    sema.SyntheticKind
	newOwnerClassId                           sema.ClassId
	// overrides is SubstitutionOverrideCache.overridesForFunctions/Variables/Constructors.
	overrides smallMap[sema.CallableSymbol, sema.CallableSymbol]
}

func NewClassSubstitutionScope(ss *ScopeSession, useSite TypeScope, substitutor *Substitutor, dispatchReceiverType sema.TypeId,
	skipPrivateMembers, makeExpect bool, derivedClass sema.ClassId, origin sema.SyntheticKind) *ClassSubstitutionScope {
	l := dispatchReceiverType
	if l.Kind() != sema.KClass {
		panic(fmt.Sprintf("memberscope: substitution scope for a non-class type %s", sema.RenderType(dispatchReceiverType)))
	}
	return &ClassSubstitutionScope{ss: ss, useSiteMemberScope: useSite, Substitutor: substitutor, dispatchReceiverTypeForSubstitutedMembers: dispatchReceiverType,
		skipPrivateMembers: skipPrivateMembers, makeExpect: makeExpect, derivedClass: derivedClass, origin: origin, newOwnerClassId: l.ClassId()}
}

func (s *ClassSubstitutionScope) overrideOf(original sema.CallableSymbol) sema.CallableSymbol {
	return s.overrides.getOrInsertWith(original, func() sema.CallableSymbol {
		switch k := original.Kind(); k {
		case sema.CallableFunction:
			return s.createSubstitutionOverrideFunction(original)
		case sema.CallableConstructor:
			return s.createSubstitutionOverrideConstructor(original)
		// FirSyntheticProperty is a FirProperty.
		case sema.CallableProperty, sema.CallableSyntheticProperty:
			return s.createSubstitutionOverrideProperty(original)
		case sema.CallableField:
			return s.createSubstitutionOverrideField(original)
		default:
			panic(fmt.Sprintf("memberscope: symbol %v %v is not overridable", k, original.Data().Id))
		}
	})
}

// substituteDispatchReceiverType is substituteDispatchReceiverType (no DNN types here).
func (s *ClassSubstitutionScope) substituteDispatchReceiverType(t sema.TypeId, sub *Substitutor) (sema.TypeId, bool) {
	r, ok := sub.SubstituteOrNull(typeContext(s.ss.Env), t)
	if !ok {
		return 0, false
	}
	return r.LowerBoundIfFlexible(), true
}

type substitutedData struct {
	newTypeParameters        []sema.TypeParamId
	hasNewTypeParameters     bool
	newDispatchReceiverType  sema.TypeId
	newReceiverType          sema.TypeId
	newReturnType            sema.TypeId
	deferred                 *DeferredReturnType
	newParameterTypes        []*NewParameterType
	newContextParameterTypes []sema.TypeId
	// explicitBackingFieldReturnType is explicitBackingFieldReturnTypeData: the substituted
	// type of an explicit backing field, or its deferred substitution.
	explicitBackingFieldReturnType sema.TypeId
	explicitBackingFieldDeferred   *DeferredReturnType
}

// substitutedOrZero is substituteOrNull: 0 when the type does not change.
func substitutedOrZero(sub *Substitutor, ctx ts.Context, t sema.TypeId) sema.TypeId {
	if r, ok := sub.SubstituteOrNull(ctx, t); ok {
		return r
	}
	return 0
}

func memberSignature(s sema.CallableSymbol) *sema.Signature {
	if sig, ok := s.Data().Signature.Get(); ok && sig != nil {
		return sig
	}
	return &sema.Signature{}
}

// createSubstitutedData is createSubstitutedData.
func (s *ClassSubstitutionScope) createSubstitutedData(member sema.CallableSymbol) *substitutedData {
	env := s.ss.Env
	ctx := typeContext(env)
	var memberOwnerClass sema.ClassId
	if member.Kind() == sema.CallableConstructor {
		if t, ok := member.Data().ReturnType.Get(); ok && t.Kind() == sema.KClass {
			memberOwnerClass = t.ClassId()
		}
	} else {
		memberOwnerClass = ContainingClassLookupTag(member)
	}
	d := &substitutedData{}
	var sub *Substitutor
	d.newTypeParameters, sub = CreateNewTypeParametersAndSubstitutor(env, CallableTypeParameters(env, member), s.Substitutor, s.origin,
		s.newOwnerClassId != memberOwnerClass)
	d.hasNewTypeParameters = d.newTypeParameters != nil
	sig := memberSignature(member)
	if sig.Receiver != 0 {
		d.newReceiverType = substitutedOrZero(sub, ctx, sig.Receiver)
	}
	d.newDispatchReceiverType, _ = s.substituteDispatchReceiverType(s.dispatchReceiverTypeForSubstitutedMembers, sub)
	if t, ok := member.Data().ReturnType.Get(); ok {
		d.newReturnType = substitutedOrZero(sub, ctx, t)
	} else {
		d.deferred = &DeferredReturnType{Substitutor: sub, Base: member}
	}
	if len(sig.ValueParameters) > 0 {
		d.newParameterTypes = make([]*NewParameterType, len(sig.ValueParameters))
		for i, p := range sig.ValueParameters {
			if t, ok := sub.SubstituteOrNull(ctx, p.Type); ok {
				n := &NewParameterType{Type: t}
				if p.VarargElement != 0 {
					n.VarargElement = sub.SubstituteOrSelf(ctx, p.VarargElement)
				}
				d.newParameterTypes[i] = n
			}
		}
	}
	if len(sig.ContextParameters) > 0 {
		d.newContextParameterTypes = make([]sema.TypeId, len(sig.ContextParameters))
		for i, p := range sig.ContextParameters {
			d.newContextParameterTypes[i] = substitutedOrZero(sub, ctx, p.Type)
		}
	}
	if field := ExplicitBackingFieldOf(env, member); field != 0 {
		if t, ok := field.Data().ReturnType.Get(); ok {
			d.explicitBackingFieldReturnType = substitutedOrZero(sub, ctx, t)
		} else {
			d.explicitBackingFieldDeferred = &DeferredReturnType{Substitutor: sub, Base: field}
		}
	}
	return d
}

func allNilParams(ps []*NewParameterType) bool {
	for _, p := range ps {
		if p != nil {
			return false
		}
	}
	return true
}

func allZero(ts []sema.TypeId) bool {
	for _, t := range ts {
		if t != 0 {
			return false
		}
	}
	return true
}

func (d *substitutedData) isUnchanged() bool {
	return d.newReceiverType == 0 && d.newReturnType == 0 && allNilParams(d.newParameterTypes) && !d.hasNewTypeParameters && d.deferred == nil &&
		allZero(d.newContextParameterTypes) && d.explicitBackingFieldReturnType == 0 && d.explicitBackingFieldDeferred == nil
}

func (s *ClassSubstitutionScope) spec(original sema.CallableSymbol, d *substitutedData, idClass sema.ClassId, withTypes bool) *CopySpec {
	spec := NewCopySpec(s.origin, CallableIdForSubstitutionOverride(original, idClass), original)
	spec.DispatchReceiverType = d.newDispatchReceiverType
	if spec.DispatchReceiverType == 0 {
		spec.DispatchReceiverType = s.dispatchReceiverTypeForSubstitutedMembers
	}
	spec.IsExpect = s.makeExpect
	if withTypes {
		spec.NewReceiverType = d.newReceiverType
		spec.NewContextParameterTypes, spec.HasNewContextTypes = d.newContextParameterTypes, true
		spec.NewParameterTypes, spec.HasNewParameterTypes = d.newParameterTypes, true
		spec.NewReturnType = d.newReturnType
		spec.HasNewTypeParameters = true
		spec.NewTypeParameters = d.newTypeParameters
		if !d.hasNewTypeParameters {
			spec.NewTypeParameters = original.Data().TypeParameters
		}
		spec.DeferredReturnType = d.deferred
		spec.ExplicitBackingFieldReturnType = d.explicitBackingFieldReturnType
		spec.ExplicitBackingFieldDeferredReturnType = d.explicitBackingFieldDeferred
	}
	return spec
}

func (s *ClassSubstitutionScope) skip(member sema.CallableSymbol) bool {
	return s.skipPrivateMembers && Status(member).Visibility == sema.Private
}

func (s *ClassSubstitutionScope) receiverChanges(original sema.CallableSymbol) bool {
	t := DispatchReceiverType(s.ss.Env, original)
	if t == 0 {
		return false
	}
	_, ok := s.substituteDispatchReceiverType(t, s.Substitutor)
	return ok
}

// createSubstitutionOverrideFunction / createSubstitutionOverrideProperty (properties have
// no value parameters).
func (s *ClassSubstitutionScope) createSubstitutionOverrideCallable(original sema.CallableSymbol, create func(Env, sema.CallableSymbol, *CopySpec) sema.CallableSymbol) sema.CallableSymbol {
	if s.Substitutor.IsEmpty() || s.skip(original) {
		return original
	}
	d := s.createSubstitutedData(original)
	if d.isUnchanged() {
		if s.receiverChanges(original) {
			return create(s.ss.Env, original, s.spec(original, d, s.newOwnerClassId, false))
		}
		return original
	}
	return create(s.ss.Env, original, s.spec(original, d, s.newOwnerClassId, true))
}

func (s *ClassSubstitutionScope) createSubstitutionOverrideFunction(original sema.CallableSymbol) sema.CallableSymbol {
	return s.createSubstitutionOverrideCallable(original, CreateCopyForFunction)
}

func (s *ClassSubstitutionScope) createSubstitutionOverrideProperty(original sema.CallableSymbol) sema.CallableSymbol {
	return s.createSubstitutionOverrideCallable(original, CreateCopyForProperty)
}

// createSubstitutionOverrideConstructor is createSubstitutionOverrideConstructor.
func (s *ClassSubstitutionScope) createSubstitutionOverrideConstructor(original sema.CallableSymbol) sema.CallableSymbol {
	if s.Substitutor.IsEmpty() {
		return original
	}
	d := s.createSubstitutedData(original)
	if d.newReturnType == 0 && allNilParams(d.newParameterTypes) && !d.hasNewTypeParameters && allZero(d.newContextParameterTypes) {
		return original
	}
	// An inner class' constructor: its dispatch receiver is substituted like every other type,
	// instead of using dispatchReceiverTypeForSubstitutedMembers.
	var newDispatch sema.TypeId
	if t := original.Data().DispatchReceiverType; t != 0 {
		newDispatch, _ = s.substituteDispatchReceiverType(t, s.Substitutor)
	}
	// Constructors' return types are expected to be non-flexible (i.e., non raw).
	if d.newReturnType != 0 {
		d.newReturnType = d.newReturnType.LowerBoundIfFlexible()
	}
	spec := s.spec(original, d, 0, true)
	spec.DispatchReceiverType = newDispatch
	spec.CopyDefaultValues = true
	return CreateCopyForConstructor(s.ss.Env, original, spec)
}

// createSubstitutionOverrideField is createSubstitutionOverrideField.
func (s *ClassSubstitutionScope) createSubstitutionOverrideField(original sema.CallableSymbol) sema.CallableSymbol {
	if s.Substitutor.IsEmpty() || s.skip(original) {
		return original
	}
	rt, ok := original.Data().ReturnType.Get()
	if !ok {
		return original
	}
	nrt, ok := s.Substitutor.SubstituteOrNull(typeContext(s.ss.Env), rt)
	if !ok {
		return original
	}
	spec := NewCopySpec(s.origin, CallableIdForSubstitutionOverride(original, s.derivedClass), original)
	spec.DispatchReceiverType = s.dispatchReceiverTypeForSubstitutedMembers
	spec.NewReturnType = nrt
	spec.MarkAsOverride = false
	return CreateCopyForField(s.ss.Env, original, spec)
}

// processDirectOverridden is processDirectOverriddenWithBaseScope.
func (s *ClassSubstitutionScope) processDirectOverridden(symbol sema.CallableSymbol, kind OverriddenKind, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	if original, ok := OriginalForSubstitutionOverride(symbol); ok {
		if _, cached := s.overrides.get(original); cached {
			if p(original, s.useSiteMemberScope).stop() {
				return Stop
			}
			return None
		}
	}
	return ProcessDirectOverriddenWithBaseScope(s.useSiteMemberScope, kind, symbol, p)
}

func (s *ClassSubstitutionScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.useSiteMemberScope.ProcessFunctionsByName(name, func(o sema.CallableSymbol) { p(s.overrideOf(o)) })
}

func (s *ClassSubstitutionScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.useSiteMemberScope.ProcessPropertiesByName(name, func(o sema.CallableSymbol) {
		switch o.Kind() {
		case sema.CallableProperty, sema.CallableSyntheticProperty, sema.CallableField:
			p(s.overrideOf(o))
		default:
			p(o)
		}
	})
}

func (s *ClassSubstitutionScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.useSiteMemberScope.ProcessDeclaredConstructors(func(o sema.CallableSymbol) { p(s.overrideOf(o)) })
}

func (s *ClassSubstitutionScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.useSiteMemberScope.ProcessClassifiersByNameWithSubstitution(name, func(c ClassifierSymbol, sub *Substitutor) { p(c, sub.Chain(s.Substitutor)) })
}

func (s *ClassSubstitutionScope) CallableNames() NameSet { return s.useSiteMemberScope.CallableNames() }
func (s *ClassSubstitutionScope) ClassifierNames() NameSet {
	return s.useSiteMemberScope.ClassifierNames()
}
func (s *ClassSubstitutionScope) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenFunction, p)
}
func (s *ClassSubstitutionScope) ProcessDirectOverriddenPropertiesWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenProperty, p)
}
func (s *ClassSubstitutionScope) Describe() string {
	return fmt.Sprintf("Substitution scope for [%s] for type %s", s.useSiteMemberScope.Describe(), library.RenderType(s.dispatchReceiverTypeForSubstitutedMembers))
}
