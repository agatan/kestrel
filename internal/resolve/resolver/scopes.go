package resolver

// Port of scopes/mod.rs and scopes/importing.rs: the importing scopes of a file
// (createImportingScopes), package member scopes, nested classifier scopes (with the
// substitution for supertypes) and type parameter scopes, as the header phases and the type
// resolver see them.

import (
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// FileScopes are the importing scopes of a file, innermost first.
type FileScopes struct {
	Scopes []Scope
}

// ScopeClassifier is a classifier found in a scope: a class (Param 0) or a type parameter.
type ScopeClassifier struct {
	Class sema.ClassSymbol
	Param sema.TypeParamId
}

// ScopeSubstitution is the ConeSubstitutor a classifier scope attaches to its results: empty,
// or a chain of type parameter maps applied in order (ChainedSubstitutor).
type ScopeSubstitution struct {
	maps []*ts.ConeSubstitutorByMap
}

func (s ScopeSubstitution) IsEmpty() bool { return len(s.maps) == 0 }

func substitutionOf(m *ts.ConeSubstitutorByMap) ScopeSubstitution {
	return ScopeSubstitution{maps: []*ts.ConeSubstitutorByMap{m}}
}

// chainedAfter is first.chain(s): apply first, then s.
func (s ScopeSubstitution) chainedAfter(first *ts.ConeSubstitutorByMap) ScopeSubstitution {
	maps := make([]*ts.ConeSubstitutorByMap, 0, len(s.maps)+1)
	if first != nil {
		maps = append(maps, first)
	}
	return ScopeSubstitution{maps: append(maps, s.maps...)}
}

// ToScopeSubstitutor is the same substitutor in the form member scopes are keyed by.
func (s ScopeSubstitution) ToScopeSubstitutor() *memberscope.Substitutor {
	return memberscope.ChainOfMaps(s.maps)
}

// SubstituteOrNull is substituteOrNull.
func (s ScopeSubstitution) SubstituteOrNull(ctx ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	cur, changed := t, false
	for _, m := range s.maps {
		if n, ok := m.SubstituteOrNull(ctx, cur); ok {
			cur, changed = n, true
		}
	}
	return cur, changed
}

// ScopeKind tags a Scope.
type ScopeKind uint8

const (
	// ScopeExplicitSimpleImporting is FirExplicitSimpleImportingScope.
	ScopeExplicitSimpleImporting ScopeKind = iota
	// ScopeExplicitStarImporting is FirExplicitStarImportingScope.
	ScopeExplicitStarImporting
	// ScopeDefaultSimpleImporting is FirDefaultSimpleImportingScope (one priority).
	ScopeDefaultSimpleImporting
	// ScopeDefaultStarImporting is FirDefaultStarImportingScope(first = HIGH, second = LOW).
	ScopeDefaultStarImporting
	// ScopePackageMember is FirPackageMemberScope.
	ScopePackageMember
	// ScopeNestedClassifier is FirNestedClassifierScopeImpl of a class.
	ScopeNestedClassifier
	// ScopeNestedClassifierWithSubstitution is FirNestedClassifierScopeWithSubstitution for a
	// supertype.
	ScopeNestedClassifierWithSubstitution
	// ScopeTypeParameters is FirMemberTypeParameterScope.
	ScopeTypeParameters
	// ScopeLocalClassifiers are the classifiers of a FirLocalScope (local classes and type
	// aliases of a body), last declared first.
	ScopeLocalClassifiers
)

type localClassifier struct {
	name  sema.Name
	class sema.ClassSymbol
}

// Scope is one scope of a tower (the variants of Kind use the matching fields).
type Scope struct {
	Kind         ScopeKind
	Simple       *SimpleImportingScope
	Star, Low    *StarImportingScope
	Package      sema.FqName
	Excluded     []sema.Name
	Class        sema.ClassSymbol
	Substitution ScopeSubstitution
	Params       []sema.TypeParamId
	Locals       []localClassifier
}

// ProcessClassifiersByNameWithSubstitution is processClassifiersByNameWithSubstitution.
func (sc *Scope) ProcessClassifiersByNameWithSubstitution(r *Resolver, session sema.SessionId, name sema.Name, f func(ScopeClassifier, ScopeSubstitution)) {
	var empty ScopeSubstitution
	class := func(c sema.ClassSymbol) { f(ScopeClassifier{Class: c}, empty) }
	switch sc.Kind {
	case ScopeExplicitSimpleImporting, ScopeDefaultSimpleImporting:
		sc.Simple.processClassifiersByName(r, session, name, class)
	case ScopeExplicitStarImporting:
		sc.Star.processClassifiersByName(r, session, name, class)
	case ScopeDefaultStarImporting:
		found := false
		sc.Star.processClassifiersByName(r, session, name, func(c sema.ClassSymbol) {
			found = true
			class(c)
		})
		if !found {
			sc.Low.processClassifiersByName(r, session, name, class)
		}
	case ScopePackageMember:
		if name.String() == "" || containsName(sc.Excluded, name) {
			return
		}
		if c, ok := r.ClassLike(session, sema.TopLevelClassId(sc.Package, name)); ok {
			class(c)
		}
	case ScopeNestedClassifier:
		matched, ok := NestedClassifier(r, session, sc.Class, name)
		if !ok {
			return
		}
		params := sc.Class.Data().TypeParameters
		if len(params) == 0 {
			class(matched)
			return
		}
		sub := make([]ts.ParamSubstitution, len(params))
		for i, p := range params {
			sub[i] = ts.ParamSubstitution{Param: p, Type: sema.TypeParameterType(p, false)}
		}
		f(ScopeClassifier{Class: matched}, substitutionOf(ts.CreateSubstitutorByMap(sub, true)))
	case ScopeNestedClassifierWithSubstitution:
		matched, ok := NestedClassifier(r, session, sc.Class, name)
		if !ok {
			return
		}
		if r.IsInner(matched) {
			f(ScopeClassifier{Class: matched}, sc.Substitution)
		} else {
			class(matched)
		}
	case ScopeTypeParameters:
		for _, p := range sc.Params {
			if p.Name() == name {
				f(ScopeClassifier{Param: p}, empty)
			}
		}
	case ScopeLocalClassifiers:
		for _, l := range sc.Locals {
			if l.name != name {
				continue
			}
			params := l.class.Data().TypeParameters
			sub := make([]ts.ParamSubstitution, len(params))
			for i, p := range params {
				sub[i] = ts.ParamSubstitution{Param: p, Type: sema.TypeParameterType(p, false)}
			}
			if m := ts.CreateSubstitutorByMap(sub, true); m != nil {
				f(ScopeClassifier{Class: l.class}, substitutionOf(m))
			} else {
				class(l.class)
			}
			return
		}
	}
}

func containsName(ns []sema.Name, n sema.Name) bool {
	for _, x := range ns {
		if x == n {
			return true
		}
	}
	return false
}

// ProcessCallablesByName is processFunctionsByName + processPropertiesByName for the scopes
// that contain callables at header level (importing and package scopes). Members imported from
// objects come from their use-site member scope (ss; before the member scopes exist, from their
// declared members). f also gets the class a member of an object or a static was imported
// through (importedFromObjectOrStaticData.objectClassId).
func (sc *Scope) ProcessCallablesByName(r *Resolver, session sema.SessionId, ss *memberscope.ScopeSession, name sema.Name, f func(sema.CallableSymbol, sema.ClassSymbol)) {
	switch sc.Kind {
	case ScopeExplicitSimpleImporting, ScopeDefaultSimpleImporting:
		sc.Simple.processCallablesByName(r, session, ss, name, f)
	case ScopeExplicitStarImporting:
		sc.Star.processCallablesByName(r, session, ss, name, f)
	case ScopeDefaultStarImporting:
		found := false
		processDefaultStarCallables(r, session, sc.Star, name, func(c sema.CallableSymbol) {
			found = true
			f(c, 0)
		})
		if !found {
			processDefaultStarCallables(r, session, sc.Low, name, func(c sema.CallableSymbol) { f(c, 0) })
		}
	case ScopePackageMember:
		if containsName(sc.Excluded, name) {
			return
		}
		for _, c := range r.TopLevelCallables(nil, session, sc.Package, name) {
			f(c, 0)
		}
	}
}

// NestedClassifier is the nested class-like name declared in klass
// (FirNestedClassifierScopeImpl.classIndex), then the one a compiler plugin generated.
func NestedClassifier(r *Resolver, session sema.SessionId, klass sema.ClassSymbol, name sema.Name) (sema.ClassSymbol, bool) {
	members, ok := firjava.ClassMembers(klass)
	if !ok {
		return 0, false
	}
	if s, ok := members.ClassifierSymbols[name]; ok {
		return s, true
	}
	if id, ok := members.Classifiers[name]; ok {
		if s, _, ok := r.SourceClass(klass); ok {
			return s.Sources.ClassLike(id)
		}
		return r.ClassLike(session, id)
	}
	g, ok := klass.Data().Generated.Get()
	if !ok || g == nil {
		return 0, false
	}
	return g.Class(name)
}

// NestedClassifierScope is FirSession.nestedClassifierScope(klass) (false when the class has no
// nested classifiers).
func NestedClassifierScope(klass sema.ClassSymbol) (Scope, bool) {
	members, ok := firjava.ClassMembers(klass)
	if !ok {
		return Scope{}, false
	}
	generated := false
	if g, ok := klass.Data().Generated.Get(); ok && g != nil && len(g.Members.Classifiers) > 0 {
		generated = true
	}
	if len(members.Classifiers) == 0 && !generated {
		return Scope{}, false
	}
	return Scope{Kind: ScopeNestedClassifier, Class: klass}, true
}

// TypeParameterScope is FirMemberTypeParameterScope of a declaration's own type parameters
// (false when empty).
func TypeParameterScope(params []sema.TypeParamId) (Scope, bool) {
	if len(params) == 0 {
		return Scope{}, false
	}
	return Scope{Kind: ScopeTypeParameters, Params: params}, true
}

// substitutionForSupertype is createSubstitutionForSupertype(superType).
func substitutionForSupertype(r *Resolver, session sema.SessionId, superType sema.TypeId) *ts.ConeSubstitutorByMap {
	if superType.Kind() != sema.KClass {
		return nil
	}
	klass, ok := r.ClassLike(session, superType.ClassId())
	if !ok || klass.Data().Like.Tag != sema.LikeClass {
		return nil
	}
	args := superType.TypeArguments()
	params := klass.Data().TypeParameters
	n := min(len(params), len(args))
	mapping := make([]ts.ParamSubstitution, n)
	for i := range n {
		t := args[i].Type
		if args[i].Kind != sema.ProjInvariant {
			t = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "illegal projection usage"})
		}
		mapping[i] = ts.ParamSubstitution{Param: params[i], Type: t}
	}
	return ts.CreateSubstitutorByMap(mapping, false)
}

