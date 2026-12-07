package checkers

// Ports of crates/kestrel_resolve/src/checkers/{types/upper_bound,
// expression/type_in_lhs_of_callable_reference} (kotlinc 2.4.21 FirUpperBoundViolatedTypeChecker,
// FirUpperBoundViolatedQualifiedAccessExpressionChecker, checkUpperBoundViolated,
// FE10LikeConeSubstitutor, FirTypeInLhsOfCallableReferenceChecker).

import (
	"fmt"
	"os"
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// upperBoundOptions are the flags of checkUpperBoundViolated.
type upperBoundOptions struct {
	reportExpansionError, ignoreTypeParameters, inOperatorOrBounds, typeAliasExpansion bool
}

type substituteFunc func(c ts.Context, t sema.TypeId) sema.TypeId

// upperBoundViolatedTypeChecker is FirUpperBoundViolatedTypeChecker.
func upperBoundViolatedTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if t.Nested || t.ExpressionTypeArgument || !t.TypeRef.Source.IsReal() {
		return
	}
	withoutArguments := false
	if u, ok := t.TypeRef.Kind.(*hir.UserTypeRef); ok && len(u.Qualifier) > 0 && len(u.Qualifier[len(u.Qualifier)-1].TypeArguments) == 0 {
		withoutArguments = true
	}
	inTypeOperator := false
	if n := len(ctx.containingExprs); n > 0 {
		if op, ok := t.Arena.Expr(ctx.containingExprs[n-1]).Kind.(*hir.TypeOperatorCall); ok && op.TypeRef == t.Id {
			inTypeOperator = true
		}
	}
	if inTypeOperator && withoutArguments {
		return
	}
	n := len(ctx.ContainingDeclarations)
	inBoundsOfNonClass := false
	if n > 0 {
		if _, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.TypeParameterDecl); ok {
			inBoundsOfNonClass = true
			if n > 1 {
				if _, ok := ctx.ContainingDeclarations[n-2].Decl.Kind.(*hir.ClassDecl); ok {
					inBoundsOfNonClass = false
				}
			}
		}
	}
	ignoreTypeParameters := false
	if n > 0 {
		_, ignoreTypeParameters = ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.TypeAliasDecl)
	}
	if t.Ty == 0 {
		return
	}
	ty := t.Ty.LowerBoundIfFlexible()
	if ty.Kind() != sema.KClass {
		return
	}
	source := t.TypeRef.Source
	checkUpperBoundType(ctx, t.Arena, t.Id, ty, &source, upperBoundOptions{ignoreTypeParameters: ignoreTypeParameters, inOperatorOrBounds: inTypeOperator || inBoundsOfNonClass}, r)
}

// upperBoundViolatedQualifiedAccessChecker is FirUpperBoundViolatedQualifiedAccessExpressionChecker.
func upperBoundViolatedQualifiedAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	upperBoundViolatedQualifiedAccess(ctx, e, r, true)
}

// VerifyW4Checkers (KESTREL_VERIFY_W4_CHECKERS) runs the full check where a checker's negative
// summary skipped it, and panics when it reports.
var VerifyW4Checkers = os.Getenv("KESTREL_VERIFY_W4_CHECKERS") != ""

