// Package memberscope is the member scopes of the resolver: FirScope,
// FirContainingNamesAwareScope, FirTypeScope and the member scopes of
// compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/** of kotlinc 2.4.21 (Kotlin
// project, Apache License 2.0) with the Java member scopes of fir-jvm, via
// crates/kestrel_resolve/src/scopes/member and crates/kestrel_resolve/src/java/{scopes,special,mapped,
// jvm_signatures,sam,synthetic,raw_scope}.rs.
//
// Scopes are immutable after construction except for their per-name caches, live for the whole
// process and are cached per use-site session in a ScopeSession. Identity matters as in FIR: a
// base scope is identified by its pointer, and every fake override is created once per (scope
// key, original) and reused. Upstream's prewarm contract holds: ProcessDirectOverridden* of a
// scope only knows about members whose name was processed through that scope before.
package memberscope

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// Env is the use-site session as member scopes see it (FirSession and its components).
// Implemented by the resolve session; tests implement it over plain providers.
type Env interface {
	ts.Env
	// SessionId is useSiteSession (fake overrides created by its scopes belong to it).
	SessionId() sema.SessionId
	// ClassSymbol is ConeClassLikeLookupTag.toSymbol(session).
	ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool)
	// HirFile is the raw HIR of a source file (declared modifiers = raw FIR status).
	HirFile(session sema.SessionId, file sema.FileId) (*hir.File, bool)
	// LanguageVersion is languageVersionSettings.languageVersion.
	LanguageVersion() ts.LanguageVersion
	// PlatformOverridabilityRules is FirSession.platformSpecificOverridabilityRules (the JVM
	// registers the Java rules; nil: none).
	PlatformOverridabilityRules() PlatformSpecificOverridabilityRules
	// IsFriendModule is moduleVisibilityChecker.isInFriendModule.
	IsFriendModule(other ModuleKey) bool
	// ResolveImplicitReturnType is symbol.resolvedReturnTypeRef of a declaration with an
	// implicit return type (false while unsupported).
	ResolveImplicitReturnType(s sema.CallableSymbol) (sema.TypeId, bool)
}

// ModuleKey is FirModuleData identity: declarations of the same module see each other's
// internals.
type ModuleKey struct {
	Kind    ModuleKind
	Session sema.SessionId
	Root    uint32
}

type ModuleKind uint8

const (
	ModuleSession ModuleKind = iota
	// ModuleLibrary is a classpath root of Kotlin or Java binaries.
	ModuleLibrary
	ModuleBuiltIns
)

func ModuleKeyOf(o sema.Origin) ModuleKey {
	switch o.Kind {
	case sema.OriginLibrary, sema.OriginJava:
		return ModuleKey{Kind: ModuleLibrary, Root: o.Root}
	case sema.OriginBuiltIns:
		return ModuleKey{Kind: ModuleBuiltIns}
	}
	s, ok := o.HasSession()
	if !ok {
		panic("memberscope: origin without a session")
	}
	return ModuleKey{Kind: ModuleSession, Session: s}
}

func typeContext(env Env) ts.Context { return ts.NewContext(env) }

// allowDnnTypeOverridingFlexibleType is LanguageFeature.AllowDnnTypeOverridingFlexibleType.
func allowDnnTypeOverridingFlexibleType(v ts.LanguageVersion) bool { return ts.Kotlin22.AtMost(v) }

// ClassifierSymbol is a FirClassifierSymbol found by a scope: a class (Param 0) or a type
// parameter.
type ClassifierSymbol struct {
	Class sema.ClassSymbol
	Param sema.TypeParamId
}

// NameSet is a set of names.
type NameSet map[sema.Name]struct{}

var emptyNames = NameSet{}

