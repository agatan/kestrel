package checkers

// Port of crates/ktrs_resolve/src/checkers/declaration/annotation_target (kotlinc 2.4.21
// FirAnnotationChecker, getAllowedAnnotationTargets of FirAnnotationHelpers.kt,
// FirTypeAnnotationChecker and the target check of FirExpressionAnnotationChecker).

import (
	"slices"
	"strings"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
)

// annTargets holds the use-site targets of one checkAnnotationContainer call.
type annTargets struct {
	ctx   *Context
	arena Arena
	// decl is the annotated declaration (nil: a receiver parameter or the file).
	decl                     *hir.Decl
	isAbstract               bool
	actual                   annotationTargetList
	backingFieldInAnnotation bool
}

func isDataClassMemberOrigin(o hir.DeclOrigin) bool { return o == hir.OriginDataClassMember }

// annotationTargetChecker is FirAnnotationChecker.
func annotationTargetChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.DanglingModifierListDecl); ok {
		return
	}
	n := len(ctx.ContainingDeclarations)
	if isDataClassMemberOrigin(d.Decl.Origin) || (n > 0 && isDataClassMemberOrigin(ctx.ContainingDeclarations[n-1].Decl.Origin)) {
		return
	}
	fromParameter := d.Decl.Source.IsDesugared(sema.DPropertyFromParameter)
	positionOf := func(owner *Containing, symbol Sym) declPosition {
		var decl *hir.Decl
		if owner != nil {
			decl = owner.Decl
		}
		return declPositionOf(ctx.R, decl, symbol)
	}
	var withCorrectTarget []sema.ExprId
	if len(d.Decl.Annotations) > 0 {
		var owner *Containing
		if n > 0 {
			owner = &ctx.ContainingDeclarations[n-1]
		}
		pos := positionOf(owner, d.Symbol)
		propertyPos := func(property *Containing) declPosition {
			var o *Containing
			if n >= 2 {
				o = &ctx.ContainingDeclarations[n-2]
			}
			return positionOf(o, property.Symbol)
		}
		var propertyWithoutField *Containing
		if _, isField := d.Decl.Kind.(*hir.BackingFieldDecl); isField && owner != nil &&
			!syntacticHasBackingField(ctx.Tree, owner.Arena, owner.Decl, propertyPos(owner).isAbstract) {
			propertyWithoutField = owner
		}
		var actual annotationTargetList
		if propertyWithoutField != nil {
			actual = actualTargetList(ctx, propertyWithoutField.Arena, propertyWithoutField.Decl, propertyPos(propertyWithoutField))
		} else {
			actual = actualTargetList(ctx, d.Arena, d.Decl, pos)
		}
		_, isField := d.Decl.Kind.(*hir.BackingFieldDecl)
		container := annTargets{ctx, d.Arena, d.Decl, pos.isAbstract, actual, isField && propertyWithoutField == nil && pos.inAnnotationClass}
		isAnnotationPropertyParameter := false
		if p, ok := d.Decl.Kind.(*hir.ValueParameterDecl); ok && p.HasValOrVar && n >= 2 {
			if k, ok := ctx.ContainingDeclarations[n-2].Decl.Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject && k.ClassKind == sema.KindAnnotationClass {
				isAnnotationPropertyParameter = true
			}
		}
		for _, a := range d.Decl.Annotations {
			call, ok := d.Arena.Expr(a).Kind.(*hir.AnnotationCall)
			if !ok {
				continue
			}
			if fromParameter && call.UseSiteTarget == hir.TargetNone {
				continue
			}
			if call.UseSiteTarget == hir.TargetNone && isAnnotationPropertyParameter {
				applicable := allowedTargetsOfCallOrAll(ctx, d.Arena, a)
				if !slices.Contains(applicable, tValueParameter) && slices.Contains(applicable, tField) && !slices.Contains(applicable, tProperty) {
					field := annTargets{ctx, d.Arena, nil, false, memberPropertyTargets(false, false, false), true}
					field.checkTarget(a, false, r)
					continue
				}
			}
			if !container.checkTarget(a, false, r) {
				withCorrectTarget = append(withCorrectTarget, a)
			}
		}
		checkDeprecatedSinceKotlin(ctx, d.Arena, d.Decl.Annotations, r)
	}
	var receiver *hir.ReceiverParameter
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		receiver = k.Receiver
	case *hir.PropertyDecl:
		receiver = k.Receiver
	}
	if receiver != nil && len(receiver.Annotations) > 0 {
		container := annTargets{ctx, d.Arena, nil, false, targetsOf(tType).onlyWithUseSite(tValueParameter), false}
		var correct []sema.ExprId
		for _, a := range receiver.Annotations {
			if !container.checkTarget(a, false, r) {
				correct = append(correct, a)
			}
		}
		checkRepeatedAnnotations(ctx, d.Arena, correct, true, r)
	}
	if !fromParameter {
		checkRepeatedAnnotations(ctx, d.Arena, withCorrectTarget, true, r)
	}
	if p, ok := d.Decl.Kind.(*hir.ValueParameterDecl); ok && p.HasValOrVar {
		checkPossibleMigrationToPropertyOrField(ctx, d, r)
	}
	if d.Decl.Source.IsReal() {
		callableType := func() sema.TypeId {
			if c, ok := d.Callable(); ok {
				t, _ := c.Data().ReturnType.Get()
				return t
			}
			return 0
		}
		var typeRef sema.TypeRefId
		var ty sema.TypeId
		_, isAlias := d.Decl.Kind.(*hir.TypeAliasDecl)
		switch k := d.Decl.Kind.(type) {
		case *hir.FunctionDecl:
			typeRef, ty = k.ReturnType, callableType()
		case *hir.PropertyDecl:
			typeRef, ty = k.ReturnType, callableType()
		case *hir.AccessorDecl:
			typeRef, ty = k.ReturnType, callableType()
		case *hir.ValueParameterDecl:
			typeRef, ty = k.TypeRef, callableType()
		case *hir.TypeAliasDecl:
			typeRef = k.Expanded
			if c, ok := d.Class(); ok {
				ty, _ = c.Data().AliasExpansion.Get()
			}
		}
		if typeRef != 0 {
			t := d.Arena.TypeRef(typeRef)
			if t.Source.IsReal() || isAlias {
				if t.Ty != 0 {
					ty = t.Ty
				}
				if ty != 0 {
					checkAllRepeatedAnnotations(ctx, d.Arena, t, ty, r)
				}
			}
		}
	}
}

