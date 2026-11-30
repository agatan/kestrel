package body

// BodyResolveContext: port of BodyResolveContext.kt, FirRegularTowerDataContexts.kt and
// collectTowerDataElementsForClass of ImplicitReceiverUtils.kt of kotlinc 2.4.21 (Kotlin
// project, Apache License 2.0), via crates/ktrs_resolve/src/body/context.rs. The with*
// functions are methods of Transformer taking the continuation as a function; the tower data
// context is a persistent value, so "cleanup" restores the saved value.
//
// Not ported: scripts, REPL snippets, code fragments, companion blocks, the IDE context
// collector mode.

import (
	"fmt"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/resolve/towerdata"
	"github.com/agatan/ktrs/go/internal/sema"
)

// TowerDataMode is FirTowerDataMode.
type TowerDataMode uint8

const (
	ModeRegular TowerDataMode = iota
	ModeNestedClass
	ModeCompanionBlock
	ModeCompanionObject
	ModeConstructorHeader
	ModeEnumEntry
)

// RegularTowerDataContexts is FirRegularTowerDataContexts (a value).
type RegularTowerDataContexts struct {
	modes                                 [6]*towerdata.Context
	PrimaryConstructorPureParametersScope *towerdata.LocalScope
	PrimaryConstructorAllParametersScope  *towerdata.LocalScope
	ActiveMode                            TowerDataMode
}

func newRegularTowerDataContexts(regular towerdata.Context) RegularTowerDataContexts {
	return RegularTowerDataContexts{modes: [6]*towerdata.Context{&regular}}
}

// Current is currentContext (nil: none).
func (r *RegularTowerDataContexts) Current() *towerdata.Context { return r.modes[r.ActiveMode] }

func (r RegularTowerDataContexts) replaceCurrentlyActiveContext(c towerdata.Context) RegularTowerDataContexts {
	r.modes[r.ActiveMode] = &c
	return r
}

func (r RegularTowerDataContexts) replaceTowerDataMode(m TowerDataMode) RegularTowerDataContexts {
	r.ActiveMode = m
	return r
}

// ContainerKind tags a Container (an element of BodyResolveContext.containers).
type ContainerKind uint8

const (
	ContainerFile ContainerKind = iota
	// ContainerClass is a regular class or anonymous object (Class, Decl, IsAnonymousObject).
	ContainerClass
	ContainerTypeAlias
	// ContainerCallable (Callable, Decl, Callable kind) is a FirCallableDeclaration.
	ContainerCallable
	ContainerAnonymousInitializer
	// ContainerField is a FirField (supertype delegation fields).
	ContainerField
	ContainerDanglingModifierList
)

// CallableContainerKind is the kind of a callable container.
type CallableContainerKind uint8

const (
	CcFunction CallableContainerKind = iota
	CcConstructor
	CcPropertyAccessor
	CcAnonymousFunction
	CcProperty
	CcField
	CcEnumEntry
	CcValueParameter
	CcBackingField
)

type Container struct {
	Kind              ContainerKind
	Class             sema.ClassSymbol
	Callable          sema.CallableSymbol
	CallableKind      CallableContainerKind
	Decl              dfa.DeclKey
	IsAnonymousObject bool
}

// isTypeParameterOwnerForTypeResolution is it is FirTypeParameterRefsOwner && it !is
// FirAnonymousFunction.
func (c Container) isTypeParameterOwnerForTypeResolution() bool {
	switch c.Kind {
	case ContainerClass, ContainerTypeAlias:
		return true
	case ContainerCallable:
		switch c.CallableKind {
		case CcFunction, CcConstructor, CcPropertyAccessor, CcProperty:
			return true
		}
	}
	return false
}