// isClassBasedType: a non-error type whose classifier is a regular class of kind CLASS.
func isClassBasedType(r *Resolver, session sema.SessionId, t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	s, ok := r.ClassLike(session, t.ClassId())
	if !ok {
		return false
	}
	l := s.Data().Like
	return l.Tag == sema.LikeAnonymousObject || (l.Tag == sema.LikeClass && l.Class == sema.KindClass)
}

// SupertypeWithSubstitution is a supertype with the substitution from the looked-up class's
// point of view.
type SupertypeWithSubstitution struct {
	Type         sema.TypeId
	Substitution ScopeSubstitution
}

// LookupSuperClasses is lookupSuperTypes(klass, lookupInterfaces = false, deep = true,
// substituteTypes = true, supertypeSupplier): superclasses (deep), each with the substitution
// from klass's point of view. supertypesOf is SupertypeSupplier.forClass (already partially
// expanded).
func LookupSuperClasses(r *Resolver, session sema.SessionId, klass sema.ClassSymbol, supertypesOf func(sema.ClassSymbol) []sema.TypeId) []SupertypeWithSubstitution {
	var result []SupertypeWithSubstitution
	visited := map[sema.ClassSymbol]bool{}
	type item struct {
		c   sema.ClassSymbol
		sub ScopeSubstitution
	}
	stack := []item{{c: klass}}
	ctx := r.TypeContext(session)
	for len(stack) > 0 {
		it := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if visited[it.c] {
			continue
		}
		visited[it.c] = true
		if it.c.Data().Like.Tag == sema.LikeTypeAlias {
			continue
		}
		var superClassTypes []sema.TypeId
		for _, t := range supertypesOf(it.c) {
			if isClassBasedType(r, session, t) {
				superClassTypes = append(superClassTypes, t)
			}
		}
		for _, t := range superClassTypes {
			st, _ := it.sub.SubstituteOrNull(ctx, t)
			result = append(result, SupertypeWithSubstitution{st, it.sub})
		}
		for _, t := range superClassTypes {
			if t.IsError() {
				continue
			}
			sym, ok := r.ClassLike(session, t.ClassId())
			if !ok {
				continue
			}
			stack = append(stack, item{sym, it.sub.chainedAfter(substitutionForSupertype(r, session, t))})
		}
	}
	return result
}