// checkAllRepeatedAnnotations is checkAllRepeatedAnnotations(typeRef).
func checkAllRepeatedAnnotations(ctx *Context, a Arena, typeRef *hir.TypeRef, ty sema.TypeId, r *Reporter) {
	ids := sema.StandardClassIDs().Annotations
	type ownAnnotation struct {
		class  sema.ClassId
		source hir.Source
	}
	var own []ownAnnotation
	for _, x := range typeRef.Annotations {
		t := AnnotationClass(ctx, a, x)
		if t == 0 || t.IsError() {
			continue
		}
		class := fullyExpanded(ctx, t).ClassId()
		if class == 0 || class == ids.ExtensionFunctionType || class == ids.UnsafeVariance || class == ids.Exact || class == ids.NoInfer {
			continue
		}
		own = append(own, ownAnnotation{class, a.Expr(x).Source})
	}
	root := fullyExpanded(ctx, ty)
	forEachExpandedType(ctx, ty, func(t sema.TypeId) {
		at := t.Attrs()
		if at == nil || len(at.Annotations) <= 1 {
			return
		}
		annotations := at.Annotations
		firstOwn := len(annotations)
		if t == root && len(annotations) >= len(own) {
			tail := annotations[len(annotations)-len(own):]
			match := true
			for i, o := range own {
				if tail[i] != o.class {
					match = false
					break
				}
			}
			if match {
				firstOwn = len(annotations) - len(own)
			}
		}
		for i, class := range annotations {
			if !slices.Contains(annotations[:i], class) {
				continue
			}
			generic := true
			if c, ok := ctx.classLike(class); ok {
				generic = len(c.Data().TypeParameters) > 0
			}
			if !generic && !isRepeatableAnnotation(ctx, sema.ClassType(class, nil, false)) {
				source := typeRef.Source
				if i >= firstOwn {
					source = own[i-firstOwn].source
				}
				r.Report(source, "REPEATED_ANNOTATION")
			}
		}
	})
}