// upperBoundViolatedQualifiedAccess: skipUnbounded lets a call without written type arguments
// whose type parameters are all bounded by Any? only, and whose inferred arguments carry no
// source, return early: every argument is then implicit (no nested check) and a subtype of
// Any?, so nothing is reported.
func upperBoundViolatedQualifiedAccess(ctx *Context, e *ExprNode, r *Reporter, skipUnbounded bool) {
	var callee *hir.Reference
	var typeArguments []hir.TypeProjectionRef
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, typeArguments, resolved = &k.Callee, k.TypeArguments, k.Resolved
	case *hir.Call:
		callee, typeArguments, resolved = &k.Callee, k.TypeArguments, k.Resolved
	default:
		return
	}
	var symbol sema.CallableSymbol
	var calleeSource hir.Source
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind != hir.SymCallable {
			return
		}
		symbol, calleeSource = callee.ResolvedSymbol.Callable, callee.Source
	case hir.RefResolvedError:
		err := callee.ResolvedError
		if err == nil || err.Symbol.Kind != hir.SymCallable {
			return
		}
		if e.Arena.Body != 0 {
			if c := ctx.Bodies.Cone(e.Arena.Body, err.Diagnostic); c != nil && c.Kind == body.ConeCall && c.Call != nil && c.Call.Factory == "UNRESOLVED_REFERENCE_WRONG_RECEIVER" {
				return
			}
		}
		symbol, calleeSource = err.Symbol.Callable, err.Source
	default:
		return
	}
	params := calls.TypeParametersOf(symbol, ctx.classLike)
	if skipUnbounded && len(typeArguments) == 0 && unboundedImplicitArguments(ctx, params, resolved) && calls.TypeAliasOfConstructor(symbol) == 0 {
		if VerifyW4Checkers {
			scratch := &Reporter{File: r.File}
			upperBoundViolatedQualifiedAccess(ctx, e, scratch, false)
			if len(scratch.Diagnostics) != 0 {
				panic(fmt.Sprintf("KESTREL_VERIFY_W4_CHECKERS: upperBoundViolatedQualifiedAccessChecker skipped %v", scratch.Diagnostics))
			}
		}
		return
	}
	inferredAt := func(i int) (sema.TypeId, bool) {
		if resolved == nil || i >= len(resolved.TypeArguments) {
			return 0, false
		}
		return resolved.TypeArguments[i].TypeOrNone()
	}
	var args []sema.Projection
	if len(typeArguments) == 0 && resolved != nil {
		implicit := sema.TypeArgumentSource{Source: calleeSource, Implicit: true}
		for _, p := range resolved.TypeArguments {
			t, ok := p.TypeOrNone()
			if !ok {
				return
			}
			args = append(args, withTypeArgumentSource(sema.Projection{Kind: sema.ProjInvariant, Type: t}, implicit))
		}
	}
	for i, a := range typeArguments {
		switch a.Kind {
		case hir.ProjInvariant:
			written := e.Arena.TypeRef(a.TypeRef).Ty
			if written == 0 {
				return
			}
			t := written
			if inferred, ok := inferredAt(i); ok && !ctx.Types().FullyExpandedType(written).IsError() {
				t = inferred
			}
			args = append(args, withTypeArgumentSource(sema.Projection{Kind: sema.ProjInvariant, Type: t}, sema.TypeArgumentSource{TypeRef: a.TypeRef, Source: a.Source}))
		case hir.ProjPlaceholder:
			t, ok := inferredAt(i)
			if !ok {
				return
			}
			args = append(args, sema.Projection{Kind: sema.ProjInvariant, Type: t})
		default:
			return
		}
	}
	// computeTypeArguments: the type parameters past the written arguments (a wrong number of
	// them) get the inferred types, with the callee as implicit source.
	if len(typeArguments) > 0 && len(typeArguments) < len(params) && resolved != nil {
		implicit := sema.TypeArgumentSource{Source: calleeSource, Implicit: true}
		for i := len(typeArguments); i < len(params); i++ {
			t, ok := inferredAt(i)
			if !ok {
				return
			}
			args = append(args, withTypeArgumentSource(sema.Projection{Kind: sema.ProjInvariant, Type: t}, implicit))
		}
	}
	if len(args) != len(params) {
		return
	}
	var subst []ts.ParamSubstitution
	for i, p := range params {
		if t, ok := args[i].TypeOrNone(); ok {
			subst = append(subst, ts.ParamSubstitution{Param: p, Type: t})
		}
	}
	substitutor := ts.CreateSubstitutorByMap(subst, false)
	fallback := e.Expr.Source
	if alias := calls.TypeAliasOfConstructor(symbol); alias != 0 {
		tps := alias.Data().TypeParameters
		dargs := make([]sema.Projection, len(tps))
		for i, p := range tps {
			dargs[i] = sema.Projection{Kind: sema.ProjInvariant, Type: sema.TypeParameterType(p, false)}
		}
		notExpanded := substitutor.SubstituteOrSelf(ctx.Types(), sema.ClassType(alias.ClassId(), dargs, false))
		checkUpperBoundType(ctx, e.Arena, 0, notExpanded, &fallback, upperBoundOptions{}, r)
		return
	}
	checkUpperBoundArguments(ctx, e.Arena, params, args, func(c ts.Context, t sema.TypeId) sema.TypeId { return substitutor.SubstituteOrSelf(c, t) }, &fallback, upperBoundOptions{}, r)
}