// Context is BodyResolveContext (the state; the with* functions are on Transformer).
type Context struct {
	FileImportsScope []*resolver.Scope
	Regular          RegularTowerDataContexts
	// AnonymousFunctionContexts are the specialTowerDataContexts of anonymous functions (saved
	// when a lambda is postponed).
	AnonymousFunctionContexts map[dfa.DeclKey]towerdata.Context
	// CallableReferenceContexts are those of callable references.
	CallableReferenceContexts                    map[dfa.ExprRef]towerdata.Context
	Containers                                   []Container
	ContainingClassDeclarations                  []sema.ClassSymbol
	IsInsideAssignmentRhs                        bool
	IsInsideAnnotationContext                    bool
	AnonymousFunctionsAnalyzedInDependentContext map[dfa.DeclKey]struct{}
	// TypeParameterScopes are the type parameters of the containers (innermost last).
	TypeParameterScopes [][]sema.TypeParamId
	// PublicApiInlineFunction is publicApiInlineFunction (0: none).
	PublicApiInlineFunction sema.CallableSymbol
}

func newContext() Context {
	return Context{
		Regular:                   newRegularTowerDataContexts(towerdata.Context{}),
		AnonymousFunctionContexts: map[dfa.DeclKey]towerdata.Context{},
		CallableReferenceContexts: map[dfa.ExprRef]towerdata.Context{},
		AnonymousFunctionsAnalyzedInDependentContext: map[dfa.DeclKey]struct{}{},
	}
}

// TowerDataContext is towerDataContext.
func (c *Context) TowerDataContext() *towerdata.Context {
	if x := c.Regular.Current(); x != nil {
		return x
	}
	panic(fmt.Sprintf("body: no regular data context found, towerDataMode = %d", c.Regular.ActiveMode))
}

// ReplaceTowerDataContext is replaceTowerDataContext.
func (c *Context) ReplaceTowerDataContext(n towerdata.Context) {
	c.Regular = c.Regular.replaceCurrentlyActiveContext(n)
}

// ContainerIfAny is containerIfAny (nil: none).
func (c *Context) ContainerIfAny() *Container {
	if len(c.Containers) == 0 {
		return nil
	}
	return &c.Containers[len(c.Containers)-1]
}

func (c *Context) AddLocalScope(s towerdata.LocalScope) {
	c.ReplaceTowerDataContext(c.TowerDataContext().AddLocalScope(s))
}

func (c *Context) AddReceiver(name sema.Name, r *towerdata.ImplicitValue) {
	c.ReplaceTowerDataContext(c.TowerDataContext().AddReceiver(name, r))
}

func (c *Context) AddNonLocalTowerDataElements(es []towerdata.Element) {
	c.ReplaceTowerDataContext(c.TowerDataContext().AddNonLocalTowerDataElements(es))
}

// StoreVariable is storeVariable.
func (c *Context) StoreVariable(name sema.Name, s sema.CallableSymbol) {
	c.ReplaceTowerDataContext(c.TowerDataContext().AddLocalVariable(name, s))
}

func (c *Context) updateLastScope(f func(towerdata.LocalScope) towerdata.LocalScope) {
	scopes := c.TowerDataContext().LocalScopes()
	if len(scopes) == 0 {
		return
	}
	c.ReplaceTowerDataContext(c.TowerDataContext().SetLastLocalScope(f(scopes[len(scopes)-1])))
}

// StoreFunction is updateLastScope { storeFunction(...) }.
func (c *Context) StoreFunction(name sema.Name, s sema.CallableSymbol) {
	c.updateLastScope(func(l towerdata.LocalScope) towerdata.LocalScope { return l.StoreFunction(name, s) })
}

// StoreBackingField is updateLastScope { storeBackingField(...) }.
func (c *Context) StoreBackingField(s sema.CallableSymbol) {
	c.updateLastScope(func(l towerdata.LocalScope) towerdata.LocalScope { return l.StoreBackingField(s) })
}

// StoreClassOrTypealiasIfNotNested is storeClassOrTypealiasIfNotNested.
func (c *Context) StoreClassOrTypealiasIfNotNested(name sema.Name, s sema.ClassSymbol) {
	if x := c.ContainerIfAny(); x != nil && x.Kind == ContainerClass {
		return
	}
	c.updateLastScope(func(l towerdata.LocalScope) towerdata.LocalScope { return l.StoreClassOrTypeAlias(name, s) })
}