// forEachExpandedType is ConeKotlinType.forEachExpandedType.
func forEachExpandedType(ctx *Context, t sema.TypeId, action func(sema.TypeId)) {
	t = fullyExpanded(ctx, t)
	d := t.Data()
	switch d.Kind {
	case sema.KFlexible:
		forEachExpandedType(ctx, d.Lower, action)
		forEachExpandedType(ctx, d.Upper, action)
	case sema.KDefinitelyNotNull:
		forEachExpandedType(ctx, d.Lower, action)
	case sema.KIntersection:
		for _, x := range d.Types() {
			forEachExpandedType(ctx, x, action)
		}
	case sema.KClass:
		for _, p := range t.TypeArguments() {
			if x, ok := p.TypeOrNone(); ok {
				forEachExpandedType(ctx, x, action)
			}
		}
	}
	action(t)
}

// fileAnnotationChecker is FirAnnotationChecker on the file.
func fileAnnotationChecker(ctx *Context, r *Reporter) {
	annotations := ctx.File.FileAnnotations
	if len(annotations) == 0 {
		return
	}
	arena := Arena{A: &ctx.File.Arena}
	container := annTargets{ctx, arena, nil, false, targetsOf(tFile), false}
	var correct []sema.ExprId
	for _, a := range annotations {
		if !container.checkTarget(a, true, r) {
			correct = append(correct, a)
		}
	}
	checkDeprecatedSinceKotlin(ctx, arena, annotations, r)
	checkRepeatedAnnotations(ctx, arena, correct, true, r)
}

func renderTargets(ts []kotlinTarget) string {
	parts := make([]string, len(ts))
	for i, t := range ts {
		parts[i] = t.description()
	}
	return strings.Join(parts, ", ")
}

func (l *annotationTargetList) firstDescription() string {
	if len(l.defaultTargets) == 0 {
		return "unidentified target"
	}
	return l.defaultTargets[0].description()
}

