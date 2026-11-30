package body

// dfa.Host over the resolved tree (crates/ktrs_resolve/src/body/dfa_host.rs): the FIR facts
// FirDataFlowAnalyzer reads from elements (resolvedType, calleeReference.symbol,
// dispatchReceiver, symbol.fir.isVar, ...), answered from the arenas being resolved, and
// expression identities (ExprRef, stable for the lifetime of the file's analyzer).
//
// Not modeled yet (answers are conservative: no smart cast is derived from them): equality
// bound types.

import (
	"fmt"
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/contract"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/resolve/towerdata"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
	"slices"
)

// ExprRefTable maps ExprRef <-> (arena, expression); refs are indices plus one (0: none).
type ExprRefTable struct {
	refs  []exprInBody
	index map[exprInBody]dfa.ExprRef
}

func (t *ExprRefTable) get(body sema.BodyId, e sema.ExprId) dfa.ExprRef {
	k := exprInBody{body, e}
	if r, ok := t.index[k]; ok {
		return r
	}
	if t.index == nil {
		t.index = map[exprInBody]dfa.ExprRef{}
	}
	t.refs = append(t.refs, k)
	r := dfa.ExprRef(len(t.refs))
	t.index[k] = r
	return r
}

// Xref is the identity of an expression of the current arena.
func (b *Transformer) Xref(e sema.ExprId) dfa.ExprRef { return b.ExprRefs.get(b.BodyId, e) }

// XrefIn is the identity of an expression of an arena.
func (b *Transformer) XrefIn(body sema.BodyId, e sema.ExprId) dfa.ExprRef {
	return b.ExprRefs.get(body, e)
}

// DerefXref is the (arena, expression) of an ExprRef.
func (b *Transformer) DerefXref(r dfa.ExprRef) (sema.BodyId, sema.ExprId) {
	if r == 0 || int(r) > len(b.ExprRefs.refs) {
		panic(fmt.Sprintf("body: expression ref %d out of range (%d refs)", r, len(b.ExprRefs.refs)))
	}
	k := b.ExprRefs.refs[r-1]
	return k.body, k.expr
}

// ExprOf is the expression of an ExprRef (current arena, an arena being resolved further out,
// or a published body; nil: none, the ref of a missing expression included).
func (b *Transformer) ExprOf(r dfa.ExprRef) *hir.Expr {
	if r == 0 || int(r) > len(b.ExprRefs.refs) {
		return nil
	}
	body, e := b.DerefXref(r)
	a := b.ArenaOf(body)
	if a == nil || e == 0 || e.Idx() >= len(a.Exprs) {
		return nil
	}
	return a.Expr(e)
}

// Dkey is the DeclKey of a declaration of the current arena.
func (b *Transformer) Dkey(d sema.DeclId) dfa.DeclKey { return dfa.DeclKey{Body: b.BodyId, Decl: d} }

func (b *Transformer) versionAtLeast(major, minor uint8) bool {
	return ts.LanguageVersion{Major: major, Minor: minor}.AtMost(b.R.Language(b.Session).LanguageVersion)
}

func dfaSymbolOf(s hir.ResolvedSymbol) (dfa.DfaSymbol, bool) {
	switch s.Kind {
	case hir.SymCallable:
		return dfa.CallableSym(s.Callable), true
	case hir.SymClass:
		return dfa.ClassSym(s.Class), true
	}
	return dfa.DfaSymbol{}, false
}

func isKind(c sema.CallableSymbol, ks ...sema.CallableKind) bool {
	k := c.Data().Kind
	for _, x := range ks {
		if k == x {
			return true
		}
	}
	return false
}

func (b *Transformer) calleeInfo(s hir.ResolvedSymbol) (dfa.Callee, bool) {
	// unwrapFakeOverridesIfNecessary: each access of c.p on c: C<*> captures the star projection
	// anew, so its substitution override differs between accesses; the variable is the one of
	// the declaration.
	if s.Kind == hir.SymCallable {
		s.Callable = memberscope.UnwrapSubstitutionOverrides(s.Callable)
	}
	symbol, ok := dfaSymbolOf(s)
	if !ok {
		return dfa.Callee{}, false
	}
	c := dfa.Callee{Symbol: symbol}
	switch s.Kind {
	case hir.SymCallable:
		c.IsVariable = isKind(s.Callable, sema.CallableProperty, sema.CallableLocalVariable, sema.CallableValueParameter, sema.CallableField, sema.CallableEnumEntry)
		c.IsSingleton = s.Callable.Data().Kind == sema.CallableEnumEntry
		c.IsContextParameter = b.isContextParameter(s.Callable)
	case hir.SymClass:
		l := s.Class.Data().Like
		c.IsSingleton = l.Tag == sema.LikeClass && l.Class == sema.KindObject
	}
	return c, true
}