// SubstitutionOfSupertype is createSubstitutionForSupertype(superType, session) as a scope
// substitution (empty for a supertype without arguments).
func SubstitutionOfSupertype(r *Resolver, session sema.SessionId, superType sema.TypeId) ScopeSubstitution {
	return ScopeSubstitution{}.chainedAfter(substitutionForSupertype(r, session, superType))
}

// SupertypeNestedClassifierScope is superType.lookupTag.getNestedClassifierScope(...)
// ?.wrapNestedClassifierScopeWithSubstitutionForSuperType(superType).
func SupertypeNestedClassifierScope(r *Resolver, session sema.SessionId, superType sema.TypeId) (Scope, bool) {
	if superType.Kind() != sema.KClass {
		return Scope{}, false
	}
	klass, ok := r.ClassLike(session, superType.ClassId())
	if !ok || klass.Data().Like.Tag != sema.LikeClass {
		return Scope{}, false
	}
	if _, ok := firjava.ClassMembers(klass); !ok {
		return Scope{}, false
	}
	return Scope{Kind: ScopeNestedClassifierWithSubstitution, Class: klass, Substitution: SubstitutionOfSupertype(r, session, superType)}, true
}

// ----------------------------------------------------------------------------- importing

// DefaultStarImportsHigh is DefaultImportsProvider.defaultImports (star part, HIGH priority)
// plus kotlin.jvm.* of FirJvmDefaultImportsProvider.platformSpecificDefaultImports.
var DefaultStarImportsHigh = [...]string{"kotlin", "kotlin.annotation", "kotlin.collections", "kotlin.ranges", "kotlin.sequences", "kotlin.text", "kotlin.io",
	"kotlin.comparisons", "kotlin.jvm"}