// checkTarget is checkAnnotationTarget: whether the target is incorrect.
func (c *annTargets) checkTarget(a sema.ExprId, isFile bool, r *Reporter) bool {
	callExpr := c.arena.Expr(a)
	call, ok := callExpr.Kind.(*hir.AnnotationCall)
	if !ok {
		return false
	}
	target := call.UseSiteTarget
	applicable := allowedTargetsOfCallOrAll(c.ctx, c.arena, a)
	incorrect := false
	if target != hir.TargetNone {
		incorrect = c.checkUseSiteTarget(callExpr, target, isFile, applicable, r)
	}
	mapped, hasMapped := kotlinTarget(0), false
	if target != hir.TargetNone {
		mapped, hasMapped = useSiteMapping(target)
	}
	check := func(ts []kotlinTarget) bool {
		for _, t := range ts {
			if slices.Contains(applicable, t) && (target == hir.TargetNone || (hasMapped && mapped == t)) {
				return true
			}
		}
		return false
	}
	withUseSite := false
	if target != hir.TargetNone && hasMapped {
		for _, t := range c.actual.onlyWithUseSiteTarget {
			if slices.Contains(applicable, t) && mapped == t {
				withUseSite = true
				break
			}
		}
	}
	if check(c.actual.defaultTargets) || check(c.actual.canBeSubstituted) || withUseSite {
		return incorrect
	}
	description := c.actual.firstDescription()
	switch {
	case c.backingFieldInAnnotation && !supports(c.ctx, FeatureForbidFieldAnnotationsOnAnnotationParameters):
		r.Report(callExpr.Source, "WRONG_ANNOTATION_TARGET_WARNING", description, renderTargets(applicable))
	case target != hir.TargetNone:
		if target != hir.TargetAll {
			r.Report(callExpr.Source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", description, useSiteTargetRenderName(target), renderTargets(applicable))
			incorrect = true
		}
	default:
		reportWrongTarget(r, callExpr, description, applicable)
		incorrect = true
	}
	return incorrect
}

func isLocalPropertyDecl(d *hir.Decl, p *hir.PropertyDecl) bool {
	return d.Modifiers.Has(hir.ModLocal) || p.IsCatchParameter || p.IsForLoopParameter || (p.IsDestructuringContainer && p.IsLocal)
}

// checkUseSiteTarget is checkAnnotationUseSiteTarget: whether the use-site target is inapplicable.
func (c *annTargets) checkUseSiteTarget(call *hir.Expr, target hir.AnnotationUseSiteTarget, isFile bool, applicable []kotlinTarget, r *Reporter) bool {
	if call.Source.IsDesugared(sema.DFromUseSiteTarget) {
		return false
	}
	ctx := c.ctx
	name := useSiteTargetRenderName(target)
	var property *hir.PropertyDecl
	if c.decl != nil {
		property, _ = c.decl.Kind.(*hir.PropertyDecl)
	}
	isLocalProperty := property != nil && isLocalPropertyDecl(c.decl, property)
	notAProperty := func(factory string) bool {
		report := property == nil || isLocalProperty
		if report {
			r.Report(call.Source, factory, name)
		}
		return report && factory == "INAPPLICABLE_TARGET_ON_PROPERTY"
	}
	var fieldOwner *Containing
	var fieldProperty *hir.PropertyDecl
	if c.decl != nil {
		if _, ok := c.decl.Kind.(*hir.BackingFieldDecl); ok && len(ctx.ContainingDeclarations) > 0 {
			last := &ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1]
			if p, ok := last.Decl.Kind.(*hir.PropertyDecl); ok {
				fieldOwner, fieldProperty = last, p
			}
		}
	}
	switch target {
	case hir.TargetProperty, hir.TargetPropertyGetter:
		factory := "INAPPLICABLE_TARGET_ON_PROPERTY_WARNING"
		if supports(ctx, FeatureProhibitUseSiteGetTargetAnnotations) {
			factory = "INAPPLICABLE_TARGET_ON_PROPERTY"
		}
		return notAProperty(factory)
	case hir.TargetField:
		if fieldProperty != nil && fieldProperty.Delegate != nil &&
			!syntacticHasBackingField(ctx.Tree, fieldOwner.Arena, fieldOwner.Decl, declPositionOf(ctx.R, nil, fieldOwner.Symbol).isAbstract) {
			r.Report(call.Source, "INAPPLICABLE_TARGET_PROPERTY_HAS_NO_BACKING_FIELD")
			return true
		}
		return false
	case hir.TargetPropertyDelegateField:
		if fieldProperty != nil && fieldProperty.Delegate == nil {
			r.Report(call.Source, "INAPPLICABLE_TARGET_PROPERTY_HAS_NO_DELEGATE")
			return true
		}
		return false
	case hir.TargetPropertySetter, hir.TargetSetterParameter:
		if notAProperty("INAPPLICABLE_TARGET_ON_PROPERTY") {
			return true
		}
		if property != nil && !property.IsVar {
			r.Report(call.Source, "INAPPLICABLE_TARGET_PROPERTY_IMMUTABLE", name)
			return true
		}
		return false
	case hir.TargetConstructorParameter:
		var p *hir.ValueParameterDecl
		if c.decl != nil {
			p, _ = c.decl.Kind.(*hir.ValueParameterDecl)
		}
		if p == nil {
			r.Report(call.Source, "INAPPLICABLE_PARAM_TARGET")
			return true
		}
		inPrimary := false
		if n := len(ctx.ContainingDeclarations); n > 0 {
			if k, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ConstructorDecl); ok && k.IsPrimary {
				inPrimary = true
			}
		}
		if !inPrimary {
			r.Report(call.Source, "INAPPLICABLE_PARAM_TARGET")
			return true
		}
		if !p.HasValOrVar {
			r.Report(call.Source, "REDUNDANT_ANNOTATION_TARGET", name)
		}
		return false
	case hir.TargetFile:
		if !isFile {
			r.Report(call.Source, "INAPPLICABLE_FILE_TARGET")
		}
		return !isFile
	case hir.TargetReceiver:
		r.Report(call.Source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", "declaration", name, renderTargets(applicable))
		return true
	}
	// @all:
	var parameter *hir.ValueParameterDecl
	if c.decl != nil {
		parameter, _ = c.decl.Kind.(*hir.ValueParameterDecl)
	}
	if !supports(ctx, FeatureAnnotationAllUseSiteTarget) {
		if parameter != nil && parameter.HasValOrVar {
			return false
		}
		r.Report(call.Source, "UNSUPPORTED_FEATURE", "The feature \"annotation all use site target\" is only available since language version 2.4")
		return true
	}
	inapplicable := func(reason string) bool {
		r.Report(call.Source, "INAPPLICABLE_ALL_TARGET", reason)
		return true
	}
	switch {
	case parameter != nil:
		if parameter.HasValOrVar {
			return false
		}
		inConstructor := false
		if n := len(ctx.ContainingDeclarations); n > 0 {
			_, inConstructor = ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ConstructorDecl)
		}
		if inConstructor {
			return inapplicable("constructor parameters without corresponding property (consider adding val/var)")
		}
		return inapplicable("value parameters, only properties are allowed")
	case property != nil:
		p := property
		switch {
		case isLocalProperty:
			return inapplicable("local properties, only member or top-level properties are allowed")
		case p.Delegate != nil:
			return inapplicable("delegated properties")
		}
		fits := false
		for _, t := range append(append([]kotlinTarget(nil), c.actual.defaultTargets...), c.actual.canBeSubstituted...) {
			if slices.Contains(applicable, t) {
				fits = true
				break
			}
		}
		if slices.Contains(applicable, tField) && p.BackingField != 0 && !syntacticHasBackingField(ctx.Tree, c.arena, c.decl, c.isAbstract) && !fits {
			reportWrongTarget(r, call, c.actual.firstDescription(), applicable)
			return true
		}
		if !slices.Contains(applicable, tProperty) {
			addedSomewhere := (slices.Contains(applicable, tField) && p.BackingField != 0) ||
				(slices.Contains(applicable, tPropertyGetter) && p.Getter != 0) ||
				(p.IsVar && slices.Contains(applicable, tValueParameter) && p.Setter != 0) ||
				(slices.Contains(applicable, tValueParameter) && p.FromParameter != 0)
			if addedSomewhere {
				return false
			}
			r.Report(call.Source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", "property", name, renderTargets(applicable))
			return true
		}
		return false
	}
	return inapplicable("elements other than properties")
}

