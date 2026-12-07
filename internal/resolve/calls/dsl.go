package calls

// CheckShadowedImplicits / CheckDslScopeViolation of ResolutionStages.kt (with
// CheckReceiverShadowedByContextParameter), via crates/kestrel_resolve/src/calls/stages/dsl.rs.

import (
	"slices"

	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
)

type implicitKind uint8

const (
	implicitDispatchReceiver implicitKind = iota
	implicitExtensionReceiver
	implicitContextArgument
)

// checkShadowedImplicits is CheckShadowedImplicits.
func checkShadowedImplicits(h Host, c *Candidate, sink *CheckerSink) bool {
	if a := c.DispatchReceiver(); a != nil {
		checkImplicit(h, a, c, implicitDispatchReceiver, sink)
	}
	if a := c.ChosenExtensionReceiver(); a != nil {
		checkImplicit(h, a, c, implicitExtensionReceiver, sink)
	}
	if as, _ := c.ContextArguments(); len(as) != 0 {
		for _, a := range as {
			checkImplicit(h, a, c, implicitContextArgument, sink)
		}
	}
	// The extension receiver of a value of a functional type is the first argument of its invoke
	// call, after the context arguments.
	if c.CallInfo.IsImplicitInvoke() && c.ArgumentMappingInitialized() {
		n := max(c.ExpectedContextParameterCountForInvoke, 0)
		for i, a := range c.Arguments() {
			kind := implicitExtensionReceiver
			if i < n {
				kind = implicitContextArgument
			}
			checkImplicit(h, a, c, kind, sink)
		}
	}
	return true
}

// implicitValueOf is the implicit value an atom denotes (implicitlyReferencedSymbolOrNull).
func implicitValueOf(h Host, a *Atom) *towerdata.ImplicitValue {
	switch a.Expr.Kind {
	case AtomExprImplicit:
		return a.Expr.Value
	case AtomExprBody:
		e := a.Expr.Expr
		if k := h.ExprKind(e); k.Tag == ExprSmartCast {
			e = k.Original
		}
		if k := h.ExprKind(e); k.Tag == ExprThisReceiver && k.IsImplicit && k.ImplicitValue != nil {
			return k.ImplicitValue
		}
	}
	return nil
}

func checkImplicit(h Host, a *Atom, c *Candidate, kind implicitKind, sink *CheckerSink) {
	value := implicitValueOf(h, a)
	if value == nil {
		return
	}
	var values []*towerdata.ImplicitValue
	for _, v := range h.TowerDataContext().Values.ImplicitValues() {
		if v.Kind != towerdata.Inaccessible {
			values = append(values, v)
		}
	}
	owner := value.Bound.ContainingDeclarationIfParameter()
	start := slices.IndexFunc(values, func(v *towerdata.ImplicitValue) bool { return v.Bound.ContainingDeclarationIfParameter() == owner })
	if start < 0 {
		return
	}
	closer := values[start:]
	// CheckDslScopeViolation.check
	markers := dslMarkers(h, value.Bound, a.ResolvedType(h))
	if len(markers) != 0 {
		for _, v := range closer {
			if v.Bound == value.Bound {
				continue
			}
			if slices.ContainsFunc(dslMarkers(h, v.Bound, v.Type()), func(m sema.ClassId) bool { return slices.Contains(markers, m) }) {
				sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DDslScopeViolation, Symbol: c.Symbol()})
				break
			}
		}
	}
	if kind != implicitContextArgument {
		checkReceiverShadowedByContextParameter(h, c, closer, kind, sink)
	}
}

// checkReceiverShadowedByContextParameter is CheckReceiverShadowedByContextParameter: the implicit
// receiver the candidate takes is shadowed by a context parameter of a closer (or the same) level
// whose type fits the receiver too.
func checkReceiverShadowedByContextParameter(h Host, c *Candidate, closer []*towerdata.ImplicitValue, kind implicitKind, sink *CheckerSink) {
	hasContext := slices.ContainsFunc(closer, func(v *towerdata.ImplicitValue) bool { return v.Kind == towerdata.ContextParameter })
	s := c.Symbol()
	if !hasContext || s.Kind != SymbolCallable {
		return
	}
	original := memberscope.OriginalOrSelf(s.Callable)
	ss := h.Session()
	starProjected := func(class sema.ClassId) (sema.TypeId, bool) {
		sym, ok := ss.Resolver.ClassLike(ss.SessionId, class)
		if !ok {
			return 0, false
		}
		args := make([]sema.Projection, len(sym.Data().TypeParameters))
		for i := range args {
			args[i] = sema.Projection{Kind: sema.ProjStar}
		}
		return sema.ClassType(class, args, false), true
	}
	var receiverType sema.TypeId
	if kind == implicitDispatchReceiver {
		receiverType = original.Data().DispatchReceiverType
		if receiverType == 0 && original.Data().DispatchClass != 0 {
			receiverType, _ = starProjected(original.Data().DispatchClass)
		}
	} else {
		receiverType = signatureOf(original).Receiver
	}
	if receiverType == 0 {
		return
	}
	potential := receiverType
	if e := ss.Ctx.FullyExpandedType(receiverType.UpperBoundIfFlexible()); e.Kind() == sema.KClass {
		if t, ok := starProjected(e.ClassId()); ok {
			potential = t
		}
	}
	var compatible []sema.CallableSymbol
	for _, v := range closer {
		if v.Kind == towerdata.ContextParameter && c.System().IsSubtypeConstraintCompatible(v.Type(), potential) && v.Bound.Kind == towerdata.BoundContextParameter {
			compatible = append(compatible, v.Bound.Parameter)
		}
	}
	if len(compatible) != 0 {
		sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DReceiverShadowedByContextParameter, Symbol: c.Symbol(),
			IsDispatchOfMemberExtension: kind == implicitDispatchReceiver && signatureOf(s.Callable).Receiver != 0, CompatibleContextParameters: compatible})
	}
}