// DefaultStarImportsLow is FirJvmDefaultImportsProvider.defaultLowPriorityImports.
var DefaultStarImportsLow = [...]string{"java.lang"}

// DefaultSimpleImports is FirJvmDefaultImportsProvider.platformSpecificDefaultImports, explicit
// part: every top-level classifier of StandardClassIds.builtInsPackagesWithDefaultNamedImport
// in the compiler's bundled built-ins, as read from the .kotlin_builtins files of
// kotlin-stdlib 2.4.
var DefaultSimpleImports = [...]struct {
	Package string
	Names   []string
}{
	{"kotlin", []string{"Annotation", "Any", "Array", "Boolean", "BooleanArray", "Byte", "ByteArray", "Char", "CharArray", "CharSequence", "Cloneable",
		"Comparable", "ContextFunctionTypeParams", "Deprecated", "DeprecatedSinceKotlin", "DeprecationLevel", "Double", "DoubleArray",
		"DslMarker", "Enum", "EqualityBound", "ExperimentalStdlibApi", "ExperimentalSubclassOptIn", "ExtensionFunctionType", "Float",
		"FloatArray", "Function", "IgnorableReturnValue", "Int", "IntArray", "Long", "LongArray", "MustUseReturnValues", "Nothing",
		"Number", "OptIn", "ParameterName", "PublishedApi", "ReplaceWith", "RequiresOptIn", "Short", "ShortArray", "SinceKotlin",
		"String", "SubclassOptInRequired", "Suppress", "Throwable", "Unit", "UnsafeVariance", "WasExperimental"}},
	{"kotlin.collections", []string{"BooleanIterator", "ByteIterator", "CharIterator", "Collection", "DoubleIterator", "FloatIterator", "IntIterator", "Iterable",
		"Iterator", "List", "ListIterator", "LongIterator", "Map", "MutableCollection", "MutableIterable", "MutableIterator",
		"MutableList", "MutableListIterator", "MutableMap", "MutableSet", "Set", "ShortIterator"}},
	{"kotlin.ranges", []string{"CharProgression", "CharProgressionIterator", "CharRange", "ClosedRange", "IntProgression", "IntProgressionIterator", "IntRange",
		"LongProgression", "LongProgressionIterator", "LongRange", "OpenEndRange"}},
	{"kotlin.annotation", []string{"AnnotationRetention", "AnnotationTarget", "MustBeDocumented", "Repeatable", "Retention", "Target"}},
}

