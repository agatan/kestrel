package memberscope

// Port of FirDelegatedMemberScope and FirJvmDelegatedMembersFilter via
// scopes/member/delegated.rs: members implemented by delegation (class C : I by d). A delegate
// field is identified by the index of its supertype in the class header
// (ClassDecl.DelegateFields); its type is the resolved supertype at that index. Delegated
// copies are created once per name (upstream creates them on every call; the use-site scope
// calls once per name).

import (
	"github.com/agatan/kestrel/internal/sema"
)

// DelegateField is a delegate field $$delegate_<Index> of type DelegatedType.
type DelegateField struct {
	Index         uint32
	DelegatedType sema.TypeId
}

// DelegatedMemberScope is FirDelegatedMemberScope.
type DelegatedMemberScope struct {
	baseScope
	ss                   *ScopeSession
	containingClass      sema.ClassSymbol
	declaredMemberScope  NamesAwareScope
	delegateFields       []DelegateField
	dispatchReceiverType sema.TypeId
	callableNames        NameSet
	classifierNames      NameSet
	functions            smallMap[sema.Name, []sema.CallableSymbol]
	properties           smallMap[sema.Name, []sema.CallableSymbol]
}

func NewDelegatedMemberScope(ss *ScopeSession, class sema.ClassSymbol, declared NamesAwareScope, fields []DelegateField) *DelegatedMemberScope {
	var scopes []TypeScope
	for i := range fields {
		if s := buildDelegateScope(ss, &fields[i]); s != nil {
			scopes = append(scopes, s)
		}
	}
	return &DelegatedMemberScope{ss: ss, containingClass: class, declaredMemberScope: declared, delegateFields: fields, dispatchReceiverType: DefaultType(class),
		callableNames:   unionNames(declared.CallableNames(), scopes, NamesAwareScope.CallableNames),
		classifierNames: unionNames(declared.ClassifierNames(), scopes, NamesAwareScope.ClassifierNames)}
}

func buildDelegateScope(ss *ScopeSession, f *DelegateField) TypeScope {
	return ss.TypeScope(f.DelegatedType, CalculateDeferredWhenPossible)
}

func (s *DelegatedMemberScope) spec(original sema.CallableSymbol, f *DelegateField) *CopySpec {
	id := s.containingClass.ClassId()
	spec := NewCopySpec(sema.SynDelegated, sema.MemberCallableId(id, original.Name()), original)
	spec.DispatchReceiverType = s.dispatchReceiverType
	open := sema.Open
	spec.NewModality = &open
	spec.Delegated = &DelegatedWrapperData{Wrapped: original, ContainingClass: id, DelegateFieldIndex: f.Index}
	return spec
}

func anyOverrides(candidates []sema.CallableSymbol, base sema.CallableSymbol, is func(c, b sema.CallableSymbol) bool) (sema.CallableSymbol, bool) {
	for _, c := range candidates {
		if is(c, base) {
			return c, true
		}
	}
	return 0, false
}

// collectFunctionsFromSpecificField is collectFunctionsFromSpecificField.
func (s *DelegatedMemberScope) collectFunctionsFromSpecificField(f *DelegateField, name sema.Name, declared, result []sema.CallableSymbol, multiple map[sema.CallableSymbol]struct{}) []sema.CallableSymbol {
	scope := buildDelegateScope(s.ss, f)
	if scope == nil {
		return result
	}
	env := s.ss.Env
	checker := s.ss.OverrideChecker
	scope.ProcessFunctionsByName(name, func(original sema.CallableSymbol) {
		st := Status(original)
		// KT-6014: abstract members of Any redeclared in an interface still need delegation.
		if IsMethodOfAny(env, original) && st.Modality != sema.Abstract {
			return
		}
		if st.Modality == sema.Final || st.Visibility == sema.Private || shouldNotGenerateDelegatedMember(original) {
			return
		}
		if _, ok := anyOverrides(declared, original, checker.IsOverriddenFunction); ok {
			return
		}
		if existing, ok := anyOverrides(result, original, checker.IsOverriddenFunction); ok {
			// multipleDelegatesWithTheSameSignature = true.
			multiple[existing] = struct{}{}
			return
		}
		result = append(result, CreateCopyForFunction(env, original, s.spec(original, f)))
	})
	return result
}

