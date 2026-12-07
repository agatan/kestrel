package checkers

// Ports of crates/kestrel_resolve/src/checkers/declaration/{type_parameter_bounds,
// inconsistent_type_parameters} (kotlinc 2.4.21 FirTypeParameterBoundsChecker,
// checkInconsistentTypeParameters / buildDeepSubstitutionMultimap).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

var inlineOnlyClassId = sema.ParseClassId("kotlin/internal/InlineOnly")

// typeParameterBoundsChecker is FirTypeParameterBoundsChecker.
func typeParameterBoundsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	tp, ok := d.Decl.Kind.(*hir.TypeParameterDecl)
	if !ok || len(ctx.ContainingDeclarations) == 0 {
		return
	}
	container := ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1]
	if _, ok := container.Decl.Kind.(*hir.ConstructorDecl); ok {
		return
	}
	if d.Symbol.Kind != resolver.DeclTypeParameter {
		return
	}
	param := d.Symbol.Param
	bounds, ok := param.Data().Bounds.Get()
	if !ok || len(bounds) != len(tp.Bounds) {
		return
	}
	checkFinalUpperBounds(ctx, &container, tp.Bounds, bounds, d, r)
	sourceOf := func(i int) hir.Source { return d.Arena.TypeRef(tp.Bounds[i]).Source }
	for i, b := range bounds {
		t := fullyExpanded(ctx, b).LowerBoundIfFlexible()
		if a := t.Attrs(); a != nil && (a.Flags&sema.AttrExtensionFunctionType != 0 || a.ContextFunctionTypeParams > 0) {
			r.Report(sourceOf(i), "UPPER_BOUND_IS_EXTENSION_OR_CONTEXT_FUNCTION_TYPE")
		}
	}
	inlineOnly := container.Symbol.Kind == resolver.DeclCallable && callableHasAnnotation(container.Symbol.Callable, inlineOnlyClassId)
	if !inlineOnly {
		checkOnlyOneTypeParameterBound(ctx, tp.Bounds, bounds, d, r)
	}
	checkBoundUniqueness(ctx, bounds, sourceOf, r)
	checkConflictingBounds(ctx, bounds, param, d, r)
	checkInconsistentTypeParameterBounds(ctx, bounds, d, r)
	if _, ok := container.Decl.Kind.(*hir.TypeAliasDecl); ok {
		for i := range tp.Bounds {
			if sourceOf(i).Kind == sema.SrcReal {
				r.Report(sourceOf(i), "BOUND_ON_TYPE_ALIAS_PARAMETER_NOT_ALLOWED")
			}
		}
	}
}

// checkOnlyOneTypeParameterBound is checkOnlyOneTypeParameterBound.
func checkOnlyOneTypeParameterBound(ctx *Context, refs []sema.TypeRefId, bounds []sema.TypeId, d *DeclNode, r *Reporter) {
	var distinct []int
	for i, b := range bounds {
		dup := false
		for _, j := range distinct {
			if bounds[j] == b {
				dup = true
				break
			}
		}
		if !dup {
			distinct = append(distinct, i)
		}
	}
	var withParam, other []int
	for _, i := range distinct {
		if bounds[i].Kind() == sema.KTypeParameter {
			withParam = append(withParam, i)
		} else {
			other = append(other, i)
		}
	}
	if !(len(withParam) > 1 || (len(withParam) == 1 && len(other) > 0)) {
		return
	}
	source := d.Decl.Source
	if len(distinct) == 2 {
		var bound int
		if len(other) > 0 {
			bound = other[0]
		} else {
			bound = withParam[len(withParam)-1]
		}
		src := d.Arena.TypeRef(refs[bound]).Source
		if !src.Src.IsNone() && ctx.Tree != nil {
			if p, ok := ctx.Tree.ParentOK(syntax.NodeID(src.Src)); ok && ctx.Tree.Kind(p) == syntax.TYPE_CONSTRAINT {
				source = src
			}
		}
	}
	r.Report(source, "BOUNDS_NOT_ALLOWED_IF_BOUNDED_BY_TYPE_PARAMETER")
}

// checkBoundUniqueness is checkBoundUniqueness.
func checkBoundUniqueness(ctx *Context, bounds []sema.TypeId, sourceOf func(int) hir.Source, r *Reporter) {
	type key struct {
		class sema.ClassId
		t     sema.TypeId
	}
	keyOf := func(i int) key {
		if c := fullyExpanded(ctx, bounds[i]).ClassId(); c != 0 {
			return key{class: c}
		}
		return key{t: bounds[i]}
	}
	var nonError, unique []int
	for i, b := range bounds {
		if !b.IsError() {
			nonError = append(nonError, i)
		}
	}
	for _, i := range nonError {
		dup := false
		for _, j := range unique {
			if keyOf(j) == keyOf(i) {
				dup = true
				break
			}
		}
		if !dup {
			unique = append(unique, i)
		}
	}
	var seen []sema.ClassSymbol
	for _, i := range unique {
		id := fullyExpanded(ctx, bounds[i]).ClassId()
		if id == 0 {
			continue
		}
		class, ok := ctx.classLike(id)
		if !ok {
			continue
		}
		k, ok := ctx.R.ClassKind(class)
		if ok && (k == sema.KindClass || k == sema.KindEnumClass || k == sema.KindObject) && !slices.Contains(seen, class) {
			seen = append(seen, class)
			if len(seen) > 1 {
				r.Report(sourceOf(i), "ONLY_ONE_CLASS_BOUND_ALLOWED")
			}
		}
	}
	for _, i := range nonError {
		if !slices.Contains(unique, i) {
			r.Report(sourceOf(i), "REPEATED_BOUND")
		}
	}
}