// checkDeprecatedSinceKotlin is checkDeprecatedCalls for @DeprecatedSinceKotlin.
func checkDeprecatedSinceKotlin(ctx *Context, a Arena, annotations []sema.ExprId, r *Reporter) {
	ids := sema.StandardClassIDs().Annotations
	ofClass := func(class sema.ClassId) sema.ExprId {
		var found sema.ExprId
		for _, x := range annotations {
			if t := AnnotationClass(ctx, a, x); t != 0 && fullyExpanded(ctx, t).ClassId() == class {
				found = x
			}
		}
		return found
	}
	since := ofClass(ids.DeprecatedSinceKotlin)
	if since == 0 {
		return
	}
	source := a.Expr(since).Source
	if first, _, _ := strings.Cut(ctx.File.Package.String(), "."); first != "kotlin" {
		r.Report(source, "DEPRECATED_SINCE_KOTLIN_OUTSIDE_KOTLIN_SUBPACKAGE")
	}
	deprecated := ofClass(ids.Deprecated)
	if deprecated == 0 {
		r.Report(source, "DEPRECATED_SINCE_KOTLIN_WITHOUT_DEPRECATED")
		return
	}
	call, ok := a.Expr(deprecated).Kind.(*hir.AnnotationCall)
	if !ok {
		return
	}
	hasLevel := false
	for i, x := range call.Arguments {
		switch x.Kind {
		case hir.ArgNamed, hir.ArgNamedSpread:
			hasLevel = hasLevel || x.Name.String() == "level"
		case hir.ArgPositional:
			if i == 2 {
				allPositional := true
				for _, y := range call.Arguments[:i] {
					allPositional = allPositional && y.Kind == hir.ArgPositional
				}
				hasLevel = hasLevel || allPositional
			}
		}
	}
	if hasLevel {
		r.Report(source, "DEPRECATED_SINCE_KOTLIN_WITH_DEPRECATED_LEVEL")
	}
}

