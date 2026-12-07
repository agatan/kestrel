// Package towerdata is the tower data context of body resolution: implicit receivers, context
// parameters, local scopes and the non-local scopes visible at a point of a body. Port of
// crates/kestrel_resolve/src/tower_data (ImplicitReceiverUtils.kt, FirReceivers.kt,
// ImplicitValue.kt, ImplicitValueStorage.kt, FirLocalScope.kt upstream).
//
// Upstream uses persistent collections so that snapshots are cheap. Here a context is a value
// over shared slices: the Add methods return a new context (copying a few slice headers and
// the one slice they extend), and a context is copied in O(1) for snapshots. Implicit values
// are pointers with a mutable type so that DFA can apply smart casts to them, exactly like the
// mutable ImplicitValue objects upstream; CreateSnapshot(false) freezes copies.
package towerdata

import (
	"iter"
	"sync"

	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// BoundKind is the kind of symbol an implicit value is bound to.
type BoundKind uint8

const (
	// BoundClass: ImplicitDispatchReceiverValue / InaccessibleImplicitReceiverValue.
	BoundClass BoundKind = iota
	// BoundExtensionReceiver: the receiver parameter of Owner.
	BoundExtensionReceiver
	// BoundContextParameter: the context parameter Parameter of Owner.
	BoundContextParameter
)

// BoundSymbol is the symbol an implicit value is bound to (FirThisOwnerSymbol / context
// parameter symbol).
type BoundSymbol struct {
	Kind      BoundKind
	Class     sema.ClassSymbol
	Owner     sema.CallableSymbol
	Parameter sema.CallableSymbol
}

// Owner is a declaration that introduces implicit values (Class or Callable).
type Owner struct {
	Class    sema.ClassSymbol
	Callable sema.CallableSymbol
}

// ContainingDeclarationIfParameter is containingDeclarationIfParameter() (also
// ImplicitReceiverValue.referencedMemberSymbol).
func (b BoundSymbol) ContainingDeclarationIfParameter() Owner {
	if b.Kind == BoundClass {
		return Owner{Class: b.Class}
	}
	return Owner{Callable: b.Owner}
}

// ValueKind is the ImplicitValue subclass.
type ValueKind uint8

const (
	DispatchReceiver ValueKind = iota
	ExtensionReceiver
	// Inaccessible is InaccessibleImplicitReceiverValue (InaccessibleKind).
	Inaccessible
	ScriptOrSnippet
	ContextParameter
)

// ImplicitValue is ImplicitValue (ImplicitReceiverValue for every kind but ContextParameter).
type ImplicitValue struct {
	Kind             ValueKind
	InaccessibleKind hir.InaccessibleReceiverKind
	Bound            BoundSymbol
	originalType     sema.TypeId
	ty               sema.TypeId
	mutable          bool
	// Source is receiverExpression.source: the declaration that introduced the value.
	Source sema.Source
	// scope is the implicitScope of the original type (computed once).
	scope       memberscope.TypeScope
	scopeLoaded bool
	// receiver and typed are the call resolver's values made from v (see Memo, TypedMemo).
	receiver  any
	typed     any
	typedType sema.TypeId
}

// Memo is f(), made once per value (the call resolver's receiver value of v: v is used by one
// goroutine at a time, as its implicit scope).
func (v *ImplicitValue) Memo(f func() any) any {
	if v.receiver == nil {
		v.receiver = f()
	}
	return v.receiver
}

// TypedMemo is f(), made again only when the type of v changed (a smart cast).
func (v *ImplicitValue) TypedMemo(f func() any) any {
	if v.typed == nil || v.typedType != v.ty {
		v.typed, v.typedType = f(), v.ty
	}
	return v.typed
}

func newValue(kind ValueKind, bound BoundSymbol, ty sema.TypeId, source sema.Source) *ImplicitValue {
	return &ImplicitValue{Kind: kind, Bound: bound, originalType: ty, ty: ty, mutable: true, Source: source}
}

// NewDispatchReceiver is ImplicitDispatchReceiverValue(boundSymbol, type).
func NewDispatchReceiver(c sema.ClassSymbol, ty sema.TypeId, source sema.Source) *ImplicitValue {
	return newValue(DispatchReceiver, BoundSymbol{Kind: BoundClass, Class: c}, ty, source)
}

// NewExtensionReceiver is ImplicitExtensionReceiverValue(receiverParameterSymbol, type).
func NewExtensionReceiver(owner sema.CallableSymbol, ty sema.TypeId, source sema.Source) *ImplicitValue {
	return newValue(ExtensionReceiver, BoundSymbol{Kind: BoundExtensionReceiver, Owner: owner}, ty, source)
}

// NewInaccessible is InaccessibleImplicitReceiverValue(boundSymbol, type, kind).
func NewInaccessible(c sema.ClassSymbol, ty sema.TypeId, kind hir.InaccessibleReceiverKind, source sema.Source) *ImplicitValue {
	v := newValue(Inaccessible, BoundSymbol{Kind: BoundClass, Class: c}, ty, source)
	v.InaccessibleKind = kind
	return v
}

// NewContextParameter is ImplicitContextParameterValue(parameterSymbol, type).
func NewContextParameter(parameter, owner sema.CallableSymbol, ty sema.TypeId, source sema.Source) *ImplicitValue {
	return newValue(ContextParameter, BoundSymbol{Kind: BoundContextParameter, Parameter: parameter, Owner: owner}, ty, source)
}

// Type is the (possibly smart cast) type.
func (v *ImplicitValue) Type() sema.TypeId { return v.ty }

func (v *ImplicitValue) OriginalType() sema.TypeId { return v.originalType }

func (v *ImplicitValue) IsReceiver() bool { return v.Kind != ContextParameter }

// ProducesInapplicableCandidate is ImplicitReceiverValue.producesInapplicableCandidate().
func (v *ImplicitValue) ProducesInapplicableCandidate() bool {
	return v.Kind == Inaccessible && !v.InaccessibleKind.ProducesApplicableCandidate()
}

func (v *ImplicitValue) IsInaccessible() bool { return v.Kind == Inaccessible }

// UpdateTypeFromSmartcast is updateTypeFromSmartcast(type) (replaceImplicitValueType).
func (v *ImplicitValue) UpdateTypeFromSmartcast(ty sema.TypeId) {
	if !v.mutable {
		panic("towerdata: cannot update the type of an immutable implicit value snapshot")
	}
	v.ty = ty
}

// ImplicitScope is implicitScope: type.scope(DoNothing, STATUS) (smart cast types are not
// cached).
func (v *ImplicitValue) ImplicitScope(ss *memberscope.ScopeSession) memberscope.TypeScope {
	if v.ty != v.originalType {
		return ss.TypeScope(v.ty, memberscope.CalculatorDoNothing)
	}
	if !v.scopeLoaded {
		v.scope, v.scopeLoaded = ss.TypeScope(v.originalType, memberscope.CalculatorDoNothing), true
	}
	return v.scope
}

// CreateSnapshot is createSnapshot(keepMutable).
func (v *ImplicitValue) CreateSnapshot(keepMutable bool) *ImplicitValue {
	return &ImplicitValue{Kind: v.Kind, InaccessibleKind: v.InaccessibleKind, Bound: v.Bound, originalType: v.originalType, ty: v.ty,
		mutable: keepMutable, Source: v.Source}
}

func (v *ImplicitValue) String() string {
	return fmt.Sprintf("%d(%+v: %s)", v.Kind, v.Bound, sema.RenderType(v.ty))
}

// ----------------------------------------------------------------------------- local scope

type named[T any] struct {
	Name  sema.Name
	Value T
}

// appended is a copy of xs with ys appended (the persistent `adding`).
func appended[T any](xs []T, ys ...T) []T {
	out := make([]T, len(xs), len(xs)+len(ys))
	copy(out, xs)
	return append(out, ys...)
}

func put[T any](list []named[T], name sema.Name, v T, replace bool) []named[T] {
	out := make([]named[T], 0, len(list)+1)
	for _, x := range list {
		if !replace || x.Name != name {
			out = append(out, x)
		}
	}
	return append(out, named[T]{name, v})
}

// LocalScope is FirLocalScope: local variables, functions and classes declared so far in a
// block (an immutable value).
type LocalScope struct {
	properties, functions []named[sema.CallableSymbol]
	classifiers           []named[sema.ClassSymbol]
	id                    *byte // identity of the scope value (same)
}

func NewLocalScope() LocalScope { return LocalScope{id: new(byte)} }

func (s LocalScope) with(f func(*LocalScope)) LocalScope {
	f(&s)
	s.id = new(byte)
	return s
}

// StoreClassOrTypeAlias is storeClassOrTypeAlias.
func (s LocalScope) StoreClassOrTypeAlias(name sema.Name, c sema.ClassSymbol) LocalScope {
	return s.with(func(x *LocalScope) { x.classifiers = put(x.classifiers, name, c, true) })
}

// StoreFunction is storeFunction.
func (s LocalScope) StoreFunction(name sema.Name, f sema.CallableSymbol) LocalScope {
	return s.with(func(x *LocalScope) { x.functions = put(x.functions, name, f, false) })
}

// StoreVariable is storeVariable.
func (s LocalScope) StoreVariable(name sema.Name, v sema.CallableSymbol) LocalScope {
	return s.with(func(x *LocalScope) { x.properties = put(x.properties, name, v, true) })
}

// StoreBackingField is storeBackingField: the backing field under the name `field`.
func (s LocalScope) StoreBackingField(f sema.CallableSymbol) LocalScope {
	return s.StoreVariable(sema.NewName("field"), f)
}

func (s LocalScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	for _, x := range s.functions {
		if x.Name == name {
			p(x.Value)
		}
	}
}

func (s LocalScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	for _, x := range s.properties {
		if x.Name == name {
			p(x.Value)
			return
		}
	}
}

func (s LocalScope) ProcessClassifiersByName(name sema.Name, p func(sema.ClassSymbol)) {
	for _, x := range s.classifiers {
		if x.Name == name {
			p(x.Value)
			return
		}
	}
}

// Classifiers are the local classes and type aliases.
func (s LocalScope) Classifiers() []named[sema.ClassSymbol] { return s.classifiers }

func (s LocalScope) MayContainName(name sema.Name) bool {
	for _, x := range s.properties {
		if x.Name == name {
			return true
		}
	}
	for _, x := range s.functions {
		if x.Name == name {
			return true
		}
	}
	for _, x := range s.classifiers {
		if x.Name == name {
			return true
		}
	}
	return false
}

func (s LocalScope) same(o LocalScope) bool { return s.id == o.id }

// ----------------------------------------------------------------------------- scopes

// ScopeKind is the kind of a tower scope.
type ScopeKind uint8

const (
	// ClassifierScope: importing, package member, nested classifier and type parameter scopes.
	ClassifierScope ScopeKind = iota + 1
	// LocalScopeKind: FirLocalScope.
	LocalScopeKind
	// MemberScope: static and nested classifier scopes of classes, companion static scopes.
	MemberScope
)

// Scope is a FirScope in a tower data element (Kind 0: none).
type Scope struct {
	Kind       ScopeKind
	Classifier *resolver.Scope
	// Local is the local scope (immutable: a changed scope is a new value).
	Local  *LocalScope
	Member memberscope.NamesAwareScope
}

// ----------------------------------------------------------------------------- elements

// Element is FirTowerDataElement: exactly one of a scope (possibly with a static scope owner),
// an implicit receiver or a context parameter group.
type Element struct {
	Scope                                 Scope
	ImplicitReceiver                      *ImplicitValue
	ContextParameterGroup                 []*ImplicitValue
	StaticScopeOwnerSymbol                sema.ClassSymbol
	IsLocal                               bool
	IsAllowedAsCompanionExtensionReceiver bool
}

// OfScope is FirScope.asTowerDataElement(isLocal).
func OfScope(s Scope, isLocal bool) Element {
	return Element{Scope: s, IsLocal: isLocal, IsAllowedAsCompanionExtensionReceiver: true}
}

// OfReceiver is ImplicitReceiverValue.asTowerDataElement().
func OfReceiver(r *ImplicitValue) Element {
	return Element{ImplicitReceiver: r, IsAllowedAsCompanionExtensionReceiver: true}
}

// ForStaticScopeLinking is FirScope.asTowerDataElementForStaticScopeLinking(owner).
func ForStaticScopeLinking(s Scope, owner sema.ClassSymbol) Element {
	return Element{Scope: s, StaticScopeOwnerSymbol: owner}
}

// ForStaticScope is FirRegularClassSymbol.asTowerDataElementForStaticScope(scope).
func ForStaticScope(owner sema.ClassSymbol, s Scope) Element {
	return Element{Scope: s, StaticScopeOwnerSymbol: owner, IsAllowedAsCompanionExtensionReceiver: true}
}

// valueMapper maps implicit values to their snapshots once (implicitValueCache).
type valueMapper struct {
	cache map[*ImplicitValue]*ImplicitValue
}

func (m *valueMapper) mapValue(v *ImplicitValue, keepMutable bool) *ImplicitValue {
	if s, ok := m.cache[v]; ok {
		return s
	}
	s := v.CreateSnapshot(keepMutable)
	m.cache[v] = s
	return s
}

func (e Element) createSnapshot(keepMutable bool, m *valueMapper) Element {
	if e.ImplicitReceiver != nil {
		e.ImplicitReceiver = m.mapValue(e.ImplicitReceiver, keepMutable)
	}
	if e.ContextParameterGroup != nil {
		g := make([]*ImplicitValue, len(e.ContextParameterGroup))
		for i, v := range e.ContextParameterGroup {
			g[i] = m.mapValue(v, keepMutable)
		}
		e.ContextParameterGroup = g
	}
	return e
}

// ElementsForClass is TowerElementsForClass (built by body resolution).
type ElementsForClass struct {
	ThisReceiver           *ImplicitValue
	StaticScope            Scope
	StaticScopeOwnerSymbol sema.ClassSymbol
	CompanionReceiver      *ImplicitValue
	CompanionStaticScope   Scope
	// SuperClassesStaticsAndCompanionReceivers are ordered from inner to outer scopes.
	SuperClassesStaticsAndCompanionReceivers []Element
}

func (t *ElementsForClass) HasStaticScopeOrOwnerSymbol() bool {
	return t.StaticScope.Kind != 0 || t.StaticScopeOwnerSymbol != 0
}

// ----------------------------------------------------------------------------- storage

// ValueStorage is ImplicitValueStorage.
type ValueStorage struct {
	receiverStack    pslice[*ImplicitValue]
	receiversByLabel []named[*ImplicitValue]
	// values are implicitValuesBySymbol (insertion order; a symbol re-added replaces its value
	// in place).
	values []*ImplicitValue
}

// ImplicitReceivers are implicitReceivers (outermost first).
func (s *ValueStorage) ImplicitReceivers() []*ImplicitValue { return s.receiverStack.view() }

// ImplicitValues are the receivers and context parameters, outermost first.
func (s *ValueStorage) ImplicitValues() []*ImplicitValue { return s.values }

func putValue(values []*ImplicitValue, v *ImplicitValue) []*ImplicitValue {
	out := make([]*ImplicitValue, len(values), len(values)+1)
	copy(out, values)
	for i, x := range out {
		if x.Bound == v.Bound {
			out[i] = v
			return out
		}
	}
	return append(out, v)
}

// AddImplicitReceiver is addImplicitReceiver(name, value) (name 0: none).
func (s ValueStorage) AddImplicitReceiver(name sema.Name, v *ImplicitValue) ValueStorage {
	r := ValueStorage{receiverStack: s.receiverStack.with(v), receiversByLabel: s.receiversByLabel, values: putValue(s.values, v)}
	if name != 0 {
		exists := false
		for _, x := range s.receiversByLabel {
			if x.Name == name && x.Value == v {
				exists = true
			}
		}
		if !exists {
			r.receiversByLabel = appended(s.receiversByLabel, named[*ImplicitValue]{name, v})
		}
	}
	return r
}

// AddAllContexts is addAllContexts(contextParameters).
func (s ValueStorage) AddAllContexts(cs []*ImplicitValue) ValueStorage {
	for _, c := range cs {
		s.values = putValue(s.values, c)
	}
	return s
}

// Get is get(name): the receivers of this@name (name 0: the last receiver).
func (s *ValueStorage) Get(name sema.Name) []*ImplicitValue {
	if name == 0 {
		for i := len(s.receiverStack.items) - 1; i >= 0; i-- {
			if !s.receiverStack.items[i].ProducesInapplicableCandidate() {
				return []*ImplicitValue{s.receiverStack.items[i]}
			}
		}
		if n := len(s.receiverStack.items); n > 0 {
			return []*ImplicitValue{s.receiverStack.items[n-1]}
		}
		return nil
	}
	var all, applicable []*ImplicitValue
	for _, x := range s.receiversByLabel {
		if x.Name == name {
			all = append(all, x.Value)
			if !x.Value.ProducesInapplicableCandidate() {
				applicable = append(applicable, x.Value)
			}
		}
	}
	if len(applicable) == 0 {
		return all
	}
	return applicable
}

// LastDispatchReceiver is lastDispatchReceiver().
func (s *ValueStorage) LastDispatchReceiver() *ImplicitValue {
	for i := len(s.receiverStack.items) - 1; i >= 0; i-- {
		if s.receiverStack.items[i].Kind == DispatchReceiver {
			return s.receiverStack.items[i]
		}
	}
	return nil
}

// ReplaceImplicitValueType is replaceImplicitValueType(symbol, type).
func (s *ValueStorage) ReplaceImplicitValueType(b BoundSymbol, ty sema.TypeId) {
	for _, v := range s.values {
		if v.Bound == b {
			v.UpdateTypeFromSmartcast(ty)
			return
		}
	}
	panic(fmt.Sprintf("towerdata: no implicit value for %+v", b))
}

func (s *ValueStorage) createSnapshot(keepMutable bool, m *valueMapper) ValueStorage {
	r := ValueStorage{receiverStack: pslices(make([]*ImplicitValue, len(s.receiverStack.items))), receiversByLabel: make([]named[*ImplicitValue], len(s.receiversByLabel)),
		values: make([]*ImplicitValue, len(s.values))}
	for i, v := range s.receiverStack.items {
		r.receiverStack.items[i] = m.mapValue(v, keepMutable)
	}
	for i, v := range s.receiversByLabel {
		r.receiversByLabel[i] = named[*ImplicitValue]{v.Name, m.mapValue(v.Value, keepMutable)}
	}
	for i, v := range s.values {
		r.values[i] = m.mapValue(v, keepMutable)
	}
	return r
}

// LocalVariableScopeStorage is LocalVariableScopeStorage (CacheLocalVariableScopes): the member
// scopes of local variable receivers, reused per (data flow variable, type). Every
// addLocalVariable starts an empty cache for its symbol; derived contexts share it.
type LocalVariableScopeStorage struct {
	variables []localVariableScopes
}

type localVariableScopes struct {
	symbol sema.CallableSymbol
	scopes *scopeCache
}

// scopeCache is the cache of one local variable. Derived contexts and snapshots share it, and
// snapshots may be resolved concurrently (lambdas analyzed in parallel), so it is locked.
type scopeCache struct {
	mu sync.Mutex
	m  map[scopeKey]memberscope.TypeScope
}

// scopeKey is (data flow variable, type); the variable is an opaque comparable value of DFA.
type scopeKey struct {
	variable any
	ty       sema.TypeId
}

func (s LocalVariableScopeStorage) addLocalVariable(symbol sema.CallableSymbol) LocalVariableScopeStorage {
	return LocalVariableScopeStorage{appended(s.variables, localVariableScopes{symbol, &scopeCache{m: map[scopeKey]memberscope.TypeScope{}}})}
}

// GetScope is getScope(receiverValue, getDataFlowVariable): compute() unless the receiver is a
// stored local variable (symbol, 0: none) with a data flow variable (variable, nil: none).
func (s *LocalVariableScopeStorage) GetScope(symbol sema.CallableSymbol, variable func() any, ty sema.TypeId, compute func() memberscope.TypeScope) memberscope.TypeScope {
	if symbol == 0 {
		return compute()
	}
	var scopes *scopeCache
	for i := len(s.variables) - 1; i >= 0; i-- {
		if s.variables[i].symbol == symbol {
			scopes = s.variables[i].scopes
			break
		}
	}
	if scopes == nil {
		return compute()
	}
	v := variable()
	if v == nil {
		return compute()
	}
	key := scopeKey{v, ty}
	scopes.mu.Lock()
	scope, ok := scopes.m[key]
	scopes.mu.Unlock()
	if ok {
		return scope
	}
	// compute runs unlocked (it may resolve other receivers); a concurrent computation of the
	// same key stores the same scope (scopes of a type are themselves cached).
	scope = compute()
	scopes.mu.Lock()
	if existing, ok := scopes.m[key]; ok {
		scope = existing
	} else {
		scopes.m[key] = scope
	}
	scopes.mu.Unlock()
	return scope
}

// ----------------------------------------------------------------------------- context

// Context is FirTowerDataContext (a value; the zero value is the empty context).
type Context struct {
	elements                   plist[Element]
	Values                     ValueStorage
	classesUnderInitialization []sema.ClassSymbol
	localScopes                plist[LocalScope]
	nonLocalElements           plist[Element]
	LocalVariableScopes        LocalVariableScopeStorage
}

// ElementsInnerFirst are towerDataElements, innermost first.
func (c *Context) ElementsInnerFirst() iter.Seq[*Element] { return c.elements.innerFirst() }

// NonLocalInnerFirst are nonLocalTowerDataElements, innermost first.
func (c *Context) NonLocalInnerFirst() iter.Seq[*Element] { return c.nonLocalElements.innerFirst() }

// NonLocalCount is the number of nonLocalTowerDataElements.
func (c *Context) NonLocalCount() int { return c.nonLocalElements.Len() }

// LocalScopesInnerFirst are localScopes, innermost first.
func (c *Context) LocalScopesInnerFirst() iter.Seq[*LocalScope] { return c.localScopes.innerFirst() }

// LastLocalScope is localScopes.lastOrNull() (false: none).
func (c *Context) LastLocalScope() (*LocalScope, bool) { return c.localScopes.innermost() }

// ClassesUnderInitialization are classesUnderInitialization.
func (c *Context) ClassesUnderInitialization() []sema.ClassSymbol {
	return c.classesUnderInitialization
}

// ImplicitReceivers is implicitReceiverStack.
func (c *Context) ImplicitReceivers() []*ImplicitValue { return c.Values.ImplicitReceivers() }

func (c Context) replaceLastLocalScope(n LocalScope) Context {
	old, ok := c.localScopes.innermost()
	if !ok {
		panic("towerdata: no local scope to replace")
	}
	locals, node := plist[LocalScope]{top: c.localScopes.top.next, n: c.localScopes.n - 1}.push(n)
	elements, ok := c.elements.replacedInnermost(func(e *Element) bool {
		return e.Scope.Kind == LocalScopeKind && e.Scope.Local.same(*old)
	}, localScopeElement(&node.v))
	if !ok {
		panic("towerdata: local scope not in the tower data elements")
	}
	c.elements, c.localScopes = elements, locals
	return c
}

// localScopeElement is the element of a local scope (s points into the localScopes node).
func localScopeElement(s *LocalScope) Element {
	return OfScope(Scope{Kind: LocalScopeKind, Local: s}, true)
}

// AddLocalVariable is addLocalVariable(variable).
func (c Context) AddLocalVariable(name sema.Name, symbol sema.CallableSymbol) Context {
	last, ok := c.localScopes.innermost()
	if !ok {
		return c
	}
	r := c.replaceLastLocalScope(last.StoreVariable(name, symbol))
	r.LocalVariableScopes = c.LocalVariableScopes.addLocalVariable(symbol)
	return r
}

// SetLastLocalScope is setLastLocalScope(newLastScope).
func (c Context) SetLastLocalScope(n LocalScope) Context { return c.replaceLastLocalScope(n) }

// AddNonLocalTowerDataElements is addNonLocalTowerDataElements(newElements).
func (c Context) AddNonLocalTowerDataElements(es []Element) Context {
	storage := c.Values
	for _, e := range es {
		if e.ImplicitReceiver != nil {
			storage = storage.AddImplicitReceiver(0, e.ImplicitReceiver)
		}
	}
	for _, e := range es {
		if e.ContextParameterGroup != nil {
			storage = storage.AddAllContexts(e.ContextParameterGroup)
		}
	}
	for _, e := range es {
		c.elements, _ = c.elements.push(e)
		c.nonLocalElements, _ = c.nonLocalElements.push(e)
	}
	c.Values = storage
	return c
}

// AddLocalScope is addLocalScope(localScope).
func (c Context) AddLocalScope(s LocalScope) Context {
	locals, node := c.localScopes.push(s)
	c.elements, _ = c.elements.push(localScopeElement(&node.v))
	c.localScopes = locals
	return c
}

// AddReceiver is addReceiver(name, implicitReceiverValue) (name 0: none).
func (c Context) AddReceiver(name sema.Name, r *ImplicitValue) Context {
	e := OfReceiver(r)
	c.elements, _ = c.elements.push(e)
	c.Values = c.Values.AddImplicitReceiver(name, r)
	c.nonLocalElements, _ = c.nonLocalElements.push(e)
	return c
}

// AddReceiverIfNotNull is addReceiverIfNotNull.
func (c Context) AddReceiverIfNotNull(name sema.Name, r *ImplicitValue) Context {
	if r == nil {
		return c
	}
	return c.AddReceiver(name, r)
}

// AddContextGroups is addContextGroups(contextParameterGroup).
func (c Context) AddContextGroups(group []*ImplicitValue) Context {
	if len(group) == 0 {
		return c
	}
	e := Element{ContextParameterGroup: group, IsAllowedAsCompanionExtensionReceiver: true}
	c.Values = c.Values.AddAllContexts(group)
	c.elements, _ = c.elements.push(e)
	c.nonLocalElements, _ = c.nonLocalElements.push(e)
	return c
}

// AddAnonymousInitializer is addAnonymousInitializer: class is its containing class.
func (c Context) AddAnonymousInitializer(class sema.ClassSymbol) Context {
	c.classesUnderInitialization = appended(c.classesUnderInitialization, class)
	return c
}

// AddNonLocalScopeIfNotNull is addNonLocalScopeIfNotNull (Kind 0: none).
func (c Context) AddNonLocalScopeIfNotNull(s Scope) Context {
	if s.Kind == 0 {
		return c
	}
	return c.AddNonLocalScope(s)
}

// AddNonLocalScope is addNonLocalScope(scope).
func (c Context) AddNonLocalScope(s Scope) Context {
	return c.addNonLocalScopeElements(OfScope(s, false))
}

func (c Context) addNonLocalScopeElements(es ...Element) Context {
	for _, e := range es {
		c.elements, _ = c.elements.push(e)
		c.nonLocalElements, _ = c.nonLocalElements.push(e)
	}
	return c
}

// AddCompanionAndStaticScopes is addCompanionAndStaticScopes(towerElementsForClass).
func (c Context) AddCompanionAndStaticScopes(t *ElementsForClass) Context {
	forStatic := Element{Scope: t.StaticScope, StaticScopeOwnerSymbol: t.StaticScopeOwnerSymbol, IsAllowedAsCompanionExtensionReceiver: true}
	switch {
	case t.CompanionStaticScope.Kind != 0 && t.HasStaticScopeOrOwnerSymbol():
		return c.addNonLocalScopeElements(OfScope(t.CompanionStaticScope, false), forStatic)
	case t.CompanionStaticScope.Kind != 0:
		return c.AddNonLocalScope(t.CompanionStaticScope)
	case t.HasStaticScopeOrOwnerSymbol():
		return c.addNonLocalScopeElements(forStatic)
	}
	return c
}

// CreateSnapshot is createSnapshot(keepMutable).
func (c Context) CreateSnapshot(keepMutable bool) Context {
	m := &valueMapper{map[*ImplicitValue]*ImplicitValue{}}
	r := c
	r.elements = snapshotElements(c.elements, keepMutable, m)
	r.Values = c.Values.createSnapshot(keepMutable, m)
	r.nonLocalElements = snapshotElements(c.nonLocalElements, keepMutable, m)
	return r
}

// snapshotElements is the elements with their implicit values snapshotted. The outer elements
// without values (file and class scopes) keep their nodes; the rest are relinked.
func snapshotElements(l plist[Element], keepMutable bool, m *valueMapper) plist[Element] {
	var buf [32]*pnode[Element]
	nodes := buf[:0]
	keep := 0 // nodes[keep:] carry no implicit value
	for n := l.top; n != nil; n = n.next {
		nodes = append(nodes, n)
		if n.v.ImplicitReceiver != nil || n.v.ContextParameterGroup != nil {
			keep = len(nodes)
		}
	}
	if keep == 0 {
		return l
	}
	var rest *pnode[Element]
	if keep < len(nodes) {
		rest = nodes[keep]
	}
	// Snapshot outermost first: implicit values map in the same order as before.
	for i := keep - 1; i >= 0; i-- {
		rest = &pnode[Element]{v: nodes[i].v.createSnapshot(keepMutable, m), next: rest}
	}
	return plist[Element]{rest, l.n}
}

// ReplaceTowerDataElements is replaceTowerDataElements(towerDataElements, nonLocalTowerDataElements).
func (c Context) ReplaceTowerDataElements(elements, nonLocal []Element) Context {
	c.elements, c.nonLocalElements = plistOf(elements), plistOf(nonLocal)
	return c
}