// declOfOrigin is the HIR declaration of a source or local symbol (nil: none).
func (b *Transformer) declOfOrigin(o sema.Origin) *hir.Decl {
	switch o.Kind {
	case sema.OriginSource:
		return b.R.HirFile(o.File).Arena.Decl(o.Decl)
	case sema.OriginLocal:
		if a := b.ArenaOf(o.Body); a != nil && o.Decl.Idx() < len(a.Decls) {
			return a.Decl(o.Decl)
		}
	}
	return nil
}

// isContextParameter is FirBasedSymbol.isContextParameter(): a value parameter of kind context
// parameter (or legacy context receiver).
func (b *Transformer) isContextParameter(c sema.CallableSymbol) bool {
	if c.Data().Kind != sema.CallableValueParameter {
		return false
	}
	d := b.declOfOrigin(c.Data().Origin)
	if d == nil {
		return false
	}
	v, ok := d.Kind.(*hir.ValueParameterDecl)
	return ok && v.Kind != hir.ParamRegular
}

// isPrivateToThisInvisibleAccess is isPrivateToThisInvisibleAccess(access, symbolFromSmartCast
// = field): a private field that is private to this, accessed on a dispatch receiver other than
// that class' this.
func (b *Transformer) isPrivateToThisInvisibleAccess(body sema.BodyId, dispatchReceiver sema.ExprId, field sema.CallableSymbol) bool {
	if dispatchReceiver == 0 || resolver.CallableVisibility(b.R, field) != sema.Private {
		return false
	}
	id := memberscope.ContainingClassLookupTag(field)
	if id == 0 {
		return false
	}
	class, ok := b.R.ClassLike(b.Session, id)
	if !ok || !IsPrivateToThisBySignature(b.R, b.Session, memberscope.UnwrapFakeOverrides(field), class) {
		return false
	}
	a := b.ArenaOf(body)
	if a == nil {
		return false
	}
	receiver := dispatchReceiver
	for receiver.Idx() < len(a.Exprs) {
		s, ok := a.Expr(receiver).Kind.(*hir.SmartCast)
		if !ok {
			break
		}
		receiver = s.Original
	}
	if receiver.Idx() < len(a.Exprs) {
		if q, ok := a.Expr(receiver).Kind.(*hir.QualifiedAccess); ok && q.Callee.Kind == hir.RefBoundThis {
			t := q.Callee.BoundThis
			if t.HasBound && t.Bound.Kind == hir.ThisClass && t.Bound.Class == class {
				return false
			}
		}
	}
	return true
}

// dfaHost is the dfa.Host of a Transformer (a separate type: calls.Host has methods of the
// same names).
type dfaHost struct{ b *Transformer }

func (b *Transformer) DfaHost() dfa.Host { return dfaHost{b} }

var _ dfa.Host = dfaHost{}

func (h dfaHost) Ctx() ts.Context { return h.b.TC }

func (h dfaHost) Features() dfa.Features {
	b := h.b
	return dfa.Features{
		UnstableSmartcastOnDelegatedProperties:                       b.versionAtLeast(2, 3),
		ProhibitNotNullSmartCastsBasedOnFlexibleComponentsInEquality: b.versionAtLeast(2, 5),
		ProhibitIllegalNotNullSmartCastsInEqualities:                 b.versionAtLeast(2, 5),
		DfaBooleanVariables:                                          b.versionAtLeast(2, 0),
		InferMoreImplicationsFromBooleanExpressions:                  b.versionAtLeast(2, 1),
	}
}

func (h dfaHost) HirFile() *hir.File { return h.b.File }

func (h dfaHost) SourceNode(r dfa.ExprRef) sema.Src {
	if e := h.b.ExprOf(r); e != nil {
		return e.Source.Src
	}
	return sema.SrcNone
}