// nestedClassifierSubstitutionScope: a static scope of a super class with the substitution of
// the supertype (NestedClassifierScopeWithSubstitution).
type nestedClassifierSubstitutionScope interface {
	NestedClassifierSubstitution() resolver.ScopeSubstitution
}

// CurrentClassifierScopes are the scopes of the current position for type resolution
// (createCurrentScopeList): the classifier scopes of the tower, innermost first.
func (c *Context) CurrentClassifierScopes() []resolver.Scope {
	var out []resolver.Scope
	elements := c.TowerDataContext().Elements()
	for i := len(elements) - 1; i >= 0; i-- {
		e := &elements[i]
		switch e.Scope.Kind {
		case towerdata.ClassifierScope:
			out = append(out, *e.Scope.Classifier)
		case towerdata.LocalScopeKind:
			classifiers := e.Scope.Local.Classifiers()
			if len(classifiers) > 0 {
				locals := make([]resolver.LocalClassifier, 0, len(classifiers))
				for j := len(classifiers) - 1; j >= 0; j-- {
					locals = append(locals, resolver.LocalClassifier{Name: classifiers[j].Name, Class: classifiers[j].Value})
				}
				out = append(out, resolver.LocalClassifiersScope(locals))
			}
		case towerdata.MemberScope:
			// createCurrentScopeList(): the static scope of the class and the static scope of
			// its companion object (companionStaticScope, no owner symbol).
			owner := e.StaticScopeOwnerSymbol
			if owner == 0 {
				owner, _ = memberscope.NestedClassifierOwner(e.Scope.Member)
			}
			if owner != 0 {
				if s, ok := e.Scope.Member.(nestedClassifierSubstitutionScope); ok {
					out = append(out, resolver.Scope{Kind: resolver.ScopeNestedClassifierWithSubstitution, Class: owner, Substitution: s.NestedClassifierSubstitution()})
				} else {
					out = append(out, resolver.Scope{Kind: resolver.ScopeNestedClassifier, Class: owner})
				}
			}
		}
	}
	return out
}

// ClassStaticScope is FirClass.staticScope(holder) of a Kotlin class: nested classifiers and
// static callables (FirKotlinScopeProvider.getStaticScope).
type ClassStaticScope struct {
	class           sema.ClassSymbol
	nested          memberscope.NamesAwareScope // nil: none
	statics         memberscope.NamesAwareScope // nil: none
	callableNames   memberscope.NameSet
	classifierNames memberscope.NameSet
}

func (s *ClassStaticScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(memberscope.ClassifierSymbol, *memberscope.Substitutor)) {
	if s.nested != nil {
		s.nested.ProcessClassifiersByNameWithSubstitution(name, p)
	}
}
func (s *ClassStaticScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	if s.statics != nil {
		s.statics.ProcessFunctionsByName(name, p)
	}
}
func (s *ClassStaticScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	if s.statics != nil {
		s.statics.ProcessPropertiesByName(name, p)
	}
}
func (s *ClassStaticScope) ProcessDeclaredConstructors(func(sema.CallableSymbol)) {}
func (s *ClassStaticScope) MayContainName(sema.Name) bool                         { return true }
func (s *ClassStaticScope) CallableNames() memberscope.NameSet                    { return s.callableNames }
func (s *ClassStaticScope) ClassifierNames() memberscope.NameSet                  { return s.classifierNames }
func (s *ClassStaticScope) HasDefinitelyNoStaticMembers() bool                    { return false }
func (s *ClassStaticScope) NestedClassifierOwner() (sema.ClassSymbol, bool) {
	return s.class, s.nested != nil
}

// NestedClassifierScopeWithSubstitution is FirNestedClassifierScopeWithSubstitution(staticScope,
// substitutor): the static scope of a super class as its subclasses see it: an inner class
// found in it carries the arguments of the supertype.
type NestedClassifierScopeWithSubstitution struct {
	original     memberscope.NamesAwareScope
	substitution resolver.ScopeSubstitution
	substitutor  *memberscope.Substitutor
}