// SimpleImportingScope is FirAbstractSimpleImportingScope (explicit or default simple imports).
type SimpleImportingScope struct {
	// SimpleImports are simpleImports: alias or imported name -> imports.
	SimpleImports map[sema.Name][]ResolvedImport
}

// StarImportingScope is FirAbstractStarImportingScope (explicit or one level of default star
// imports).
type StarImportingScope struct {
	StarImports         []ResolvedImport
	ExcludedImportNames map[sema.FqName]bool
}

func (s *StarImportingScope) isExcluded(i *ResolvedImport, name sema.Name) bool {
	return len(s.ExcludedImportNames) > 0 && s.ExcludedImportNames[i.ImportedFqName.Child(name)]
}

// DefaultImportingScopes are the session-wide default importing scopes (cached in ScopeSession
// upstream).
type DefaultImportingScopes struct {
	StarHigh, StarLow     *StarImportingScope
	SimpleHigh, SimpleLow *SimpleImportingScope
	// simpleHighImports are the default simple imports (to rebuild with exclusions).
	simpleHighImports []ResolvedImport
}

func starImport(fq sema.FqName) ResolvedImport {
	return ResolvedImport{Source: sema.SourceNone, ImportedFqName: fq, IsAllUnder: true, PackageFqName: fq}
}

func defaultStar(names []string, excluded map[sema.FqName]bool) *StarImportingScope {
	s := &StarImportingScope{ExcludedImportNames: excluded}
	for _, n := range names {
		s.StarImports = append(s.StarImports, starImport(sema.ParseFqName(n)))
	}
	return s
}

func groupSimple(imports []ResolvedImport, keep func(*ResolvedImport) bool) *SimpleImportingScope {
	s := &SimpleImportingScope{SimpleImports: map[sema.Name][]ResolvedImport{}}
	for i := range imports {
		im := imports[i]
		if keep != nil && !keep(&im) {
			continue
		}
		name, ok := im.ImportedName()
		if !ok {
			continue
		}
		if im.Alias != 0 {
			name = im.Alias
		}
		s.SimpleImports[name] = append(s.SimpleImports[name], im)
	}
	return s
}

// DefaultImportingScopesOf are the default importing scopes of a session.
func DefaultImportingScopesOf(r *Resolver, session sema.SessionId) *DefaultImportingScopes {
	s := r.Session(session)
	if d, ok := s.defaultScopes.Get(); ok {
		return d
	}
	var simple []ResolvedImport
	for _, p := range DefaultSimpleImports {
		pkg := sema.ParseFqName(p.Package)
		for _, n := range p.Names {
			if i, ok := ResolveImport(r, session, sema.SourceNone, pkg.Child(sema.NewName(n)), false, 0); ok {
				simple = append(simple, i)
			}
		}
	}
	d := &DefaultImportingScopes{StarHigh: defaultStar(DefaultStarImportsHigh[:], nil), StarLow: defaultStar(DefaultStarImportsLow[:], nil),
		SimpleHigh: groupSimple(simple, nil), SimpleLow: &SimpleImportingScope{SimpleImports: map[sema.Name][]ResolvedImport{}}, simpleHighImports: simple}
	s.defaultScopes.Set(d)
	d, _ = s.defaultScopes.Get()
	return d
}

