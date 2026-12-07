package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/exposed_visibility (kotlinc 2.4.21
// FirExposedVisibilityDeclarationChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

type relationToType uint8

const (
	relConstructor relationToType = iota
	relContainer
	relArgument
	relArgumentContainer
)

func (r relationToType) containerRelation() relationToType {
	if r == relConstructor || r == relContainer {
		return relContainer
	}
	return relArgumentContainer
}

func (r relationToType) description() string {
	switch r {
	case relContainer:
		return " containing declaration"
	case relArgument:
		return " argument"
	case relArgumentContainer:
		return " argument containing declaration"
	}
	return ""
}

type exposure struct {
	symbol           sema.ClassSymbol
	symbolVisibility effectiveVisibility
	relation         relationToType
	baseVisibility   effectiveVisibility
}

func (e *exposure) report(r *Reporter, factory string, source hir.Source) {
	r.Report(source, factory, e.baseVisibility.render(), e.symbol.ClassId().ShortName().String(), e.relation.description(), e.symbolVisibility.render())
}

type exposedChecker struct {
	ctx *Context
	d   *DeclNode
}

// exposedVisibilityChecker is FirExposedVisibilityDeclarationChecker.
func exposedVisibilityChecker(ctx *Context, d *DeclNode, r *Reporter) {
	c := &exposedChecker{ctx, d}
	switch k := d.Decl.Kind.(type) {
	case *hir.TypeAliasDecl:
		c.checkTypeAlias(k.TypeParameters, r)
	case *hir.PropertyDecl:
		c.checkProperty(k, r)
	case *hir.FunctionDecl, *hir.ConstructorDecl:
		c.checkFunction(r)
	case *hir.ClassDecl:
		if !k.IsAnonymousObject {
			c.checkClass(k, r)
		}
	}
}

func (c *exposedChecker) typeRefSource(id sema.TypeRefId) hir.Source {
	return c.d.Arena.TypeRef(id).Source
}

func (c *exposedChecker) checkClass(k *hir.ClassDecl, r *Reporter) {
	class, ok := c.d.Class()
	if !ok {
		return
	}
	v, ok := classEffectiveVisibility(c.ctx, class)
	if !ok {
		return
	}
	c.checkSupertypes(k, class, v, r)
	c.checkParameterBounds(k.TypeParameters, v, true, r)
}

func (c *exposedChecker) checkSupertypes(k *hir.ClassDecl, class sema.ClassSymbol, v effectiveVisibility, r *Reporter) {
	if v.Kind == evLocal {
		return
	}
	supers, ok := class.Data().Supertypes.Get()
	if !ok || len(supers) != len(k.SuperTypes) {
		return
	}
	isInterface := k.ClassKind == sema.KindInterface
	for i, ref := range k.SuperTypes {
		source := c.typeRefSource(ref)
		if !source.IsReal() {
			continue
		}
		s, ok := exposedRegularClass(c.ctx, supers[i])
		if !ok {
			continue
		}
		superIsInterface := s.Data().Like.Tag == sema.LikeClass && s.Data().Like.Class == sema.KindInterface
		if superIsInterface != isInterface {
			continue
		}
		if e, ok := c.findExposure(supers[i], v, false); ok {
			factory := "EXPOSED_SUPER_CLASS"
			if isInterface {
				factory = "EXPOSED_SUPER_INTERFACE"
			}
			e.report(r, factory, source)
		}
	}
}

func (c *exposedChecker) checkParameterBounds(params []sema.DeclId, v effectiveVisibility, isClass bool, r *Reporter) {
	if v.Kind == evLocal {
		return
	}
	if _, ok := c.d.Decl.Kind.(*hir.ConstructorDecl); ok {
		return
	}
	factory := func(f Feature) string {
		if supports(c.ctx, f) || isClass {
			return "EXPOSED_TYPE_PARAMETER_BOUND"
		}
		return "EXPOSED_TYPE_PARAMETER_BOUND_DEPRECATION_WARNING"
	}
	forNonInternal := factory(FeatureReportExposedTypeForMoreCasesOfTypeParameterBounds)
	forInternal := factory(FeatureReportExposedTypeForInternalTypeParameterBounds)
	for _, tp := range params {
		decl, ok := c.d.Arena.Decl(tp).Kind.(*hir.TypeParameterDecl)
		if !ok {
			continue
		}
		s := c.ctx.SymbolOf(c.d.Arena, tp)
		if s.Kind != resolver.DeclTypeParameter {
			continue
		}
		bounds, ok := s.Param.Data().Bounds.Get()
		if !ok || len(bounds) != len(decl.Bounds) {
			continue
		}
		for i, ref := range decl.Bounds {
			if e, ok := c.findExposure(bounds[i], v, true); ok {
				e.report(r, forNonInternal, c.typeRefSource(ref))
			} else if e, ok := c.findExposure(bounds[i], v, false); ok {
				e.report(r, forInternal, c.typeRefSource(ref))
			}
		}
	}
}

func (c *exposedChecker) checkTypeAlias(params []sema.DeclId, r *Reporter) {
	alias, ok := c.d.Class()
	if !ok {
		return
	}
	v, ok := classEffectiveVisibility(c.ctx, alias)
	if !ok || v.Kind == evLocal {
		return
	}
	c.checkParameterBounds(params, v, false, r)
	if expanded, ok := alias.Data().AliasExpansion.Get(); ok {
		if e, ok := c.findExposure(expanded, v, false); ok {
			e.report(r, "EXPOSED_TYPEALIAS_EXPANDED_TYPE", c.d.Decl.Source)
		}
	}
}

func (c *exposedChecker) checkFunction(r *Reporter) {
	if !c.d.Decl.Source.IsReal() {
		return
	}
	function, ok := c.d.Callable()
	if !ok {
		return
	}
	v, ok := callableEffectiveVisibility(c.ctx, function)
	if !ok {
		return
	}
	var typeParameters, valueParameters, contextParameters []sema.DeclId
	var receiver *hir.ReceiverParameter
	_, isFunction := c.d.Decl.Kind.(*hir.FunctionDecl)
	switch k := c.d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		typeParameters, valueParameters, contextParameters, receiver = k.TypeParameters, k.ValueParameters, k.ContextParameters, k.Receiver
	case *hir.ConstructorDecl:
		if st, ok := function.Data().Status.Get(); ok && st.Has(sema.StatusFromSealed) {
			v = ev(evPrivateInClass)
		}
		typeParameters, valueParameters, contextParameters = k.TypeParameters, k.ValueParameters, k.ContextParameters
	}
	nonLocal := v.Kind != evLocal
	sig, ok := function.Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	if nonLocal && isFunction {
		if rt, ok := function.Data().ReturnType.Get(); ok {
			if e, ok := c.findExposure(rt, v, false); ok {
				e.report(r, "EXPOSED_FUNCTION_RETURN_TYPE", c.d.Decl.Source)
			}
		}
	}
	if len(valueParameters) == len(sig.ValueParameters) {
		for i, p := range valueParameters {
			c.checkParameterExposure(p, sig.ValueParameters[i].Type, v, r)
		}
	}
	if len(contextParameters) == len(sig.ContextParameters) {
		for i, p := range contextParameters {
			c.checkParameterExposure(p, sig.ContextParameters[i].Type, v, r)
		}
	}
	if nonLocal && receiver != nil && sig.Receiver != 0 {
		if e, ok := c.findExposure(sig.Receiver, v, false); ok {
			e.report(r, "EXPOSED_RECEIVER_TYPE", c.typeRefSource(receiver.TypeRef))
		}
	}
	c.checkParameterBounds(typeParameters, v, false, r)
}