func (s *NestedClassifierScopeWithSubstitution) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(memberscope.ClassifierSymbol, *memberscope.Substitutor)) {
	s.original.ProcessClassifiersByNameWithSubstitution(name, func(c memberscope.ClassifierSymbol, _ *memberscope.Substitutor) {
		if c.Class != 0 && calls.IsInnerClass(c.Class) {
			p(c, s.substitutor)
		} else {
			p(c, memberscope.EmptySubstitutor)
		}
	})
}
func (s *NestedClassifierScopeWithSubstitution) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.original.ProcessFunctionsByName(name, p)
}
func (s *NestedClassifierScopeWithSubstitution) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.original.ProcessPropertiesByName(name, p)
}
func (s *NestedClassifierScopeWithSubstitution) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.original.ProcessDeclaredConstructors(p)
}
func (s *NestedClassifierScopeWithSubstitution) MayContainName(name sema.Name) bool {
	return s.original.MayContainName(name)
}
func (s *NestedClassifierScopeWithSubstitution) CallableNames() memberscope.NameSet {
	return s.original.CallableNames()
}
func (s *NestedClassifierScopeWithSubstitution) ClassifierNames() memberscope.NameSet {
	return s.original.ClassifierNames()
}
func (s *NestedClassifierScopeWithSubstitution) HasDefinitelyNoStaticMembers() bool {
	return s.original.HasDefinitelyNoStaticMembers()
}
func (s *NestedClassifierScopeWithSubstitution) NestedClassifierOwner() (sema.ClassSymbol, bool) {
	return memberscope.NestedClassifierOwner(s.original)
}
func (s *NestedClassifierScopeWithSubstitution) NestedClassifierSubstitution() resolver.ScopeSubstitution {
	return s.substitution
}

type staticScopeKey struct {
	session sema.SessionId
	class   sema.ClassSymbol
}

type superTypeStaticScopeKey struct {
	session sema.SessionId
	class   sema.ClassSymbol
	super   sema.TypeId
}

// staticScopeOfSuperType is superClass.staticScope(holder)?.wrapNestedClassifierScopeWith
// SubstitutionForSuperType(superType, session). The wrapper only changes what inner classes are
// found with, so a scope without classifiers or a supertype without arguments is used as it is.
func (b *Transformer) staticScopeOfSuperType(superClass sema.ClassSymbol, superType sema.TypeId) (towerdata.Scope, bool) {
	s, ok := b.StaticScope(superClass)
	if !ok {
		return s, false
	}
	original := s.Member
	if len(original.ClassifierNames()) == 0 {
		return s, true
	}
	substitution := resolver.SubstitutionOfSupertype(b.R, b.Session, superType)
	if substitution.IsEmpty() {
		return s, true
	}
	key := superTypeStaticScopeKey{b.Session, superClass, superType}
	v, ok := b.Phase.superTypeStaticScopes.Load(key)
	if !ok {
		v, _ = b.Phase.superTypeStaticScopes.LoadOrStore(key, memberscope.NamesAwareScope(&NestedClassifierScopeWithSubstitution{original, substitution, substitution.ToScopeSubstitutor()}))
	}
	return towerdata.Scope{Kind: towerdata.MemberScope, Member: v.(memberscope.NamesAwareScope)}, true
}

// StaticScope is FirClass.staticScope(holder) (false: none).
func (b *Transformer) StaticScope(class sema.ClassSymbol) (towerdata.Scope, bool) {
	key := staticScopeKey{b.Session, class}
	v, ok := b.Phase.staticScopes.Load(key)
	if !ok {
		var s memberscope.NamesAwareScope
		if c := createStaticScope(b.SS, class); c != nil {
			s = c
		}
		v, _ = b.Phase.staticScopes.LoadOrStore(key, &s)
	}
	s := *v.(*memberscope.NamesAwareScope)
	if s == nil {
		return towerdata.Scope{}, false
	}
	return towerdata.Scope{Kind: towerdata.MemberScope, Member: s}, true
}