func (h dfaHost) Shape(r dfa.ExprRef) dfa.ExprShape {
	b := h.b
	body, _ := b.DerefXref(r)
	e := b.ExprOf(r)
	if e == nil {
		return dfa.ExprShape{}
	}
	x := func(id sema.ExprId) dfa.ExprRef { return b.XrefIn(body, id) }
	switch k := e.Kind.(type) {
	case *hir.SmartCast:
		return dfa.ExprShape{Kind: dfa.ShapeSmartCast, Original: x(k.Original)}
	case *hir.SafeCall:
		return dfa.ExprShape{Kind: dfa.ShapeSafeCall, Receiver: x(k.Receiver), Selector: x(k.Selector), HasSelector: true, SafeCallKind: k.Kind}
	case *hir.CheckedSafeCallSubject:
		return dfa.ExprShape{Kind: dfa.ShapeCheckedSafeCallSubject, Original: x(k.OriginalReceiver)}
	case *hir.CheckNotNull:
		return dfa.ExprShape{Kind: dfa.ShapeCheckNotNull, Original: x(k.Argument)}
	case *hir.DesugaredAssignmentValueReference:
		return dfa.ExprShape{Kind: dfa.ShapeDesugaredAssignmentValueReference, Original: x(k.Expression)}
	case *hir.ResolvedQualifierExpr:
		s := dfa.ExprShape{Kind: dfa.ShapeResolvedQualifier}
		if q := k.Q; q.Symbol != 0 {
			s.Class = q.Symbol
			if q.Symbol.Data().Like.Tag == sema.LikeTypeAlias {
				if id := b.FullyExpandedType(memberscope.DefaultType(q.Symbol)).ClassId(); id != 0 {
					if c, ok := b.R.ClassLike(b.Session, id); ok {
						s.Class = c
					}
				}
			}
		}
		if o := k.Q.AccessedObject; o != 0 {
			if l := o.Data().Like; l.Tag == sema.LikeClass && l.Class == sema.KindObject {
				s.SingletonObject, s.HasSingleton = dfa.ClassSym(o), true
			}
		}
		return s
	case *hir.CallableReference:
		return dfa.ExprShape{Kind: dfa.ShapeCallableReference}
	case *hir.Literal:
		c := dfa.LiteralOther
		switch {
		case k.Value.Kind == hir.ValNull:
			c = dfa.LiteralNull
		case k.Value.Kind == hir.ValBool && k.Value.I != 0:
			c = dfa.LiteralTrue
		case k.Value.Kind == hir.ValBool:
			c = dfa.LiteralFalse
		}
		return dfa.ExprShape{Kind: dfa.ShapeLiteral, Literal: c}
	case *hir.AnonymousFunctionExpr:
		return dfa.ExprShape{Kind: dfa.ShapeAnonymousFunction, Function: dfa.DeclKey{Body: body, Decl: k.Decl}}
	case *hir.WhenSubject:
		s := dfa.ExprShape{Kind: dfa.ShapeWhenSubject}
		if v := k.Variable; v != 0 {
			arena := b.SavedArena(body)
			if body == b.BodyId {
				arena = &b.Arena
			}
			if arena != nil && v.Idx() < len(arena.Decls) {
				if p, ok := arena.Decl(v).Kind.(*hir.PropertyDecl); ok && p.Initializer != nil {
					s.Subject, s.HasSubject = x(p.Initializer.Root), true
				}
			}
			if body == b.BodyId {
				if ls := b.LocalSymbol(v); ls.Kind == LocalCallable {
					s.Callee, s.HasCallee = b.calleeInfo(callableSym(ls.Callable))
				}
			}
		}
		return s
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefBoundThis {
			s := dfa.ExprShape{Kind: dfa.ShapeThisReceiver}
			if t := k.Callee.BoundThis; t.HasBound {
				s.HasBound = true
				switch t.Bound.Kind {
				case hir.ThisClass:
					s.Bound = dfa.ClassSym(t.Bound.Class)
				case hir.ThisExtensionReceiver:
					s.Bound = dfa.ExtensionReceiverSym(t.Bound.Callable)
				case hir.ThisContextReceiver:
					s.Bound = dfa.CallableSym(t.Bound.Callable)
				}
			}
			return s
		}
		return h.resolvableShape(body, &k.Callee, k.Resolved, true)
	case *hir.Call:
		return h.resolvableShape(body, &k.Callee, k.Resolved, false)
	case *hir.ComponentCall:
		return h.resolvableShape(body, &k.Callee, k.Resolved, false)
	}
	return dfa.ExprShape{}
}

// resolvableShape: FirReference.symbol: a FirResolvedErrorReference is a resolved named
// reference too (an invisible member keeps its smart casts). A FirNamedReferenceWithCandidate
// gives its candidateSymbol (a call that is not completed yet); the receivers of such an access
// are its candidate's.
func (h dfaHost) resolvableShape(body sema.BodyId, callee *hir.Reference, resolved *hir.ResolvedAccess, isPropertyAccess bool) dfa.ExprShape {
	b := h.b
	s := dfa.ExprShape{Kind: dfa.ShapeResolvable, IsPropertyAccess: isPropertyAccess}
	var candidate *calls.Candidate
	if callee.Kind == hir.RefWithCandidate {
		candidate = b.Calls.candidate(callee.Candidate)
	}
	switch callee.Kind {
	case hir.RefResolvedNamed:
		s.Callee, s.HasCallee = b.calleeInfo(callee.ResolvedSymbol)
	case hir.RefResolvedError:
		s.Callee, s.HasCallee = b.calleeInfo(callee.ResolvedError.Symbol)
	case hir.RefWithCandidate:
		if candidate != nil {
			if c := candidate.Symbol().CallableOrZero(); c != 0 {
				s.Callee, s.HasCallee = b.calleeInfo(callableSym(c))
			}
		}
	}
	if candidate != nil {
		if a := candidate.DispatchReceiver(); a != nil {
			if e, ok := a.Expr.BodyExpr(); ok {
				s.DispatchReceiver, s.HasDispatch = e, true
			}
		}
		if a := candidate.ChosenExtensionReceiver(); a != nil {
			if e, ok := a.Expr.BodyExpr(); ok {
				s.ExtensionReceiver, s.HasExtension = e, true
			}
		}
	} else if resolved != nil {
		if resolved.DispatchReceiver != 0 {
			s.DispatchReceiver, s.HasDispatch = b.XrefIn(body, resolved.DispatchReceiver), true
		}
		if resolved.ExtensionReceiver != 0 {
			s.ExtensionReceiver, s.HasExtension = b.XrefIn(body, resolved.ExtensionReceiver), true
		}
	}
	return s
}