// Scope is FirScope. Functions are symbols of kind Function (FirNamedFunctionSymbol),
// properties are variables (Property, Field, EnumEntry, SyntheticProperty), constructors are
// Constructors.
type Scope interface {
	ProcessClassifiersByNameWithSubstitution(name sema.Name, processor func(ClassifierSymbol, *Substitutor))
	ProcessFunctionsByName(name sema.Name, processor func(sema.CallableSymbol))
	ProcessPropertiesByName(name sema.Name, processor func(sema.CallableSymbol))
	ProcessDeclaredConstructors(processor func(sema.CallableSymbol))
	MayContainName(name sema.Name) bool
}

// NamesAwareScope is FirContainingNamesAwareScope.
type NamesAwareScope interface {
	Scope
	CallableNames() NameSet
	ClassifierNames() NameSet
	HasDefinitelyNoStaticMembers() bool
}

// TypeScope is FirTypeScope: the member scope of a type, which also knows the direct
// overridden members of the callables it returned.
type TypeScope interface {
	NamesAwareScope
	ProcessDirectOverriddenFunctionsWithBaseScope(f sema.CallableSymbol, processor func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction
	ProcessDirectOverriddenPropertiesWithBaseScope(p sema.CallableSymbol, processor func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction
	// Describe is for debugging (toString).
	Describe() string
}

// baseScope provides the empty defaults of FirScope.
type baseScope struct{}

func (baseScope) ProcessClassifiersByNameWithSubstitution(sema.Name, func(ClassifierSymbol, *Substitutor)) {
}
func (baseScope) ProcessFunctionsByName(sema.Name, func(sema.CallableSymbol))  {}
func (baseScope) ProcessPropertiesByName(sema.Name, func(sema.CallableSymbol)) {}
func (baseScope) ProcessDeclaredConstructors(func(sema.CallableSymbol))        {}
func (baseScope) MayContainName(sema.Name) bool                                { return true }
func (baseScope) HasDefinitelyNoStaticMembers() bool                           { return false }

// ProcessorAction is ProcessorAction.
type ProcessorAction uint8

const (
	Stop ProcessorAction = iota
	Next
	None
)

func (a ProcessorAction) stop() bool { return a == Stop }

// Plus is ProcessorAction.plus.
func (a ProcessorAction) Plus(o ProcessorAction) ProcessorAction {
	if a == Next || o == Next {
		return Next
	}
	return a
}

// emptyTypeScope is FirTypeScope.Empty.
type emptyTypeScope struct{ baseScope }

var EmptyTypeScope TypeScope = &emptyTypeScope{}

func (*emptyTypeScope) CallableNames() NameSet   { return emptyNames }
func (*emptyTypeScope) ClassifierNames() NameSet { return emptyNames }
func (*emptyTypeScope) ProcessDirectOverriddenFunctionsWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return Next
}
func (*emptyTypeScope) ProcessDirectOverriddenPropertiesWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return Next
}
func (*emptyTypeScope) Describe() string { return "Empty scope" }

// MemberWithBaseScope is MemberWithBaseScope.
type MemberWithBaseScope struct {
	Member    sema.CallableSymbol
	BaseScope TypeScope
}

func (m MemberWithBaseScope) String() string {
	return fmt.Sprintf("%v in %s", m.Member, m.BaseScope.Describe())
}

// OverriddenKind tells which processDirectOverridden*WithBaseScope to use.
type OverriddenKind uint8

const (
	OverriddenFunction OverriddenKind = iota
	OverriddenProperty
)

// OverriddenKindOf is the kind for a member (FirNamedFunctionSymbol / FirPropertySymbol); false
// for other callables (fields, enum entries, ...), which have no overridden members.
func OverriddenKindOf(s sema.CallableSymbol) (OverriddenKind, bool) {
	switch s.Kind() {
	case sema.CallableFunction:
		return OverriddenFunction, true
	case sema.CallableProperty, sema.CallableSyntheticProperty:
		return OverriddenProperty, true
	}
	return 0, false
}