func createStaticScope(ss *memberscope.ScopeSession, class sema.ClassSymbol) *ClassStaticScope {
	var nested memberscope.NamesAwareScope
	if n := ss.NestedClassifierScope(class); n != nil {
		nested = n
	}
	statics := ss.StaticCallableMemberScope(class)
	if nested == nil && statics == nil {
		return nil
	}
	s := &ClassStaticScope{class: class, nested: nested, statics: statics, callableNames: memberscope.NameSet{}, classifierNames: memberscope.NameSet{}}
	if statics != nil {
		s.callableNames = statics.CallableNames()
	}
	if nested != nil {
		s.classifierNames = nested.ClassifierNames()
	}
	return s
}

// CollectTowerDataElementsForClass is collectTowerDataElementsForClass(owner, defaultType).
func (b *Transformer) CollectTowerDataElementsForClass(owner sema.ClassSymbol, defaultType sema.TypeId) towerdata.ElementsForClass {
	companion, hasCompanion := b.CompanionObjectSymbol(owner)
	var companionReceiver *towerdata.ImplicitValue
	if hasCompanion {
		companionReceiver = towerdata.NewDispatchReceiver(companion, memberscope.DefaultType(companion), sema.SourceNone)
	}
	var superElements []towerdata.Element
	// lookupSuperTypes(owner, lookupInterfaces = false, deep = true, substituteTypes = true).
	for _, st := range resolver.LookupSuperClasses(b.R, b.Session, owner, b.R.Supertypes) {
		expanded := b.FullyExpandedType(st.Type)
		id := expanded.ClassId()
		if id == 0 {
			continue
		}
		superClass, ok := b.R.ClassLike(b.Session, id)
		if !ok || superClass.Data().Like.Tag != sema.LikeClass {
			continue
		}
		if s, ok := b.staticScopeOfSuperType(superClass, expanded); ok {
			superElements = append(superElements, towerdata.ForStaticScopeLinking(s, superClass))
		}
		if c, ok := b.CompanionObjectSymbol(superClass); ok {
			superElements = append(superElements, towerdata.OfReceiver(towerdata.NewDispatchReceiver(c, memberscope.DefaultType(c), sema.SourceNone)))
		}
	}
	for i, j := 0, len(superElements)-1; i < j; i, j = i+1, j-1 {
		superElements[i], superElements[j] = superElements[j], superElements[i]
	}
	t := towerdata.ElementsForClass{
		ThisReceiver:                             towerdata.NewDispatchReceiver(owner, defaultType, sema.SourceNone),
		CompanionReceiver:                        companionReceiver,
		SuperClassesStaticsAndCompanionReceivers: superElements,
	}
	if s, ok := b.StaticScope(owner); ok {
		t.StaticScope = s
	}
	if owner.Data().Like.Tag == sema.LikeClass {
		t.StaticScopeOwnerSymbol = owner
	}
	if hasCompanion {
		if s, ok := b.StaticScope(companion); ok {
			t.CompanionStaticScope = s
		}
	}
	return t
}