func (h dfaHost) ResolvedType(r dfa.ExprRef) (sema.TypeId, bool) {
	if e := h.b.ExprOf(r); e != nil && e.Ty != 0 {
		return e.Ty, true
	}
	return 0, false
}

func (h dfaHost) VariableDeclInfo(symbol dfa.DfaSymbol) dfa.VariableDeclInfo {
	b := h.b
	switch symbol.Kind {
	case dfa.SymClass:
		return dfa.VariableDeclInfo{}
	case dfa.SymExtensionReceiver:
		return dfa.VariableDeclInfo{Kind: dfa.DeclValueParameter}
	}
	c := symbol.Callable
	d := c.Data()
	status, hasStatus := d.Status.Get()
	isVar := b.IsVar(c)
	switch d.Kind {
	case sema.CallableFunction, sema.CallableConstructor, sema.CallableAnonymousFunction, sema.CallablePropertyAccessor:
		return dfa.VariableDeclInfo{}
	case sema.CallableEnumEntry:
		return dfa.VariableDeclInfo{Kind: dfa.DeclEnumEntry}
	case sema.CallableValueParameter:
		return dfa.VariableDeclInfo{Kind: dfa.DeclValueParameter}
	case sema.CallableField:
		return dfa.VariableDeclInfo{Kind: dfa.DeclField, IsVal: !isVar}
	}
	// LocalVariable, Property, SyntheticProperty.
	var decl *hir.Decl
	switch d.Origin.Kind {
	case sema.OriginSource:
		decl = b.R.HirFile(d.Origin.File).Arena.Decl(d.Origin.Decl)
	case sema.OriginLocal:
		a := b.SavedArena(d.Origin.Body)
		if d.Origin.Body == b.BodyId {
			a = &b.Arena
		}
		if a == nil {
			if r := b.Phase.Resolved(b.File.Id, d.Origin.Body); r != nil {
				a = &r.Arena
			}
		}
		if a != nil {
			decl = a.Decl(d.Origin.Decl)
		}
	}
	var isDelegated, hasCustomGetter, isImplicitWhenSubject, isLateinit bool
	if decl != nil {
		if p, ok := decl.Kind.(*hir.PropertyDecl); ok {
			if p.Getter != 0 {
				var gd *hir.Decl
				if d.Origin.Kind == sema.OriginSource {
					gd = b.R.HirFile(d.Origin.File).Arena.Decl(p.Getter)
				} else if p.Getter.Idx() < len(b.Arena.Decls) {
					gd = b.Arena.Decl(p.Getter)
				}
				if gd != nil {
					a, ok := gd.Kind.(*hir.AccessorDecl)
					hasCustomGetter = ok && !a.IsDefault
				}
			}
			isDelegated = p.Delegate != nil
			isImplicitWhenSubject = decl.Origin == hir.OriginImplicitWhenSubject
			isLateinit = decl.Modifiers&hir.ModLateinit != 0
		}
	} else {
		hasCustomGetter = d.Kind == sema.CallableSyntheticProperty
		isLateinit = hasStatus && status.Has(sema.StatusLateinit)
	}
	isLocal := d.Origin.Kind == sema.OriginLocal && d.Kind == sema.CallableLocalVariable
	isFinal := !hasStatus || status.Modality == sema.Final
	if isFinal && d.DispatchClass != 0 {
		if k, ok := b.R.ClassLike(b.Session, d.DispatchClass); ok {
			isFinal = b.R.Modality(k) == sema.Final || !(hasStatus && status.Has(sema.StatusOverride)) || (hasStatus && status.Modality == sema.Final)
		}
	}
	sig, _ := d.Signature.Get()
	return dfa.VariableDeclInfo{Kind: dfa.DeclProperty, Property: dfa.PropertyInfo{
		IsExpect:              hasStatus && status.Has(sema.StatusExpect),
		IsDelegated:           isDelegated,
		IsDelegatedMember:     memberscope.IsDelegated(c),
		IsLocal:               isLocal,
		IsVar:                 isVar,
		IsLateinit:            isLateinit,
		IsInstanceExtension:   sig != nil && sig.Receiver != 0,
		HasCustomGetter:       hasCustomGetter,
		IsPrivate:             hasStatus && status.Visibility == sema.Private,
		IsFinal:               isFinal,
		IsEffectivelyLocal:    d.Origin.Kind == sema.OriginLocal,
		IsImplicitWhenSubject: isImplicitWhenSubject,
	}}
}

