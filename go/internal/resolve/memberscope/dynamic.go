package memberscope

// Port of FirDynamicScope and FirDynamicMembersStorage: the member scope of the `dynamic` type.
// Every name is a member: the members of Any, else a pseudo function `name(vararg args:
// dynamic): dynamic` and a pseudo property `var name: dynamic`.

import (
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// DynamicFqName is DYNAMIC_FQ_NAME, the package of the pseudo members.
var DynamicFqName = sema.ParseFqName("<dynamic>")

// DynamicScope is FirDynamicScope.
type DynamicScope struct {
	baseScope
	ss *ScopeSession
}

func (ss *ScopeSession) dynamicScope() TypeScope { return &DynamicScope{ss: ss} }

// DynamicType is ConeDynamicType.create(session).
func DynamicType() sema.TypeId {
	return sema.DynamicType(sema.ClassType(sema.StandardClassIDs().Nothing, nil, false), ts.Standard().NullableAny)
}

func (s *DynamicScope) anyScope() TypeScope {
	return s.ss.TypeScope(ts.Standard().Any, CalculatorDoNothing)
}

func (s *DynamicScope) ProcessFunctionsByName(name sema.Name, processor func(sema.CallableSymbol)) {
	found := false
	if any := s.anyScope(); any != nil {
		any.ProcessFunctionsByName(name, func(c sema.CallableSymbol) {
			found = true
			processor(c)
		})
	}
	if found {
		return
	}
	processor(s.ss.dynamicFunctions.getOrInsertWith(name, func() sema.CallableSymbol { return s.ss.buildPseudoFunction(name) }))
}

func (s *DynamicScope) ProcessPropertiesByName(name sema.Name, processor func(sema.CallableSymbol)) {
	found := false
	if any := s.anyScope(); any != nil {
		any.ProcessPropertiesByName(name, func(c sema.CallableSymbol) {
			found = true
			processor(c)
		})
	}
	if found {
		return
	}
	processor(s.ss.dynamicProperties.getOrInsertWith(name, func() sema.CallableSymbol { return s.ss.buildPseudoProperty(name) }))
}

func (*DynamicScope) CallableNames() NameSet   { return emptyNames }
func (*DynamicScope) ClassifierNames() NameSet { return emptyNames }
func (*DynamicScope) ProcessDirectOverriddenFunctionsWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return Next
}
func (*DynamicScope) ProcessDirectOverriddenPropertiesWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return Next
}
func (*DynamicScope) Describe() string { return "Dynamic scope" }

func (ss *ScopeSession) dynamicOrigin() sema.Origin {
	return sema.Origin{Kind: sema.OriginSynthetic, Session: ss.Env.SessionId(), Synthetic: sema.SynDynamicScope}
}

// buildPseudoFunction is buildPseudoFunctionByName: a public final infix operator function
// with one `vararg args: dynamic` parameter, returning dynamic.
func (ss *ScopeSession) buildPseudoFunction(name sema.Name) sema.CallableSymbol {
	dyn := DynamicType()
	array := sema.ClassType(sema.StandardClassIDs().Array, []sema.Projection{sema.InvariantOf(dyn)}, false)
	origin := ss.dynamicOrigin()
	f := sema.AllocCallable(sema.CallableFunction, sema.TopLevelCallableId(DynamicFqName, name), origin, func(d *sema.CallableData) {
		d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Final, Flags: sema.StatusInfix | sema.StatusOperator})
		d.ReturnType.Set(dyn)
		d.Annotations.Set(nil)
	})
	args := sema.NewName("args")
	parameter := sema.AllocCallable(sema.CallableValueParameter, sema.TopLevelCallableId(DynamicFqName, args), origin, func(d *sema.CallableData) {
		d.ReturnType.Set(array)
		d.Annotations.Set(nil)
	})
	f.Data().Signature.Set(&sema.Signature{ValueParameters: []sema.ValueParam{{Name: args, Type: array, VarargElement: dyn, Symbol: parameter}}})
	return f
}

// buildPseudoPropertyByName: a public final `var name: dynamic`.
func (ss *ScopeSession) buildPseudoProperty(name sema.Name) sema.CallableSymbol {
	return sema.AllocCallable(sema.CallableProperty, sema.TopLevelCallableId(DynamicFqName, name), ss.dynamicOrigin(), func(d *sema.CallableData) {
		d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Final, Flags: sema.StatusIsVar})
		d.ReturnType.Set(DynamicType())
		d.Signature.Set(&sema.Signature{})
		d.Annotations.Set(nil)
		d.Accessors.Set(sema.PropertyAccessors{})
	})
}