// FileScopesOf is createImportingScopes(file): scopes innermost first (the order
// FirTypeResolveTransformer iterates them).
func FileScopesOf(r *Resolver, session sema.SessionId, fileIdx uint32) *FileScopes {
	s := r.Session(session)
	slot := &s.fileScopes[fileIdx]
	if v, ok := slot.Get(); ok {
		return v
	}
	file := s.File(fileIdx)
	imports := FileImportsOf(r, session, fileIdx)
	excluded := map[sema.FqName]bool{}
	for _, i := range imports.Imports {
		if i.Alias != 0 {
			excluded[i.ImportedFqName] = true
		}
	}
	var excludedNamesInPackage []sema.Name
	for _, i := range imports.Imports {
		if i.Alias == 0 {
			continue
		}
		if p, ok := i.ImportedFqName.Parent(); ok && p == file.Package && !containsName(excludedNamesInPackage, i.ImportedFqName.ShortName()) {
			excludedNamesInPackage = append(excludedNamesInPackage, i.ImportedFqName.ShortName())
		}
	}
	defaults := DefaultImportingScopesOf(r, session)
	starHigh, starLow, simpleHigh, simpleLow := defaults.StarHigh, defaults.StarLow, defaults.SimpleHigh, defaults.SimpleLow
	if len(excluded) > 0 {
		starHigh = defaultStar(DefaultStarImportsHigh[:], excluded)
		starLow = defaultStar(DefaultStarImportsLow[:], excluded)
		simpleHigh = groupSimple(defaults.simpleHighImports, func(i *ResolvedImport) bool { return !excluded[i.ImportedFqName] })
	}
	explicitStar := &StarImportingScope{ExcludedImportNames: excluded}
	for _, i := range imports.Imports {
		if i.IsAllUnder {
			explicitStar.StarImports = append(explicitStar.StarImports, i)
		}
	}
	explicitSimple := groupSimple(imports.Imports, func(i *ResolvedImport) bool { return !i.IsAllUnder })
	scopes := &FileScopes{Scopes: []Scope{
		{Kind: ScopeExplicitSimpleImporting, Simple: explicitSimple},
		{Kind: ScopePackageMember, Package: file.Package, Excluded: excludedNamesInPackage},
		{Kind: ScopeDefaultSimpleImporting, Simple: simpleHigh},
		{Kind: ScopeDefaultSimpleImporting, Simple: simpleLow},
		{Kind: ScopeExplicitStarImporting, Star: explicitStar},
		{Kind: ScopeDefaultStarImporting, Star: starHigh, Low: starLow},
	}}
	slot.Set(scopes)
	scopes, _ = slot.Get()
	return scopes
}

// processClassifiersFromImports is processClassifiersFromImportsByName (name 0: the imported
// name of each import).
func processClassifiersFromImports(r *Resolver, session sema.SessionId, name sema.Name, imports []ResolvedImport, isExcluded func(*ResolvedImport, sema.Name) bool,
	f func(sema.ClassSymbol)) {
	for i := range imports {
		im := &imports[i]
		importedName := name
		if importedName == 0 {
			n, ok := im.ImportedName()
			if !ok {
				continue
			}
			importedName = n
		}
		if isExcluded != nil && isExcluded(im, importedName) {
			continue
		}
		var classId sema.ClassId
		if parent, ok := im.ResolvedParentClassId(); ok {
			classId = parent.Nested(importedName)
		} else {
			classId = sema.TopLevelClassId(im.PackageFqName, importedName)
		}
		if sym, ok := r.ClassLike(session, classId); ok {
			f(sym)
		}
	}
}

func (s *SimpleImportingScope) processClassifiersByName(r *Resolver, session sema.SessionId, name sema.Name, f func(sema.ClassSymbol)) {
	if imports, ok := s.SimpleImports[name]; ok {
		processClassifiersFromImports(r, session, 0, imports, nil, f)
	}
}