// WithScopesForClass is withScopesForClass(owner) { f } (pure/all: the primary constructor
// parameter scopes, nil for none).
func (b *Transformer) WithScopesForClass(owner sema.ClassSymbol, labelName sema.Name, pure, all *towerdata.LocalScope, f func()) {
	ty := memberscope.DefaultType(owner)
	elements := b.CollectTowerDataElementsForClass(owner, ty)
	current := *b.Ctx.TowerDataContext()
	base := current.AddNonLocalTowerDataElements(elements.SuperClassesStaticsAndCompanionReceivers)
	statics := base.AddCompanionAndStaticScopes(&elements)
	companionReceiver := elements.CompanionReceiver
	staticsAndCompanion := statics
	if companionReceiver != nil {
		staticsAndCompanion = base.AddReceiver(0, companionReceiver).AddCompanionAndStaticScopes(&elements)
	}
	typeParameterScope, hasTypeParameters := b.classTypeParameterScope(owner)
	withTypeParameters := staticsAndCompanion
	if hasTypeParameters {
		withTypeParameters = current.
			AddNonLocalTowerDataElements(elements.SuperClassesStaticsAndCompanionReceivers).
			AddReceiverIfNotNull(0, companionReceiver).
			AddCompanionAndStaticScopes(&elements).
			AddNonLocalScope(typeParameterScope)
	}
	forMembersResolution := withTypeParameters.AddReceiver(labelName, elements.ThisReceiver)
	scopeForEnumEntries := withTypeParameters
	k, _ := owner.Data().Like.Class, true
	isSingleton := owner.Data().Like.Tag == sema.LikeClass && (k == sema.KindObject || k == sema.KindEnumEntry)
	var forNestedClasses towerdata.Context
	if isSingleton {
		forNestedClasses = forMembersResolution
	} else {
		inaccessible := towerdata.NewInaccessible(owner, ty, hir.InaccessibleOuterClassOfNonInner, sema.SourceNone)
		forNestedClasses = staticsAndCompanion.AddReceiver(labelName, inaccessible)
	}
	inaccessibleThisInHeader := towerdata.NewInaccessible(owner, ty, hir.InaccessibleClassHeader, sema.SourceNone)
	forConstructorHeader := current.
		AddReceiver(labelName, inaccessibleThisInHeader).
		AddNonLocalTowerDataElements(elements.SuperClassesStaticsAndCompanionReceivers).
		AddReceiverIfNotNull(0, companionReceiver).
		AddCompanionAndStaticScopes(&elements)
	if hasTypeParameters {
		forConstructorHeader = forConstructorHeader.AddNonLocalScopeIfNotNull(typeParameterScope)
	}
	n := RegularTowerDataContexts{PrimaryConstructorPureParametersScope: pure, PrimaryConstructorAllParametersScope: all}
	n.modes = [6]*towerdata.Context{&forMembersResolution, &forNestedClasses, nil, &statics, &forConstructorHeader, &scopeForEnumEntries}
	b.WithTowerDataContexts(n, f)
}

// WithTowerDataContexts is withTowerDataContexts(newContexts) { f }.
func (b *Transformer) WithTowerDataContexts(n RegularTowerDataContexts, f func()) {
	old := b.Ctx.Regular
	b.Ctx.Regular = n
	defer func() { b.Ctx.Regular = old }()
	f()
}

// WithTowerDataContext is withTowerDataContext(newContext) { f }.
func (b *Transformer) WithTowerDataContext(n towerdata.Context, f func()) {
	initial := *b.Ctx.TowerDataContext()
	b.Ctx.ReplaceTowerDataContext(n)
	defer b.Ctx.ReplaceTowerDataContext(initial)
	f()
}

// WithTowerDataCleanup is withTowerDataCleanup { f }.
func (b *Transformer) WithTowerDataCleanup(f func()) {
	initial := *b.Ctx.TowerDataContext()
	defer b.Ctx.ReplaceTowerDataContext(initial)
	f()
}

// WithTowerDataModeCleanup is withTowerDataModeCleanup { f }.
func (b *Transformer) WithTowerDataModeCleanup(f func()) {
	initial := b.Ctx.Regular.ActiveMode
	defer func() { b.Ctx.Regular = b.Ctx.Regular.replaceTowerDataMode(initial) }()
	f()
}

// WithTowerDataMode is withTowerDataMode(mode) { f }.
func (b *Transformer) WithTowerDataMode(m TowerDataMode, f func()) {
	b.WithTowerDataModeCleanup(func() {
		b.Ctx.Regular = b.Ctx.Regular.replaceTowerDataMode(m)
		f()
	})
}

