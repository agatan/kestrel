package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/jvm_annotations (kotlinc 2.4.21
// FirJvmFieldApplicabilityChecker, FirJvmStaticChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

var (
	jvmMultifileClassId = sema.ParseClassId("kotlin/jvm/JvmMultifileClass")
	resultClassId       = sema.ParseClassId("kotlin/Result")
)

// findAnnotation is the first annotation whose fully expanded class is id and whose use-site
// target is one of targets.
func findAnnotation(ctx *Context, a Arena, annotations []sema.ExprId, id sema.ClassId, targets ...hir.AnnotationUseSiteTarget) (sema.ExprId, bool) {
	for _, x := range annotations {
		call, ok := a.Expr(x).Kind.(*hir.AnnotationCall)
		if !ok || !slices.Contains(targets, call.UseSiteTarget) {
			continue
		}
		if t := AnnotationClass(ctx, a, x); t != 0 && fullyExpanded(ctx, t).ClassId() == id {
			return x, true
		}
	}
	return 0, false
}

func declStatusOf(ctx *Context, a Arena, d sema.DeclId) (sema.Status, bool) {
	s := ctx.SymbolOf(a, d)
	if s.Kind != resolver.DeclCallable {
		return sema.Status{}, false
	}
	return s.Callable.Data().Status.Get()
}

func isRegularClassDecl(d *hir.Decl) (*hir.ClassDecl, bool) {
	k, ok := d.Kind.(*hir.ClassDecl)
	return k, ok && !k.IsAnonymousObject
}

func isCompanionContaining(c *Containing) bool {
	k, ok := isRegularClassDecl(c.Decl)
	return ok && k.ClassKind == sema.KindObject && c.Decl.Modifiers.Has(hir.ModCompanion)
}

// jvmFieldApplicabilityChecker is FirJvmFieldApplicabilityChecker.
func jvmFieldApplicabilityChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.IsLocal {
		return
	}
	// backingField?.getAnnotationByClassId: the annotations without a use-site target moved to
	// the backing field, and its @field: and @delegate: annotations.
	annotation, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmFieldAnnotation, hir.TargetNone, hir.TargetField)
	if !ok && p.BackingField != 0 {
		annotation, ok = findAnnotation(ctx, d.Arena, d.Arena.Decl(p.BackingField).Annotations, jvmFieldAnnotation, hir.TargetField, hir.TargetPropertyDelegateField)
	}
	if !ok {
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return
	}
	var class *Containing
	if n := len(ctx.ContainingDeclarations); n > 0 {
		if _, ok := isRegularClassDecl(ctx.ContainingDeclarations[n-1].Decl); ok {
			class = &ctx.ContainingDeclarations[n-1]
		}
	}
	classFinal := false
	if class != nil && class.Symbol.Kind == resolver.DeclClass {
		classFinal = ctx.R.ClassStatus(class.Symbol.Class).Modality == sema.Final
	}
	var problem string
	switch {
	case p.Delegate != nil:
		problem = "JvmField cannot be applied to delegated property"
	case !propertyHasBackingField(ctx, d.Arena, p, symbol, status):
		return
	case status.Visibility != sema.Private && status.Modality != sema.Final && !classFinal:
		problem = "JvmField can only be applied to final property"
	case status.Visibility == sema.Private:
		problem = "JvmField has no effect on a private property"
	case hasCustomAccessor(d.Arena, p):
		problem = "JvmField cannot be applied to a property with a custom accessor"
	case status.Has(sema.StatusOverride):
		problem = "JvmField cannot be applied to a property that overrides some other property"
	case status.Has(sema.StatusLateinit):
		problem = "JvmField cannot be applied to lateinit property"
	case status.Has(sema.StatusConst):
		problem = "JvmField cannot be applied to const property"
	case class != nil && isCompanionContaining(class) && isInsideInterfaceOrAnnotationClass(ctx):
		if interfaceCompanionWithPublicJvmFieldProperties(ctx, class) {
			return
		}
		problem = "JvmField could be applied only if all interface companion properties are 'public final val' with '@JvmField' annotation"
	case class == nil && len(ctx.ContainingDeclarations) == 0 && fileIsJvmMultifileClass(ctx):
		problem = "JvmField cannot be applied to top level property of a file annotated with JvmMultifileClass"
	case isInlineClassThatRequiresMangling(ctx, symbol):
		problem = "JvmField cannot be applied to a property of a value class type"
	case class != nil && isAnnotationClassDecl(class.Decl):
		message := "JvmField has no effect on an annotation property"
		if !supports(ctx, FeatureForbidJvmAnnotationsOnAnnotationParameters) {
			r.Report(d.Arena.Expr(annotation).Source, "INAPPLICABLE_JVM_FIELD_WARNING", message)
			return
		}
		if supports(ctx, FeatureForbidFieldAnnotationsOnAnnotationParameters) {
			return
		}
		problem = message
	case p.BackingField != 0 && isExplicitBackingField(d.Arena, p.BackingField):
		problem = "@JvmField cannot be applied to a property with an explicit backing fields"
	default:
		return
	}
	r.Report(d.Arena.Expr(annotation).Source, "INAPPLICABLE_JVM_FIELD", problem)
}