// checkRepeatedAnnotations is checkRepeatedAnnotation(annotations, sources).
func checkRepeatedAnnotations(ctx *Context, a Arena, annotations []sema.ExprId, expand bool, r *Reporter) {
	if len(annotations) <= 1 {
		return
	}
	seen := make([]sema.TypeId, 0, len(annotations))
	for _, x := range annotations {
		ty := AnnotationClass(ctx, a, x)
		if ty == 0 || ty.IsError() {
			continue
		}
		if expand {
			ty = fullyExpanded(ctx, ty)
			if at := ty.Attrs(); at != nil && at.Abbreviation != 0 {
				copy := *at
				copy.Abbreviation = 0
				ty = ty.WithAttrs(&copy)
			}
		}
		if slices.Contains(seen, ty) {
			if !isRepeatableAnnotation(ctx, ty) {
				r.Report(a.Expr(x).Source, "REPEATED_ANNOTATION")
			}
		} else {
			seen = append(seen, ty)
		}
	}
}

var javaRepeatableClassId = sema.ParseClassId("java/lang/annotation/Repeatable")

// isRepeatableAnnotation is FirAnnotation.isRepeatable.
func isRepeatableAnnotation(ctx *Context, ty sema.TypeId) bool {
	id := fullyExpanded(ctx, ty).ClassId()
	if id == 0 {
		return true
	}
	class, ok := ctx.classLike(id)
	if !ok {
		return true
	}
	if class.ClassId().IsLocal() {
		return false
	}
	annotations, ok := class.Data().Annotations.Get()
	if !ok {
		return true
	}
	kotlin := sema.StandardClassIDs().Annotations.Repeatable
	for _, a := range annotations {
		if a.ClassId == kotlin || a.ClassId == javaRepeatableClassId {
			return true
		}
	}
	return false
}

// allowedTargetsOfCall are the targets an annotation call allows (false: unresolved).
func allowedTargetsOfCall(ctx *Context, a Arena, x sema.ExprId) ([]kotlinTarget, bool) {
	t := AnnotationClass(ctx, a, x)
	if t == 0 {
		return nil, false
	}
	return allowedAnnotationTargets(ctx, t)
}

func allKotlinTargets() []kotlinTarget {
	out := make([]kotlinTarget, kotlinTargetCount)
	for i := range out {
		out[i] = kotlinTarget(i)
	}
	return out
}

func allowedTargetsOfCallOrAll(ctx *Context, a Arena, x sema.ExprId) []kotlinTarget {
	if ts, ok := allowedTargetsOfCall(ctx, a, x); ok {
		return ts
	}
	return allKotlinTargets()
}

func reportWrongTarget(r *Reporter, call *hir.Expr, target string, applicable []kotlinTarget) {
	r.Report(call.Source, "WRONG_ANNOTATION_TARGET", target, renderTargets(applicable))
}

var extensionFunctionTypeClassId = sema.ParseClassId("kotlin/ExtensionFunctionType")