// ProcessDirectOverriddenWithBaseScope is processDirectOverriddenFunctions/PropertiesWithBaseScope.
func ProcessDirectOverriddenWithBaseScope(scope TypeScope, kind OverriddenKind, s sema.CallableSymbol, processor func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	if kind == OverriddenFunction {
		return scope.ProcessDirectOverriddenFunctionsWithBaseScope(s, processor)
	}
	return scope.ProcessDirectOverriddenPropertiesWithBaseScope(s, processor)
}

type scopeSymbol struct {
	scope TypeScope
	s     sema.CallableSymbol
}

// overriddenWalk is doProcessAllOverriddenCallables with a visited set of (scope, symbol): one
// object and one step closure for the whole walk instead of a map and a closure per level.
// The visited sets are a handful of entries, so a list beats a map.
type overriddenWalk struct {
	kind      OverriddenKind
	processor func(sema.CallableSymbol) ProcessorAction
	visited   []scopeSymbol
	step      func(sema.CallableSymbol, TypeScope) ProcessorAction
}

func newOverriddenWalk(kind OverriddenKind, processor func(sema.CallableSymbol) ProcessorAction) *overriddenWalk {
	w := &overriddenWalk{kind: kind, processor: processor}
	w.step = func(o sema.CallableSymbol, base TypeScope) ProcessorAction {
		if w.processor(o).stop() {
			return Stop
		}
		return w.walk(base, o)
	}
	return w
}

func (w *overriddenWalk) walk(scope TypeScope, s sema.CallableSymbol) ProcessorAction {
	k := scopeSymbol{scope, s}
	for _, v := range w.visited {
		if v == k {
			return None
		}
	}
	w.visited = append(w.visited, k)
	return ProcessDirectOverriddenWithBaseScope(scope, w.kind, s, w.step)
}

// ProcessAllOverridden is processOverriddenFunctions / processOverriddenProperties (requires
// prewarm).
func ProcessAllOverridden(scope TypeScope, kind OverriddenKind, s sema.CallableSymbol, processor func(sema.CallableSymbol) ProcessorAction) ProcessorAction {
	return newOverriddenWalk(kind, processor).walk(scope, s)
}

// ProcessAllOverriddenInScopes is List<FirTypeScope>.processOverriddenFunctions/Properties
// (shared visited set).
func ProcessAllOverriddenInScopes(scopes []TypeScope, kind OverriddenKind, s sema.CallableSymbol, processor func(sema.CallableSymbol) ProcessorAction) {
	w := newOverriddenWalk(kind, processor)
	for _, scope := range scopes {
		if w.walk(scope, s).stop() {
			return
		}
	}
}

// AnyOverriddenOf is anyOverriddenOf.
func AnyOverriddenOf(scope TypeScope, kind OverriddenKind, s sema.CallableSymbol, predicate func(sema.CallableSymbol) bool) bool {
	result := false
	ProcessAllOverridden(scope, kind, s, func(x sema.CallableSymbol) ProcessorAction {
		if predicate(x) {
			result = true
			return Stop
		}
		return Next
	})
	return result
}

// Prewarm prewarms scope for a name (process*ByName(name) {}).
func Prewarm(scope Scope, kind OverriddenKind, name sema.Name) {
	if kind == OverriddenFunction {
		scope.ProcessFunctionsByName(name, func(sema.CallableSymbol) {})
	} else {
		scope.ProcessPropertiesByName(name, func(sema.CallableSymbol) {})
	}
}

// GetDirectOverriddenMembersWithBaseScope is getDirectOverriddenMembersWithBaseScope (requires
// prewarm): distinct, in order.
func GetDirectOverriddenMembersWithBaseScope(scope TypeScope, member sema.CallableSymbol) []MemberWithBaseScope {
	kind, ok := OverriddenKindOf(member)
	if !ok {
		return nil
	}
	var result []MemberWithBaseScope
	ProcessDirectOverriddenWithBaseScope(scope, kind, member, func(s sema.CallableSymbol, base TypeScope) ProcessorAction {
		m := MemberWithBaseScope{s, base}
		for _, x := range result {
			if x == m {
				return Next
			}
		}
		result = append(result, m)
		return Next
	})
	return result
}