func isAnnotationClassDecl(d *hir.Decl) bool {
	k, ok := isRegularClassDecl(d)
	return ok && k.ClassKind == sema.KindAnnotationClass
}

func isExplicitBackingField(a Arena, f sema.DeclId) bool {
	bf, ok := a.Decl(f).Kind.(*hir.BackingFieldDecl)
	return ok && !bf.IsDefault
}

// hasCustomAccessor: an accessor with a real source.
func hasCustomAccessor(a Arena, p *hir.PropertyDecl) bool {
	for _, x := range [2]sema.DeclId{p.Getter, p.Setter} {
		if x != 0 {
			if s := a.Decl(x).Source; s.Kind == sema.SrcReal && !s.Src.IsNone() {
				return true
			}
		}
	}
	return false
}

func isInsideInterfaceOrAnnotationClass(ctx *Context) bool {
	n := len(ctx.ContainingDeclarations)
	if n < 2 {
		return false
	}
	k, ok := isRegularClassDecl(ctx.ContainingDeclarations[n-2].Decl)
	return ok && (k.ClassKind == sema.KindInterface || k.ClassKind == sema.KindAnnotationClass)
}

func interfaceCompanionWithPublicJvmFieldProperties(ctx *Context, companion *Containing) bool {
	k, ok := isRegularClassDecl(companion.Decl)
	if !ok {
		return false
	}
	for _, m := range k.Declarations {
		member := companion.Arena.Decl(m)
		if _, ok := member.Kind.(*hir.PropertyDecl); !ok {
			continue
		}
		status, ok := declStatusOf(ctx, companion.Arena, m)
		if !ok || status.Visibility != sema.Public || status.Has(sema.StatusIsVar) || status.Modality != sema.Final {
			return false
		}
		if _, ok := findAnnotation(ctx, companion.Arena, member.Annotations, jvmFieldAnnotation, hir.TargetNone, hir.TargetField); !ok {
			return false
		}
	}
	return true
}

func fileIsJvmMultifileClass(ctx *Context) bool {
	_, ok := findAnnotation(ctx, Arena{A: &ctx.File.Arena}, ctx.File.FileAnnotations, jvmMultifileClassId, hir.TargetNone, hir.TargetFile)
	return ok
}

func isInlineClassThatRequiresMangling(ctx *Context, symbol sema.CallableSymbol) bool {
	t, ok := symbol.Data().ReturnType.Get()
	if !ok {
		return false
	}
	class, ok := regularClassOf(ctx, fullyExpanded(ctx, t))
	return ok && ctx.R.ClassStatus(class).Has(sema.StatusValueClass) && class.ClassId() != resultClassId
}

// jvmStaticChecker is FirJvmStaticChecker.
func jvmStaticChecker(ctx *Context, d *DeclNode, r *Reporter) {
	switch d.Decl.Kind.(type) {
	case *hir.ConstructorDecl, *hir.AccessorDecl:
		return
	}
	jvmStatic := sema.StandardClassIDs().Annotations.JvmStatic
	_, isProperty := d.Decl.Kind.(*hir.PropertyDecl)
	targets := []hir.AnnotationUseSiteTarget{hir.TargetNone}
	if isProperty {
		targets = append(targets, hir.TargetProperty)
	}
	if a, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmStatic, targets...); ok {
		checkJvmStaticAnnotated(ctx, d, d.Arena.Expr(a).Source, false, 0, r)
	}
	if p, ok := d.Decl.Kind.(*hir.PropertyDecl); ok {
		// checkIfAnnotated(getter / setter): the accessors' own annotations (`@JvmStatic get`, and
		// `@get:JvmStatic` the raw builder moves there), else those still on the property.
		reported := map[sema.Src]bool{}
		for i, accessor := range [2]sema.DeclId{p.Getter, p.Setter} {
			target := [2]hir.AnnotationUseSiteTarget{hir.TargetPropertyGetter, hir.TargetPropertySetter}[i]
			if accessor != 0 {
				if a, ok := findAnnotation(ctx, d.Arena, d.Arena.Decl(accessor).Annotations, jvmStatic, hir.TargetNone, target); ok {
					s := d.Arena.Expr(a).Source
					if !reported[s.Src] {
						reported[s.Src] = true
						checkJvmStaticAnnotated(ctx, d, s, true, accessor, r)
					}
				}
			}
			if a, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmStatic, target); ok {
				s := d.Arena.Expr(a).Source
				if !reported[s.Src] {
					reported[s.Src] = true
					checkJvmStaticAnnotated(ctx, d, s, true, accessor, r)
				}
			}
		}
	}
}

