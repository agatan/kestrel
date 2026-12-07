package calls

// Port of crates/kestrel_resolve/src/calls/visibility.rs: FirVisibilityChecker.isVisible for call
// candidates (FirVisibilityChecker.kt, FirJvmVisibilityChecker.kt, VisibilityUtils.kt,
// findClassRepresentation of LookupTagUtils.kt). Not modeled: the replacement of a smart-cast
// dispatch receiver by a rebuilt not-null smart cast.

import (
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type visDeclKind uint8

const (
	visCallable visDeclKind = iota
	visClass
	// visSetter: the setter of a property: its own visibility, everything else as Member.
	visSetter
)

// visDecl is the declaration whose visibility is checked.
type visDecl struct {
	kind        visDeclKind
	callable    sema.CallableSymbol // visCallable, visSetter (the member)
	class       sema.ClassSymbol
	accessor    sema.CallableSymbol // visSetter
	isSynthetic bool                // visSetter
}

// visReceiver is what the visibility checks read of the dispatch receiver expression.
type visReceiver struct {
	ty sema.TypeId
	// superThisType: for `super`, the type of its own dispatch receiver (0: none).
	superThisType sema.TypeId
	// thisBound: for a this receiver, its bound class (hasThisBound; 0: bound to a non-class).
	thisBound    sema.ClassId
	hasThisBound bool
	isExplicit   bool
	// qualifierClass of a FirResolvedQualifier receiver (expanded; 0: none).
	qualifierClass         sema.ClassSymbol
	isCallToPropertySetter bool
}

func boundClassId(b towerdata.BoundSymbol) sema.ClassId {
	if b.Kind == towerdata.BoundClass {
		return b.Class.ClassId()
	}
	return 0
}

func qualifierClassOf(h Host, q *ResolvedQualifier) sema.ClassSymbol {
	if q.Symbol == 0 {
		return 0
	}
	c, ok := fullyExpandedClass(h, q.Symbol)
	if !ok || c.Data().Like.Tag != sema.LikeClass {
		return 0
	}
	return c
}

func receiverOf(h Host, e *AtomExpr, ty sema.TypeId) visReceiver {
	r := visReceiver{ty: ty}
	switch e.Kind {
	case AtomExprBody:
		r.isExplicit = true
		k := h.ExprKind(e.Expr)
		switch k.Tag {
		case ExprSuperReceiver:
			if this := h.TowerDataContext().Values.LastDispatchReceiver(); this != nil {
				r.superThisType = this.Type()
			}
		case ExprThisReceiver:
			r.isExplicit = !k.IsImplicit
			r.hasThisBound = true
			if k.ImplicitValue != nil {
				r.thisBound = boundClassId(k.ImplicitValue.Bound)
			}
		case ExprResolvedQualifier:
			r.qualifierClass = qualifierClassOf(h, k.Qualifier)
		case ExprSmartCast:
			if o := h.ExprKind(k.Original); o.Tag == ExprResolvedQualifier {
				r.qualifierClass = qualifierClassOf(h, o.Qualifier)
			}
		}
	case AtomExprImplicit:
		// ImplicitValue.computeExpression(): an implicit this, or a smart cast of it when the
		// value's type was refined.
		if e.Type == e.Value.OriginalType() {
			r.thisBound, r.hasThisBound = boundClassId(e.Value.Bound), true
		}
	default:
		r.isExplicit = true
	}
	return r
}

func dispatchReceiverOf(h Host, c *Candidate) *visReceiver {
	d := c.DispatchReceiver()
	if d == nil {
		return nil
	}
	r := receiverOf(h, &d.Expr, d.ResolvedType(h))
	return &r
}

// isVisible is visibilityChecker.isVisible(declaration, candidate) (VisibilityUtils.kt), which
// also records candidate.hasVisibleBackingField for a property with an explicit backing field.
func isVisible(h Host, s sema.CallableSymbol, c *Candidate) bool {
	if !isVisibleDeclaration(h, s, c) {
		return false
	}
	if field := explicitBackingField(h, s); field != 0 {
		c.HasVisibleBackingField = isVisibleWith(h, field, dispatchReceiverOf(h, c), false)
	}
	return true
}

// isTypeAliasOfConstructorVisible is visibilityChecker.isVisible(typeAlias.fir, candidate) for
// the type alias of a type alias constructor.
func isTypeAliasOfConstructorVisible(h Host, constructor sema.CallableSymbol) bool {
	alias := typeAliasOfConstructor(constructor)
	return alias == 0 || isClassLikeVisible(h, alias)
}

func outerClassOf(h Host, c sema.ClassSymbol) sema.ClassSymbol {
	id := c.ClassId()
	if id.IsLocal() {
		return 0
	}
	o, ok := id.Outer()
	if !ok {
		return 0
	}
	s := h.Session()
	oc, _ := s.Resolver.ClassLike(s.SessionId, o)
	return oc
}

func isClassLikeVisible(h Host, class sema.ClassSymbol) bool {
	for c := class; c != 0; c = outerClassOf(h, c) {
		if !isSpecificDeclarationVisible(h, visDecl{kind: visClass, class: c}, nil) {
			return false
		}
	}
	return true
}

// invisibleSymbol is the symbol of ConeVisibilityError for an invisible candidate: the invisible
// type alias of a type alias constructor; for a declaration visible by itself the nearest
// invisible containing class; else the candidate's symbol.
func invisibleSymbol(h Host, s sema.CallableSymbol, c *Candidate) resolver.DeclSymbol {
	if alias := typeAliasOfConstructor(s); alias != 0 && !isClassLikeVisible(h, alias) {
		return resolver.DeclSymbol{Kind: resolver.DeclClass, Class: alias}
	}
	var receiver *visReceiver
	if s.Kind() != sema.CallableConstructor {
		receiver = dispatchReceiverOf(h, c)
	}
	if isVisibleWith(h, s, receiver, true) {
		for p := containingNonLocalClassOfCallable(h, s, receiver); p != 0; p = outerClassOf(h, p) {
			if !isSpecificDeclarationVisible(h, visDecl{kind: visClass, class: p}, nil) {
				return resolver.DeclSymbol{Kind: resolver.DeclClass, Class: p}
			}
		}
	}
	return resolver.DeclSymbol{Kind: resolver.DeclCallable, Callable: s}
}

// isSetterVisible is shouldInvisibleSetterBeReported of FirReassignmentAndInvisibleSetterChecker,
// negated, with the dispatch receiver of the assignment's candidate.
func isSetterVisible(h Host, property sema.CallableSymbol, c *Candidate) bool {
	property = memberscope.UnwrapFakeOverrides(property)
	a, ok := property.Data().Accessors.Get()
	if !ok || a.Setter == 0 {
		return true
	}
	// The setter of a synthetic property is the Java method (FirSyntheticPropertyAccessor).
	isSynthetic := property.Kind() == sema.CallableSyntheticProperty
	member := property
	if isSynthetic {
		member = a.Setter
	}
	receiver := dispatchReceiverOf(h, c)
	if !isSpecificDeclarationVisible(h, visDecl{kind: visSetter, accessor: a.Setter, callable: member, isSynthetic: isSynthetic}, receiver) {
		return false
	}
	for p := containingNonLocalClassOfCallable(h, member, receiver); p != 0; p = outerClassOf(h, p) {
		if !isSpecificDeclarationVisible(h, visDecl{kind: visClass, class: p}, nil) {
			return false
		}
	}
	return true
}

// explicitBackingField is getBackingFieldIfApplicable: the explicit backing field (field = ...)
// of a source property (0: none).
func explicitBackingField(h Host, s sema.CallableSymbol) sema.CallableSymbol {
	// unwrapFakeOverridesAccountingForExplicitBackingFields: explicit fields of intersection
	// overrides point to the proper bases themselves.
	p := s
	for memberscope.IsSubstitutionOverride(p) {
		o := p.Data().Original
		if o == 0 {
			break
		}
		p = o
	}
	return memberscope.ExplicitBackingFieldOf(h.Session().Scopes.Env, p)
}

func isVisibleDeclaration(h Host, s sema.CallableSymbol, c *Candidate) bool {
	// Dispatch receivers are not considered for constructors (and type alias constructors).
	if s.Kind() == sema.CallableConstructor {
		return isVisibleWith(h, s, nil, false)
	}
	d := c.DispatchReceiver()
	if d == nil {
		return isVisibleWith(h, s, nil, false)
	}
	receiver := receiverOf(h, &d.Expr, d.ResolvedType(h))
	receiver.isCallToPropertySetter = c.CallInfo.CallSite.Kind == SiteVariableAssignment
	if isVisibleWith(h, s, &receiver, false) {
		return true
	}
	// Applying a smart cast can make a callable invisible: retry without the smart cast.
	withoutSmartCast, replacement, ok := removeSmartCastTypeForAttemptToFitVisibility(h, &d.Expr, receiver.ty)
	if !ok || !isVisibleWith(h, s, &withoutSmartCast, false) {
		return false
	}
	if !isVisibleWith(h, s, &receiver, true) && replacement != nil {
		c.SetDispatchReceiver(replacement)
	}
	return true
}

// removeSmartCastTypeForAttemptToFitVisibility: the receiver without its stable smart cast, with
// the atom to use as the new dispatch receiver when the original expression itself is it.
func removeSmartCastTypeForAttemptToFitVisibility(h Host, e *AtomExpr, receiverType sema.TypeId) (visReceiver, *Atom, bool) {
	c := h.Session().Ctx
	var originalType sema.TypeId
	var original AtomExpr
	switch e.Kind {
	case AtomExprBody:
		k := h.ExprKind(e.Expr)
		if k.Tag != ExprSmartCast || !k.IsStable {
			return visReceiver{}, nil, false
		}
		originalType, original = h.ResolvedType(k.Original), bodyExpr(k.Original)
	case AtomExprImplicit:
		if e.Type == e.Value.OriginalType() {
			return visReceiver{}, nil, false
		}
		originalType, original = e.Value.OriginalType(), AtomExpr{Kind: AtomExprImplicit, Value: e.Value, Type: e.Value.OriginalType()}
	default:
		return visReceiver{}, nil, false
	}
	if ts.IsNullableNothing(receiverType) {
		return visReceiver{}, nil, false
	}
	originalNotNullable := c.MakeDefinitelyNotNullOrNotNull(originalType, false)
	if originalNotNullable == receiverType {
		return visReceiver{}, nil, false
	}
	if c.IsNullableType(originalType) && !c.IsNullableType(receiverType) {
		// A not-null smart cast of the original expression (buildSmartCastExpression).
		r := receiverOf(h, e, originalNotNullable)
		r.thisBound, r.hasThisBound = 0, false
		return r, nil, true
	}
	r := receiverOf(h, &original, originalType)
	var atom *Atom
	if original.Kind == AtomExprBody {
		atom = createRawAtomForExpr(h, original.Expr)
	} else {
		atom = leafAtom(original)
	}
	return r, atom, true
}

// isVisibleWith is FirVisibilityChecker.isVisible(declaration, ..., dispatchReceiver,
// staticQualifierClassForCallable, skipCheckForContainingClassVisibility).
func isVisibleWith(h Host, s sema.CallableSymbol, receiver *visReceiver, skipContainingClassCheck bool) bool {
	if !isSpecificDeclarationVisible(h, visDecl{kind: visCallable, callable: memberscope.OriginalOrSelf(s)}, receiver) {
		return false
	}
	if skipContainingClassCheck {
		return true
	}
	if receiver != nil && isStatic(s) && receiver.isExplicit && receiver.qualifierClass != 0 {
		return isSpecificDeclarationVisible(h, visDecl{kind: visClass, class: receiver.qualifierClass}, nil)
	}
	for p := containingNonLocalClassOfCallable(h, s, receiver); p != 0; p = outerClassOf(h, p) {
		if !isSpecificDeclarationVisible(h, visDecl{kind: visClass, class: p}, nil) {
			return false
		}
	}
	return true
}

// dispatchReceiverClassOrNull is the class of dispatchReceiverClassTypeOrNull() (source members
// keep the dispatch receiver type implicit as their dispatch class; 0: none).
func dispatchReceiverClassOrNull(s sema.CallableSymbol) sema.ClassId {
	d := s.Data()
	if t := d.DispatchReceiverType; t != 0 {
		switch t.Kind() {
		case sema.KIntersection:
			if memberscope.IsIntersectionOverride(s) && d.Original != 0 {
				return dispatchReceiverClassOrNull(d.Original)
			}
			return 0
		case sema.KClass:
			return t.ClassId()
		}
		return 0
	}
	if isStatic(s) {
		return 0
	}
	return d.DispatchClass
}

// containingNonLocalClassOfCallable is containingNonLocalClass of a callable: the class that
// represents the member's dispatch receiver class in the receiver's type, the use-site subclass
// for statics, or the containing class (0: none).
func containingNonLocalClassOfCallable(h Host, s sema.CallableSymbol, receiver *visReceiver) sema.ClassSymbol {
	ss := h.Session()
	if receiver != nil {
		if dc := dispatchReceiverClassOrNull(s); dc != 0 {
			if base, ok := starProjected(h, dc, false); ok {
				if id, ok := findClassRepresentation(h, receiver.ty, base); ok {
					if c, ok := ss.Resolver.ClassLike(ss.SessionId, id); ok {
						return c
					}
				}
			}
		}
	}
	tag := memberscope.ContainingClassLookupTag(s)
	if tag == 0 {
		return 0
	}
	containing, ok := ss.Resolver.ClassLike(ss.SessionId, tag)
	if ok && isStatic(s) {
		for _, c := range containingClasses(h) {
			if isSubclassOf(h, c, tag) {
				return c
			}
		}
	}
	return containing
}

// findClassRepresentation is ConeKotlinType.findClassRepresentation(dispatchReceiverParameterType).
func findClassRepresentation(h Host, t, dispatchReceiverParameterType sema.TypeId) (sema.ClassId, bool) {
	c := h.Session().Ctx
	among := func(types []sema.TypeId) (sema.ClassId, bool) {
		sup := dispatchReceiverParameterType.LowerBoundIfFlexible()
		for _, x := range types {
			if c.IsSubtypeOfTypes(x, sup, false) {
				return findClassRepresentation(h, x, sup)
			}
		}
		return 0, false
	}
	d := t.Value()
	switch t.Kind() {
	case sema.KClass:
		e := c.FullyExpandedType(t)
		return e.ClassId(), e.Kind() == sema.KClass
	case sema.KDynamic:
		return findClassRepresentation(h, d.Upper, dispatchReceiverParameterType)
	case sema.KFlexible, sema.KDefinitelyNotNull:
		return findClassRepresentation(h, d.Lower, dispatchReceiverParameterType)
	case sema.KCaptured:
		return among(d.Constructor.Supertypes())
	case sema.KIntegerLiteral:
		return among(ts.PossibleIntegerLiteralTypes(d.Lit.Possible))
	case sema.KIntersection:
		return among(d.Types())
	case sema.KTypeParameter:
		return among(c.GetUpperBounds(d.Param))
	}
	// Type variables and stub types of non-type-parameter origin have no class.
	return 0, false
}

func visibilityOfDecl(h Host, d visDecl) sema.Visibility {
	switch d.kind {
	case visSetter:
		return resolver.CallableVisibility(h.Session().Resolver, d.accessor)
	case visCallable:
		return visibilityOf(d.callable)
	}
	if st, ok := d.class.Data().Status.Get(); ok {
		return st.Visibility
	}
	return sema.Public
}

func originOfDecl(d visDecl) sema.Origin {
	if d.kind == visClass {
		return d.class.Data().Origin
	}
	return d.callable.Data().Origin
}

// ownerClassOfDecl is getOwnerLookupTag(): the containing class of a member (0: none).
func ownerClassOfDecl(d visDecl) sema.ClassId {
	if d.kind == visClass {
		o, _ := d.class.ClassId().Outer()
		return o
	}
	return memberscope.ContainingClassLookupTag(d.callable)
}

func packageOfDecl(d visDecl) sema.FqName {
	switch {
	case d.kind == visSetter && d.isSynthetic:
		// The setter of a synthetic property has the package of its property: that of the
		// original accessors' class.
		return memberscope.OriginalOrSelf(d.callable).Data().Id.Package
	case d.kind == visClass:
		return d.class.ClassId().Package()
	}
	return d.callable.Data().Id.Package
}

func useSiteModule(h Host) memberscope.ModuleKey {
	return memberscope.ModuleKey{Kind: memberscope.ModuleSession, Session: h.Session().SessionId}
}

func isStaticDecl(d visDecl) bool {
	if d.kind == visClass {
		return true
	}
	return isStatic(d.callable)
}

// isVariableOrNamedFunction (variables, named functions and property accessors).
func isVariableOrNamedFunction(d visDecl) bool {
	switch d.kind {
	case visSetter:
		return true
	case visCallable:
		k := d.callable.Kind()
		return k != sema.CallableConstructor && k != sema.CallableAnonymousFunction
	}
	return false
}

func isSpecificDeclarationVisible(h Host, d visDecl, receiver *visReceiver) bool {
	switch visibilityOfDecl(h, d) {
	case sema.Public, sema.UnknownVisibility, sema.LocalVisibility:
		return true
	case sema.Internal:
		m := memberscope.ModuleKeyOf(originOfDecl(d))
		return m == useSiteModule(h) || h.Session().Scopes.Env.IsFriendModule(m)
	case sema.Private, sema.PrivateToThis:
		if memberscope.ModuleKeyOf(originOfDecl(d)) != useSiteModule(h) {
			return false
		}
		owner := ownerClassOfDecl(d)
		if owner == 0 {
			o := originOfDecl(d)
			if o.Kind == sema.OriginSource || o.Kind == sema.OriginLocal {
				return o.File == h.File()
			}
			return true
		}
		return canSeePrivateMemberOf(h, d, owner, receiver)
	case sema.Protected:
		owner := ownerClassOfDecl(d)
		return owner != 0 && canSeeProtectedMemberOf(h, d, owner, receiver)
	case sema.PackagePrivate:
		return packageOfDecl(d) == useSitePackage(h)
	case sema.ProtectedAndPackage:
		if packageOfDecl(d) == useSitePackage(h) {
			return true
		}
		if owner := ownerClassOfDecl(d); owner != 0 && canSeeProtectedMemberOf(h, d, owner, receiver) {
			return true
		}
		return isPublicSetterOfProtectedSyntheticPropertyCalledFromSubclass(h, d, receiver)
	}
	return true
}

// isPublicSetterOfProtectedSyntheticPropertyCalledFromSubclass: FirJavaVisibilityChecker allows
// public setters with property assignment syntax if the getter is protected, from a subclass.
func isPublicSetterOfProtectedSyntheticPropertyCalledFromSubclass(h Host, d visDecl, receiver *visReceiver) bool {
	if receiver == nil || !receiver.isCallToPropertySetter || d.kind != visCallable {
		return false
	}
	property := d.callable
	if property.Kind() != sema.CallableSyntheticProperty {
		return false
	}
	a, ok := property.Data().Accessors.Get()
	if !ok || a.Setter == 0 || resolver.CallableVisibility(h.Session().Resolver, a.Setter) != sema.Public {
		return false
	}
	owner := memberscope.ContainingClassLookupTag(property)
	if owner == 0 {
		return false
	}
	for _, c := range containingClasses(h) {
		if isSubclassOf(h, c, owner) {
			return true
		}
	}
	return false
}

func useSitePackage(h Host) sema.FqName { return h.Session().Resolver.HirFile(h.File()).Package }

func containingClasses(h Host) []sema.ClassSymbol {
	var out []sema.ClassSymbol
	for _, d := range h.ContainingDeclarations() {
		if d.Class != 0 {
			out = append(out, d.Class)
		}
	}
	return out
}

// ownerIfCompanion is ownerIfCompanion (0: not a companion).
func ownerIfCompanion(h Host, c sema.ClassId) sema.ClassId {
	outer, ok := c.Outer()
	if !ok || c.IsLocal() {
		return 0
	}
	s := h.Session()
	sym, ok := s.Resolver.ClassLike(s.SessionId, c)
	if !ok || !s.Resolver.IsCompanion(sym) {
		return 0
	}
	return outer
}

func canSeePrivateMemberOf(h Host, d visDecl, owner sema.ClassId, receiver *visReceiver) bool {
	if co := ownerIfCompanion(h, owner); co != 0 {
		return canSeePrivateMemberOf(h, d, co, receiver)
	}
	// Private static members are not accessible through a use-site dispatch receiver.
	if receiver != nil && d.kind != visClass && !isStaticDecl(d) {
		parameterClass := dispatchReceiverClassOrNull(d.callable)
		if parameterClass == 0 {
			return true
		}
		star, ok := starProjected(h, parameterClass, true)
		if !ok {
			return true
		}
		if id, ok := findClassRepresentation(h, receiver.ty, star); !ok || id != parameterClass {
			return false
		}
		if visibilityOfDecl(h, d) == sema.PrivateToThis && !(receiver.hasThisBound && receiver.thisBound == parameterClass) {
			return false
		}
	}
	for _, c := range containingClasses(h) {
		if c.ClassId() == owner {
			return true
		}
	}
	return false
}

func starProjected(h Host, class sema.ClassId, nullable bool) (sema.TypeId, bool) {
	s := h.Session()
	sym, ok := s.Resolver.ClassLike(s.SessionId, class)
	if !ok {
		return 0, false
	}
	args := make([]sema.Projection, len(sym.Data().TypeParameters))
	return sema.ClassType(class, args, nullable), true
}

// isSubclassOf is isSubclassOf(ownerLookupTag, isStrict = false); class is a containing class of
// the use site: its own supertypes are looked up.
func isSubclassOf(h Host, class sema.ClassSymbol, owner sema.ClassId) bool {
	if class.ClassId() == owner {
		return true
	}
	s := h.Session()
	c := s.Ctx
	ownerStar, ok := starProjected(h, owner, false)
	if !ok {
		return false
	}
	for _, t := range s.Resolver.Supertypes(class) {
		e := c.FullyExpandedType(t).LowerBoundIfFlexible()
		if e.Kind() != sema.KClass {
			continue
		}
		id := e.ClassId()
		if id == owner {
			return true
		}
		if sup, ok := starProjected(h, id, false); ok && c.IsSubtypeOfTypes(sup, ownerStar, false) {
			return true
		}
	}
	return false
}

// canSeeProtectedMemberOf is canSeeProtectedMemberOf(usedSymbol, containingDeclarationOfUseSite,
// dispatchReceiver, ...).
func canSeeProtectedMemberOf(h Host, d visDecl, owner sema.ClassId, receiver *visReceiver) bool {
	// The dispatch receiver is not relevant for protected statics.
	if d.kind != visClass && isStaticDecl(d) {
		receiver = nil
	}
	isSyntheticProperty := (d.kind == visCallable && d.callable.Kind() == sema.CallableSyntheticProperty) || (d.kind == visSetter && d.isSynthetic)
	if canSeePrivateMemberOf(h, d, owner, receiver) {
		return true
	}
	if isSyntheticProperty && useSitePackage(h) == owner.Package() {
		return true
	}
	for _, c := range containingClasses(h) {
		if canSeeProtectedMemberOfClass(h, c, receiver, owner, isVariableOrNamedFunction(d), isSyntheticProperty) {
			return true
		}
	}
	return false
}

func canSeeProtectedMemberOfClass(h Host, class sema.ClassSymbol, receiver *visReceiver, owner sema.ClassId, isVariableOrNamedFunction, isSyntheticProperty bool) bool {
	if receiver != nil {
		if l := receiver.ty.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
			if co := ownerIfCompanion(h, l.ClassId()); co != 0 && isSubclassOf(h, class, co) {
				return true
			}
		}
	}
	if !isSubclassOf(h, class, owner) {
		return false
	}
	if !isVariableOrNamedFunction {
		return true
	}
	return doesReceiverFitForProtectedVisibility(h, receiver, class, owner, isSyntheticProperty)
}

// doesReceiverFitForProtectedVisibility is doesReceiverFitForProtectedVisibility.
func doesReceiverFitForProtectedVisibility(h Host, receiver *visReceiver, class sema.ClassSymbol, owner sema.ClassId, isSyntheticProperty bool) bool {
	if receiver == nil {
		return true
	}
	// super: the type of this, not of super, is checked.
	t := receiver.ty
	if receiver.superThisType != 0 {
		t = receiver.superThisType
	}
	c := h.Session().Ctx
	if star, ok := starProjected(h, class.ClassId(), false); ok && c.IsSubtypeOfTypes(c.FullyExpandedType(t), star, false) {
		return true
	}
	return isSyntheticProperty && class.ClassId().Package() == owner.Package()
}