// typeAnnotationChecker is FirTypeAnnotationChecker.
func typeAnnotationChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	for _, a := range t.TypeRef.Annotations {
		callExpr := t.Arena.Expr(a)
		call, ok := callExpr.Kind.(*hir.AnnotationCall)
		if !ok || !callExpr.Source.IsReal() {
			continue
		}
		annotationType := AnnotationClass(ctx, t.Arena, a)
		var applicable []kotlinTarget
		if annotationType != 0 {
			applicable, ok = allowedAnnotationTargets(ctx, annotationType)
		}
		if annotationType == 0 || !ok {
			applicable = allKotlinTargets()
		}
		if call.UseSiteTarget != hir.TargetNone {
			r.Report(callExpr.Source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", tType.description(), useSiteTargetRenderName(call.UseSiteTarget), renderTargets(applicable))
		} else if !slices.Contains(applicable, tType) {
			reportWrongTarget(r, callExpr, tType.description(), applicable)
		}
		if annotationType != 0 && fullyExpanded(ctx, annotationType).ClassId() == extensionFunctionTypeClassId {
			isFunctionType, short := false, false
			if t.Ty != 0 {
				ty := fullyExpanded(ctx, t.Ty)
				if id := ty.ClassId(); id != 0 {
					_, isFunctionType = sema.FunctionTypeKindOf(id)
				}
				short = len(ty.TypeArguments()) <= 1
			}
			if !isFunctionType || (t.Ty != 0 && short) {
				r.Report(callExpr.Source, "WRONG_EXTENSION_FUNCTION_TYPE")
			}
		}
	}
}

// useSiteTargetRenderName is AnnotationUseSiteTarget.renderName.
func useSiteTargetRenderName(t hir.AnnotationUseSiteTarget) string {
	switch t {
	case hir.TargetField:
		return "field"
	case hir.TargetFile:
		return "file"
	case hir.TargetProperty:
		return "property"
	case hir.TargetPropertyGetter:
		return "get"
	case hir.TargetPropertySetter:
		return "set"
	case hir.TargetReceiver:
		return "receiver"
	case hir.TargetConstructorParameter:
		return "param"
	case hir.TargetSetterParameter:
		return "setparam"
	case hir.TargetPropertyDelegateField:
		return "delegate"
	}
	return "all"
}

// expressionAnnotationChecker is FirExpressionAnnotationChecker (targets and repetition).
func expressionAnnotationChecker(ctx *Context, e *ExprNode, r *Reporter) {
	annotations := e.Arena.ExprAnnotations(e.Id)
	if len(annotations) == 0 {
		return
	}
	switch k := e.Expr.Kind.(type) {
	case *hir.ErrorExpr:
		return
	case *hir.Assignment:
		if _, ok := e.Arena.Expr(k.LValue).Kind.(*hir.DesugaredAssignmentValueReference); ok {
			return
		}
	}
	_, isBlock := e.Expr.Kind.(*hir.Block)
	inRealBlock := isBlock && e.Expr.Source.IsReal()
	_, isObject := e.Expr.Kind.(*hir.AnonymousObjectExpr)
	checked := make([]sema.ExprId, 0, len(annotations))
	for _, a := range annotations {
		callExpr := e.Arena.Expr(a)
		call, ok := callExpr.Kind.(*hir.AnnotationCall)
		if !ok {
			continue
		}
		if call.UseSiteTarget == hir.TargetNone {
			checked = append(checked, a)
		}
		useSiteOnExpression := func() {
			if call.UseSiteTarget != hir.TargetNone {
				r.ReportDeprecation(callExpr.Source, "ANNOTATION_WITH_USE_SITE_TARGET_ON_EXPRESSION", ctx.Language())
			}
		}
		if inRealBlock {
			useSiteOnExpression()
			continue
		}
		applicable, ok := allowedTargetsOfCall(ctx, e.Arena, a)
		if !ok {
			useSiteOnExpression()
			continue
		}
		if isObject {
			actual := targetsOf(tObjectLiteral, tClass, tExpression)
			fits := func(ts []kotlinTarget) bool {
				for _, t := range ts {
					if slices.Contains(applicable, t) {
						return true
					}
				}
				return false
			}
			if !fits(actual.defaultTargets) && !fits(actual.canBeSubstituted) {
				reportWrongTarget(r, callExpr, actual.firstDescription(), applicable)
			}
			continue
		}
		if !slices.Contains(applicable, tExpression) {
			reportWrongTarget(r, callExpr, tExpression.description(), applicable)
		} else {
			useSiteOnExpression()
		}
	}
	checkRepeatedAnnotations(ctx, e.Arena, checked, true, r)
}