// unboundedImplicitArguments: every type parameter is bounded by Any? only and no inferred
// type argument has a source of its own (one would make it explicit).
func unboundedImplicitArguments(ctx *Context, params []sema.TypeParamId, resolved *hir.ResolvedAccess) bool {
	c := ctx.Types()
	for _, p := range params {
		if !onlyNullableAny(c.GetUpperBounds(p)) {
			return false
		}
	}
	if resolved != nil {
		for _, a := range resolved.TypeArguments {
			if t, ok := a.TypeOrNone(); ok {
				if at := t.Attrs(); at != nil && at.Source != nil {
					return false
				}
			}
		}
	}
	return true
}

// onlyNullableAny: the bounds are exactly [Any?]. No bounds at all is not Any?: the full check
// keeps its own path for them (the intersection of nothing).
func onlyNullableAny(bounds []sema.TypeId) bool {
	return len(bounds) == 1 && ts.IsNullableAny(bounds[0])
}

// withTypeArgumentSource is ConeTypeProjection.withSource (an existing source is kept).
func withTypeArgumentSource(p sema.Projection, s sema.TypeArgumentSource) sema.Projection {
	t, ok := p.TypeOrNone()
	if !ok {
		return p
	}
	attrs := sema.Attrs{}
	if a := t.Attrs(); a != nil {
		if a.Source != nil {
			return p
		}
		attrs = *a
	}
	src := s
	attrs.Source = &src
	return ts.ReplaceProjectionType(p, t.WithAttrs(&attrs))
}

func typeArgumentSourceOf(a hir.TypeProjectionRef) sema.TypeArgumentSource {
	if a.Kind == hir.ProjStar || a.Kind == hir.ProjPlaceholder {
		return sema.TypeArgumentSource{Source: a.Source}
	}
	return sema.TypeArgumentSource{TypeRef: a.TypeRef, Source: a.Source}
}

// extractArgumentsTypeRefAndSource is extractArgumentsTypeRefAndSource(typeRef).
func extractArgumentsTypeRefAndSource(a Arena, id sema.TypeRefId) ([]sema.TypeArgumentSource, bool) {
	of := func(r sema.TypeRefId) sema.TypeArgumentSource {
		return sema.TypeArgumentSource{TypeRef: r, Source: a.TypeRef(r).Source}
	}
	var out []sema.TypeArgumentSource
	switch k := a.TypeRef(id).Kind.(type) {
	case *hir.UserTypeRef:
		for i := len(k.Qualifier) - 1; i >= 0; i-- {
			for _, x := range k.Qualifier[i].TypeArguments {
				out = append(out, typeArgumentSourceOf(x))
			}
		}
	case *hir.FunctionTypeRef:
		for _, x := range k.ContextParameters {
			out = append(out, of(x))
		}
		if k.Receiver != 0 {
			out = append(out, of(k.Receiver))
		}
		for _, p := range k.Parameters {
			out = append(out, of(p.TypeRef))
		}
		out = append(out, of(k.ReturnType))
	default:
		return nil, false
	}
	return out, true
}