func (s *SimpleImportingScope) processCallablesByName(r *Resolver, session sema.SessionId, ss *memberscope.ScopeSession, name sema.Name, f func(sema.CallableSymbol, sema.ClassSymbol)) {
	if imports, ok := s.SimpleImports[name]; ok {
		processCallablesFromImports(r, session, ss, 0, imports, nil, f)
	}
}

func (s *StarImportingScope) processClassifiersByName(r *Resolver, session sema.SessionId, name sema.Name, f func(sema.ClassSymbol)) {
	if (!name.IsSpecial() && name.String() == "") || len(s.StarImports) == 0 {
		return
	}
	processClassifiersFromImports(r, session, name, s.StarImports, s.isExcluded, f)
}

func (s *StarImportingScope) processCallablesByName(r *Resolver, session sema.SessionId, ss *memberscope.ScopeSession, name sema.Name, f func(sema.CallableSymbol, sema.ClassSymbol)) {
	processCallablesFromImports(r, session, ss, name, s.StarImports, s.isExcluded, f)
}

func isStaticStatus(c sema.CallableSymbol) bool {
	st, ok := c.Data().Status.Get()
	return ok && st.Has(sema.StatusStatic)
}

// processCallablesFromImports is processCallablesFromImportsByName (functions and properties
// together). Members of an imported object come from its use-site member scope, statics of Java
// classes from their static scope, statics of other classes from their declared members.
// Instead of the imported copies of buildImportedVersion, f gets the class a member of an
// object or a static was imported through (enum entries get no copy).
func processCallablesFromImports(r *Resolver, session sema.SessionId, ss *memberscope.ScopeSession, name sema.Name, imports []ResolvedImport,
	isExcluded func(*ResolvedImport, sema.Name) bool, f func(sema.CallableSymbol, sema.ClassSymbol)) {
	for i := range imports {
		im := &imports[i]
		importedName := name
		if importedName == 0 {
			n, ok := im.ImportedName()
			if !ok {
				continue
			}
			importedName = n
		}
		if isExcluded != nil && isExcluded(im, importedName) {
			continue
		}
		if parent, ok := im.ResolvedParentClassId(); ok {
			if c, ok := r.ClassLike(session, parent); ok {
				if owner, ok := fullyExpandedClass(r, session, c); ok {
					k, isClass := r.ClassKind(owner)
					isObject := isClass && k == sema.KindObject
					imported := func(c sema.CallableSymbol) {
						var through sema.ClassSymbol
						if (isObject || isStaticStatus(c)) && c.Kind() != sema.CallableEnumEntry {
							through = owner
						}
						f(c, through)
					}
					if isObject && ss != nil {
						scope := ss.UnsubstitutedScope(owner)
						scope.ProcessFunctionsByName(importedName, imported)
						scope.ProcessPropertiesByName(importedName, imported)
						continue
					}
					if owner.Data().Origin.IsJava() && ss != nil {
						if scope := ss.StaticCallableMemberScope(owner); scope != nil {
							scope.ProcessFunctionsByName(importedName, imported)
							scope.ProcessPropertiesByName(importedName, imported)
							continue
						}
					}
					if members, ok := firjava.ClassMembers(owner); ok {
						for _, c := range members.StaticCallables[importedName] {
							imported(c)
						}
						for _, c := range members.Callables[importedName] {
							if isObject || isStaticStatus(c) || c.Kind() == sema.CallableEnumEntry {
								imported(c)
							}
						}
						continue
					}
				}
			}
		}
		if importedName.IsSpecial() || importedName.String() != "" {
			for _, c := range r.TopLevelCallables(nil, session, im.PackageFqName, importedName) {
				f(c, 0)
			}
		}
	}
}