// GetDirectOverridden is getDirectOverriddenFunctions / getDirectOverriddenProperties (requires
// prewarm).
func GetDirectOverridden(scope TypeScope, member sema.CallableSymbol, unwrapIntersectionAndSubstitutionOverride bool) []sema.CallableSymbol {
	kind, ok := OverriddenKindOf(member)
	if !ok {
		return nil
	}
	var result []sema.CallableSymbol
	add := func(s sema.CallableSymbol) {
		for _, x := range result {
			if x == s {
				return
			}
		}
		result = append(result, s)
	}
	ProcessDirectOverriddenWithBaseScope(scope, kind, member, func(s sema.CallableSymbol, _ TypeScope) ProcessorAction {
		switch {
		case !unwrapIntersectionAndSubstitutionOverride:
			add(s)
		case IsIntersectionOverride(s):
			for _, i := range s.Data().Intersections {
				add(i)
			}
		default:
			if o, ok := OriginalForSubstitutionOverride(s); ok {
				add(o)
			} else {
				add(s)
			}
		}
		return Next
	})
	// The original symbol may appear in processOverridden*; a member never directly overrides
	// itself.
	out := result[:0]
	for _, s := range result {
		if s != member {
			out = append(out, s)
		}
	}
	return out
}

// GetDirectOverriddenSafe is getDirectOverriddenSafe: prewarms, then GetDirectOverridden.
func GetDirectOverriddenSafe(scope TypeScope, member sema.CallableSymbol) []sema.CallableSymbol {
	kind, ok := OverriddenKindOf(member)
	if !ok {
		panic(fmt.Sprintf("memberscope: unexpected member kind %v", member.Kind()))
	}
	Prewarm(scope, kind, member.Name())
	return GetDirectOverridden(scope, member, false)
}

// ----------------------------------------------------------------------------- symbol utilities

func isFunction(s sema.CallableSymbol) bool { return s.Kind() == sema.CallableFunction }

// isVariable: a FirVariableSymbol that member scopes return from processPropertiesByName.
func isVariable(s sema.CallableSymbol) bool {
	switch s.Kind() {
	case sema.CallableProperty, sema.CallableField, sema.CallableEnumEntry, sema.CallableSyntheticProperty:
		return true
	}
	return false
}

func syntheticKind(s sema.CallableSymbol) (sema.SyntheticKind, bool) {
	o := s.Data().Origin
	return o.Synthetic, o.Kind == sema.OriginSynthetic
}

// IsSubstitutionOverride: origin is FirDeclarationOrigin.SubstitutionOverride.
func IsSubstitutionOverride(s sema.CallableSymbol) bool {
	k, ok := syntheticKind(s)
	return ok && (k == sema.SynFakeOverride || k == sema.SynSubstitutionOverrideCallSite)
}

// IsIntersectionOverride: origin == FirDeclarationOrigin.IntersectionOverride.
func IsIntersectionOverride(s sema.CallableSymbol) bool {
	k, ok := syntheticKind(s)
	return ok && k == sema.SynIntersectionOverride
}

// IsDelegated: origin == FirDeclarationOrigin.Delegated.
func IsDelegated(s sema.CallableSymbol) bool {
	k, ok := syntheticKind(s)
	return ok && k == sema.SynDelegated
}

// IsFromSupertypes is origin.fromSupertypes.
func IsFromSupertypes(s sema.CallableSymbol) bool {
	return IsSubstitutionOverride(s) || IsIntersectionOverride(s)
}

// OriginalForSubstitutionOverride is originalForSubstitutionOverride.
func OriginalForSubstitutionOverride(s sema.CallableSymbol) (sema.CallableSymbol, bool) {
	if IsSubstitutionOverride(s) && s.Data().Original != 0 {
		return s.Data().Original, true
	}
	return 0, false
}