// containerAt is getContainerAt(outerLevel) (one level more inside a property).
func containerAt(ctx *Context, outerLevel int) (*Containing, bool) {
	n := len(ctx.ContainingDeclarations)
	correction := 0
	if n > 0 {
		if _, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.PropertyDecl); ok {
			correction = 1
		}
	}
	i := n - 1 - outerLevel - correction
	if i < 0 {
		return nil, false
	}
	return &ctx.ContainingDeclarations[i], true
}

// checkJvmStaticAnnotated is checkAnnotated; accessorDecl is the annotated accessor of the
// property d (0: d itself, or an accessor without a declaration).
func checkJvmStaticAnnotated(ctx *Context, d *DeclNode, source hir.Source, accessor bool, accessorDecl sema.DeclId, r *Reporter) {
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl, *hir.PropertyDecl, *hir.TypeAliasDecl, *hir.EnumEntryDecl:
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			return
		}
	default:
		return
	}
	container, ok := containerAt(ctx, 0)
	if !ok {
		return
	}
	k, isClass := isRegularClassDecl(container.Decl)
	inObject := isClass && k.ClassKind == sema.KindObject
	if !inObject {
		r.Report(source, "JVM_STATIC_NOT_IN_OBJECT_OR_COMPANION")
	} else if isCompanionContaining(container) {
		if outer, ok := containerAt(ctx, 1); ok {
			if ok2, isInterface := isRegularClassDecl(outer.Decl); isInterface && ok2.ClassKind == sema.KindInterface {
				checkJvmStaticForInterface(ctx, d, source, accessorDecl, r)
			}
		}
	}
	var status sema.Status
	hasStatus := false
	if c, ok := d.Callable(); ok {
		status, hasStatus = c.Data().Status.Get()
	}
	if hasStatus && status.Has(sema.StatusOverride) && inObject && !isCompanionContaining(container) {
		r.Report(source, "OVERRIDE_CANNOT_BE_STATIC")
	}
	if !accessor {
		if _, ok := d.Decl.Kind.(*hir.PropertyDecl); ok {
			_, jvmField := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmFieldAnnotation, hir.TargetNone, hir.TargetField)
			if (hasStatus && status.Has(sema.StatusConst)) || jvmField {
				r.Report(source, "JVM_STATIC_ON_CONST_OR_JVM_FIELD")
			}
		}
	}
}

func checkJvmStaticForInterface(ctx *Context, d *DeclNode, source hir.Source, accessorDecl sema.DeclId, r *Reporter) {
	// An annotated accessor: its own visibility and external modifier.
	if accessorDecl != 0 {
		if s, ok := declStatusOf(ctx, d.Arena, accessorDecl); ok {
			if s.Visibility != sema.Public {
				r.Report(source, "JVM_STATIC_ON_NON_PUBLIC_MEMBER")
			} else if s.Has(sema.StatusExternal) {
				r.Report(source, "JVM_STATIC_ON_EXTERNAL_IN_INTERFACE")
			}
		}
		return
	}
	c, ok := d.Callable()
	if !ok {
		return
	}
	status, ok := c.Data().Status.Get()
	if !ok {
		return
	}
	visibility, external := status.Visibility, status.Has(sema.StatusExternal)
	if p, ok := d.Decl.Kind.(*hir.PropertyDecl); ok {
		for _, a := range [2]sema.DeclId{p.Getter, p.Setter} {
			if a == 0 {
				continue
			}
			if s, ok := declStatusOf(ctx, d.Arena, a); ok {
				visibility = mostSpecificVisibility(visibility, s.Visibility)
				external = external || s.Has(sema.StatusExternal)
			}
		}
	}
	if visibility != sema.Public {
		r.Report(source, "JVM_STATIC_ON_NON_PUBLIC_MEMBER")
	} else if external {
		r.Report(source, "JVM_STATIC_ON_EXTERNAL_IN_INTERFACE")
	}
}

// mostSpecificVisibility is chooseMostSpecific.
func mostSpecificVisibility(a, b sema.Visibility) sema.Visibility {
	rank := func(v sema.Visibility) int {
		switch v {
		case sema.Public:
			return 3
		case sema.Protected, sema.Internal:
			return 2
		case sema.Private:
			return 1
		}
		return 0
	}
	x, y := rank(a), rank(b)
	switch {
	case a == b:
		return a
	case x == 2 && y == 2:
		return a
	case x > 0 && y > 0 && y < x:
		return b
	}
	return a
}