// checkUpperBoundType is checkUpperBoundViolated(typeRef, notExpandedType, ...); typeRef 0: none.
func checkUpperBoundType(ctx *Context, a Arena, typeRef sema.TypeRefId, notExpanded sema.TypeId, fallback *hir.Source, options upperBoundOptions, r *Reporter) {
	abbreviated := notExpanded
	if at := notExpanded.Attrs(); at != nil && at.Abbreviation != 0 {
		abbreviated = at.Abbreviation
	}
	var ty sema.TypeId
	if typeRef != 0 {
		if abbreviated.Kind() != sema.KClass {
			return
		}
		sources, ok := extractArgumentsTypeRefAndSource(a, typeRef)
		if !ok {
			return
		}
		aargs := abbreviated.TypeArguments()
		args := make([]sema.Projection, len(aargs))
		for i, p := range aargs {
			if i < len(sources) {
				p = withTypeArgumentSource(p, sources[i])
			}
			args[i] = p
		}
		expanded := fullyExpanded(ctx, ts.WithArguments(abbreviated, args))
		whole := sema.TypeArgumentSource{Source: a.TypeRef(typeRef).Source}
		eargs := expanded.TypeArguments()
		wrapped := make([]sema.Projection, len(eargs))
		for i, p := range eargs {
			wrapped[i] = withTypeArgumentSource(p, whole)
		}
		ty = ts.WithArguments(expanded, wrapped)
	} else {
		ty = fullyExpanded(ctx, notExpanded)
	}
	if ty.Kind() != sema.KClass {
		return
	}
	args := ty.TypeArguments()
	if len(args) == 0 {
		return
	}
	symbol, ok := ctx.classLike(ty.Value().Class)
	if !ok || symbol.Data().Like.Tag == sema.LikeTypeAlias {
		return
	}
	params := symbol.Data().TypeParameters
	if len(params) == 0 {
		return
	}
	substitute := fe10LikeSubstitutor(params, args)
	aliasExpansion := false
	if id := abbreviated.ClassId(); id != 0 {
		_, aliasExpansion = ctx.R.TypeAlias(ctx.Session, id)
	}
	options.reportExpansionError, options.typeAliasExpansion = true, aliasExpansion
	checkUpperBoundArguments(ctx, a, params, args, substitute, fallback, options, r)
}

// fe10LikeSubstitutor is FE10LikeConeSubstitutor(typeParameters, typeArguments).
func fe10LikeSubstitutor(params []sema.TypeParamId, args []sema.Projection) substituteFunc {
	projectionOf := func(t sema.TypeId) (sema.Projection, bool) {
		d := t.Value()
		if d.Kind != sema.KTypeParameter {
			return sema.Projection{}, false
		}
		for i, p := range params {
			if p == d.Param && i < len(args) {
				return args[i], true
			}
		}
		return sema.Projection{}, false
	}
	var s ts.Substitutor
	substituteArgument := func(c ts.Context, p sema.Projection) (sema.Projection, bool) {
		t, ok := p.TypeOrNone()
		if !ok {
			return p, false
		}
		substituted, ok := s.SubstituteOrNull(c, t)
		if !ok {
			return p, false
		}
		from, ok := projectionOf(t.LowerBoundIfFlexible())
		if !ok {
			return ts.ReplaceProjectionType(p, substituted), true
		}
		switch {
		case from.Kind == sema.ProjStar:
			return sema.StarProjection, true
		case from.Kind == sema.ProjInvariant, from.Kind == p.Kind:
			return ts.ReplaceProjectionType(p, substituted), true
		case p.Kind == sema.ProjInvariant:
			return ts.ReplaceProjectionType(from, substituted), true
		}
		return sema.StarProjection, true
	}
	s = ts.NewFuncSubstitutor(func(_ ts.Substitutor, c ts.Context, t sema.TypeId) (sema.TypeId, bool) {
		if p, ok := projectionOf(t); ok {
			n, ok := p.TypeOrNone()
			if !ok {
				n = c.NullableAnyType()
			}
			return ts.WithCombinedAttributesFrom(ts.UpdateNullabilityIfNeeded(c, n, t), t), true
		}
		targs := t.TypeArguments()
		if t.Kind() != sema.KClass || len(targs) == 0 {
			return 0, false
		}
		out := make([]sema.Projection, len(targs))
		changed := false
		for i, a := range targs {
			if x, ok := substituteArgument(c, a); ok {
				out[i] = x
			} else {
				out[i] = a
			}
			changed = changed || out[i] != a
		}
		if !changed {
			return 0, false
		}
		return ts.WithArguments(t, out), true
	})
	return func(c ts.Context, t sema.TypeId) sema.TypeId { return ts.SubstituteOrSelf(s, c, t) }
}

// withoutTypeArgumentSources removes the source attributes this checker adds (for rendering).
func withoutTypeArgumentSources(c ts.Context, t sema.TypeId) sema.TypeId {
	s := ts.NewFuncSubstitutor(func(self ts.Substitutor, c ts.Context, t sema.TypeId) (sema.TypeId, bool) {
		a := t.Attrs()
		if a == nil || a.Source == nil {
			return 0, false
		}
		copy := *a
		copy.Source = nil
		return ts.SubstituteOrSelf(self, c, t.WithAttrs(&copy)), true
	})
	return ts.SubstituteOrSelf(s, c, t)
}