// UnwrapSubstitutionOverrides is unwrapSubstitutionOverrides().
func UnwrapSubstitutionOverrides(s sema.CallableSymbol) sema.CallableSymbol {
	for {
		o, ok := OriginalForSubstitutionOverride(s)
		if !ok {
			return s
		}
		s = o
	}
}

// UnwrapFakeOverrides is unwrapFakeOverrides(): through substitution and intersection overrides.
func UnwrapFakeOverrides(s sema.CallableSymbol) sema.CallableSymbol {
	for IsFromSupertypes(s) && s.Data().Original != 0 {
		s = s.Data().Original
	}
	return s
}

// OriginalOrSelf is originalOrSelf(): the declaration a copy (fake override, delegated member)
// was made from.
func OriginalOrSelf(s sema.CallableSymbol) sema.CallableSymbol {
	for (IsFromSupertypes(s) || IsDelegated(s)) && s.Data().Original != 0 {
		s = s.Data().Original
	}
	return s
}

// ContainingClassLookupTag is containingClassLookupTag() (dispatchReceiverClassLookupTagOrNull()
// for members); 0 for none.
func ContainingClassLookupTag(s sema.CallableSymbol) sema.ClassId {
	d := s.Data()
	if t := d.DispatchReceiverType; t != 0 {
		if l := t.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
			return l.ClassId()
		}
		return 0
	}
	return d.DispatchClass
}

// FirClassIdString is ClassId.toString() upstream (/Name in the root package).
func FirClassIdString(id sema.ClassId) string {
	if id.Package().IsRoot() {
		return "/" + id.Relative().String()
	}
	return id.String()
}

// DefaultType is FirClassLikeDeclaration.defaultType(): C<T1, ..., Tn> over all type parameters
// (including outer ones for inner classes).
func DefaultType(c sema.ClassSymbol) sema.TypeId {
	d := c.Data()
	args := make([]sema.Projection, len(d.TypeParameters))
	for i, p := range d.TypeParameters {
		args[i] = sema.InvariantOf(sema.TypeParameterType(p, false))
	}
	return sema.ClassType(d.ClassId, args, false)
}

// DispatchReceiverType is dispatchReceiverType of a callable: explicit for copies, the default
// type of the containing class for (non-static) members, 0 otherwise.
func DispatchReceiverType(env Env, s sema.CallableSymbol) sema.TypeId {
	d := s.Data()
	if d.DispatchReceiverType != 0 {
		return d.DispatchReceiverType
	}
	if d.DispatchClass == 0 || d.Kind == sema.CallableConstructor || isStaticRaw(env, s) {
		return 0
	}
	c, ok := env.ClassSymbol(d.DispatchClass)
	if !ok {
		return 0
	}
	return DefaultType(c)
}

// localExplicitBackingFields are explicit backing fields (field = ...) of members of local
// classes, anonymous objects and enum entry bodies: their declarations live in body arenas,
// which scopes cannot see.
var localExplicitBackingFields shardedMap[sema.CallableSymbol, bool]

// RegisterLocalExplicitBackingField records an explicit backing field declared in a body arena.
func RegisterLocalExplicitBackingField(field sema.CallableSymbol) {
	localExplicitBackingFields.insertIfAbsent(field, true)
}

// ExplicitBackingFieldOf is FirProperty.getExplicitBackingField() (0: none).
func ExplicitBackingFieldOf(env Env, property sema.CallableSymbol) sema.CallableSymbol {
	if property.Kind() != sema.CallableProperty {
		return 0
	}
	acc, ok := property.Data().Accessors.Get()
	if !ok || acc.BackingField == 0 {
		return 0
	}
	field := acc.BackingField
	o := field.Data().Origin
	switch o.Kind {
	case sema.OriginSynthetic:
		return field
	case sema.OriginLocal:
		if _, ok := localExplicitBackingFields.get(field); ok {
			return field
		}
		return 0
	}
	d := sourceDecl(env, o)
	if d == nil {
		return 0
	}
	if bf, ok := d.Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
		return field
	}
	return 0
}