// checkConflictingBounds is checkConflictingBounds.
func checkConflictingBounds(ctx *Context, bounds []sema.TypeId, param sema.TypeParamId, d *DeclNode, r *Reporter) {
	if len(bounds) < 2 {
		return
	}
	related := func(a, b sema.TypeId) bool { return isSubtypeOf(ctx, a, b) || isSubtypeOf(ctx, b, a) }
	for _, t := range bounds {
		if canHaveSubtypesAccordingToK1(ctx, t) {
			continue
		}
		for _, o := range bounds {
			if t != o && !related(t, o) {
				r.Report(d.Decl.Source, "CONFLICTING_UPPER_BOUNDS", resolver.RenderSym(ctx.R, ctx.Session, resolver.TypeParameterSym(param)))
				return
			}
		}
	}
}

// checkFinalUpperBounds is checkFinalUpperBounds.
func checkFinalUpperBounds(ctx *Context, container *Containing, refs []sema.TypeRefId, bounds []sema.TypeId, d *DeclNode, r *Reporter) {
	isOverride := false
	if container.Symbol.Kind == resolver.DeclCallable {
		if st, ok := container.Symbol.Callable.Data().Status.Get(); ok {
			isOverride = st.Has(sema.StatusOverride)
		} else {
			isOverride = container.Decl.Modifiers.Has(hir.ModOverride)
		}
	}
	if isOverride {
		switch container.Decl.Kind.(type) {
		case *hir.FunctionDecl, *hir.PropertyDecl:
			return
		}
	}
	for i, b := range bounds {
		if b.Kind() == sema.KDynamic {
			continue
		}
		if !canHaveSubtypesAccordingToK1(ctx, b) {
			r.Report(d.Arena.TypeRef(refs[i]).Source, "FINAL_UPPER_BOUND", renderType(b))
		}
	}
}

type classWithType struct {
	t     sema.TypeId // 0: no type arguments
	class sema.ClassSymbol
}

// checkInconsistentTypeParameterBounds is checkInconsistentTypeParameterBounds.
func checkInconsistentTypeParameterBounds(ctx *Context, bounds []sema.TypeId, d *DeclNode, r *Reporter) {
	if len(bounds) <= 1 {
		return
	}
	var classes []classWithType
	for _, b := range bounds {
		class, ok := regularClassOf(ctx, fullyExpanded(ctx, b))
		if !ok {
			continue
		}
		for _, c := range classes {
			if c.class == class {
				return
			}
		}
		classes = append(classes, classWithType{b, class})
	}
	checkInconsistentTypeParameters(ctx, classes, d.Decl.Source, false, r)
}

type substitutionEntry struct {
	param       sema.TypeParamId
	class       sema.ClassSymbol
	projections []sema.Projection
}

type deepSubstitutionBuilder struct {
	ctx               *Context
	result            []substitutionEntry
	substitution      []sema.TypeParamId
	substitutionValue []sema.Projection
	visitedSupertypes []sema.TypeId
}

// checkInconsistentTypeParameters is checkInconsistentTypeParameters.
func checkInconsistentTypeParameters(ctx *Context, classes []classWithType, source hir.Source, isValues bool, r *Reporter) {
	b := &deepSubstitutionBuilder{ctx: ctx}
	for _, c := range classes {
		var args []sema.Projection
		has := c.t != 0
		if has {
			args = fullyExpanded(ctx, c.t).TypeArguments()
		}
		b.fill(args, has, c.class)
	}
	any := sema.ClassType(sema.StandardClassIDs().Any, nil, true)
	for _, e := range b.result {
		if len(e.projections) <= 1 {
			continue
		}
		types := make([]sema.TypeId, len(e.projections))
		for i, p := range e.projections {
			if t, ok := p.TypeOrNone(); ok {
				types[i] = t
			} else {
				types[i] = any
			}
		}
		rr := resolver.NewTypeRenderer(types)
		rendered := make([]string, len(types))
		for i, t := range types {
			rendered[i] = rr.Render(t)
		}
		factory := "INCONSISTENT_TYPE_PARAMETER_BOUNDS"
		if isValues {
			factory = "INCONSISTENT_TYPE_PARAMETER_VALUES"
		}
		r.Report(source, factory, resolver.RenderSym(ctx.R, ctx.Session, resolver.TypeParameterSym(e.param)),
			resolver.RenderClassSymbol(ctx.R, ctx.Session, e.class), strings.Join(rendered, ", "))
	}
}