// checkUpperBoundArguments is checkUpperBoundViolated(typeParameters, typeArguments, substitutor, ...).
func checkUpperBoundArguments(ctx *Context, a Arena, params []sema.TypeParamId, args []sema.Projection, substitute substituteFunc, fallback *hir.Source, options upperBoundOptions, r *Reporter) {
	c := ctx.Types()
	for i, param := range params {
		if i >= len(args) {
			break
		}
		argType, ok := args[i].TypeOrNone()
		if !ok {
			continue
		}
		var src *sema.TypeArgumentSource
		if at := argType.Attrs(); at != nil {
			src = at.Source
		}
		var argRef sema.TypeRefId
		var argSource *hir.Source
		implicit := false
		if src != nil {
			argRef, implicit = src.TypeRef, src.Implicit
			s := src.Source
			argSource = &s
		}
		mustRelax := (argSource == nil || implicit) && !supports(ctx, FeatureDontIgnoreUpperBoundViolatedOnImplicitArguments)
		if !options.ignoreTypeParameters || (len(argType.TypeArguments()) == 0 && argType.Kind() != sema.KTypeParameter) {
			upper := substitute(c, c.IntersectTypes(c.GetUpperBounds(param)))
			stale := ts.Contains(upper, func(t sema.TypeId) bool { return t.Kind() == sema.KTypeVariable })
			if !stale && !ts.IsSubtypeOfCtx(c, argType, upper, true) {
				source := argSource
				if source == nil {
					source = fallback
				}
				if source != nil {
					upperR, actual := withoutTypeArgumentSources(c, upper), withoutTypeArgumentSources(c, argType)
					parameter := sema.TypeParameterType(param, false)
					rr := resolver.NewTypeRenderer([]sema.TypeId{upperR, actual, parameter})
					rendered := []string{rr.Render(upperR), rr.Render(actual), rr.Render(parameter)}
					if options.reportExpansionError && ((argRef == 0 && !implicit) || options.typeAliasExpansion) {
						factory := "UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION"
						if mustRelax {
							factory = "UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION_DEPRECATION_WARNING"
						}
						r.Report(*source, factory, rendered...)
					} else {
						hint := ""
						if upperR.LowerBoundIfFlexible().Kind() == sema.KCaptured {
							hint = "Consider removing the explicit type arguments"
						}
						rendered = append(rendered, hint)
						switch {
						case options.inOperatorOrBounds:
							r.ReportDeprecation(*source, "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS", ctx.Language(), rendered...)
						case mustRelax:
							r.Report(*source, "UPPER_BOUND_VIOLATED_DEPRECATION_WARNING", rendered...)
						default:
							r.Report(*source, "UPPER_BOUND_VIOLATED", rendered...)
						}
					}
				}
			}
		}
		if argType.Kind() == sema.KClass && !implicit {
			checkUpperBoundType(ctx, a, argRef, argType, fallback, upperBoundOptions{ignoreTypeParameters: options.ignoreTypeParameters}, r)
		}
	}
}

// ---- FirTypeInLhsOfCallableReferenceChecker

type lhsQualifier struct {
	node ExprNode
	q    *hir.ResolvedQualifier
}

func lhsQualifierOf(n ExprNode) (lhsQualifier, bool) {
	k, ok := n.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok {
		return lhsQualifier{}, false
	}
	return lhsQualifier{n, k.Q}, true
}

func (q lhsQualifier) parent() (lhsQualifier, bool) {
	if q.q.ExplicitParent == 0 {
		return lhsQualifier{}, false
	}
	return lhsQualifierOf(q.node.at(q.q.ExplicitParent))
}

// typeArguments are the own arguments, then those of the explicit parents.
func (q lhsQualifier) typeArguments() []hir.TypeProjectionRef {
	all := append([]hir.TypeProjectionRef(nil), q.q.TypeArgumentRefs...)
	if p, ok := q.parent(); ok {
		all = append(all, p.typeArguments()...)
	}
	return all
}

func ownTypeParameterCountOf(ctx *Context, s sema.ClassSymbol) int {
	if s.Data().Like.Tag == sema.LikeTypeAlias {
		return len(s.Data().TypeParameters)
	}
	return ctx.R.OwnTypeParameterCount(s)
}

