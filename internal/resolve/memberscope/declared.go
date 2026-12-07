package memberscope

// Port of FirClassDeclaredMemberScope, FirNestedClassifierScope, FirStaticScope,
// FirOnlyCallablesScope and FirDeclaredMemberScopeProvider via scopes/member/declared.rs. The
// declared members of a class are ClassData.Members (filled when the class symbol is created;
// built on demand for Java classes). Members compiler plugins generate into a source class
// (ClassData.Generated) are processed after the declared ones.

import (
	"fmt"
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func classMembers(c sema.ClassSymbol) *sema.ClassMembers {
	m, ok := c.Data().Members.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: members of %v are not indexed", c.ClassId()))
	}
	return m
}

// ClassDeclaredMemberScope is FirClassDeclaredMemberScopeImpl: static and non-static members
// and nested classifiers (KT-62023).
type ClassDeclaredMemberScope struct {
	baseScope
	Class            sema.ClassSymbol
	members          *sema.ClassMembers
	generated        *sema.ClassMembers
	nested           *NestedClassifierScope
	callableNames    NameSet
	hasStaticMembers bool
}

func newClassDeclaredMemberScope(env Env, nested *NestedClassifierScope, c sema.ClassSymbol) *ClassDeclaredMemberScope {
	s := &ClassDeclaredMemberScope{Class: c, members: classMembers(c), nested: nested, callableNames: NameSet{}}
	if g, ok := c.Data().Generated.Get(); ok && g != nil {
		s.generated = &g.Members
	}
	for _, m := range []*sema.ClassMembers{s.members, s.generated} {
		if m == nil {
			continue
		}
		for n := range m.Callables {
			s.callableNames[n] = struct{}{}
		}
		if len(m.Constructors) > 0 {
			s.callableNames[sema.KnownInit] = struct{}{}
		}
		for _, l := range m.Callables {
			for _, x := range l {
				if isStaticRaw(env, x) {
					s.hasStaticMembers = true
				}
			}
		}
		for _, x := range m.Constructors {
			if isStaticRaw(env, x) {
				s.hasStaticMembers = true
			}
		}
	}
	return s
}

func (s *ClassDeclaredMemberScope) callables(name sema.Name, f func(sema.CallableSymbol)) {
	for _, x := range s.members.Callables[name] {
		f(x)
	}
	if s.generated != nil {
		for _, x := range s.generated.Callables[name] {
			f(x)
		}
	}
}

func (s *ClassDeclaredMemberScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	if name == sema.KnownInit {
		return
	}
	s.callables(name, func(x sema.CallableSymbol) {
		if isFunction(x) {
			p(x)
		}
	})
}

func (s *ClassDeclaredMemberScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.callables(name, func(x sema.CallableSymbol) {
		if isVariable(x) {
			p(x)
		}
	})
}

func (s *ClassDeclaredMemberScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	for _, x := range s.members.Constructors {
		p(x)
	}
	if s.generated != nil {
		for _, x := range s.generated.Constructors {
			p(x)
		}
	}
}

func (s *ClassDeclaredMemberScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	if s.nested != nil {
		s.nested.ProcessClassifiersByNameWithSubstitution(name, p)
	}
}

func (s *ClassDeclaredMemberScope) CallableNames() NameSet { return s.callableNames }
func (s *ClassDeclaredMemberScope) ClassifierNames() NameSet {
	if s.nested != nil {
		return s.nested.names
	}
	return emptyNames
}
func (s *ClassDeclaredMemberScope) HasDefinitelyNoStaticMembers() bool { return !s.hasStaticMembers }

type namedClassifier struct {
	name sema.Name
	sym  sema.ClassSymbol
}

// NestedClassifierScope is FirNestedClassifierScopeImpl: nested classes and type aliases, with
// the substitution of the outer class's type parameters by themselves.
type NestedClassifierScope struct {
	baseScope
	Class       sema.ClassSymbol
	classifiers []namedClassifier
	names       NameSet
	substitutor *Substitutor
}