func (c *exposedChecker) checkProperty(p *hir.PropertyDecl, r *Reporter) {
	if p.FromParameter != 0 || p.IsLocal || !c.d.Decl.Source.IsReal() {
		return
	}
	property, ok := c.d.Callable()
	if !ok {
		return
	}
	v, ok := callableEffectiveVisibility(c.ctx, property)
	if !ok || v.Kind == evLocal {
		return
	}
	if t, ok := property.Data().ReturnType.Get(); ok {
		if e, ok := c.findExposure(t, v, false); ok {
			e.report(r, "EXPOSED_PROPERTY_TYPE", c.d.Decl.Source)
		}
	}
	sig, hasSig := property.Data().Signature.Get()
	if p.Receiver != nil && hasSig && sig != nil && sig.Receiver != 0 {
		if e, ok := c.findExposure(sig.Receiver, v, false); ok {
			e.report(r, "EXPOSED_RECEIVER_TYPE", c.typeRefSource(p.Receiver.TypeRef))
		}
	}
	c.checkParameterBounds(p.TypeParameters, v, false, r)
	if hasSig && sig != nil && len(p.ContextParameters) == len(sig.ContextParameters) {
		for i, x := range p.ContextParameters {
			c.checkParameterExposure(x, sig.ContextParameters[i].Type, v, r)
		}
	}
}

// checkParameterExposure is FirValueParameter.checkExposure.
func (c *exposedChecker) checkParameterExposure(parameter sema.DeclId, ty sema.TypeId, v effectiveVisibility, r *Reporter) {
	decl := c.d.Arena.Decl(parameter)
	vp, ok := decl.Kind.(*hir.ValueParameterDecl)
	if !ok {
		return
	}
	if v.Kind != evLocal {
		if e, ok := c.findExposure(ty, v, false); ok {
			factory := "EXPOSED_PARAMETER_TYPE"
			if vp.Kind == hir.ParamLegacyContextReceiver {
				factory = "EXPOSED_RECEIVER_TYPE"
			}
			e.report(r, factory, decl.Source)
			return
		}
	}
	if !vp.HasValOrVar {
		return
	}
	property := c.correspondingProperty(parameter)
	if property == 0 {
		return
	}
	pv, ok := callableEffectiveVisibility(c.ctx, property)
	if !ok || pv.Kind == evLocal {
		return
	}
	pt, ok := property.Data().ReturnType.Get()
	if !ok {
		return
	}
	if e, ok := c.findExposure(pt, pv, false); ok {
		e.report(r, "EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR", decl.Source)
	}
}