func isClassTypeParameter(p sema.TypeParamId) bool {
	o, ok := p.Data().Owner.Get()
	return ok && (o.Kind == sema.OwnerClass || o.Kind == sema.OwnerTypeAlias)
}

type wrongNumberOfTypeArguments struct {
	desired     int
	symbol      sema.ClassSymbol
	source      hir.Source
	deprecation bool
}

// matchQualifierPartsAndClasses is matchQualifierPartsAndClassesForLhs.
func matchQualifierPartsAndClasses(ctx *Context, q lhsQualifier, class sema.ClassSymbol) *wrongNumberOfTypeArguments {
	var d *wrongNumberOfTypeArguments
	cq, cc := q, class
	for {
		own := ownTypeParameterCountOf(ctx, cc)
		if len(cq.q.TypeArgumentRefs) != own {
			d = &wrongNumberOfTypeArguments{own, cc, cq.node.Expr.Source, true}
		}
		parent, ok := cq.parent()
		if !ok || cc.Data().Like.Tag == sema.LikeTypeAlias || !ctx.R.IsInner(cc) || parent.q.Symbol == 0 {
			break
		}
		cq, cc = parent, parent.q.Symbol
	}
	return d
}

func projectionInLhs(node ExprNode, a hir.TypeProjectionRef) (sema.Projection, bool) {
	if a.Kind == hir.ProjStar || a.Kind == hir.ProjPlaceholder {
		return sema.StarProjection, true
	}
	t := node.Arena.TypeRef(a.TypeRef).Ty
	if t == 0 {
		return sema.Projection{}, false
	}
	kind := sema.ProjInvariant
	switch a.Kind {
	case hir.ProjIn:
		kind = sema.ProjIn
	case hir.ProjOut:
		kind = sema.ProjOut
	}
	return withTypeArgumentSource(sema.Projection{Kind: kind, Type: t}, typeArgumentSourceOf(a)), true
}