// WithContainer is withContainer(declaration) { f }.
func (b *Transformer) WithContainer(c Container, f func()) {
	b.Ctx.Containers = append(b.Ctx.Containers, c)
	hasDeclaration := false
	switch c.Kind {
	case ContainerClass:
		b.Calls.ContainingDeclarations = append(b.Calls.ContainingDeclarations, calls.ContainingDeclaration{Class: c.Class})
		hasDeclaration = true
	case ContainerCallable:
		b.Calls.ContainingDeclarations = append(b.Calls.ContainingDeclarations, calls.ContainingDeclaration{Callable: c.Callable})
		hasDeclaration = true
	}
	// withPublicApiInlineFunctionIfApplicable of named functions and property accessors.
	publicApiInlineFunction := b.Ctx.PublicApiInlineFunction
	if c.Kind == ContainerCallable && (c.CallableKind == CcFunction || c.CallableKind == CcPropertyAccessor) && b.isPublicInline(c.Callable) {
		b.Ctx.PublicApiInlineFunction = c.Callable
	}
	defer func() {
		b.Ctx.PublicApiInlineFunction = publicApiInlineFunction
		if hasDeclaration {
			b.Calls.ContainingDeclarations = b.Calls.ContainingDeclarations[:len(b.Calls.ContainingDeclarations)-1]
		}
		b.Ctx.Containers = b.Ctx.Containers[:len(b.Ctx.Containers)-1]
	}()
	f()
}

func hasPublishedApi(annotations []sema.AnnotationValue, ok bool) bool {
	if !ok {
		return false
	}
	publishedApi := sema.StandardClassIDs().Annotations.PublishedApi
	for _, a := range annotations {
		if a.ClassId == publishedApi {
			return true
		}
	}
	return false
}

// isPublicInline is FirFunction.isPublicInline: inline (an accessor also when its property is)
// with a public-API publishedApiEffectiveVisibility ?: effectiveVisibility.
func (b *Transformer) isPublicInline(symbol sema.CallableSymbol) bool {
	var property sema.CallableSymbol
	if symbol.Data().Kind == sema.CallablePropertyAccessor {
		for i := len(b.Ctx.Containers) - 1; i >= 0; i-- {
			if c := b.Ctx.Containers[i]; c.Kind == ContainerCallable && c.CallableKind == CcProperty {
				property = c.Callable
				break
			}
		}
	}
	inline := func(s sema.CallableSymbol) bool {
		st, ok := s.Data().Status.Get()
		return ok && st.Has(sema.StatusInline)
	}
	if !inline(symbol) && !(property != 0 && inline(property)) {
		return false
	}
	publicApi := func(v sema.Visibility, published bool) bool {
		return v == sema.Public || v == sema.Protected || (v == sema.Internal && published)
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return false
	}
	owner := symbol
	if property != 0 {
		owner = property
	}
	if calls.IsLocalSymbol(owner) || !publicApi(status.Visibility, hasPublishedApi(owner.Data().Annotations.Get())) {
		return false
	}
	for id, more := owner.Data().DispatchClass, owner.Data().DispatchClass != 0; more; id, more = id.Outer() {
		if id.IsLocal() {
			return false
		}
		class, ok := b.R.ClassLike(b.Session, id)
		if !ok {
			return false
		}
		st, ok := class.Data().Status.Get()
		if !ok {
			return false
		}
		if !publicApi(st.Visibility, hasPublishedApi(class.Data().Annotations.Get())) {
			return false
		}
	}
	return true
}

// WithContainingClass is withContainingClass(declaration) { f }.
func (b *Transformer) WithContainingClass(class sema.ClassSymbol, f func()) {
	b.Ctx.ContainingClassDeclarations = append(b.Ctx.ContainingClassDeclarations, class)
	defer func() {
		b.Ctx.ContainingClassDeclarations = b.Ctx.ContainingClassDeclarations[:len(b.Ctx.ContainingClassDeclarations)-1]
	}()
	f()
}

// WithTypeParametersOf is withTypeParametersOf(declaration) { f }.
func (b *Transformer) WithTypeParametersOf(params []sema.TypeParamId, f func()) {
	if len(params) == 0 {
		f()
		return
	}
	b.Ctx.TypeParameterScopes = append(b.Ctx.TypeParameterScopes, params)
	defer func() { b.Ctx.TypeParameterScopes = b.Ctx.TypeParameterScopes[:len(b.Ctx.TypeParameterScopes)-1] }()
	b.WithTowerDataCleanup(func() {
		scope := resolver.Scope{Kind: resolver.ScopeTypeParameters, Params: params}
		b.Ctx.AddNonLocalTowerDataElements([]towerdata.Element{towerdata.OfScope(towerdata.Scope{Kind: towerdata.ClassifierScope, Classifier: &scope}, false)})
		f()
	})
}