// allowedAnnotationTargets is FirAnnotation.getAllowedAnnotationTargets (false: unresolved).
func allowedAnnotationTargets(ctx *Context, ty sema.TypeId) ([]kotlinTarget, bool) {
	if ty.IsError() {
		return nil, false
	}
	id := fullyExpanded(ctx, ty).ClassId()
	if id != 0 {
		if class, ok := ctx.classLike(id); ok {
			return classAllowedTargets(class), true
		}
	}
	return defaultKotlinTargets(), true
}

// classAllowedTargets is FirClassLikeSymbol.getAllowedAnnotationTargets.
func classAllowedTargets(class sema.ClassSymbol) []kotlinTarget {
	target := sema.StandardClassIDs().Annotations.Target
	var annotation *sema.AnnotationValue
	if as, ok := class.Data().Annotations.Get(); ok {
		for i := range as {
			if as[i].ClassId == target {
				annotation = &as[i]
				break
			}
		}
	}
	var targets []kotlinTarget
	if annotation == nil {
		targets = defaultKotlinTargets()
	} else {
		targets = []kotlinTarget{}
		for _, arg := range annotation.Arguments {
			collectEnumTargets(arg.Value, &targets)
		}
	}
	if class.Data().Origin.IsJava() && !slices.Contains(targets, tExpression) {
		targets = append(targets, tExpression)
	}
	return targets
}

func collectEnumTargets(v sema.ConstValue, out *[]kotlinTarget) {
	switch v.Kind {
	case sema.ConstArray:
		for _, x := range v.Array {
			collectEnumTargets(x, out)
		}
	case sema.ConstEnum:
		if t, ok := kotlinTargetFromName(v.Name.String()); ok && !slices.Contains(*out, t) {
			*out = append(*out, t)
		}
	}
}

var (
	javaDeprecatedClassId       = sema.ParseClassId("java/lang/Deprecated")
	javaSuppressWarningsClassId = sema.ParseClassId("java/lang/SuppressWarnings")
)

// checkPossibleMigrationToPropertyOrField is checkPossibleMigrationToPropertyOrField.
func checkPossibleMigrationToPropertyOrField(ctx *Context, d *DeclNode, r *Reporter) {
	if !supports(ctx, FeatureAnnotationDefaultTargetMigrationWarning) || supports(ctx, FeaturePropertyParamAnnotationDefaultTargetMode) {
		return
	}
	inAnnotationClass := false
	if n := len(ctx.ContainingDeclarations); n >= 2 {
		if k, ok := ctx.ContainingDeclarations[n-2].Decl.Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject && k.ClassKind == sema.KindAnnotationClass {
			inAnnotationClass = true
		}
	}
	for _, a := range d.Decl.Annotations {
		callExpr := d.Arena.Expr(a)
		call, ok := callExpr.Kind.(*hir.AnnotationCall)
		if !ok || call.UseSiteTarget != hir.TargetNone {
			continue
		}
		ty := AnnotationClass(ctx, d.Arena, a)
		if ty == 0 {
			continue
		}
		var class sema.ClassSymbol
		if id := fullyExpanded(ctx, ty).ClassId(); id != 0 {
			class, _ = ctx.classLike(id)
		}
		if !requiresMigrationToPropertyOrFieldWarning(class) {
			continue
		}
		allowed, ok := allowedAnnotationTargets(ctx, ty)
		if !ok || !slices.Contains(allowed, tValueParameter) {
			continue
		}
		if slices.Contains(allowed, tProperty) {
			r.Report(callExpr.Source, "ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD", "property")
		} else if slices.Contains(allowed, tField) && !inAnnotationClass {
			r.Report(callExpr.Source, "ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD", "field")
		}
	}
}

func requiresMigrationToPropertyOrFieldWarning(class sema.ClassSymbol) bool {
	if class == 0 {
		return true
	}
	ids := sema.StandardClassIDs().Annotations
	id := class.ClassId()
	if id == ids.Deprecated || id == ids.DeprecatedSinceKotlin || id == ids.Suppress || id == optInClassId || id == javaDeprecatedClassId || id == javaSuppressWarningsClassId {
		return false
	}
	as, _ := class.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == requiresOptInClassId {
			return false
		}
	}
	return true
}