func (b *deepSubstitutionBuilder) lookup(p sema.TypeParamId) (sema.Projection, bool) {
	for i, x := range b.substitution {
		if x == p {
			return b.substitutionValue[i], true
		}
	}
	return sema.Projection{}, false
}

func (b *deepSubstitutionBuilder) fill(arguments []sema.Projection, hasArguments bool, class sema.ClassSymbol) {
	ctx := b.ctx
	if hasArguments {
		params := class.Data().TypeParameters
		for i := 0; i < len(arguments) && i < len(params); i++ {
			parameter := params[i]
			substituted := b.substituteArgument(arguments[i])
			if j := slices.Index(b.substitution, parameter); j >= 0 {
				b.substitutionValue[j] = substituted
			} else {
				b.substitution = append(b.substitution, parameter)
				b.substitutionValue = append(b.substitutionValue, substituted)
			}
			index := -1
			for k := range b.result {
				if b.result[k].param == parameter {
					index = k
					break
				}
			}
			if index < 0 {
				b.result = append(b.result, substitutionEntry{param: parameter, class: class})
				index = len(b.result) - 1
			}
			known := false
			for _, p := range b.result[index].projections {
				pt, pok := p.TypeOrNone()
				st, sok := substituted.TypeOrNone()
				switch {
				case pok && sok:
					known = ts.EqualTypesCtx(ctx.Types(), pt, st, false, false)
				case !pok && !sok:
					known = true
				}
				if known {
					break
				}
			}
			if !known {
				b.result[index].projections = append(b.result[index].projections, substituted)
			}
		}
	}
	supertypes, _ := ctx.Env().ClassSupertypes(class.ClassId())
	for _, s := range supertypes {
		expanded := fullyExpanded(ctx, s)
		if slices.Contains(b.visitedSupertypes, expanded) {
			continue
		}
		b.visitedSupertypes = append(b.visitedSupertypes, expanded)
		superClass, ok := regularClassOf(ctx, expanded)
		if !ok || expanded.ClassId() == sema.StandardClassIDs().Enum {
			continue
		}
		b.fill(expanded.TypeArguments(), true, superClass)
	}
}

func wrapProjection(old sema.Projection, t sema.TypeId) sema.Projection {
	if old.Kind == sema.ProjStar {
		return old
	}
	return sema.Projection{Kind: old.Kind, Type: t}
}

// substituteArgument is substitutor.substituteArgument(typeArgument, index) ?: typeArgument.
func (b *deepSubstitutionBuilder) substituteArgument(argument sema.Projection) sema.Projection {
	ty, ok := argument.TypeOrNone()
	if !ok {
		return argument
	}
	newType := b.substituteType(ty)
	if newType == ty {
		return argument
	}
	if l := ty.LowerBoundIfFlexible(); l.Kind() == sema.KTypeParameter {
		if replacement, ok := b.lookup(l.Value().Param); ok {
			switch {
			case replacement.Kind == sema.ProjStar:
				return sema.StarProjection
			case replacement.Kind == sema.ProjInvariant:
				return wrapProjection(argument, newType)
			case (replacement.Kind == sema.ProjIn && argument.Kind == sema.ProjIn) || (replacement.Kind == sema.ProjOut && argument.Kind == sema.ProjOut):
				return wrapProjection(argument, newType)
			case argument.Kind == sema.ProjInvariant:
				return wrapProjection(replacement, newType)
			}
			return sema.StarProjection
		}
	}
	return wrapProjection(argument, newType)
}

// substituteType is substituteOrSelf.
func (b *deepSubstitutionBuilder) substituteType(ty sema.TypeId) sema.TypeId {
	if len(b.substitution) == 0 {
		return ty
	}
	c := b.ctx.Types()
	d := ty.Value()
	switch d.Kind {
	case sema.KTypeParameter:
		replacement, ok := b.lookup(d.Param)
		if !ok {
			return ty
		}
		t, ok := replacement.TypeOrNone()
		switch {
		case !ok:
			return sema.ClassType(sema.StandardClassIDs().Any, nil, true)
		case d.Nullable:
			return c.WithNullability(t, true)
		}
		return t
	case sema.KFlexible:
		nl, nu := b.substituteType(d.Lower), b.substituteType(d.Upper)
		if nl == d.Lower && nu == d.Upper {
			return ty
		}
		return c.CreateFlexibleType(nl.LowerBoundIfFlexible(), nu.UpperBoundIfFlexible())
	}
	args := ty.TypeArguments()
	if len(args) == 0 {
		return ty
	}
	out := make([]sema.Projection, len(args))
	changed := false
	for i, a := range args {
		out[i] = b.substituteArgument(a)
		changed = changed || out[i] != a
	}
	if !changed {
		return ty
	}
	return c.ReplaceArguments(ty, out)
}