// WithSwitchedTowerDataModeForStaticNestedClass is withSwitchedTowerDataModeForStaticNestedClass.
func (b *Transformer) WithSwitchedTowerDataModeForStaticNestedClass(class sema.ClassSymbol, f func()) {
	b.WithTowerDataModeCleanup(func() {
		if c := b.Ctx.ContainerIfAny(); !b.R.IsInner(class) && c != nil && c.Kind == ContainerClass && !c.IsAnonymousObject {
			m := ModeNestedClass
			if b.R.IsCompanion(class) {
				m = ModeCompanionObject
			}
			b.Ctx.Regular = b.Ctx.Regular.replaceTowerDataMode(m)
		}
		f()
	})
}

// ContextParameterValue is a context parameter of a callable with its type.
type ContextParameterValue struct {
	Parameter sema.CallableSymbol
	Type      sema.TypeId
	IsLegacy  bool
}

// WithLabelAndReceiverType is withLabelAndReceiverType(labelName, owner, type) { f }
// (extension receiver, 0 for none, and context parameters of a callable).
func (b *Transformer) WithLabelAndReceiverType(labelName sema.Name, owner sema.CallableSymbol, receiverType sema.TypeId, contextParameters []ContextParameterValue, f func()) {
	b.WithTowerDataCleanup(func() {
		var values []*towerdata.ImplicitValue
		for _, p := range contextParameters {
			if !p.IsLegacy {
				values = append(values, towerdata.NewContextParameter(p.Parameter, owner, p.Type, sema.SourceNone))
			}
		}
		b.Ctx.ReplaceTowerDataContext(b.Ctx.TowerDataContext().AddContextGroups(values))
		if receiverType != 0 {
			b.Ctx.AddReceiver(labelName, towerdata.NewExtensionReceiver(owner, receiverType, sema.SourceNone))
		}
		f()
	})
}

// ForPropertyInitializer is forPropertyInitializer { f }: initializers see the pure primary
// constructor parameters and the class under initialization.
func (b *Transformer) ForPropertyInitializer(f func()) {
	b.WithTowerDataCleanup(func() {
		if s := b.Ctx.Regular.PrimaryConstructorPureParametersScope; s != nil {
			b.Ctx.AddLocalScope(*s)
		}
		f()
	})
}

// classTypeParameterScope is the type parameter scope of a regular class
// (FirMemberTypeParameterScope), own type parameters only.
func (b *Transformer) classTypeParameterScope(owner sema.ClassSymbol) (towerdata.Scope, bool) {
	if owner.Data().Like.Tag != sema.LikeClass {
		return towerdata.Scope{}, false
	}
	var own []sema.TypeParamId
	for _, p := range owner.Data().TypeParameters {
		if resolver.IsOwnTypeParameter(p, owner) {
			own = append(own, p)
		}
	}
	s, ok := resolver.TypeParameterScope(own)
	if !ok {
		return towerdata.Scope{}, false
	}
	return towerdata.Scope{Kind: towerdata.ClassifierScope, Classifier: &s}, true
}

// CompanionObjectSymbol is FirRegularClass.companionObjectSymbol.
func (b *Transformer) CompanionObjectSymbol(class sema.ClassSymbol) (sema.ClassSymbol, bool) {
	name := class.Data().CompanionName()
	if name == 0 {
		return 0, false
	}
	return resolver.NestedClassifier(b.R, b.Session, class, name)
}

// FullyExpandedType is ConeKotlinType.fullyExpandedType(session).
func (b *Transformer) FullyExpandedType(t sema.TypeId) sema.TypeId {
	if e, ok := b.R.Env(b.Session).ExpandTypeAlias(t); ok {
		return e
	}
	return t
}

// ConstructorParametersScope is a scope over declared parameters of a constructor
// (buildConstructorParametersScope).
func ConstructorParametersScope(names []sema.Name, params []sema.CallableSymbol) towerdata.LocalScope {
	s := towerdata.NewLocalScope()
	for i, p := range params {
		s = s.StoreVariable(names[i], p)
	}
	return s
}