// IsInCurrentOrFriendModule: originalOrSelf().moduleData (substitution and intersection
// overrides belong to the module of the overridden declaration).
func (h dfaHost) IsInCurrentOrFriendModule(symbol dfa.DfaSymbol) bool {
	b := h.b
	var o sema.Origin
	if symbol.Kind == dfa.SymClass {
		o = symbol.Class.Data().Origin
	} else {
		o = memberscope.UnwrapFakeOverrides(symbol.Callable).Data().Origin
	}
	s, ok := o.HasSession()
	if !ok {
		return false
	}
	if s == b.Session {
		return true
	}
	for _, f := range b.R.Session(b.Session).Friends {
		if f == s {
			return true
		}
	}
	return false
}

func (h dfaHost) IsValueClassUnderlyingProperty(dfa.DfaSymbol) bool { return false }

func (h dfaHost) SymbolType(s sema.CallableSymbol) sema.TypeId { return ReturnType(h.b.Phase, s) }

func (h dfaHost) LocalPropertySymbol(d dfa.DeclKey) (sema.CallableSymbol, bool) {
	b := h.b
	var s LocalSymbol
	switch {
	case d.Body == b.BodyId:
		s = b.LocalSymbol(d.Decl)
	case d.Body == 0:
		s = b.DeclRefSymbol(hir.FileRef(d.Decl))
	default:
		if r := b.Phase.Resolved(b.File.Id, d.Body); r != nil && d.Decl.Idx() < len(r.DeclSymbols) {
			s = r.DeclSymbols[d.Decl.Idx()]
		}
	}
	return s.Callable, s.Kind == LocalCallable
}

func (h dfaHost) LocalPropertyDecl(s sema.CallableSymbol) (dfa.DeclKey, bool) {
	o := s.Data().Origin
	switch {
	case o.Kind == sema.OriginLocal && o.File == h.b.File.Id:
		return dfa.DeclKey{Body: o.Body, Decl: o.Decl}, true
	case o.Kind == sema.OriginSource && o.File == h.b.File.Id:
		return dfa.DeclKey{Decl: o.Decl}, true
	}
	return dfa.DeclKey{}, false
}

// SealedSiblings is FirRegularClassSymbol.getSealedSiblings() (FirSealedSiblingsCalculator.
// collectSealedSiblingsFor).
func (h dfaHost) SealedSiblings(class sema.ClassId) []dfa.DfaSymbol {
	b := h.b
	symbol, ok := b.R.ClassLike(b.Session, class)
	if !ok || symbol.Data().Like.Tag != sema.LikeClass {
		return nil
	}
	isFinal := func(c sema.ClassSymbol) bool { return b.R.Modality(c) == sema.Final }
	isClass := func(c sema.ClassSymbol) bool { k, ok := b.R.ClassKind(c); return ok && k == sema.KindClass }
	var out []dfa.DfaSymbol
	for _, other := range b.relevantSealedUniverse(symbol) {
		if (isFinal(symbol) || isFinal(other) || (isClass(symbol) && isClass(other))) && !b.isSubclassOf(other, symbol) {
			out = append(out, dfa.ClassSym(other))
		}
	}
	return out
}

// EnumSiblings is FirEnumEntrySymbol.getEnumSiblings().
func (h dfaHost) EnumSiblings(entry sema.CallableSymbol) []dfa.DfaSymbol {
	b := h.b
	id := ReturnType(b.Phase, entry).ClassId()
	if id == 0 {
		return nil
	}
	class, ok := b.R.ClassLike(b.Session, id)
	if !ok {
		return nil
	}
	members, ok := firjava.ClassMembers(class)
	if !ok {
		return nil
	}
	var out []dfa.DfaSymbol
	for _, e := range members.EnumEntries {
		if e != entry {
			out = append(out, dfa.CallableSym(e))
		}
	}
	return out
}

func (h dfaHost) IsClassVisibleForSmartcast(class sema.ClassId) (bool, bool) {
	c, ok := h.b.R.ClassLike(h.b.Session, class)
	if !ok {
		return false, false
	}
	if c.Data().Like.Tag == sema.LikeClass {
		return true, true
	}
	return false, false
}

func (h dfaHost) CallContractInfo(call dfa.ExprRef) (dfa.CallContractInfo, bool) {
	return h.b.contractInfoOfCall(call)
}

// EqualsIsSafeForSmartCast is computeEqualsOverrideContract(type, trustExpectClasses = false) ==
// SAFE_FOR_SMART_CAST.
func (h dfaHost) EqualsIsSafeForSmartCast(leftType sema.TypeId) bool {
	b := h.b
	var classes []sema.ClassSymbol
	b.collectSymbolsForType(leftType, &classes)
	any := false
	for _, c := range classes {
		if b.R.Modality(c) == sema.Final && b.declaredEqualsIsSafeForSmartCast(c) {
			any = true
			break
		}
	}
	if !any {
		return false
	}
	for _, c := range classes {
		for _, st := range resolver.LookupSuperClasses(b.R, b.Session, c, b.R.Supertypes) {
			id := b.TC.FullyExpandedType(st.Type).ClassId()
			if id == 0 {
				continue
			}
			if k, ok := b.R.ClassLike(b.Session, id); ok && !b.declaredEqualsIsSafeForSmartCast(k) {
				return false
			}
		}
	}
	return true
}