// fullyExpandedClass is fullyExpandedClass(session): a class itself, the class a type alias
// expands to.
func fullyExpandedClass(r *Resolver, session sema.SessionId, c sema.ClassSymbol) (sema.ClassSymbol, bool) {
	if c.Data().Like.Tag != sema.LikeTypeAlias {
		return c, true
	}
	x, ok := r.AliasExpansion(c)
	if !ok {
		return 0, false
	}
	expanded := r.FullyExpandedType(session, x, r.AliasExpansion)
	if expanded.Kind() != sema.KClass {
		return 0, false
	}
	e, ok := r.ClassLike(session, expanded.ClassId())
	if !ok || e.Data().Like.Tag == sema.LikeTypeAlias {
		return 0, false
	}
	return e, true
}

// processDefaultStarCallables is FirSingleLevelDefaultStarImportingScope.processFunctionsByName
// / processPropertiesByName.
func processDefaultStarCallables(r *Resolver, session sema.SessionId, scope *StarImportingScope, name sema.Name, f func(sema.CallableSymbol)) {
	if !name.IsSpecial() && name.String() == "" {
		return
	}
	for i := range scope.StarImports {
		im := &scope.StarImports[i]
		if scope.isExcluded(im, name) {
			continue
		}
		for _, c := range r.TopLevelCallables(nil, session, im.PackageFqName, name) {
			f(c)
		}
	}
}

// LocalClassifier is a classifier of a FirLocalScope (body resolution builds the classifier
// scopes of its tower positions).
type LocalClassifier struct {
	Name  sema.Name
	Class sema.ClassSymbol
}

// LocalClassifiersScope is a ScopeLocalClassifiers scope over classes (last declared first).
func LocalClassifiersScope(classes []LocalClassifier) Scope {
	locals := make([]localClassifier, len(classes))
	for i, c := range classes {
		locals[i] = localClassifier{c.Name, c.Class}
	}
	return Scope{Kind: ScopeLocalClassifiers, Locals: locals}
}

// LocalClassifierClasses are the classes of a ScopeLocalClassifiers scope, in scope order.
func LocalClassifierClasses(s *Scope) []sema.ClassSymbol {
	out := make([]sema.ClassSymbol, len(s.Locals))
	for i, l := range s.Locals {
		out[i] = l.class
	}
	return out
}

// MayHaveVariableOrClassifier is false only when the scope has no property, field or classifier
// named name (Wave 2 W2c: the invoke receiver of a call of name can come only from such a
// declaration). It is conservative: the scopes not indexed here answer true.
func (sc *Scope) MayHaveVariableOrClassifier(r *Resolver, session sema.SessionId, name sema.Name) bool {
	switch sc.Kind {
	case ScopeExplicitSimpleImporting, ScopeDefaultSimpleImporting:
		_, ok := sc.Simple.SimpleImports[name]
		return ok
	case ScopeExplicitStarImporting:
		return starMayHaveVariableOrClassifier(r, session, sc.Star, name)
	case ScopeDefaultStarImporting:
		return starMayHaveVariableOrClassifier(r, session, sc.Star, name) || starMayHaveVariableOrClassifier(r, session, sc.Low, name)
	case ScopePackageMember:
		return !containsName(sc.Excluded, name) && packageMayHaveVariableOrClassifier(r, session, sc.Package, name)
	}
	return true
}

func starMayHaveVariableOrClassifier(r *Resolver, session sema.SessionId, s *StarImportingScope, name sema.Name) bool {
	if s == nil {
		return false
	}
	for i := range s.StarImports {
		im := &s.StarImports[i]
		if im.RelativeParentClassName != 0 {
			return true // the members of a class or object: not indexed here
		}
		if s.isExcluded(im, name) {
			continue
		}
		if packageMayHaveVariableOrClassifier(r, session, im.PackageFqName, name) {
			return true
		}
	}
	return false
}

// packageMayHaveVariableOrClassifier: the package has a top-level callable named name that is
// not a function, or a class named name.
func packageMayHaveVariableOrClassifier(r *Resolver, session sema.SessionId, pkg sema.FqName, name sema.Name) bool {
	for _, c := range r.TopLevelCallables(nil, session, pkg, name) {
		if c.Kind() != sema.CallableFunction {
			return true
		}
	}
	_, ok := r.ClassLike(session, sema.TopLevelClassId(pkg, name))
	return ok
}
