package memberscope

// Port of AbstractFirUseSiteMemberScope and FirClassUseSiteMemberScope via
// scopes/member/use_site.rs. JavaClassUseSiteMemberScope overrides several hooks of the
// abstract scope and lives in javascopes.go.

import (
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

type results = []*ResultOfIntersection

type declaredOverridden struct {
	symbol  sema.CallableSymbol
	results results
}

// membersEntry are the per-name members of the scope (functions[name]/properties[name]) with
// the direct overridden results of the declared ones (directOverriddenFunctions/Properties).
type membersEntry struct {
	members          []sema.CallableSymbol
	directOverridden []declaredOverridden
}

// propertiesFromSupertypes is propertiesFromSupertypes[name] + fieldsFromSupertypes[name].
type propertiesFromSupertypes struct {
	properties results
	fields     []sema.CallableSymbol
}

// ClassUseSiteMemberScope is FirClassUseSiteMemberScope.
type ClassUseSiteMemberScope struct {
	baseScope
	Class                   sema.ClassSymbol
	ss                      *ScopeSession
	overrideChecker         OverrideChecker
	superTypeScopes         []TypeScope
	declaredMemberScope     NamesAwareScope
	supertypeScopeContext   *TypeIntersectionScopeContext
	callableNames           NameSet
	classifierNames         NameSet
	functions               smallMap[sema.Name, *membersEntry]
	properties              smallMap[sema.Name, *membersEntry]
	functionsFromSupertypes smallMap[sema.Name, results]
	propsFromSupertypes     smallMap[sema.Name, *propertiesFromSupertypes]
	// declaredMask has the bit of every name of the declared scope (bit name % 64); a clear bit
	// proves the class declares no member of that name. All bits are set when the declared scope
	// is wrapped (synthesized or delegated members are not in its names).
	declaredMask uint64
	// delegatedLists are, per name and kind answered by delegation to the single supertype
	// scope, the members passed through (the supertype scope's, constructors left out,
	// properties before fields): one slice where FIR fills functionsFromSupertypes /
	// propertiesFromSupertypes with a result per member. Their presence is what
	// processDirectOverridden reads (FIR's caches are filled by processing too).
	delegatedLists smallMap[delegatedKey, delegatedList]
}

type delegatedKey struct {
	name sema.Name
	kind OverriddenKind
}

// delegatedList: members, of which the first properties are the properties (the rest fields)
// for the property kind.
type delegatedList struct {
	members    []sema.CallableSymbol
	properties int
}

func nameBit(name sema.Name) uint64 { return 1 << (uint32(name) % 64) }

// plainDeclared is the declared scope when it is the class's own declared member scope, whose
// callable names are exactly the names it has members of (nil: a wrapping scope, with
// synthesized or delegated members its names may not list).
func plainDeclared(declared NamesAwareScope) *ClassDeclaredMemberScope {
	d, _ := declared.(*ClassDeclaredMemberScope)
	return d
}

func declaredNameMask(declared NamesAwareScope) uint64 {
	d := plainDeclared(declared)
	if d == nil {
		return ^uint64(0)
	}
	var mask uint64
	for n := range d.CallableNames() {
		mask |= nameBit(n)
	}
	return mask
}

// delegates reports whether the members of name and kind are exactly those of the single
// supertype scope: one supertype scope and no declared member of that kind and name. Then the
// class's results for the name are the supertype scope's members (constructors left out) in its
// order, as FirTypeIntersectionScopeContext builds them for one scope without an intersection.
func (s *ClassUseSiteMemberScope) delegates(name sema.Name, kind OverriddenKind) bool {
	if len(s.superTypeScopes) != 1 {
		return false
	}
	if s.declaredMask&nameBit(name) == 0 {
		return true
	}
	if d := plainDeclared(s.declaredMemberScope); d != nil {
		_, declared := d.CallableNames()[name]
		return !declared
	}
	v := getVisitor()
	defer putVisitor(v)
	if kind == OverriddenFunction {
		s.declaredMemberScope.ProcessFunctionsByName(name, v.hitFn)
	} else {
		s.declaredMemberScope.ProcessPropertiesByName(name, v.hitFn)
	}
	return !v.found
}

// delegatedList is the list of members of a delegated name and kind, collected once.
func (s *ClassUseSiteMemberScope) delegatedList(name sema.Name, kind OverriddenKind) delegatedList {
	return s.delegatedLists.getOrInsertWith(delegatedKey{name, kind}, func() delegatedList {
		v := getVisitor()
		defer putVisitor(v)
		var out delegatedList
		v.list = &out.members
		if kind == OverriddenFunction {
			s.superTypeScopes[0].ProcessFunctionsByName(name, v.functionFn)
			out.properties = len(out.members)
			return out
		}
		s.superTypeScopes[0].ProcessPropertiesByName(name, v.propertyFn)
		out.properties = len(out.members)
		out.members = append(out.members, v.fields...)
		return out
	})
}

// visitor holds the state of a delegated lookup, with its callbacks bound once (a closure per
// lookup would allocate).
type visitor struct {
	list   *[]sema.CallableSymbol
	fields []sema.CallableSymbol
	found  bool

	functionFn, propertyFn, hitFn func(sema.CallableSymbol)
}

var visitors = sync.Pool{New: func() any {
	v := &visitor{}
	v.functionFn, v.propertyFn, v.hitFn = v.function, v.property, v.hit
	return v
}}

func getVisitor() *visitor { return visitors.Get().(*visitor) }

func putVisitor(v *visitor) {
	clear(v.fields)
	v.list, v.fields, v.found = nil, v.fields[:0], false
	visitors.Put(v)
}

func (v *visitor) function(m sema.CallableSymbol) {
	if m.Kind() != sema.CallableConstructor {
		*v.list = append(*v.list, m)
	}
}

func (v *visitor) property(m sema.CallableSymbol) {
	switch m.Kind() {
	case sema.CallableProperty, sema.CallableSyntheticProperty:
		*v.list = append(*v.list, m)
	case sema.CallableField:
		v.fields = append(v.fields, m)
	}
}

func (v *visitor) hit(sema.CallableSymbol) { v.found = true }

// delegatedFunctions passes the functions of name of the single supertype scope to p.
func (s *ClassUseSiteMemberScope) delegatedFunctions(name sema.Name, p func(sema.CallableSymbol)) {
	for _, m := range s.delegatedList(name, OverriddenFunction).members {
		p(m)
	}
}

// delegatedProperties passes the properties of name of the single supertype scope to p, then
// its fields (collectProperties: only properties take part in intersections; fields come
// after them).
func (s *ClassUseSiteMemberScope) delegatedProperties(name sema.Name, p func(sema.CallableSymbol)) {
	for _, m := range s.delegatedList(name, OverriddenProperty).members {
		p(m)
	}
}

// delegatedDirectOverridden is processDirectOverridden for a name answered by delegation:
// the result for symbol is the member itself in the supertype scope (one hop), when the
// supertype scope has it among the members of that kind (properties, not fields), and nothing
// otherwise.
func (s *ClassUseSiteMemberScope) delegatedDirectOverridden(list delegatedList, symbol sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	if slices.Contains(list.members[:list.properties], symbol) && p(symbol, s.superTypeScopes[0]).stop() {
		return Stop
	}
	return None
}

func unionNames(first NameSet, rest []TypeScope, get func(NamesAwareScope) NameSet) NameSet {
	out := make(NameSet, len(first))
	for n := range first {
		out[n] = struct{}{}
	}
	for _, s := range rest {
		for n := range get(s) {
			out[n] = struct{}{}
		}
	}
	return out
}

func NewClassUseSiteMemberScope(ss *ScopeSession, class sema.ClassSymbol, superTypeScopes []TypeScope, declared NamesAwareScope) *ClassUseSiteMemberScope {
	// The checker matching supertype intersections: platform rules first
	// (FirIntersectionScopeOverrideChecker), as session.firOverrideChecker is standard.
	return &ClassUseSiteMemberScope{
		Class: class, ss: ss, overrideChecker: ss.OverrideChecker, superTypeScopes: superTypeScopes, declaredMemberScope: declared,
		supertypeScopeContext: NewTypeIntersectionScopeContext(ss, ss.IntersectionOverrideChecker, superTypeScopes, DefaultType(class), true),
		callableNames:         unionNames(declared.CallableNames(), superTypeScopes, NamesAwareScope.CallableNames),
		classifierNames:       unionNames(declared.ClassifierNames(), superTypeScopes, NamesAwareScope.ClassifierNames),
		declaredMask:          declaredNameMask(declared),
	}
}

func (s *ClassUseSiteMemberScope) SuperTypeScopes() []TypeScope { return s.superTypeScopes }

// functionsFromSupertypesByName is getFunctionsFromSupertypesByName.
func (s *ClassUseSiteMemberScope) functionsFromSupertypesByName(name sema.Name) results {
	return s.functionsFromSupertypes.getOrInsertWith(name, func() results {
		return s.supertypeScopeContext.collectIntersectionResultsForCallables(name, OverriddenFunction)
	})
}

// propertiesAndFieldsFromSupertypesByName is getPropertiesAndFieldsFromSupertypesByName.
func (s *ClassUseSiteMemberScope) propertiesAndFieldsFromSupertypesByName(name sema.Name) *propertiesFromSupertypes {
	return s.propsFromSupertypes.getOrInsertWith(name, func() *propertiesFromSupertypes {
		var fields []sema.CallableSymbol
		grouped := s.supertypeScopeContext.collectMembersGroupedByScope(name, OverriddenProperty)
		// Only properties take part in intersections; fields are collected aside.
		kept := grouped[:0]
		for _, g := range grouped {
			ms := g.members[:0:0]
			for _, m := range g.members {
				switch m.Kind() {
				// is FirPropertySymbol (synthetic overrides from Java supertypes included).
				case sema.CallableProperty, sema.CallableSyntheticProperty:
					ms = append(ms, m)
				case sema.CallableField:
					fields = append(fields, m)
				}
			}
			if len(ms) > 0 {
				kept = append(kept, scopeMembers{g.scope, ms})
			}
		}
		return &propertiesFromSupertypes{properties: s.supertypeScopeContext.convertGroupedCallablesToIntersectionResults(kept), fields: fields}
	})
}

// overridden is FirCallableSymbol.getOverridden(overrideCandidates) (receiver: a supertype
// member).
func (s *ClassUseSiteMemberScope) overridden(base sema.CallableSymbol, candidates []sema.CallableSymbol) bool {
	for _, c := range candidates {
		if similarFunctionsOrBothProperties(s.overrideChecker, c, base) {
			return true
		}
	}
	return false
}

func singletonGroups(ms []MemberWithBaseScope) []scopeMembers {
	out := make([]scopeMembers, len(ms))
	for i, m := range ms {
		out[i] = scopeMembers{m.BaseScope, []sema.CallableSymbol{m.Member}}
	}
	return out
}

// collectNonOverriddenDeclarations is collectNonOverriddenDeclarations.
func (s *ClassUseSiteMemberScope) collectNonOverriddenDeclarations(r *ResultOfIntersection, explicitlyDeclared []sema.CallableSymbol, dst []sema.CallableSymbol) []sema.CallableSymbol {
	if !r.IsIntersectionOverride() {
		// isInvisible() is always false for Kotlin classes (isVisibleInCurrentClass).
		if !s.overridden(r.rawChosen(), explicitlyDeclared) {
			dst = append(dst, r.rawChosen())
		}
		return dst
	}
	// Some of the intersected symbols can be overridden and some not.
	var visibleNotOverridden []MemberWithBaseScope
	overriddenOrInvisible := false
	for _, m := range r.OverriddenMembers() {
		if s.overridden(m.Member, explicitlyDeclared) {
			overriddenOrInvisible = true
		} else {
			visibleNotOverridden = append(visibleNotOverridden, m)
		}
	}
	switch {
	case !overriddenOrInvisible:
		// Case 1: no intersected symbol is overridden.
		dst = append(dst, r.ChosenSymbol())
	case len(visibleNotOverridden) > 0:
		// Case 2: some are; a new intersection of the non-overridden ones.
		for _, x := range s.supertypeScopeContext.convertGroupedCallablesToIntersectionResults(singletonGroups(visibleNotOverridden)) {
			dst = append(dst, x.ChosenSymbol())
		}
	}
	// Case 3: all are overridden.
	return dst
}

// collectDirectOverriddenForDeclared is collectDirectOverriddenForDeclared.
func (s *ClassUseSiteMemberScope) collectDirectOverriddenForDeclared(r *ResultOfIntersection, declared sema.CallableSymbol, out results,
	isOverridden func(declared, base sema.CallableSymbol) bool) results {
	if !r.IsIntersectionOverride() {
		if isOverridden(declared, r.rawChosen()) {
			out = append(out, r)
		}
		return out
	}
	var overridden []MemberWithBaseScope
	nonOverridden := false
	for _, m := range r.OverriddenMembers() {
		if isOverridden(declared, m.Member) {
			overridden = append(overridden, m)
		} else {
			nonOverridden = true
		}
	}
	if !nonOverridden {
		return append(out, r)
	}
	if len(overridden) > 0 {
		out = append(out, s.supertypeScopeContext.convertGroupedCallablesToIntersectionResults(singletonGroups(overridden))...)
	}
	return out
}

// collectFunctions: declared functions, then non-overridden ones from supertypes.
func (s *ClassUseSiteMemberScope) collectFunctions(name sema.Name) *membersEntry {
	e := &membersEntry{}
	env := s.ss.Env
	fromSupertypes := s.functionsFromSupertypesByName(name)
	// collectDeclaredFunctions.
	s.declaredMemberScope.ProcessFunctionsByName(name, func(symbol sema.CallableSymbol) {
		if isStaticRaw(env, symbol) {
			return
		}
		var out results
		for _, r := range fromSupertypes {
			out = s.collectDirectOverriddenForDeclared(r, symbol, out, s.overrideChecker.IsOverriddenFunction)
		}
		e.directOverridden = append(e.directOverridden, declaredOverridden{symbol, out})
		e.members = append(e.members, symbol)
	})
	explicitlyDeclared := e.members[:len(e.members):len(e.members)]
	for _, r := range fromSupertypes {
		e.members = s.collectNonOverriddenDeclarations(r, explicitlyDeclared, e.members)
	}
	return e
}

// collectProperties is collectProperties.
func (s *ClassUseSiteMemberScope) collectProperties(name sema.Name) *membersEntry {
	e := &membersEntry{}
	env := s.ss.Env
	fromSupertypes := s.propertiesAndFieldsFromSupertypesByName(name)
	s.declaredMemberScope.ProcessPropertiesByName(name, func(symbol sema.CallableSymbol) {
		if isStaticRaw(env, symbol) {
			return
		}
		if symbol.Kind() == sema.CallableProperty {
			var out results
			for _, r := range fromSupertypes.properties {
				out = s.collectDirectOverriddenForDeclared(r, symbol, out, s.overrideChecker.IsOverriddenProperty)
			}
			e.directOverridden = append(e.directOverridden, declaredOverridden{symbol, out})
		}
		e.members = append(e.members, symbol)
	})
	explicitlyDeclared := e.members[:len(e.members):len(e.members)]
	for _, r := range fromSupertypes.properties {
		e.members = s.collectNonOverriddenDeclarations(r, explicitlyDeclared, e.members)
	}
	e.members = append(e.members, fromSupertypes.fields...)
	return e
}

func (s *ClassUseSiteMemberScope) entry(name sema.Name, kind OverriddenKind) *membersEntry {
	if kind == OverriddenFunction {
		return s.functions.getOrInsertWith(name, func() *membersEntry { return s.collectFunctions(name) })
	}
	return s.properties.getOrInsertWith(name, func() *membersEntry { return s.collectProperties(name) })
}

// processDirectOverridden is processDirectOverriddenMembersWithBaseScopeImpl (requires prewarm).
func (s *ClassUseSiteMemberScope) processDirectOverridden(symbol sema.CallableSymbol, kind OverriddenKind, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	name := symbol.Name()
	var e *membersEntry
	var ok bool
	if kind == OverriddenFunction {
		e, ok = s.functions.get(name)
	} else {
		e, ok = s.properties.get(name)
	}
	var rs results
	found := false
	if ok {
		for _, d := range e.directOverridden {
			if d.symbol == symbol {
				rs, found = d.results, true
				break
			}
		}
	}
	if !found {
		if !ok {
			if list, delegated := s.delegatedLists.get(delegatedKey{name, kind}); delegated {
				return s.delegatedDirectOverridden(list, symbol, p)
			}
		}
		var from results
		var have bool
		if kind == OverriddenFunction {
			from, have = s.functionsFromSupertypes.get(name)
		} else if p, ok := s.propsFromSupertypes.get(name); ok {
			from, have = p.properties, true
		}
		if !have {
			return None
		}
		for _, r := range from {
			if r.ChosenSymbol() == symbol {
				rs = results{r}
				break
			}
		}
		if rs == nil {
			return None
		}
	}
	for _, r := range rs {
		for _, m := range r.OverriddenMembers() {
			if p(m.Member, m.BaseScope).stop() {
				return Stop
			}
		}
	}
	return None
}

func (s *ClassUseSiteMemberScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	// Important optimization: avoid creating cache keys for names that are definitely absent.
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	if s.delegates(name, OverriddenFunction) {
		s.delegatedFunctions(name, p)
		return
	}
	for _, m := range s.entry(name, OverriddenFunction).members {
		p(m)
	}
}

func (s *ClassUseSiteMemberScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	if s.delegates(name, OverriddenProperty) {
		s.delegatedProperties(name, p)
		return
	}
	for _, m := range s.entry(name, OverriddenProperty).members {
		p(m)
	}
}

// ProcessCallablesByNameOnce: names without declared members are only inherited; their
// members are the chosen symbols of the (cached) supertype results, and their cache entries
// would hold nothing else (no direct overridden of declared members), so they are not cached.
func (s *ClassUseSiteMemberScope) ProcessCallablesByNameOnce(name sema.Name, p func(sema.CallableSymbol)) {
	if _, ok := s.callableNames[name]; !ok {
		return
	}
	_, f := s.functions.get(name)
	_, pr := s.properties.get(name)
	cached := f || pr
	// Asked by processing, not by name sets: synthesized members (value/data class equals,
	// ...) are not in the declared scope's names.
	declared := false
	if !cached {
		hit := func(sema.CallableSymbol) { declared = true }
		s.declaredMemberScope.ProcessFunctionsByName(name, hit)
		if !declared {
			s.declaredMemberScope.ProcessPropertiesByName(name, hit)
		}
	}
	if cached || declared {
		s.ProcessFunctionsByName(name, p)
		s.ProcessPropertiesByName(name, p)
		return
	}
	// collectFunctions / collectProperties without declared members: every supertype result
	// is non-overridden (collectNonOverriddenDeclarations, case 1).
	if len(s.superTypeScopes) == 1 {
		s.delegatedFunctions(name, p)
		s.delegatedProperties(name, p)
		return
	}
	for _, r := range s.functionsFromSupertypesByName(name) {
		p(r.ChosenSymbol())
	}
	props := s.propertiesAndFieldsFromSupertypesByName(name)
	for _, r := range props.properties {
		p(r.ChosenSymbol())
	}
	for _, f := range props.fields {
		p(f)
	}
}

func (s *ClassUseSiteMemberScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	if _, ok := s.classifierNames[name]; !ok {
		return
	}
	shadowed := false
	s.declaredMemberScope.ProcessClassifiersByNameWithSubstitution(name, func(c ClassifierSymbol, sub *Substitutor) {
		shadowed = true
		p(c, sub)
	})
	if !shadowed {
		s.supertypeScopeContext.processClassifiersByNameWithSubstitution(name, p)
	}
}

func (s *ClassUseSiteMemberScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.declaredMemberScope.ProcessDeclaredConstructors(p)
}
func (s *ClassUseSiteMemberScope) CallableNames() NameSet   { return s.callableNames }
func (s *ClassUseSiteMemberScope) ClassifierNames() NameSet { return s.classifierNames }
func (s *ClassUseSiteMemberScope) ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenFunction, p)
}
func (s *ClassUseSiteMemberScope) ProcessDirectOverriddenPropertiesWithBaseScope(f sema.CallableSymbol, p func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return s.processDirectOverridden(f, OverriddenProperty, p)
}
func (s *ClassUseSiteMemberScope) Describe() string {
	return "Use site scope of " + FirClassIdString(s.Class.ClassId())
}