func (h dfaHost) EqualityBoundType(sema.TypeId) (sema.TypeId, bool) { return 0, false }

// ExplicitBackingFieldType is processBackingFieldAccess / tryAccessExplicitFieldSymbol.
func (h dfaHost) ExplicitBackingFieldType(access dfa.ExprRef) (sema.TypeId, bool) {
	b := h.b
	body, _ := b.DerefXref(access)
	e := b.ExprOf(access)
	if e == nil {
		return 0, false
	}
	q, ok := e.Kind.(*hir.QualifiedAccess)
	if !ok {
		return 0, false
	}
	c := &q.Callee
	if c.Kind != hir.RefResolvedNamed || c.ResolvedSymbol.Kind != hir.SymCallable || c.ResolvedKind.Kind != hir.RefPropertyWithExplicitBackingField || !c.ResolvedKind.HasVisibleBackingField {
		return 0, false
	}
	property := c.ResolvedSymbol.Callable
	if b.Ctx.PublicApiInlineFunction != 0 {
		return 0, false
	}
	isEffectivelyFinal := memberscope.Status(property).Modality == sema.Final
	if !isEffectivelyFinal && property.Data().DispatchClass != 0 {
		if k, ok := b.R.ClassLike(b.Session, property.Data().DispatchClass); ok {
			ck, _ := b.R.ClassKind(k)
			isEffectivelyFinal = b.R.Modality(k) == sema.Final && ck != sema.KindEnumClass
		}
	}
	if !isEffectivelyFinal {
		return 0, false
	}
	field := memberscope.ExplicitBackingFieldOf(b.CallSession.Scopes.Env, property)
	if field == 0 {
		return 0, false
	}
	var dispatch sema.ExprId
	if q.Resolved != nil {
		dispatch = q.Resolved.DispatchReceiver
	}
	if b.isPrivateToThisInvisibleAccess(body, dispatch, field) {
		return 0, false
	}
	return ReturnType(b.Phase, field), true
}

func (h dfaHost) EqualityBoundTypeOfParameterAccess(dfa.ExprRef) (sema.TypeId, bool) { return 0, false }

func (h dfaHost) ReportSmartcastToTypeVariable(dfa.ExprRef) {}

func (h dfaHost) ThisDelegationTarget(constructor dfa.DeclKey) (dfa.DeclKey, bool) {
	b := h.b
	// The resolved delegated constructor call: the root of its published body for a non-local
	// constructor, the updated declaration of a local one.
	var arena *hir.Body
	var root sema.ExprId
	if constructor.Body == 0 {
		c, ok := b.File.Arena.Decl(constructor.Decl).Kind.(*hir.ConstructorDecl)
		if !ok || c.DelegatedCall == nil {
			return dfa.DeclKey{}, false
		}
		published := b.Phase.Resolved(b.File.Id, c.DelegatedCall.Body)
		if published == nil {
			return dfa.DeclKey{}, false
		}
		arena, root = &published.Arena, published.Root
	} else {
		arena = b.ArenaOf(constructor.Body)
		if arena == nil || constructor.Decl.Idx() >= len(arena.Decls) {
			return dfa.DeclKey{}, false
		}
		c, ok := arena.Decl(constructor.Decl).Kind.(*hir.ConstructorDecl)
		if !ok || c.DelegatedCall == nil {
			return dfa.DeclKey{}, false
		}
		root = c.DelegatedCall.Root
	}
	if root.Idx() >= len(arena.Exprs) {
		return dfa.DeclKey{}, false
	}
	call, ok := arena.Expr(root).Kind.(*hir.DelegatedConstructorCall)
	if !ok || !call.IsThis {
		return dfa.DeclKey{}, false
	}
	var target sema.CallableSymbol
	switch call.Callee.Kind {
	case hir.RefResolvedNamed:
		if call.Callee.ResolvedSymbol.Kind == hir.SymCallable {
			target = call.Callee.ResolvedSymbol.Callable
		}
	case hir.RefResolvedError:
		if s := call.Callee.ResolvedError.Symbol; s.Kind == hir.SymCallable {
			target = s.Callable
		}
	}
	if target == 0 || target.Data().Kind != sema.CallableConstructor {
		return dfa.DeclKey{}, false
	}
	// A constructor declared in the same class (the same arena of this file).
	o := target.Data().Origin
	switch {
	case o.Kind == sema.OriginSource && o.File == b.File.Id && constructor.Body == 0:
		return dfa.DeclKey{Decl: o.Decl}, true
	case o.Kind == sema.OriginLocal && o.File == b.File.Id && constructor.Body == o.Body:
		return dfa.DeclKey{Body: o.Body, Decl: o.Decl}, true
	}
	return dfa.DeclKey{}, false
}