// dslMarkers is getDslMarkersOfImplicitValue: the markers of the type of the value, and for a
// value of a lambda those written on the function type of the parameter the lambda is passed for.
func dslMarkers(h Host, bound towerdata.BoundSymbol, t sema.TypeId) []sema.ClassId {
	var out []sema.ClassId
	var functionType sema.TypeId
	if (bound.Kind == towerdata.BoundExtensionReceiver || bound.Kind == towerdata.BoundContextParameter) && bound.Owner.Kind() == sema.CallableAnonymousFunction {
		functionType = h.MatchingParameterFunctionType(bound.Owner)
	}
	var visited []sema.TypeId
	if functionType != 0 {
		x := h.Session().Ctx
		out = addDslAnnotations(h, functionType.Attrs().Annotations, out)
		switch bound.Kind {
		case towerdata.BoundContextParameter:
			index := slices.IndexFunc(signatureOf(bound.Owner).ContextParameters, func(p sema.ValueParam) bool { return p.Symbol == bound.Parameter })
			if index >= 0 {
				if cs := contextParameterTypes(x, functionType); index < len(cs) {
					out = collectDslMarkers(h, cs[index], out, &visited)
					visited = visited[:0]
				}
			}
		case towerdata.BoundExtensionReceiver:
			if r, ok := functionReceiverType(x, functionType); ok {
				out = collectDslMarkers(h, r, out, &visited)
				visited = visited[:0]
			}
		}
	}
	return collectDslMarkers(h, t, out, &visited)
}

func addDslAnnotation(h Host, a sema.ClassId, out []sema.ClassId) []sema.ClassId {
	if slices.Contains(out, a) {
		return out
	}
	ss := h.Session()
	if class, ok := ss.Resolver.ClassLike(ss.SessionId, a); ok {
		dsl := sema.StandardClassIDs().Annotations.DslMarker
		if slices.ContainsFunc(classAnnotationsOf(class), func(x sema.AnnotationValue) bool { return x.ClassId == dsl }) {
			out = append(out, a)
		}
	}
	return out
}

func addDslAnnotations(h Host, as []sema.ClassId, out []sema.ClassId) []sema.ClassId {
	for _, a := range as {
		out = addDslAnnotation(h, a, out)
	}
	return out
}

func collectDslMarkers(h Host, t sema.TypeId, out []sema.ClassId, visited *[]sema.TypeId) []sema.ClassId {
	if slices.Contains(*visited, t) {
		return out
	}
	*visited = append(*visited, t)
	if a := t.Attrs().Abbreviation; a != 0 {
		t = a
	}
	out = addDslAnnotations(h, t.Attrs().Annotations, out)
	ss := h.Session()
	d := t.Value()
	switch t.Kind() {
	case sema.KFlexible:
		out = collectDslMarkers(h, d.Lower, out, visited)
		out = collectDslMarkers(h, d.Upper, out, visited)
	case sema.KCaptured:
		if d.Constructor.Data().Projection.Kind == sema.ProjOut {
			for _, st := range d.Constructor.Supertypes() {
				out = collectDslMarkers(h, st, out, visited)
			}
		}
	case sema.KDefinitelyNotNull:
		out = collectDslMarkers(h, d.Original(), out, visited)
	case sema.KIntersection:
		for _, x := range d.Types() {
			out = collectDslMarkers(h, x, out, visited)
		}
	case sema.KClass:
		sym, ok := ss.Resolver.ClassLike(ss.SessionId, d.Class)
		if !ok {
			return out
		}
		for _, a := range classAnnotationsOf(sym) {
			out = addDslAnnotation(h, a.ClassId, out)
		}
		if sym.Data().Like.Tag == sema.LikeTypeAlias {
			if e, ok := ss.Resolver.AliasExpansion(sym); ok {
				out = collectDslMarkers(h, e, out, visited)
			}
		} else {
			for _, st := range ss.Resolver.Supertypes(sym) {
				out = collectDslMarkers(h, st, out, visited)
			}
		}
	case sema.KTypeParameter:
		for _, b := range ss.Ctx.GetUpperBounds(d.Param) {
			out = collectDslMarkers(h, b, out, visited)
		}
	}
	return out
}