// correspondingProperty is the class property generated from a primary constructor parameter.
func (c *exposedChecker) correspondingProperty(parameter sema.DeclId) sema.CallableSymbol {
	n := len(c.ctx.ContainingDeclarations)
	if n == 0 {
		return 0
	}
	class := &c.ctx.ContainingDeclarations[n-1]
	k, ok := isRegularClassDecl(class.Decl)
	if !ok {
		return 0
	}
	for _, m := range k.Declarations {
		if p, ok := class.Arena.Decl(m).Kind.(*hir.PropertyDecl); ok && p.FromParameter == parameter {
			if s := c.ctx.SymbolOf(class.Arena, m); s.Kind == resolver.DeclCallable {
				return s.Callable
			}
			return 0
		}
	}
	return 0
}

func (c *exposedChecker) findExposure(ty sema.TypeId, base effectiveVisibility, ignoreInternal bool) (*exposure, bool) {
	var visited []sema.TypeId
	return c.findExposureIn(ty, base, ignoreInternal, &visited)
}

// findExposureIn is ConeKotlinType.findVisibilityExposure.
func (c *exposedChecker) findExposureIn(ty sema.TypeId, base effectiveVisibility, ignoreInternal bool, visited *[]sema.TypeId) (*exposure, bool) {
	if slices.Contains(*visited, ty) {
		return nil, false
	}
	*visited = append(*visited, ty)
	switch d := ty.Value(); {
	case d.Kind == sema.KClass:
	case d.Kind == sema.KFlexible && d.Lower.Kind() == sema.KClass:
		ty = d.Lower
	default:
		return nil, false
	}
	id := fullyExpanded(c.ctx, ty).ClassId()
	if id == 0 {
		return nil, false
	}
	symbol, ok := c.ctx.classLike(id)
	if !ok {
		return nil, false
	}
	var vis effectiveVisibility
	hasVis := false
	if symbol.Data().Like.Tag != sema.LikeAnonymousObject {
		vis, hasVis = classEffectiveVisibility(c.ctx, symbol)
	}
	if ignoreInternal && hasVis && vis.Kind == evInternal {
		return nil, false
	}
	if hasVis {
		isIP := func(k evKind) bool { return k == evInternal || k == evPackagePrivate }
		mixed := isIP(vis.Kind) && isIP(base.Kind) && vis != base
		if !mixed {
			if p := c.ctx.evRelation(vis, base); p == permLess || p == permUnknown {
				return c.symbolWithRelation(symbol, vis, base, len(*visited) > 1), true
			}
		}
	}
	for i, a := range ty.TypeArguments() {
		if a.Kind == sema.ProjStar {
			s, ok := exposedRegularClass(c.ctx, ty)
			if !ok || i >= len(s.Data().TypeParameters) {
				continue
			}
			bounds, ok := s.Data().TypeParameters[i].Data().Bounds.Get()
			if !ok {
				continue
			}
			for _, b := range bounds {
				if e, ok := c.findExposureIn(b, base, ignoreInternal, visited); ok {
					return e, true
				}
			}
			continue
		}
		if e, ok := c.findExposureIn(a.Type, base, ignoreInternal, visited); ok {
			return e, true
		}
	}
	return nil, false
}

// symbolWithRelation is symbolWithRelation: the outermost container as invisible as the symbol.
func (c *exposedChecker) symbolWithRelation(symbol sema.ClassSymbol, symbolVisibility, baseVisibility effectiveVisibility, fromTypeArgument bool) *exposure {
	visibility := symbolVisibility.toVisibility()
	visibilityOf := func(s sema.ClassSymbol) (sema.Visibility, bool) {
		st, ok := s.Data().Status.Get()
		return st.Visibility, ok
	}
	lowestVisibility, hasLowest := visibilityOf(symbol)
	lowest := symbol
	for outer, ok := symbol.ClassId().Outer(); ok; {
		cur, found := c.ctx.classLike(outer)
		if !found {
			break
		}
		if hasLowest && lowestVisibility == visibility {
			break
		}
		if cv, ok := visibilityOf(cur); ok && hasLowest {
			if r, ok := compareVisibility(cv, lowestVisibility); ok && r < 0 {
				lowest, lowestVisibility = cur, cv
			}
		}
		outer, ok = cur.ClassId().Outer()
	}
	relation := relConstructor
	if fromTypeArgument {
		relation = relArgument
	}
	if lowest != symbol {
		relation = relation.containerRelation()
	}
	return &exposure{lowest, symbolVisibility, relation, baseVisibility}
}

// exposedRegularClass is ConeKotlinType.toRegularClassSymbol() (any class-like but type aliases).
func exposedRegularClass(ctx *Context, t sema.TypeId) (sema.ClassSymbol, bool) {
	id := t.LowerBoundIfFlexible().ClassId()
	if id == 0 {
		return 0, false
	}
	s, ok := ctx.classLike(id)
	if !ok || s.Data().Like.Tag == sema.LikeTypeAlias {
		return 0, false
	}
	return s, true
}