func (b *Transformer) arenaForKey(body sema.BodyId) *hir.Body {
	if body == b.BodyId {
		return &b.Arena
	}
	return b.SavedArena(body)
}

func (h dfaHost) AnonymousFunctionLastStatement(f dfa.DeclKey) dfa.LambdaLastStatement {
	b := h.b
	arena := b.arenaForKey(f.Body)
	if arena == nil {
		return dfa.LambdaLastStatement{}
	}
	af, ok := arena.Decl(f.Decl).Kind.(*hir.AnonymousFunctionDecl)
	if !ok || af.Body == nil {
		return dfa.LambdaLastStatement{}
	}
	block, ok := arena.Expr(af.Body.Root).Kind.(*hir.Block)
	if !ok || len(block.Statements) == 0 {
		return dfa.LambdaLastStatement{}
	}
	last := block.Statements[len(block.Statements)-1]
	if last.IsDecl {
		return dfa.LambdaLastStatement{Kind: dfa.LastNonExpression}
	}
	e := arena.Expr(last.Expr)
	if r, ok := e.Kind.(*hir.Return); ok && r.Target.Kind == hir.ReturnAnonymousFunction && !r.Target.Function.IsFile && r.Target.Function.Id == f.Decl && e.Source.IsReal() {
		return dfa.LambdaLastStatement{Kind: dfa.LastExplicitReturnToSelf}
	}
	return dfa.LambdaLastStatement{Kind: dfa.LastExpression, Expr: b.XrefIn(f.Body, last.Expr)}
}

func (h dfaHost) ReturnResult(ret dfa.ExprRef) (dfa.ExprRef, bool) {
	body, _ := h.b.DerefXref(ret)
	if e := h.b.ExprOf(ret); e != nil {
		if r, ok := e.Kind.(*hir.Return); ok {
			return h.b.XrefIn(body, r.Result), true
		}
	}
	return 0, false
}

func (b *Transformer) resolvedAnonymousFunction(f dfa.DeclKey) *hir.ResolvedAnonymousFunction {
	arena := b.arenaForKey(f.Body)
	if arena == nil {
		return nil
	}
	af, ok := arena.Decl(f.Decl).Kind.(*hir.AnonymousFunctionDecl)
	if !ok {
		return nil
	}
	return af.Resolved
}

func (h dfaHost) InvocationKind(f dfa.DeclKey) (contract.EventOccurrencesRange, bool) {
	r := h.b.resolvedAnonymousFunction(f)
	if r == nil || !r.HasInvocationKind {
		return 0, false
	}
	switch r.InvocationKind {
	case hir.AtMostOnce:
		return contract.AtMostOnce, true
	case hir.ExactlyOnce:
		return contract.ExactlyOnce, true
	case hir.AtLeastOnce:
		return contract.AtLeastOnce, true
	}
	return contract.Unknown, true
}

func (h dfaHost) InlineStatus(f dfa.DeclKey) dfa.InlineStatus {
	r := h.b.resolvedAnonymousFunction(f)
	if r == nil {
		return dfa.UnknownInline
	}
	switch r.InlineStatus {
	case hir.InlineStatusInline:
		return dfa.Inline
	case hir.InlineStatusCrossInline:
		return dfa.CrossInline
	case hir.InlineStatusNoInline:
		return dfa.NoInline
	}
	return dfa.UnknownInline
}

func (h dfaHost) LambdaArgumentParent(f dfa.DeclKey) (dfa.ExprRef, bool) {
	r := h.b.resolvedAnonymousFunction(f)
	if r == nil || r.LambdaArgumentParent == 0 {
		return 0, false
	}
	return h.b.XrefIn(f.Body, r.LambdaArgumentParent), true
}

func boundDfaSymbol(b towerdata.BoundSymbol) dfa.DfaSymbol {
	switch b.Kind {
	case towerdata.BoundClass:
		return dfa.ClassSym(b.Class)
	case towerdata.BoundExtensionReceiver:
		return dfa.ExtensionReceiverSym(b.Owner)
	}
	return dfa.CallableSym(b.Parameter)
}

func (h dfaHost) ImplicitValues() []dfa.ImplicitValueInfo {
	values := h.b.Ctx.TowerDataContext().Values.ImplicitValues()
	out := make([]dfa.ImplicitValueInfo, len(values))
	for i, v := range values {
		out[i] = dfa.ImplicitValueInfo{Symbol: boundDfaSymbol(v.Bound), Type: v.OriginalType()}
	}
	return out
}

