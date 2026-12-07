package calls

// Port of TowerLevels.kt, TowerLevelHandler.kt and ConstructorProcessing.kt via
// crates/kestrel_resolve/src/calls/tower/levels.rs. Not supported yet: backing field candidates of
// `field`, companion extensions and FirActualizingScope.

import (
	"fmt"
	"sync"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// processResult is ProcessResult (true: Found, false: ScopeEmpty).
type processResult bool

const (
	resultFound      processResult = true
	resultScopeEmpty processResult = false
)

// receiverValue is ReceiverValue: ExpressionReceiverValue (Implicit nil) or
// ImplicitReceiverValue.
type receiverValue struct {
	Explicit ExplicitReceiver
	Implicit *towerdata.ImplicitValue
	// atom is the expression receiver's atom, made once (atoms never change).
	atom *AtomExpr
}

func expressionReceiver(r ExplicitReceiver) *receiverValue { return &receiverValue{Explicit: r} }

// implicitReceiver is the receiver value of v, made once (receiver values never change).
func implicitReceiver(v *towerdata.ImplicitValue) *receiverValue {
	return v.Memo(func() any { return &receiverValue{Implicit: v} }).(*receiverValue)
}

// atomExpr is receiverExpression.
func (r *receiverValue) atomExpr() *AtomExpr {
	switch {
	case r.Implicit != nil:
		// Shared while the value's type is the same (atoms never change).
		v := r.Implicit
		return v.TypedMemo(func() any { return &AtomExpr{Kind: AtomExprImplicit, Value: v, Type: v.Type()} }).(*AtomExpr)
	case r.atom != nil:
		return r.atom
	case r.Explicit.IsStub:
		r.atom = &AtomExpr{Kind: AtomExprStub, Type: r.Explicit.StubType, Source: r.Explicit.StubSource}
		return r.atom
	}
	r.atom = &AtomExpr{Kind: AtomExprBody, Expr: r.Explicit.Expr}
	return r.atom
}

// typeOf is type.
func (r *receiverValue) typeOf(h Host) sema.TypeId {
	switch {
	case r.Implicit != nil:
		return r.Implicit.Type()
	case r.Explicit.IsStub:
		return r.Explicit.StubType
	}
	return h.ResolvedType(r.Explicit.Expr)
}

// memberScope is the scope DispatchReceiverMemberScopeTowerLevel.processMembers looks members up
// in: with CacheLocalVariableScopes, cachedScopeIfAvailable() of expression receivers (the scope
// of the implicit receiver an explicit `this` refers to, or the cached scope of a local
// variable), else scope().
func (r *receiverValue) memberScope(h Host) memberscope.TypeScope {
	if r.Implicit != nil || r.Explicit.IsStub || !h.Session().Supports(ts.CacheLocalVariableScopes) {
		return r.scope(h)
	}
	e := r.Explicit.Expr
	if k := h.ExprKind(e); k.Tag == ExprThisReceiver && k.Bound != nil {
		// implicitValueStorage.getBySymbol(boundSymbol)?.scope(): the receiver value of the
		// current context, whose scope is computed once.
		for _, v := range h.TowerDataContext().Values.ImplicitValues() {
			b := v.Bound
			if (b.Kind == towerdata.BoundClass && k.Bound.Kind == hir.ThisClass && b.Class == k.Bound.Class) ||
				(b.Kind == towerdata.BoundExtensionReceiver && k.Bound.Kind == hir.ThisExtensionReceiver && b.Owner == k.Bound.Callable) {
				return v.ImplicitScope(h.Session().Scopes)
			}
		}
	}
	return h.TowerDataContext().LocalVariableScopes.GetScope(h.ResolvedVariableOf(e), func() any { return h.DataFlowVariable(e) }, h.ResolvedType(e),
		func() memberscope.TypeScope { return r.scope(h) })
}

// scope is scope().
func (r *receiverValue) scope(h Host) memberscope.TypeScope {
	ss := h.Session().Scopes
	switch {
	case r.Implicit != nil:
		return r.Implicit.ImplicitScope(ss)
	case r.Explicit.IsStub:
		return ss.TypeScope(r.Explicit.StubType, memberscope.CalculatorDoNothing)
	}
	e := r.Explicit.Expr
	if k := h.ExprKind(e); k.Tag == ExprCheckNotNull {
		e = k.Original
	}
	// FirSmartCastExpression.smartcastScope: the scope of the smart cast type, or of
	// smartcastTypeWithoutNullableNothing when the smart cast type is Nothing?.
	t := h.ResolvedType(e)
	if k := h.ExprKind(e); k.Tag == ExprSmartCast && k.SmartcastType.Kind() != sema.KError {
		smartcastType := k.SmartcastTypeWithoutNullableNothing
		if !k.IsStable {
			// FirUnstableSmartcastTypeScope: members of the smart cast type are found, and
			// rejected by CheckDispatchReceiver.
			if smartcastType == 0 {
				smartcastType = k.SmartcastType
			}
			s := ss.TypeScope(smartcastType, memberscope.CalculatorDoNothing)
			o := ss.TypeScope(h.ResolvedType(k.Original), memberscope.CalculatorDoNothing)
			switch {
			case s != nil && o != nil:
				return memberscope.UnstableSmartcastScope(s, o)
			case o == nil:
				return s
			}
			return o
		}
		if smartcastType == 0 {
			smartcastType = h.ResolvedType(e)
		}
		t = smartcastType
	}
	if t.Kind() == sema.KIntegerLiteral {
		return integerConstantOperatorScope(ss, t)
	}
	return ss.TypeScope(t, memberscope.CalculatorDoNothing)
}

// originalIfStableSmartCast is getOriginalReceiverExpressionIfStableSmartCast (nil: none).
func (r *receiverValue) originalIfStableSmartCast(h Host) *AtomExpr {
	switch {
	case r.Implicit != nil:
		if r.Implicit.Type() != r.Implicit.OriginalType() {
			return &AtomExpr{Kind: AtomExprImplicit, Value: r.Implicit, Type: r.Implicit.OriginalType()}
		}
	case !r.Explicit.IsStub:
		if k := h.ExprKind(r.Explicit.Expr); k.Tag == ExprSmartCast && k.IsStable {
			return &AtomExpr{Kind: AtomExprBody, Expr: k.Original}
		}
	}
	return nil
}

// constructorFilter is ConstructorFilter.
type constructorFilter uint8

const (
	filterOnlyInner constructorFilter = iota
	filterOnlyNested
	filterBoth
)

func (f constructorFilter) accepts(inner bool) bool {
	switch f {
	case filterOnlyInner:
		return inner
	case filterOnlyNested:
		return !inner
	}
	return true
}

type levelScopeKind uint8

const (
	levelScopeLocal levelScopeKind = iota
	levelScopeNonLocal
	levelScopeOwn
)

// levelScope is the scope of a scope-based level: a scope of the task's tower data by position,
// or a scope of the level's own.
type levelScope struct {
	Kind  levelScopeKind
	Index uint32
	Own   *towerdata.Scope
}

// staticsReceiver is the ExpressionReceiverValue of statics: an explicit qualifier or an implicit
// qualifier of a class (materialized only when a static candidate uses it).
type staticsReceiver struct {
	Explicit ExplicitReceiver
	Class    sema.ClassSymbol // non-0: ImplicitQualifier
}

type towerLevelKind uint8

const (
	levelDispatchReceiverMember towerLevelKind = iota
	levelScopeBased
)

// towerLevel is a tower level (DispatchReceiverMemberScopeTowerLevel or ScopeBasedTowerLevel).
type towerLevel struct {
	Kind                   towerLevelKind
	DispatchReceiver       *receiverValue
	GivenExtensionReceiver *receiverValue
	SkipSynthetics         bool
	Scope                  levelScope
	WithHideMembersOnly    bool
	ConstructorFilter      constructorFilter
	StaticsReceiver        *staticsReceiver
}

// levelCandidate is the TowerLevelProcessor output: the candidate data before createCandidate.
type levelCandidate struct {
	Symbol                                   CandidateSymbol
	DispatchReceiver, GivenExtensionReceiver *AtomExpr
	Scope                                    OriginScope
	ObjectsByName                            bool
	IsFromOriginalTypeInPresenceOfSmartCast  bool
}

type levelConsumer func(c levelCandidate) inference.CandidateApplicability

func hasExtensionReceiver(s sema.CallableSymbol) bool { return receiverTypeOf(s) != 0 }

func isFunctionSymbol(s sema.CallableSymbol) bool {
	k := s.Kind()
	return k == sema.CallableFunction || k == sema.CallableConstructor
}

func isVariableSymbol(s sema.CallableSymbol) bool {
	switch s.Kind() {
	case sema.CallableProperty, sema.CallableField, sema.CallableEnumEntry, sema.CallableLocalVariable, sema.CallableValueParameter, sema.CallableSyntheticProperty:
		return true
	}
	return false
}

type importedCallable struct {
	symbol       sema.CallableSymbol
	importedFrom sema.ClassSymbol
}

// callableCollector collects the callables of tower scopes; its processors are created once
// per collector (a func value passed to a scope escapes), and collectors are pooled.
type callableCollector struct {
	out       []importedCallable
	functions bool
	add       func(sema.CallableSymbol)
	addFrom   func(sema.CallableSymbol, sema.ClassSymbol)
	// owner, ownerSub: the first class (and its substitutor) found by findOwner.
	owner     sema.ClassSymbol
	ownerSub  *memberscope.Substitutor
	findOwner func(memberscope.ClassifierSymbol, *memberscope.Substitutor)
}

// callableCollectors are the collectors of finished resolutions (towerResolver.release).
var callableCollectors = sync.Pool{New: func() any { return newCallableCollector() }}

func newCallableCollector() *callableCollector {
	c := &callableCollector{}
	c.add = func(s sema.CallableSymbol) { c.out = append(c.out, importedCallable{s, 0}) }
	c.addFrom = func(s sema.CallableSymbol, from sema.ClassSymbol) {
		if (c.functions && isFunctionSymbol(s)) || (!c.functions && isVariableSymbol(s)) {
			c.out = append(c.out, importedCallable{s, from})
		}
	}
	c.findOwner = func(cl memberscope.ClassifierSymbol, sub *memberscope.Substitutor) {
		if c.owner == 0 && cl.Class != 0 {
			c.owner, c.ownerSub = cl.Class, sub
		}
	}
	return c
}

// collector takes the collector of the context (a nested level gets its own); give it back
// with releaseCollector.
func (t *towerContext) collector(functions bool) *callableCollector {
	c := t.freeCollector
	if c == nil {
		c = callableCollectors.Get().(*callableCollector)
	}
	t.freeCollector = nil
	c.out, c.functions = c.out[:0], functions
	return c
}

func (t *towerContext) releaseCollector(c *callableCollector) {
	clear(c.out)
	c.out = c.out[:0]
	c.owner, c.ownerSub = 0, nil
	if t.freeCollector != nil {
		callableCollectors.Put(c)
		return
	}
	t.freeCollector = c
}

// releaseCollectors returns the context's free collector to the pool (the resolution ended).
func (t *towerContext) releaseCollectors() {
	if t.freeCollector != nil {
		callableCollectors.Put(t.freeCollector)
		t.freeCollector = nil
	}
}

// towerScopeCallables collects the callables of a tower scope (functions or properties) with the
// class each member of an object or static was imported through.
func towerScopeCallables(t *towerContext, scope *towerdata.Scope, name sema.Name, c *callableCollector) {
	switch scope.Kind {
	case towerdata.LocalScopeKind:
		if c.functions {
			scope.Local.ProcessFunctionsByName(name, c.add)
		} else {
			scope.Local.ProcessPropertiesByName(name, c.add)
		}
	case towerdata.MemberScope:
		if c.functions {
			scope.Member.ProcessFunctionsByName(name, c.add)
		} else {
			scope.Member.ProcessPropertiesByName(name, c.add)
		}
	case towerdata.ClassifierScope:
		ss := t.h.Session()
		scope.Classifier.ProcessCallablesByName(ss.Resolver, ss.SessionId, ss.Scopes, name, c.addFrom)
	}
}

func originScopeOf(scope *towerdata.Scope) OriginScope {
	switch scope.Kind {
	case towerdata.LocalScopeKind:
		return OriginScope{Kind: OriginLocal}
	case towerdata.ClassifierScope:
		return OriginScope{Kind: OriginImporting, IsDefaultStar: scope.Classifier.Kind == resolver.ScopeDefaultStarImporting}
	}
	return OriginScope{Kind: OriginOther}
}

// handle is TowerLevelHandler.handleLevel for this level.
func (l *towerLevel) handle(names *towerDataElementsForName, t *towerContext, info *CallInfo, shouldStopResolve func() bool, consumer levelConsumer) processResult {
	switch info.CallKind {
	case KindVariableAccess:
		r := l.processCallablesByName(names, t, info, false, consumer)
		if !shouldStopResolve() && l.Kind == levelScopeBased && l.GivenExtensionReceiver == nil {
			// ProcessResult.plus: objects are processed even when properties were found.
			objects := l.processObjectsByName(names, t, info, consumer)
			r = r || objects
		}
		return r
	case KindFunction, KindCollectionLiteral:
		return l.processCallablesByName(names, t, info, true, consumer)
	case KindCallableReference:
		a := l.processCallablesByName(names, t, info, true, consumer)
		b := l.processCallablesByName(names, t, info, false, consumer)
		return a || b
	}
	panic(fmt.Sprintf("calls: unsupported call kind in tower resolver: %d", info.CallKind))
}

func (l *towerLevel) processCallablesByName(names *towerDataElementsForName, t *towerContext, info *CallInfo, functions bool, consumer levelConsumer) processResult {
	if l.Kind == levelDispatchReceiverMember {
		return processMembers(t, info, l.DispatchReceiver, l.GivenExtensionReceiver, l.SkipSynthetics, functions, consumer)
	}
	scope := names.scope(&l.Scope)
	c := t.collector(functions)
	if functions {
		processConstructorsByName(t, scope, info, l.ConstructorFilter, c.add)
	}
	towerScopeCallables(t, scope, info.Name, c)
	for _, x := range c.out {
		consumeCallableCandidate(t, scope, x.symbol, x.importedFrom, l.GivenExtensionReceiver, l.WithHideMembersOnly, l.StaticsReceiver, consumer)
	}
	found := len(c.out) != 0
	t.releaseCollector(c)
	return processResult(found)
}

func (l *towerLevel) processObjectsByName(names *towerDataElementsForName, t *towerContext, info *CallInfo, consumer levelConsumer) processResult {
	if l.Kind != levelScopeBased {
		return resultFound
	}
	scope := names.scope(&l.Scope)
	var classes []CandidateSymbol
	processClassifiersByName(t, scope, info.Name, func(c memberscope.ClassifierSymbol, _ *memberscope.Substitutor) {
		if c.Class != 0 {
			classes = append(classes, CandidateSymbol{Kind: SymbolClass, Class: c.Class})
		} else {
			classes = append(classes, CandidateSymbol{Kind: SymbolTypeParameter, Param: c.Param})
		}
	})
	for _, s := range classes {
		consumer(levelCandidate{Symbol: s, Scope: originScopeOf(scope), ObjectsByName: true})
	}
	return processResult(len(classes) != 0)
}

// processClassifiersByName is processClassifiersByName of a tower scope.
func processClassifiersByName(t *towerContext, scope *towerdata.Scope, name sema.Name, f func(memberscope.ClassifierSymbol, *memberscope.Substitutor)) {
	switch scope.Kind {
	case towerdata.ClassifierScope:
		ss := t.h.Session()
		scope.Classifier.ProcessClassifiersByNameWithSubstitution(ss.Resolver, ss.SessionId, name, func(c resolver.ScopeClassifier, s resolver.ScopeSubstitution) {
			sub := memberscope.EmptySubstitutor
			if !s.IsEmpty() {
				sub = s.ToScopeSubstitutor()
			}
			f(memberscope.ClassifierSymbol{Class: c.Class, Param: c.Param}, sub)
		})
	case towerdata.LocalScopeKind:
		scope.Local.ProcessClassifiersByName(name, func(c sema.ClassSymbol) { f(memberscope.ClassifierSymbol{Class: c}, memberscope.EmptySubstitutor) })
	case towerdata.MemberScope:
		scope.Member.ProcessClassifiersByNameWithSubstitution(name, f)
	}
}

// classifierCollector collects the classifiers whose constructors a scope level offers
// (FirTypeCandidateCollector); its processor is created once per context.
type classifierCollector struct {
	t          *towerContext
	filter     constructorFilter
	containing []sema.ClassSymbol
	collector  resolver.ClassCandidateCollector[*memberscope.Substitutor]
	process    func(memberscope.ClassifierSymbol, *memberscope.Substitutor)
}

// takeClassifierCollector takes the classifier collector of the context (a nested level gets its
// own); give it back with releaseClassifierCollector.
func (t *towerContext) takeClassifierCollector(filter constructorFilter) *classifierCollector {
	cc := t.freeClassifiers
	if cc == nil {
		cc = &classifierCollector{t: t}
		cc.process = func(c memberscope.ClassifierSymbol, sub *memberscope.Substitutor) {
			ss := cc.t.h.Session()
			if c.Class == 0 || !cc.filter.accepts(ss.Resolver.IsInner(c.Class)) {
				return
			}
			cc.collector.Process(ss.Resolver, ss.SessionId, cc.t.h.File(), cc.containing, c.Class, sub)
		}
	}
	t.freeClassifiers = nil
	cc.filter, cc.containing = filter, t.containingClasses()
	return cc
}

func (t *towerContext) releaseClassifierCollector(cc *classifierCollector) {
	cc.collector.Reset()
	cc.containing = nil
	t.freeClassifiers = cc
}

// processConstructorsByName is processConstructorsByName: constructors of the matching
// classifier, substituted by the substitutor the scope attaches to it. getFirstClassifierOrNull
// (FirTypeCandidateCollector): the classifier of the best applicability; when two differ the
// scope offers no constructor at all.
func processConstructorsByName(t *towerContext, scope *towerdata.Scope, info *CallInfo, filter constructorFilter, f func(sema.CallableSymbol)) {
	cc := t.takeClassifierCollector(filter)
	processClassifiersByName(t, scope, info.Name, cc.process)
	matched, sub, ok := cc.collector.Single()
	t.releaseClassifierCollector(cc)
	if !ok {
		return
	}
	ss := t.h.Session()
	class, ok := fullyExpandedClass(t.h, matched)
	if !ok || class.Data().Like.Tag != sema.LikeClass {
		return
	}
	if matched.Data().Like.Tag == sema.LikeTypeAlias {
		var constructors []sema.CallableSymbol
		ss.Scopes.DeclaredMemberScope(class).ProcessDeclaredConstructors(func(c sema.CallableSymbol) { constructors = append(constructors, c) })
		for _, c := range constructors {
			if copy, ok := typeAliasConstructor(t.h, matched, c); ok {
				f(copy)
			}
		}
	} else {
		processConstructorsOf(t.h, class, sub, f)
	}
	// processSyntheticConstructors
	if sam, ok := samConstructor(t.h, matched); ok {
		f(sam)
	}
}

// processConstructorsOf processes the declared constructors of FirClass.scopeForConstructors
// (substitutor, memberOwnerClass = null): the constructors of class as the scope that found the
// class sees them. An interface has no such scope (the error constructor of an interface with a
// supertype call, `interface D : C()`, is not callable).
func processConstructorsOf(h Host, class sema.ClassSymbol, sub *memberscope.Substitutor, f func(sema.CallableSymbol)) {
	if k, ok := classKindOf(class); ok && k == sema.KindInterface {
		return
	}
	h.Session().Scopes.ScopeForClass(class, sub, class.ClassId()).ProcessDeclaredConstructors(f)
}

// consumeCallableCandidate is ScopeBasedTowerLevel.consumeCallableCandidate.
func consumeCallableCandidate(t *towerContext, scope *towerdata.Scope, candidate sema.CallableSymbol, importedFrom sema.ClassSymbol, given *receiverValue,
	withHideMembersOnly bool, statics *staticsReceiver, consumer levelConsumer) {
	if isCompanionExtension(candidate) {
		return
	}
	if withHideMembersOnly && !hasAnnotation(candidate, sema.StandardClassIDs().Annotations.HidesMembers) {
		return
	}
	if hasExtensionReceiver(candidate) != (withHideMembersOnly || given != nil) {
		return
	}
	// importedFromObjectOrStaticData: members of objects and statics imported by name are called
	// on the class they were imported through (an implicit qualifier).
	if importedFrom != 0 && importedFrom.Data().Like.Tag != sema.LikeClass {
		importedFrom = 0
	}
	var dispatch *AtomExpr
	// candidate is FirBackingFieldSymbol: the dispatch receiver of the property's class.
	if scope.Kind == towerdata.LocalScopeKind && candidate.Kind() == sema.CallableField {
		if owner := candidate.Data().DispatchClass; owner != 0 {
			x := t.h.Session().Ctx
			rs := t.h.TowerDataContext().ImplicitReceivers()
			for i := len(rs) - 1; i >= 0; i-- {
				r := rs[i]
				if e := x.FullyExpandedType(r.Type()); r.Kind == towerdata.DispatchReceiver && e.Kind() == sema.KClass && e.ClassId() == owner {
					dispatch = &AtomExpr{Kind: AtomExprImplicit, Value: r, Type: r.Type()}
					break
				}
			}
		}
	}
	switch {
	case dispatch != nil:
	case importedFrom != 0:
		dispatch = &AtomExpr{Kind: AtomExprBody, Expr: t.implicitQualifier(importedFrom)}
	case candidate.Kind() != sema.CallableConstructor && isStatic(candidate) && statics != nil:
		switch {
		case statics.Class != 0:
			dispatch = &AtomExpr{Kind: AtomExprBody, Expr: t.implicitQualifier(statics.Class)}
		case statics.Explicit.IsStub:
			dispatch = &AtomExpr{Kind: AtomExprStub, Type: statics.Explicit.StubType, Source: statics.Explicit.StubSource}
		default:
			dispatch = &AtomExpr{Kind: AtomExprBody, Expr: statics.Explicit.Expr}
		}
	}
	if dispatch == nil && shouldSkipCandidateWithInconsistentExtensionReceiver(t, scope, candidate, given) {
		return
	}
	lc := levelCandidate{Symbol: CandidateSymbol{Kind: SymbolCallable, Callable: candidate}, DispatchReceiver: dispatch, Scope: originScopeOf(scope)}
	if given != nil {
		lc.GivenExtensionReceiver = given.atomExpr()
	}
	consumer(lc)
}

// shouldSkipCandidateWithInconsistentExtensionReceiver is
// shouldSkipCandidateWithInconsistentExtensionReceiver.
func shouldSkipCandidateWithInconsistentExtensionReceiver(t *towerContext, scope *towerdata.Scope, candidate sema.CallableSymbol, given *receiverValue) bool {
	if scope.Kind != towerdata.ClassifierScope || scope.Classifier.Kind != resolver.ScopeDefaultStarImporting || given == nil {
		return false
	}
	r := receiverTypeOf(candidate)
	if r == 0 || r.Kind() != sema.KClass {
		return false
	}
	e := given.typeOf(t.h)
	if e.Kind() != sema.KClass {
		return false
	}
	// Wave 2 W3b: decided by the class hierarchy where it can (StarProjectedSubtypeByHierarchy:
	// never for a type alias R, whose star projection keeps the arguments the alias fixes).
	x := t.h.Session().Ctx
	if subtype, decided := ts.StarProjectedSubtypeByHierarchy(x, e, r); decided {
		if VerifyHierarchy && subtype != x.IsSubtypeOfTypes(e, starProjectedNullable(r), false) {
			panic(fmt.Sprintf("calls: %v <: %v? by the class hierarchy: %v", sema.RenderType(e), sema.RenderType(r), subtype))
		}
		return !subtype
	}
	starProjected := starProjectedNullable(r)
	if start, ok := skipCheckTime.Start(); ok {
		defer skipCheckTime.Stop(start)
	}
	return !t.h.Session().Ctx.IsSubtypeOfTypes(e, starProjected, false)
}

// starProjectedNullable is R<*, ..., *>? for the class type r.
func starProjectedNullable(r sema.TypeId) sema.TypeId {
	star := make([]sema.Projection, len(r.TypeArguments()))
	for i := range star {
		star[i] = sema.Projection{Kind: sema.ProjStar}
	}
	return sema.ClassType(r.ClassId(), star, true)
}

type dispatchReceiverToUse uint8

const (
	useUnwrapSmartcast dispatchReceiverToUse = iota
	useSmartcastWithoutUnwrapping
	useSmartcastIfUnwrappedInvisible
)

type memberEntry struct {
	symbol sema.CallableSymbol
	base   memberscope.TypeScope
	use    dispatchReceiverToUse
}

func atomExprType(h Host, e *AtomExpr) (sema.TypeId, bool) {
	switch e.Kind {
	case AtomExprBody:
		return h.ResolvedType(e.Expr), true
	}
	return e.Type, e.Type != 0
}

// collectMembers appends to c.out the members named name of scope (functions with the
// constructors of an inner class of that name, or properties, after c.functions) whose
// extension receiver presence is extension; the result is whether the scope had any member
// of that name.
func collectMembers(c *callableCollector, ss *memberscope.ScopeSession, scope memberscope.TypeScope, name sema.Name, extension bool) processResult {
	from := len(c.out)
	if c.functions {
		// processFunctionsAndConstructorsByName(info, ConstructorFilter.OnlyInner): inner class
		// constructors through the member scope.
		c.owner, c.ownerSub = 0, nil
		scope.ProcessClassifiersByNameWithSubstitution(name, c.findOwner)
		owner, ownerSub := c.owner, c.ownerSub
		c.owner, c.ownerSub = 0, nil
		if owner != 0 && isInnerClass(owner) {
			ss.ScopeForClass(owner, ownerSub, owner.ClassId()).ProcessDeclaredConstructors(c.add)
		}
		scope.ProcessFunctionsByName(name, c.add)
	} else {
		scope.ProcessPropertiesByName(name, c.add)
	}
	if len(c.out) == from {
		return resultScopeEmpty
	}
	kept := c.out[:from]
	for _, m := range c.out[from:] {
		if hasExtensionReceiver(m.symbol) == extension {
			kept = append(kept, m)
		}
	}
	clear(c.out[len(kept):])
	c.out = kept
	return resultFound
}

// processMembers is DispatchReceiverMemberScopeTowerLevel.processMembers.
func processMembers(t *towerContext, info *CallInfo, dispatch, given *receiverValue, skipSynthetics, functions bool, consumer levelConsumer) processResult {
	scope := dispatch.memberScope(t.h)
	if scope == nil {
		return resultScopeEmpty
	}
	ss := t.h.Session().Scopes
	var givenAtom *AtomExpr
	if given != nil {
		givenAtom = given.atomExpr()
	}
	original := dispatch.originalIfStableSmartCast(t.h)
	var withoutSmartcast memberscope.TypeScope
	if original != nil {
		if ot, ok := atomExprType(t.h, original); ok {
			withoutSmartcast = ss.TypeScope(ot, memberscope.CalculatorDoNothing)
		}
	}
	var result processResult
	c := t.collector(functions)
	defer t.releaseCollector(c)
	if withoutSmartcast == nil {
		result = collectMembers(c, ss, scope, info.Name, given != nil)
		for _, m := range c.out {
			consumer(levelCandidate{Symbol: CandidateSymbol{Kind: SymbolCallable, Callable: m.symbol}, DispatchReceiver: dispatch.atomExpr(), GivenExtensionReceiver: givenAtom,
				Scope: OriginScope{Kind: OriginTypeScope, Type: scope}})
		}
	} else {
		var entries []memberEntry
		r1 := collectMembers(c, ss, withoutSmartcast, info.Name, given != nil)
		for _, m := range c.out {
			entries = append(entries, memberEntry{m.symbol, withoutSmartcast, useUnwrapSmartcast})
		}
		c.out = c.out[:0]
		r2 := collectMembers(c, ss, scope, info.Name, given != nil)
		fromSmartcast := make([]sema.CallableSymbol, len(c.out))
		for i, m := range c.out {
			fromSmartcast[i] = m.symbol
		}
		result = r1 || r2
		receiverType := dispatch.typeOf(t.h)
		originalType, ok := atomExprType(t.h, original)
		if !ok {
			panic("calls: stub without type")
		}
		originalUnsafe := !ts.IsSubtypeOfAnyCtx(t.h.Session().Ctx, originalType)
		for _, m := range fromSmartcast {
			found := false
			for i := range entries {
				if entries[i].symbol != m {
					continue
				}
				found = true
				if !ts.IsNullableNothing(receiverType) && !originalUnsafe {
					entries[i].use = useSmartcastIfUnwrappedInvisible
				} else {
					entries[i].base, entries[i].use = scope, useSmartcastWithoutUnwrapping
				}
				break
			}
			if !found {
				entries = append(entries, memberEntry{m, scope, useSmartcastWithoutUnwrapping})
			}
		}
		for _, e := range entries {
			unwrap := e.use != useSmartcastWithoutUnwrapping
			receiver := original
			if !unwrap {
				receiver = dispatch.atomExpr()
			}
			a := consumer(levelCandidate{Symbol: CandidateSymbol{Kind: SymbolCallable, Callable: e.symbol}, DispatchReceiver: receiver, GivenExtensionReceiver: givenAtom,
				Scope: OriginScope{Kind: OriginTypeScope, Type: e.base}, IsFromOriginalTypeInPresenceOfSmartCast: unwrap})
			if a == inference.K2VisibilityError && e.use == useSmartcastIfUnwrappedInvisible {
				consumer(levelCandidate{Symbol: CandidateSymbol{Kind: SymbolCallable, Callable: e.symbol}, DispatchReceiver: dispatch.atomExpr(), GivenExtensionReceiver: givenAtom,
					Scope: OriginScope{Kind: OriginTypeScope, Type: e.base}})
			}
		}
	}
	if given == nil && !skipSynthetics && !functions {
		dispatchType := dispatch.typeOf(t.h)
		forSynthetic, useSite := dispatchType, scope
		if ts.IsRaw(dispatchType) {
			forSynthetic = ts.ConvertToNonRawVersion(dispatchType)
			useSite = ss.TypeScope(forSynthetic, memberscope.CalculatorDoNothing)
			if useSite == nil {
				panic("calls: no scope for flexible type scope, while it's not null")
			}
		}
		// isSuperCall = info.callSite.isSuperCall().
		superCall := info.ExplicitReceiver != nil && !info.ExplicitReceiver.IsStub && t.h.ExprKind(info.ExplicitReceiver.Expr).Tag == ExprSuperReceiver
		synthetic := memberscope.NewSyntheticPropertiesScope(ss.Env, useSite, forSynthetic, superCall)
		var found []sema.CallableSymbol
		synthetic.ProcessPropertiesByName(info.Name, func(s sema.CallableSymbol) { found = append(found, s) })
		for _, s := range found {
			result = resultFound
			consumer(levelCandidate{Symbol: CandidateSymbol{Kind: SymbolCallable, Callable: s}, DispatchReceiver: dispatch.atomExpr(), Scope: OriginScope{Kind: OriginTypeScope, Type: scope}})
		}
	}
	return result
}

// isObject: classes are values when they are objects (for diagnostics on qualifiers).
func isObject(c sema.ClassSymbol) bool {
	k, ok := classKindOf(c)
	return ok && k == sema.KindObject
}
