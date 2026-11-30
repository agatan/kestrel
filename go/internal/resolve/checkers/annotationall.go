package checkers

import (
	"slices"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
)

// The annotations FirTypeResolveTransformer.moveOrDeleteIrrelevantAnnotations leaves on a
// property, its parameter and its parts. The HIR keeps the annotations where the raw builder put
// them; the repeated-annotation check sees them where kotlinc moved them: an @all: annotation is
// copied (without a use-site target) to the backing field, getter and setter parameter, and an
// annotation of a val/var parameter without a use-site target is also on the property in the
// param-property mode.

// useSiteTargets is FirAnnotation.useSiteTargetsFromMetaAnnotation.
type useSiteTargets struct {
	constructorParameter, setterParameter, field, property, getter bool
}

func useSiteTargetsOf(ctx *Context, a Arena, x sema.ExprId) useSiteTargets {
	all := useSiteTargets{true, true, true, true, true}
	ty := AnnotationClass(ctx, a, x)
	if ty == 0 || ty.IsError() {
		return all
	}
	id := fullyExpanded(ctx, ty).ClassId()
	if id == 0 {
		return all
	}
	class, ok := ctx.classLike(id)
	if !ok {
		return all
	}
	target := sema.StandardClassIDs().Annotations.Target
	as, _ := class.Data().Annotations.Get()
	i := slices.IndexFunc(as, func(v sema.AnnotationValue) bool { return v.ClassId == target })
	if i < 0 {
		// DEFAULT_USE_SITE_TARGETS: every use-site target but FILE.
		return all
	}
	var kotlin []kotlinTarget
	for _, arg := range as[i].Arguments {
		collectEnumTargets(arg.Value, &kotlin)
	}
	has := func(t kotlinTarget) bool { return slices.Contains(kotlin, t) }
	return useSiteTargets{
		constructorParameter: has(tValueParameter),
		setterParameter:      has(tValueParameter),
		field:                has(tField),
		property:             has(tProperty),
		getter:               has(tPropertyGetter),
	}
}

// annotationRef is an annotation with the arena it lives in.
type annotationRef struct {
	arena Arena
	expr  sema.ExprId
}

func useSiteTargetOf(a Arena, x sema.ExprId) hir.AnnotationUseSiteTarget {
	if call, ok := a.Expr(x).Kind.(*hir.AnnotationCall); ok {
		return call.UseSiteTarget
	}
	return hir.TargetNone
}

// allTargetKeptOnProperty reports whether the @all: annotation x of property p is kept on the
// property (multiplexWithAllUseSiteTarget).
func allTargetKeptOnProperty(p *hir.PropertyDecl, fromParameter bool, targets useSiteTargets) bool {
	addedSomewhere := (targets.field && p.Delegate == nil && p.BackingField != 0) ||
		(targets.getter && p.Getter != 0) ||
		(p.IsVar && targets.setterParameter && p.Setter != 0) ||
		(targets.constructorParameter && fromParameter)
	return targets.property || !addedSomewhere || p.Delegate != nil
}

// repeatedAnnotationCandidates are the annotations checkRepeatedAnnotation sees on d:
// correct are its annotations with a correct target (without those of a parameter property
// that have no use-site target).
func repeatedAnnotationCandidates(ctx *Context, d *DeclNode, correct []sema.ExprId, fromParameter bool) []annotationRef {
	allEnabled := supports(ctx, FeatureAnnotationAllUseSiteTarget)
	var out []annotationRef
	switch k := d.Decl.Kind.(type) {
	case *hir.PropertyDecl:
		if isLocalPropertyDecl(d.Decl, k) {
			break
		}
		for _, x := range d.Decl.Annotations {
			target := useSiteTargetOf(d.Arena, x)
			switch {
			case target == hir.TargetNone && fromParameter:
				if noTargetKeptOnParameterProperty(ctx, d.Arena, x, k) {
					out = append(out, annotationRef{d.Arena, x})
				}
			case !slices.Contains(correct, x):
			case target == hir.TargetAll && allEnabled:
				if allTargetKeptOnProperty(k, fromParameter, useSiteTargetsOf(ctx, d.Arena, x)) {
					out = append(out, annotationRef{d.Arena, x})
				}
			default:
				out = append(out, annotationRef{d.Arena, x})
			}
		}
		return out
	case *hir.ValueParameterDecl:
		if k.HasValOrVar && allEnabled {
			for _, x := range correct {
				if useSiteTargetOf(d.Arena, x) != hir.TargetAll || useSiteTargetsOf(ctx, d.Arena, x).constructorParameter {
					out = append(out, annotationRef{d.Arena, x})
				}
			}
			return append(out, allTargetCopies(ctx, d, allEnabled)...)
		}
	}
	if fromParameter {
		return nil
	}
	for _, x := range correct {
		out = append(out, annotationRef{d.Arena, x})
	}
	return append(out, allTargetCopies(ctx, d, allEnabled)...)
}