func (h dfaHost) ImplicitUpdated(symbol dfa.DfaSymbol, t sema.TypeId) {
	storage := &h.b.Ctx.TowerDataContext().Values
	var bound towerdata.BoundSymbol
	switch symbol.Kind {
	case dfa.SymClass:
		bound = towerdata.BoundSymbol{Kind: towerdata.BoundClass, Class: symbol.Class}
	case dfa.SymExtensionReceiver:
		bound = towerdata.BoundSymbol{Kind: towerdata.BoundExtensionReceiver, Owner: symbol.Callable}
	default:
		found := false
		for _, v := range storage.ImplicitValues() {
			if v.Bound.Kind == towerdata.BoundContextParameter && v.Bound.Parameter == symbol.Callable {
				bound, found = v.Bound, true
				break
			}
		}
		if !found {
			return
		}
	}
	storage.ReplaceImplicitValueType(bound, t)
}

// collectSymbolsForType is collectSymbolsForType: the classes of a type (intersection
// components, type parameter bounds, supertypes of captured types; flexible types by their
// lower bound).
func (b *Transformer) collectSymbolsForType(t sema.TypeId, out *[]sema.ClassSymbol) {
	var visited []sema.TypeParamId
	b.collectSymbolsForTypeVisiting(t, out, &visited)
}

// collectSymbolsForTypeVisiting walks each type parameter's bounds once (a bound cycle that
// reaches here, e.g. through a captured type, must not recurse forever).
func (b *Transformer) collectSymbolsForTypeVisiting(t sema.TypeId, out *[]sema.ClassSymbol, visited *[]sema.TypeParamId) {
	t = b.TC.FullyExpandedType(t.LowerBoundIfFlexible())
	d := t.Data()
	switch d.Kind {
	case sema.KDefinitelyNotNull:
		b.collectSymbolsForTypeVisiting(d.Original(), out, visited)
	case sema.KClass:
		if c, ok := b.R.ClassLike(b.Session, d.Class); ok && c.Data().Like.Tag == sema.LikeClass {
			for _, x := range *out {
				if x == c {
					return
				}
			}
			*out = append(*out, c)
		}
	case sema.KIntersection:
		for _, x := range d.Types() {
			b.collectSymbolsForTypeVisiting(x, out, visited)
		}
	case sema.KTypeParameter:
		if slices.Contains(*visited, d.Param) {
			return
		}
		*visited = append(*visited, d.Param)
		if bounds, ok := d.Param.Data().Bounds.Get(); ok {
			for _, x := range bounds {
				b.collectSymbolsForTypeVisiting(x, out, visited)
			}
		}
	case sema.KCaptured:
		for _, x := range d.Constructor.Supertypes() {
			b.collectSymbolsForTypeVisiting(x, out, visited)
		}
	}
}

// declaredEqualsIsSafeForSmartCast is getDeclaredEqualsOverrideContract(...) ==
// SAFE_FOR_SMART_CAST.
func (b *Transformer) declaredEqualsIsSafeForSmartCast(class sema.ClassSymbol) bool {
	ids := sema.StandardClassIDs()
	id := class.ClassId()
	if id == ids.String || id == ids.Any || id == ids.Enum {
		return true
	}
	status := b.R.ClassStatus(class)
	if id == ids.Float || id == ids.Double || status.Has(sema.StatusExpect) || status.Has(sema.StatusData) || status.Has(sema.StatusValueClass) {
		return false
	}
	declaresEquals := false
	b.SS.DeclaredMemberScope(class).ProcessFunctionsByName(sema.NewName("equals"), func(f sema.CallableSymbol) {
		sig := calls.SignatureOfCallable(f)
		isEquals := sig.Receiver == 0 && len(sig.ValueParameters) == 1
		if isEquals {
			pd := sig.ValueParameters[0].Type.Data()
			isEquals = pd.Kind == sema.KClass && pd.Nullable && pd.Class == ids.Any
		}
		declaresEquals = declaresEquals || (isEquals && f.Data().DispatchClass == id)
	})
	return !declaresEquals
}

// relevantSealedUniverse is relevantSealedUniverseCache: the members of the sealed hierarchies
// above symbol that are not its supertypes.
func (b *Transformer) relevantSealedUniverse(symbol sema.ClassSymbol) []sema.ClassSymbol {
	var result []sema.ClassSymbol
	addIfNonSuper := func(other sema.ClassSymbol) {
		if b.isSubclassOf(symbol, other) {
			return
		}
		for _, x := range result {
			if x == other {
				return
			}
		}
		result = append(result, other)
	}
	for _, st := range b.R.Supertypes(symbol) {
		id := b.TC.FullyExpandedType(st).ClassId()
		if id == 0 || id == sema.StandardClassIDs().Any {
			continue
		}
		s, ok := b.R.ClassLike(b.Session, id)
		if !ok || s.Data().Like.Tag != sema.LikeClass {
			continue
		}
		for _, x := range b.relevantSealedUniverse(s) {
			addIfNonSuper(x)
		}
		for _, x := range b.collectAllSubclassesIfSealed(s) {
			addIfNonSuper(x)
		}
	}
	return result
}