// collectPropertiesFromSpecificField is collectPropertiesFromSpecificField.
func (s *DelegatedMemberScope) collectPropertiesFromSpecificField(f *DelegateField, name sema.Name, declared, result []sema.CallableSymbol, multiple map[sema.CallableSymbol]struct{}) []sema.CallableSymbol {
	scope := buildDelegateScope(s.ss, f)
	if scope == nil {
		return result
	}
	env := s.ss.Env
	checker := s.ss.OverrideChecker
	scope.ProcessPropertiesByName(name, func(original sema.CallableSymbol) {
		if original.Kind() != sema.CallableProperty {
			return
		}
		// Final modality and private visibility never require status resolution: the raw
		// status is enough (there is a potential status -> status dependency here).
		raw := rawStatus(env, original)
		if (raw.HasModality && raw.Modality == sema.Final) || (raw.HasVisibility && raw.Visibility == sema.Private) || shouldNotGenerateDelegatedMember(original) {
			return
		}
		for _, d := range declared {
			if d.Kind() == sema.CallableProperty && checker.IsOverriddenProperty(d, original) {
				return
			}
		}
		if existing, ok := anyOverrides(result, original, checker.IsOverriddenProperty); ok {
			multiple[existing] = struct{}{}
			return
		}
		result = append(result, CreateCopyForProperty(env, original, s.spec(original, f)))
	})
	return result
}

func (s *DelegatedMemberScope) delegated(name sema.Name, properties bool) []sema.CallableSymbol {
	m := &s.functions
	if properties {
		m = &s.properties
	}
	return m.getOrInsertWith(name, func() []sema.CallableSymbol {
		var declared, result []sema.CallableSymbol
		multiple := map[sema.CallableSymbol]struct{}{}
		if properties {
			s.declaredMemberScope.ProcessPropertiesByName(name, func(x sema.CallableSymbol) { declared = append(declared, x) })
		} else {
			s.declaredMemberScope.ProcessFunctionsByName(name, func(x sema.CallableSymbol) { declared = append(declared, x) })
		}
		for i := range s.delegateFields {
			if properties {
				result = s.collectPropertiesFromSpecificField(&s.delegateFields[i], name, declared, result, multiple)
			} else {
				result = s.collectFunctionsFromSpecificField(&s.delegateFields[i], name, declared, result, multiple)
			}
		}
		for x := range multiple {
			multipleDelegates.insertIfAbsent(x, struct{}{})
		}
		return result
	})
}

var multipleDelegates shardedMap[sema.CallableSymbol, struct{}]

// MultipleDelegatesWithTheSameSignature is multipleDelegatesWithTheSameSignature of a
// delegated member.
func MultipleDelegatesWithTheSameSignature(s sema.CallableSymbol) bool {
	_, ok := multipleDelegates.get(s)
	return ok
}

var (
	jvmDefaultId        = sema.ParseClassId("kotlin/jvm/JvmDefault")
	platformDependentId = sema.ParseClassId("kotlin/internal/PlatformDependent")
)

func hasAnnotation(s sema.CallableSymbol, id sema.ClassId) bool {
	as, _ := s.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == id {
			return true
		}
	}
	return false
}

// shouldNotGenerateDelegatedMember is FirJvmDelegatedMembersFilter.shouldNotGenerateDelegatedMember
// (KT-18324: no delegation to Java default methods).
func shouldNotGenerateDelegatedMember(fromSuperInterface sema.CallableSymbol) bool {
	original := UnwrapFakeOverrides(fromSuperInterface)
	d := original.Data()
	st, ok := d.Status.Get()
	notAbstract := !ok || st.Modality != sema.Abstract
	return (d.Origin.IsJava() && notAbstract) || hasAnnotation(original, jvmDefaultId) || (notAbstract && hasAnnotation(original, platformDependentId))
}

func (s *DelegatedMemberScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.declaredMemberScope.ProcessFunctionsByName(name, p)
	for _, x := range s.delegated(name, false) {
		p(x)
	}
}
func (s *DelegatedMemberScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.declaredMemberScope.ProcessPropertiesByName(name, p)
	for _, x := range s.delegated(name, true) {
		p(x)
	}
}
func (s *DelegatedMemberScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.declaredMemberScope.ProcessClassifiersByNameWithSubstitution(name, p)
}
func (s *DelegatedMemberScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.declaredMemberScope.ProcessDeclaredConstructors(p)
}
func (s *DelegatedMemberScope) CallableNames() NameSet   { return s.callableNames }
func (s *DelegatedMemberScope) ClassifierNames() NameSet { return s.classifierNames }