// typeInLhsOfCallableReferenceChecker is FirTypeInLhsOfCallableReferenceChecker.
func typeInLhsOfCallableReferenceChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.CallableReference)
	if !ok || k.ExplicitReceiver == 0 {
		return
	}
	lhs, ok := lhsQualifierOf(unwrapSmartcastNode(e.at(k.ExplicitReceiver)))
	if !ok || lhs.q.Symbol == 0 {
		return
	}
	symbol := lhs.q.Symbol
	typeArguments := lhs.typeArguments()
	for _, a := range typeArguments {
		if a.Kind == hir.ProjPlaceholder {
			r.Report(a.Source, "PLACEHOLDER_PROJECTION_IN_QUALIFIER")
		}
	}
	if supports(ctx, FeatureProperSupportOfInnerClassesInCallableReferenceLHS) {
		return
	}
	expandedClass, hasExpanded := expandedClassOf(ctx, symbol, true)
	if !k.HasQuestionMarkAtLhs && hasExpanded {
		if kind, ok := ctx.R.ClassKind(expandedClass); ok && kind == sema.KindObject {
			return
		}
	}
	typeParameters := symbol.Data().TypeParameters
	var classTypeParameters []sema.TypeParamId
	for _, p := range typeParameters {
		if isClassTypeParameter(p) {
			classTypeParameters = append(classTypeParameters, p)
		}
	}
	var diagnostic *wrongNumberOfTypeArguments
	if len(typeArguments) != len(classTypeParameters) {
		diagnostic = &wrongNumberOfTypeArguments{len(classTypeParameters), symbol, lhs.node.Expr.Source, false}
	}
	isLocal := symbol.ClassId().IsLocal()
	projections := make([]sema.Projection, len(typeArguments))
	for i, a := range typeArguments {
		p, ok := projectionInLhs(lhs.node, a)
		if !ok {
			return
		}
		projections[i] = p
	}
	lhsArgs := make([]sema.Projection, len(typeParameters))
	for i, p := range typeParameters {
		switch {
		case i < len(projections):
			lhsArgs[i] = projections[i]
		case isLocal && !isClassTypeParameter(p):
			lhsArgs[i] = sema.Projection{Kind: sema.ProjInvariant, Type: sema.TypeParameterType(p, false)}
		default:
			lhsArgs[i] = sema.StarProjection
		}
	}
	lhsType := sema.ClassType(symbol.ClassId(), lhsArgs, k.HasQuestionMarkAtLhs)
	if diagnostic == nil {
		diagnostic = matchQualifierPartsAndClasses(ctx, lhs, symbol)
	}
	reportedWarning := false
	if d := diagnostic; d != nil {
		args := []string{strconv.Itoa(d.desired), resolver.RenderClassSymbol(ctx.R, ctx.Session, d.symbol)}
		strategy := resolver.StrategyDefault
		if d.deprecation {
			strategy = resolver.StrategyTypeArgumentListOrWithoutReceiver
		}
		if !d.deprecation {
			r.ReportStrategy(d.source, "WRONG_NUMBER_OF_TYPE_ARGUMENTS", strategy, args...)
			return
		}
		if isLocal {
			r.ReportStrategy(d.source, "WRONG_NUMBER_OF_TYPE_ARGUMENTS_IN_LOCAL_CLASS_IN_LHS_WARNING", strategy, args...)
		} else {
			r.ReportStrategy(d.source, "WRONG_NUMBER_OF_TYPE_ARGUMENTS_WARNING", strategy, append(args, renderType(lhsType))...)
		}
		reportedWarning = true
	} else {
		reportInvalidStaticReceiver(ctx, e, &k.Callee, k.Resolved, lhs, k.HasQuestionMarkAtLhs, len(typeArguments) > 0, r)
	}
	var boundParameters []sema.TypeParamId
	var boundArguments []sema.Projection
	if symbol.Data().Like.Tag == sema.LikeTypeAlias {
		expanded := fullyExpanded(ctx, sema.ClassType(symbol.ClassId(), projections, false))
		if !hasExpanded || expandedClass.Data().Like.Tag == sema.LikeTypeAlias {
			return
		}
		boundParameters, boundArguments = expandedClass.Data().TypeParameters, expanded.TypeArguments()
	} else {
		boundParameters, boundArguments = classTypeParameters, projections
	}
	fallback := lhs.node.Expr.Source
	checkUpperBoundArguments(ctx, lhs.node.Arena, boundParameters, boundArguments, fe10LikeSubstitutor(boundParameters, boundArguments), &fallback, upperBoundOptions{}, r)
	if !reportedWarning {
		sources := make([]hir.Source, len(typeArguments))
		for i, a := range typeArguments {
			sources[i] = a.Source
		}
		checkProjectionRelation(ctx, sources, lhsType, "CONFLICTING_PROJECTION_IN_CALLABLE_REFERENCE_WARNING", r)
	}
}

// reportInvalidStaticReceiver is ConeInvalidStaticReceiverInCallableReference.
func reportInvalidStaticReceiver(ctx *Context, e *ExprNode, callee *hir.Reference, resolved *hir.ResolvedAccess, lhs lhsQualifier, hasNullableMark, hasExplicitTypeArguments bool, r *Reporter) {
	if !hasNullableMark || callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	callable := callee.ResolvedSymbol.Callable
	isConstructor := callable.Kind() == sema.CallableConstructor
	o := callable.Data().Origin
	isStatic := calls.IsStatic(callable) ||
		(isConstructor && !calls.IsInnerConstructor(callable, ctx.classLike)) ||
		(o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynSamConstructor)
	if resolved != nil {
		for _, x := range [2]sema.ExprId{resolved.DispatchReceiver, resolved.ExtensionReceiver} {
			if x != 0 {
				if _, stub := e.Arena.Expr(x).Kind.(*hir.Stub); stub {
					return
				}
			}
		}
	}
	forObject := !isStatic
	dueToNullableMark := !hasExplicitTypeArguments
	isError := supports(ctx, FeatureProhibitCallableReferencesToStaticsWithTypeArgumentsOrNullMarkInLhs) || (forObject && !dueToNullableMark)
	factory := "INVALID_QUALIFIER_IN_LHS_OF_CALLABLE_REFERENCE_TO_STATIC_WARNING"
	if isError {
		factory = "INVALID_QUALIFIER_IN_LHS_OF_CALLABLE_REFERENCE_TO_STATIC_ERROR"
	}
	description := "callable reference to static"
	if forObject {
		description = "bound callable reference"
	}
	r.Report(lhs.node.Expr.Source, factory, description)
}
