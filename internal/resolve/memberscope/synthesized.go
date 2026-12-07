package memberscope

// Port of FirClassAnySynthesizedMemberScope via scopes/member/synthesized.rs: data and value
// classes get equals/hashCode/toString stubs unless they declare them or inherit a final one
// from their superclass.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ClassAnySynthesizedMemberScope is FirClassAnySynthesizedMemberScope.
type ClassAnySynthesizedMemberScope struct {
	baseScope
	ss                  *ScopeSession
	declaredMemberScope NamesAwareScope
	class               sema.ClassSymbol
	originForFunctions  sema.SyntheticKind
	superKlassScope     TypeScope
}

func NewClassAnySynthesizedMemberScope(ss *ScopeSession, declared NamesAwareScope, class sema.ClassSymbol, origin sema.SyntheticKind) *ClassAnySynthesizedMemberScope {
	s := &ClassAnySynthesizedMemberScope{ss: ss, declaredMemberScope: declared, class: class, originForFunctions: origin}
	// lookupSuperTypes(klass, lookupInterfaces = false, deep = false).firstOrNull().
	if sts := ss.LookupSuperTypes(class, false); len(sts) > 0 {
		s.superKlassScope = ss.ScopeForSupertype(sts[0], class)
	}
	return s
}

func (s *ClassAnySynthesizedMemberScope) matchesSomeAnyMember(m sema.CallableSymbol, name sema.Name) bool {
	switch name {
	case sema.KnownHashCode:
		return IsHashCode(s.ss.Env, m)
	case sema.KnownToString:
		return IsToString(s.ss.Env, m)
	}
	return IsEquals(s.ss.Env, m)
}

// synthesizedFunction is generateSyntheticFunctionByName (cached in the session:
// FirSynthesizedStorage).
func (s *ClassAnySynthesizedMemberScope) synthesizedFunction(name sema.Name) sema.CallableSymbol {
	return s.ss.synthesized.getOrInsertWith(classAndName{s.class, name}, func() sema.CallableSymbol {
		types := ts.Standard()
		// kotlin.Any is compiled in FULL mode, so overrides of Any functions are must-use.
		flags := sema.StatusReturnValueMustUse
		var params []sema.ValueParam
		var rt sema.TypeId
		switch name {
		case sema.KnownEquals:
			flags |= sema.StatusOperator
			params = []sema.ValueParam{{Name: sema.NewName("other"), Type: types.NullableAny}}
			rt = types.Boolean
		case sema.KnownHashCode:
			rt = types.Int
		case sema.KnownToString:
			rt = types.String
		default:
			panic(fmt.Sprintf("memberscope: no synthesized Any member %v", name))
		}
		origin := sema.Origin{Kind: sema.OriginSynthetic, Session: s.ss.Env.SessionId(), Synthetic: s.originForFunctions}
		return sema.AllocCallable(sema.CallableFunction, sema.MemberCallableId(s.class.ClassId(), name), origin, func(d *sema.CallableData) {
			d.DispatchReceiverType = DefaultType(s.class)
			d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Open, Flags: flags})
			d.Signature.Set(&sema.Signature{ValueParameters: params})
			d.ReturnType.Set(rt)
		})
	})
}

func (s *ClassAnySynthesizedMemberScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	if name != sema.KnownHashCode && name != sema.KnownEquals && name != sema.KnownToString {
		s.declaredMemberScope.ProcessFunctionsByName(name, p)
		return
	}
	needed := true
	s.declaredMemberScope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) {
		if s.matchesSomeAnyMember(f, name) {
			needed = false
		}
		p(f)
	})
	if !needed {
		return
	}
	if s.superKlassScope != nil {
		env := s.ss.Env
		s.superKlassScope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) {
			if needed {
				if r := rawStatus(env, f); r.HasModality && r.Modality == sema.Final && s.matchesSomeAnyMember(f, name) {
					needed = false
				}
			}
		})
	}
	if needed {
		p(s.synthesizedFunction(name))
	}
}

func (s *ClassAnySynthesizedMemberScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.declaredMemberScope.ProcessPropertiesByName(name, p)
}
func (s *ClassAnySynthesizedMemberScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.declaredMemberScope.ProcessClassifiersByNameWithSubstitution(name, p)
}
func (s *ClassAnySynthesizedMemberScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.declaredMemberScope.ProcessDeclaredConstructors(p)
}
func (s *ClassAnySynthesizedMemberScope) CallableNames() NameSet {
	return s.declaredMemberScope.CallableNames()
}
func (s *ClassAnySynthesizedMemberScope) ClassifierNames() NameSet {
	return s.declaredMemberScope.ClassifierNames()
}