func newNestedClassifierScope(env Env, c sema.ClassSymbol) *NestedClassifierScope {
	m := classMembers(c)
	var cs []namedClassifier
	// Loaded in name order: loading allocates the symbols of binary classes, whose order must
	// not depend on map iteration.
	declaredNames := make([]sema.Name, 0, len(m.Classifiers))
	for name := range m.Classifiers {
		declaredNames = append(declaredNames, name)
	}
	slices.SortFunc(declaredNames, func(a, b sema.Name) int { return strings.Compare(a.String(), b.String()) })
	for _, name := range declaredNames {
		id := m.Classifiers[name]
		s, ok := m.ClassifierSymbols[name]
		if !ok {
			s, ok = env.ClassSymbol(id)
		}
		if !ok {
			panic(fmt.Sprintf("memberscope: nested classifier %v of %v has no symbol", id, c.ClassId()))
		}
		cs = append(cs, namedClassifier{name, s})
	}
	// FirGeneratedClassNestedClassifierScope after the declared classifiers.
	if g, ok := c.Data().Generated.Get(); ok && g != nil {
		for _, x := range g.Classes {
			n := x.ClassId().ShortName()
			if _, declared := m.Classifiers[n]; !declared {
				cs = append(cs, namedClassifier{n, x})
			}
		}
	}
	if len(cs) == 0 {
		return nil
	}
	slices.SortFunc(cs, func(a, b namedClassifier) int { return strings.Compare(a.name.String(), b.name.String()) })
	names := NameSet{}
	for _, x := range cs {
		names[x.name] = struct{}{}
	}
	subst := EmptySubstitutor
	if tps := c.Data().TypeParameters; len(tps) > 0 {
		m := make([]ts.ParamSubstitution, len(tps))
		for i, p := range tps {
			m[i] = ts.ParamSubstitution{Param: p, Type: sema.TypeParameterType(p, false)}
		}
		subst = SubstitutorByMap(m, true)
	}
	return &NestedClassifierScope{Class: c, classifiers: cs, names: names, substitutor: subst}
}

func (s *NestedClassifierScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	for _, x := range s.classifiers {
		if x.name == name {
			p(ClassifierSymbol{Class: x.sym}, s.substitutor)
			return
		}
	}
}
func (s *NestedClassifierScope) CallableNames() NameSet   { return emptyNames }
func (s *NestedClassifierScope) ClassifierNames() NameSet { return s.names }

// StaticScope is FirNameAwareOnlyCallablesScope(FirStaticScope(declaredMemberScope)): static
// callables of a class, no classifiers.
type StaticScope struct {
	baseScope
	env      Env
	declared *ClassDeclaredMemberScope
}

func (s *StaticScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.declared.ProcessFunctionsByName(name, func(x sema.CallableSymbol) {
		if isStaticRaw(s.env, x) {
			p(x)
		}
	})
}
func (s *StaticScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.declared.ProcessPropertiesByName(name, func(x sema.CallableSymbol) {
		if isStaticRaw(s.env, x) {
			p(x)
		}
	})
}
func (s *StaticScope) CallableNames() NameSet   { return s.declared.CallableNames() }
func (s *StaticScope) ClassifierNames() NameSet { return emptyNames }

// NestedClassifierScope is session.nestedClassifierScope(klass) (nil without nested
// classifiers).
func (ss *ScopeSession) NestedClassifierScope(c sema.ClassSymbol) *NestedClassifierScope {
	return ss.nested.getOrInsertWith(c, func() *NestedClassifierScope {
		// Declarations of Java classes are built on demand (FirLazyJavaDeclarationList).
		firjava.EnsureMembers(c)
		return newNestedClassifierScope(ss.Env, c)
	})
}

// DeclaredMemberScope is session.declaredMemberScope(klass).
func (ss *ScopeSession) DeclaredMemberScope(c sema.ClassSymbol) *ClassDeclaredMemberScope {
	return ss.declared.getOrInsertWith(c, func() *ClassDeclaredMemberScope {
		return newClassDeclaredMemberScope(ss.Env, ss.NestedClassifierScope(c), c)
	})
}

// StaticCallableMemberScope is FirKotlinScopeProvider.getStaticCallableMemberScope (nil: none).
func (ss *ScopeSession) StaticCallableMemberScope(c sema.ClassSymbol) NamesAwareScope {
	// FirJavaClass.scopeProvider is JavaScopeProvider.
	if c.Data().Origin.IsJava() {
		return ss.JavaStaticCallableMemberScope(c)
	}
	return ss.statics.getOrInsertWith(c, func() NamesAwareScope {
		d := ss.DeclaredMemberScope(c)
		if d.HasDefinitelyNoStaticMembers() {
			return nil
		}
		return &StaticScope{env: ss.Env, declared: d}
	})
}