// sourceDecl is the HIR declaration of a source symbol (nil for others).
func sourceDecl(env Env, o sema.Origin) *hir.Decl {
	if o.Kind != sema.OriginSource {
		return nil
	}
	f, ok := env.HirFile(o.Session, o.File)
	if !ok {
		return nil
	}
	return f.Arena.Decl(o.Decl)
}

// Status is the resolved status; it panics when the STATUS phase has not run (upstream
// resolvedStatus resolves lazily; statuses are resolved before scopes need them).
func Status(s sema.CallableSymbol) sema.Status {
	st, ok := s.Data().Status.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: status of %v (%v) is not resolved", s.Data().Id, s.Kind()))
	}
	return st
}

// RawStatus is the raw (declared) status of a callable: the resolved status when available,
// the declared modifiers of a source declaration otherwise (rawStatus). HasVisibility and
// HasModality are false when not declared.
type RawStatus struct {
	Visibility    sema.Visibility
	HasVisibility bool
	Modality      sema.Modality
	HasModality   bool
	IsStatic      bool
	IsExpect      bool
}

func RawStatusOfModifiers(m hir.Modifiers) RawStatus {
	r := RawStatus{IsStatic: m&hir.ModStatic != 0, IsExpect: m&hir.ModExpect != 0}
	r.Visibility, r.HasVisibility = VisibilityOfModifiers(m)
	r.Modality, r.HasModality = ModalityOfModifiers(m)
	return r
}

// VisibilityOfModifiers is the declared visibility (false: Visibilities.Unknown).
func VisibilityOfModifiers(m hir.Modifiers) (sema.Visibility, bool) {
	switch {
	case m&hir.ModLocal != 0:
		return sema.LocalVisibility, true
	case m&hir.ModPrivate != 0:
		return sema.Private, true
	case m&hir.ModProtected != 0:
		return sema.Protected, true
	case m&hir.ModInternal != 0:
		return sema.Internal, true
	case m&hir.ModPublic != 0:
		return sema.Public, true
	}
	return 0, false
}

// ModalityOfModifiers is the declared modality (KtDeclaration.modality of the raw builder).
func ModalityOfModifiers(m hir.Modifiers) (sema.Modality, bool) {
	switch {
	case m&hir.ModFinal != 0:
		return sema.Final, true
	case m&hir.ModSealed != 0:
		return sema.Sealed, true
	case m&hir.ModAbstract != 0:
		return sema.Abstract, true
	case m&hir.ModOpen != 0:
		return sema.Open, true
	}
	return 0, false
}

// localRawStatuses are the raw statuses of members of local classes whose status is resolved
// with the member headers of their class.
var localRawStatuses shardedMap[sema.CallableSymbol, RawStatus]

// RegisterLocalRawStatus registers the raw status of a local declaration whose status is not
// resolved yet.
func RegisterLocalRawStatus(s sema.CallableSymbol, raw RawStatus) {
	localRawStatuses.insertIfAbsent(s, raw)
}

func rawStatus(env Env, s sema.CallableSymbol) RawStatus {
	d := s.Data()
	if st, ok := d.Status.Get(); ok {
		return RawStatus{Visibility: st.Visibility, HasVisibility: true, Modality: st.Modality, HasModality: true,
			IsStatic: st.Has(sema.StatusStatic), IsExpect: st.Has(sema.StatusExpect)}
	}
	if decl := sourceDecl(env, d.Origin); decl != nil {
		return RawStatusOfModifiers(decl.Modifiers)
	}
	if r, ok := localRawStatuses.get(s); ok {
		return r
	}
	panic(fmt.Sprintf("memberscope: raw status of %v: unresolved non-source declaration", d.Id))
}