// noTargetKeptOnParameterProperty is multiplexWithoutUseSiteTarget for the property of a val/var
// parameter.
func noTargetKeptOnParameterProperty(ctx *Context, a Arena, x sema.ExprId, p *hir.PropertyDecl) bool {
	targets := useSiteTargetsOf(ctx, a, x)
	if targets.constructorParameter {
		return supports(ctx, FeaturePropertyParamAnnotationDefaultTargetMode) && targets.property
	}
	movedToField := p.BackingField != 0 && targets.field && !targets.property
	return !movedToField
}

// allTargetCopies are the copies of the @all: annotations of the owning property that
// multiplexWithAllUseSiteTarget adds to d: its backing field, getter or setter parameter.
func allTargetCopies(ctx *Context, d *DeclNode, allEnabled bool) []annotationRef {
	if !allEnabled {
		return nil
	}
	n := len(ctx.ContainingDeclarations)
	property := func(i int) (*Containing, *hir.PropertyDecl) {
		if i < 0 {
			return nil, nil
		}
		c := &ctx.ContainingDeclarations[i]
		p, ok := c.Decl.Kind.(*hir.PropertyDecl)
		if !ok || isLocalPropertyDecl(c.Decl, p) {
			return nil, nil
		}
		return c, p
	}
	var owner *Containing
	var p *hir.PropertyDecl
	var applies func(useSiteTargets) bool
	switch k := d.Decl.Kind.(type) {
	case *hir.BackingFieldDecl:
		owner, p = property(n - 1)
		applies = func(t useSiteTargets) bool { return t.field && p.Delegate == nil }
	case *hir.AccessorDecl:
		if !k.IsGetter {
			return nil
		}
		owner, p = property(n - 1)
		applies = func(t useSiteTargets) bool { return t.getter }
	case *hir.ValueParameterDecl:
		if n < 1 {
			return nil
		}
		if a, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.AccessorDecl); !ok || a.IsGetter {
			return nil
		}
		owner, p = property(n - 2)
		applies = func(t useSiteTargets) bool { return p.IsVar && t.setterParameter }
	}
	if owner == nil {
		return nil
	}
	var out []annotationRef
	for _, x := range owner.Decl.Annotations {
		if useSiteTargetOf(owner.Arena, x) == hir.TargetAll && applies(useSiteTargetsOf(ctx, owner.Arena, x)) {
			out = append(out, annotationRef{owner.Arena, x})
		}
	}
	return out
}

// checkRepeatedAnnotationRefs is checkRepeatedAnnotation over annotations of several arenas.
func checkRepeatedAnnotationRefs(ctx *Context, annotations []annotationRef, r *Reporter) {
	if len(annotations) <= 1 {
		return
	}
	seen := make([]sema.TypeId, 0, len(annotations))
	for _, x := range annotations {
		ty := AnnotationClass(ctx, x.arena, x.expr)
		if ty == 0 || ty.IsError() {
			continue
		}
		ty = withoutAbbreviation(fullyExpanded(ctx, ty))
		if slices.Contains(seen, ty) {
			if !isRepeatableAnnotation(ctx, ty) {
				r.Report(x.arena.Expr(x.expr).Source, "REPEATED_ANNOTATION")
			}
		} else {
			seen = append(seen, ty)
		}
	}
}