// isStaticRaw is isStatic (works before STATUS for source declarations).
func isStaticRaw(env Env, s sema.CallableSymbol) bool {
	if st, ok := s.Data().Status.Get(); ok {
		return st.Has(sema.StatusStatic)
	}
	return rawStatus(env, s).IsStatic
}

// classIsExpect is isExpect of a class (raw status before STATUS).
func classIsExpect(env Env, c sema.ClassSymbol) bool {
	if st, ok := c.Data().Status.Get(); ok {
		return st.Has(sema.StatusExpect)
	}
	d := sourceDecl(env, c.Data().Origin)
	return d != nil && d.Modifiers&hir.ModExpect != 0
}

// RegularClassSymbol is toRegularClassSymbol: a class/object/interface/enum/annotation class.
func RegularClassSymbol(env Env, id sema.ClassId) (sema.ClassSymbol, bool) {
	c, ok := env.ClassSymbol(id)
	if !ok || c.Data().Like.Tag != sema.LikeClass {
		return 0, false
	}
	return c, true
}

// ClassSymbolNoAlias is toClassSymbol: regular classes and anonymous objects.
func ClassSymbolNoAlias(env Env, id sema.ClassId) (sema.ClassSymbol, bool) {
	c, ok := env.ClassSymbol(id)
	if !ok || c.Data().Like.Tag == sema.LikeTypeAlias {
		return 0, false
	}
	return c, true
}

// callablesOnceScope is implemented by scopes that answer one-off queries without filling
// their long-lived per-name caches (FirScope.processCallablesByNameOnce in the Rust port).
type callablesOnceScope interface {
	ProcessCallablesByNameOnce(name sema.Name, processor func(sema.CallableSymbol))
}

// ProcessCallablesByNameOnce is the functions, then the properties named name, for one-off
// queries over every name of a scope (the not-implemented checker): a scope may answer without
// filling its per-name caches where that is unobservable (see the Prewarm contract).
func ProcessCallablesByNameOnce(s Scope, name sema.Name, processor func(sema.CallableSymbol)) {
	if o, ok := s.(callablesOnceScope); ok {
		o.ProcessCallablesByNameOnce(name, processor)
		return
	}
	s.ProcessFunctionsByName(name, processor)
	s.ProcessPropertiesByName(name, processor)
}

// nestedClassifierOwnerScope: the class whose nested classifiers this scope contains (static
// scopes of classes), for type resolution against the scopes of a tower data context.
type nestedClassifierOwnerScope interface {
	NestedClassifierOwner() (sema.ClassSymbol, bool)
}

// NestedClassifierOwner is the class whose nested classifiers s contains.
func NestedClassifierOwner(s Scope) (sema.ClassSymbol, bool) {
	if o, ok := s.(nestedClassifierOwnerScope); ok {
		return o.NestedClassifierOwner()
	}
	return 0, false
}

// CallableTypeParameters is member.typeParameters: a constructor has those its class declares
// (its own, not the outer class's).
func CallableTypeParameters(env Env, s sema.CallableSymbol) []sema.TypeParamId {
	d := s.Data()
	isTypeAliasConstructor := d.Origin.Kind == sema.OriginSynthetic && d.Origin.Synthetic == sema.SynTypeAliasConstructor
	if d.Kind == sema.CallableConstructor && len(d.TypeParameters) == 0 && !isTypeAliasConstructor && d.DispatchClass != 0 {
		if c, ok := env.ClassSymbol(d.DispatchClass); ok {
			all := c.Data().TypeParameters
			own := 0
			for own < len(all) && IsOwnTypeParameter(all[own], c) {
				own++
			}
			return all[:own]
		}
	}
	return d.TypeParameters
}

// IsOwnTypeParameter: p is declared by owner (a class or type alias).
func IsOwnTypeParameter(p sema.TypeParamId, owner sema.ClassSymbol) bool {
	o, ok := p.Data().Owner.Get()
	return ok && (o.Kind == sema.OwnerClass || o.Kind == sema.OwnerTypeAlias) && o.Class == owner
}
