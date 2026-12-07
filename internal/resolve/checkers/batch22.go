package checkers

// Ports of crates/kestrel_resolve/src/checkers/{declaration/annotation_class,
// declaration/repeatable_annotations, expression/jvm_serializable_lambda} (kotlinc 2.4.21
// FirAnnotationClassDeclarationChecker, FirRepeatableAnnotationChecker,
// FirJvmSerializableLambdaChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

func classKindOfSymbol(c sema.ClassSymbol) (sema.ClassKind, bool) {
	l := c.Data().Like
	return l.Class, l.Tag == sema.LikeClass
}

// annotationParameterDefaultValueChecker: the default value of an annotation class parameter
// must be a constant.
func annotationParameterDefaultValueChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.ValueParameterDecl)
	n := len(ctx.ContainingDeclarations)
	if !ok || p.DefaultValue == nil || n < 2 {
		return
	}
	c, ok1 := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ConstructorDecl)
	k, ok2 := ctx.ContainingDeclarations[n-2].Decl.Kind.(*hir.ClassDecl)
	if !ok1 || !ok2 || k.IsAnonymousObject || !c.IsPrimary || k.ClassKind != sema.KindAnnotationClass {
		return
	}
	root, ok := codeRoot(ctx, d.Arena, *p.DefaultValue)
	if !ok {
		return
	}
	if res, ok := evaluateExpression(ctx, root); ok && !res.Evaluated && res.Failure != failResolutionError {
		r.Report(root.Expr.Source, "ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT")
	}
}

// annotationClassDeclarationChecker is FirAnnotationClassDeclarationChecker.
func annotationClassDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject || k.ClassKind != sema.KindAnnotationClass {
		return
	}
	if k.IsLocal {
		r.Report(d.Decl.Source, "LOCAL_ANNOTATION_CLASS_ERROR")
	}
	if len(k.SuperTypes) != 1 {
		r.Report(d.Decl.Source, "SUPERTYPES_FOR_ANNOTATION_CLASS")
	}
	for _, m := range k.Declarations {
		checkAnnotationClassMember(ctx, d, m, r)
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	ids := sema.StandardClassIDs().Annotations
	if ret, _ := annotationRetention(class); ret != "SOURCE" && slices.Contains(classAllowedTargets(class), tExpression) {
		source, ok := declarationAnnotationSource(ctx, d, ids.Retention)
		if !ok {
			if source, ok = declarationAnnotationSource(ctx, d, ids.Target); !ok {
				source = d.Decl.Source
			}
		}
		r.Report(source, "RESTRICTED_RETENTION_FOR_EXPRESSION_ANNOTATION_ERROR")
	}
	checkCyclesInParameters(ctx, d, k, class, r)
}

// declarationAnnotationSource is the source of the declaration's annotation of class id.
func declarationAnnotationSource(ctx *Context, d *DeclNode, id sema.ClassId) (hir.Source, bool) {
	for _, a := range d.Decl.Annotations {
		if t := AnnotationClass(ctx, d.Arena, a); t != 0 && fullyExpanded(ctx, t).ClassId() == id {
			return d.Arena.Expr(a).Source, true
		}
	}
	return hir.Source{}, false
}

var annotationRetentionClassId = sema.ParseClassId("kotlin/annotation/AnnotationRetention")

// annotationRetention is FirRegularClass.getRetention() by entry name (false: RUNTIME default).
func annotationRetention(class sema.ClassSymbol) (string, bool) {
	as, ok := class.Data().Annotations.Get()
	if !ok {
		return "", false
	}
	ret := sema.StandardClassIDs().Annotations.Retention
	for _, a := range as {
		if a.ClassId != ret {
			continue
		}
		for _, x := range a.Arguments {
			if x.Name.String() == "value" {
				if x.Value.Kind == sema.ConstEnum && x.Value.Class == annotationRetentionClassId {
					switch n := x.Value.Name.String(); n {
					case "SOURCE", "BINARY", "RUNTIME":
						return n, true
					}
				}
				return "", false
			}
		}
		return "", false
	}
	return "", false
}

func checkAnnotationClassMember(ctx *Context, d *DeclNode, m sema.DeclId, r *Reporter) {
	member := d.Arena.Decl(m)
	switch k := member.Kind.(type) {
	case *hir.ConstructorDecl:
		if !k.IsPrimary {
			break
		}
		var parameters []sema.ValueParam
		if s := ctx.SymbolOf(d.Arena, m); s.Kind == resolver.DeclCallable {
			parameters = calls.SignatureOfCallable(s.Callable).ValueParameters
		}
		for i, p := range k.ValueParameters {
			decl := d.Arena.Decl(p)
			vp, ok := decl.Kind.(*hir.ValueParameterDecl)
			if !ok || !decl.Source.IsReal() {
				continue
			}
			switch {
			case !vp.HasValOrVar:
				r.Report(decl.Source, "MISSING_VAL_ON_ANNOTATION_PARAMETER")
			case vp.IsVar:
				r.Report(decl.Source, "VAR_ANNOTATION_PARAMETER")
			}
			if i >= len(parameters) {
				continue
			}
			checkAnnotationParameterType(ctx, parameters[i].Type, vp.IsVararg, d.Arena.TypeRef(vp.TypeRef).Source, r)
		}
		return
	case *hir.ClassDecl:
		if !k.IsAnonymousObject {
			return
		}
	case *hir.PropertyDecl:
		if member.Source.IsDesugared(sema.DPropertyFromParameter) {
			return
		}
	}
	if member.Origin != hir.OriginSource {
		return
	}
	r.Report(member.Source, "ANNOTATION_CLASS_MEMBER")
}

func checkAnnotationParameterType(ctx *Context, ty sema.TypeId, isVararg bool, source hir.Source, r *Reporter) {
	ids := sema.StandardClassIDs()
	t := fullyExpanded(ctx, ty)
	if t.IsError() {
		return
	}
	if t.IsMarkedNullable() {
		r.Report(source, "NULLABLE_TYPE_OF_ANNOTATION_MEMBER")
		return
	}
	id := t.ClassId()
	if id == 0 {
		r.Report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER")
		return
	}
	allowed := slices.Contains(ids.PrimitiveTypes[:], id) || slices.Contains(ids.UnsignedTypes[:], id) || id == ids.KClass || id == ids.String
	for _, a := range ids.PrimitiveArrayTypeByElementType {
		allowed = allowed || a == id
	}
	for _, a := range ids.UnsignedArrayTypeByElementType {
		allowed = allowed || a == id
	}
	if allowed {
		return
	}
	if id == ids.Array {
		args := t.TypeArguments()
		if !isAllowedAnnotationArray(ctx, t) {
			r.Report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER")
		} else if !isVararg && (len(args) == 0 || args[0].Kind != sema.ProjInvariant) {
			r.ReportDeprecation(source, "PROJECTION_IN_TYPE_OF_ANNOTATION_MEMBER", ctx.Language())
		}
		return
	}
	if !isAllowedAnnotationClassKind(ctx, t) {
		r.Report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER")
	}
}

func isAllowedAnnotationClassKind(ctx *Context, expanded sema.TypeId) bool {
	c, ok := regularClassOf(ctx, expanded)
	if !ok {
		return false
	}
	k, ok := classKindOfSymbol(c)
	return ok && (k == sema.KindAnnotationClass || k == sema.KindEnumClass)
}

func isAllowedAnnotationArray(ctx *Context, t sema.TypeId) bool {
	ids := sema.StandardClassIDs()
	args := t.TypeArguments()
	if len(args) != 1 {
		return false
	}
	element, ok := args[0].TypeOrNone()
	if !ok {
		return false
	}
	element = fullyExpanded(ctx, element)
	if element.IsMarkedNullable() {
		return false
	}
	id := element.ClassId()
	return (id != 0 && (id == ids.KClass || id == ids.String)) || isAllowedAnnotationClassKind(ctx, element)
}

// checkCyclesInParameters is checkCyclesInParameters.
func checkCyclesInParameters(ctx *Context, d *DeclNode, k *hir.ClassDecl, annotation sema.ClassSymbol, r *Reporter) {
	var decl *hir.ConstructorDecl
	var constructor sema.CallableSymbol
	for _, m := range k.Declarations {
		c, ok := d.Arena.Decl(m).Kind.(*hir.ConstructorDecl)
		if !ok || !c.IsPrimary {
			continue
		}
		s := ctx.SymbolOf(d.Arena, m)
		if s.Kind != resolver.DeclCallable {
			continue
		}
		decl, constructor = c, s.Callable
		break
	}
	if decl == nil {
		return
	}
	checker := &annotationCycleChecker{ctx, annotation, []sema.ClassSymbol{annotation}, []sema.ClassSymbol{annotation}}
	parameters := calls.SignatureOfCallable(constructor).ValueParameters
	for i, p := range decl.ValueParameters {
		if i >= len(parameters) {
			continue
		}
		if checker.parameterHasCycle(annotation, &parameters[i]) {
			r.Report(d.Arena.Decl(p).Source, "CYCLE_IN_ANNOTATION_PARAMETER_ERROR")
		}
	}
}

type annotationCycleChecker struct {
	ctx       *Context
	target    sema.ClassSymbol
	visited   []sema.ClassSymbol
	withCycle []sema.ClassSymbol
}

func (c *annotationCycleChecker) annotationHasCycle(annotation sema.ClassSymbol) bool {
	constructor := primaryConstructorOf(c.ctx, annotation)
	if constructor == 0 {
		return false
	}
	ps := calls.SignatureOfCallable(constructor).ValueParameters
	for i := range ps {
		if c.parameterHasCycle(annotation, &ps[i]) {
			return true
		}
	}
	return false
}

func (c *annotationCycleChecker) parameterHasCycle(owned sema.ClassSymbol, p *sema.ValueParam) bool {
	ids := sema.StandardClassIDs()
	t := fullyExpanded(c.ctx, p.Type)
	if p.VarargElement != 0 || t.ClassId() == ids.Array {
		return false
	}
	if args := t.TypeArguments(); len(args) > 0 {
		if t.ClassId() == ids.KClass {
			return false
		}
		for _, a := range args {
			if x, ok := a.TypeOrNone(); ok && c.typeHasCycle(owned, x) {
				return true
			}
		}
		return false
	}
	return c.typeHasCycle(owned, t)
}

func (c *annotationCycleChecker) addCycle(owned sema.ClassSymbol) {
	if !slices.Contains(c.withCycle, owned) {
		c.withCycle = append(c.withCycle, owned)
	}
}

func (c *annotationCycleChecker) typeHasCycle(owned sema.ClassSymbol, t sema.TypeId) bool {
	referenced, ok := regularClassOf(c.ctx, fullyExpanded(c.ctx, t))
	if !ok {
		return false
	}
	if k, ok := classKindOfSymbol(referenced); !ok || k != sema.KindAnnotationClass {
		return false
	}
	if slices.Contains(c.visited, referenced) {
		has := slices.Contains(c.withCycle, referenced)
		if has {
			c.addCycle(owned)
		}
		return has
	}
	c.visited = append(c.visited, referenced)
	if referenced == c.target {
		c.addCycle(owned)
		return true
	}
	return c.annotationHasCycle(referenced)
}

// retentionOrder is getAnnotationRetention: (order, name), SOURCE < BINARY < RUNTIME.
func retentionOrder(class sema.ClassSymbol) (int, string) {
	name, ok := annotationRetention(class)
	if !ok && class.Data().Origin.IsJava() {
		name, ok = "BINARY", true
		if as, found := class.Data().Annotations.Get(); found {
			for _, a := range as {
				if a.ClassId.String() == "java/lang/annotation/Retention" {
					if len(a.Arguments) > 0 && a.Arguments[0].Value.Kind == sema.ConstEnum {
						switch a.Arguments[0].Value.Name.String() {
						case "SOURCE":
							name = "SOURCE"
						case "RUNTIME":
							name = "RUNTIME"
						}
					}
					break
				}
			}
		}
	}
	switch {
	case ok && name == "SOURCE":
		return 0, "SOURCE"
	case ok && name == "BINARY":
		return 1, "BINARY"
	}
	return 2, "RUNTIME"
}

func repeatableValueClass(a *sema.AnnotationValue) sema.ClassId {
	for _, x := range a.Arguments {
		if x.Name.String() == "value" {
			if x.Value.Kind == sema.ConstClass {
				return x.Value.Type.LowerBoundIfFlexible().ClassId()
			}
			return 0
		}
	}
	return 0
}

// repeatableContainerOf is resolveContainerAnnotation of an annotation class.
func repeatableContainerOf(class sema.ClassSymbol) sema.ClassId {
	as, ok := class.Data().Annotations.Get()
	if !ok {
		return 0
	}
	kotlin := sema.StandardClassIDs().Annotations.Repeatable
	for _, id := range []sema.ClassId{kotlin, javaRepeatableClassId} {
		for i := range as {
			if as[i].ClassId == id {
				return repeatableValueClass(&as[i])
			}
		}
	}
	return 0
}

// repeatableAnnotationChecker is FirRepeatableAnnotationChecker.
func repeatableAnnotationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	annotations := d.Decl.Annotations
	if len(annotations) == 0 {
		return
	}
	classIdOf := func(a sema.ExprId) sema.ClassId {
		t := AnnotationClass(ctx, d.Arena, a)
		if t == 0 || t.IsError() {
			return 0
		}
		return fullyExpanded(ctx, t).ClassId()
	}
	type seenEntry struct {
		t       sema.TypeId
		targets []hir.AnnotationUseSiteTarget
	}
	var seen []seenEntry
	for _, a := range annotations {
		callExpr := d.Arena.Expr(a)
		call, ok := callExpr.Kind.(*hir.AnnotationCall)
		if !ok {
			continue
		}
		ty := AnnotationClass(ctx, d.Arena, a)
		if ty == 0 || ty.IsError() {
			continue
		}
		unexpanded := ty
		if at := ty.Attrs(); at != nil && at.Abbreviation != 0 {
			unexpanded = at.Abbreviation
		}
		unexpandedId := unexpanded.ClassId()
		if unexpandedId == 0 {
			continue
		}
		expanded := fullyExpanded(ctx, ty)
		id := expanded.ClassId()
		if id == 0 {
			continue
		}
		class, ok := ctx.classLike(id)
		if !ok || class.ClassId().IsLocal() {
			continue
		}
		index := -1
		for i := range seen {
			if seen[i].t == expanded {
				index = i
				break
			}
		}
		if index < 0 {
			seen = append(seen, seenEntry{t: expanded})
			index = len(seen) - 1
		}
		existing := seen[index].targets
		duplicate := slices.Contains(existing, call.UseSiteTarget)
		for _, t := range existing {
			duplicate = duplicate || ((t == hir.TargetNone) != (call.UseSiteTarget == hir.TargetNone))
		}
		if _, ret := retentionOrder(class); duplicate && isRepeatableAnnotation(ctx, expanded) && ret != "SOURCE" {
			if container := repeatableContainerOf(class); container != 0 {
				for _, x := range annotations {
					if classIdOf(x) == container {
						r.Report(callExpr.Source, "REPEATED_ANNOTATION_WITH_CONTAINER", memberscope.FirClassIdString(unexpandedId), memberscope.FirClassIdString(container))
						break
					}
				}
			}
		}
		seen[index].targets = append(seen[index].targets, call.UseSiteTarget)
	}
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	callOf := func(match func(sema.ClassId) bool) sema.ExprId {
		for _, a := range annotations {
			if id := classIdOf(a); id != 0 && match(id) {
				return a
			}
		}
		return 0
	}
	if javaRepeatable := callOf(func(id sema.ClassId) bool { return id == javaRepeatableClassId }); javaRepeatable != 0 {
		as, _ := class.Data().Annotations.Get()
		var containerId sema.ClassId
		for i := range as {
			if as[i].ClassId == javaRepeatableClassId {
				containerId = repeatableValueClass(&as[i])
				break
			}
		}
		if containerId == 0 {
			return
		}
		container, ok := ctx.classLike(containerId)
		if !ok || container.Data().Like.Tag != sema.LikeClass {
			return
		}
		checkRepeatableContainer(ctx, class, container, d.Arena.Expr(javaRepeatable).Source, r)
	} else if kotlinRepeatable := callOf(func(id sema.ClassId) bool { return id == sema.StandardClassIDs().Annotations.Repeatable }); kotlinRepeatable != 0 {
		if members, ok := class.Data().Members.Get(); ok && members != nil {
			for n := range members.Classifiers {
				if n.String() == "Container" {
					r.Report(d.Arena.Expr(kotlinRepeatable).Source, "REPEATABLE_ANNOTATION_HAS_NESTED_CLASS_NAMED_CONTAINER_ERROR")
					break
				}
			}
		}
	}
}

// checkRepeatableContainer is checkRepeatableAnnotationContainer.
func checkRepeatableContainer(ctx *Context, annotation, container sema.ClassSymbol, source hir.Source, r *Reporter) {
	containerId, annotationId := memberscope.FirClassIdString(container.ClassId()), memberscope.FirClassIdString(annotation.ClassId())
	if members, ok := container.Data().Members.Get(); ok && members != nil && len(members.Constructors) > 0 {
		if sig, ok := members.Constructors[0].Data().Signature.Get(); ok && sig != nil {
			var element sema.TypeId
			for _, p := range sig.ValueParameters {
				if p.Name.String() == "value" {
					t := fullyExpanded(ctx, p.Type)
					if t.Kind() == sema.KClass && t.Value().Class == sema.StandardClassIDs().Array {
						if args := t.TypeArguments(); len(args) > 0 {
							element, _ = args[0].TypeOrNone()
						}
					}
					break
				}
			}
			if element == 0 || element != memberscope.DefaultType(annotation) {
				r.Report(source, "REPEATABLE_CONTAINER_MUST_HAVE_VALUE_ARRAY_ERROR", containerId, annotationId)
			} else {
				for _, p := range sig.ValueParameters {
					if p.Name.String() != "value" && !p.HasDefault {
						r.Report(source, "REPEATABLE_CONTAINER_HAS_NON_DEFAULT_PARAMETER_ERROR", containerId, p.Name.String())
						break
					}
				}
			}
		}
	}
	ao, an := retentionOrder(annotation)
	co, cn := retentionOrder(container)
	if co < ao {
		r.Report(source, "REPEATABLE_CONTAINER_HAS_SHORTER_RETENTION_ERROR", containerId, cn, annotationId, an)
	}
	annotationTargets := classAllowedTargets(annotation)
	for _, target := range classAllowedTargets(container) {
		ok := slices.Contains(annotationTargets, target)
		switch target {
		case tAnnotationClass:
			ok = ok || slices.Contains(annotationTargets, tClass) || slices.Contains(annotationTargets, tType)
		case tClass, tTypeParameter:
			ok = ok || slices.Contains(annotationTargets, tType)
		}
		if !ok {
			r.Report(source, "REPEATABLE_CONTAINER_TARGET_SET_NOT_A_SUBSET_ERROR", containerId, annotationId)
			return
		}
	}
}

var jvmSerializableLambdaClassId = sema.ParseClassId("kotlin/jvm/JvmSerializableLambda")

// jvmSerializableLambdaChecker is FirJvmSerializableLambdaChecker.
func jvmSerializableLambdaChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var lambda sema.DeclId
	if f, ok := e.Expr.Kind.(*hir.AnonymousFunctionExpr); ok {
		lambda = f.Decl
	}
	all := append([]sema.ExprId(nil), e.Arena.ExprAnnotations(e.Id)...)
	if lambda != 0 {
		all = append(all, e.Arena.Decl(lambda).Annotations...)
	}
	_, isObject := e.Expr.Kind.(*hir.AnonymousObjectExpr)
	for _, a := range all {
		t := AnnotationClass(ctx, e.Arena, a)
		if t == 0 || t.ClassId() != jvmSerializableLambdaClassId {
			continue
		}
		source := e.Arena.Expr(a).Source
		switch {
		case lambda != 0:
			f, ok := e.Arena.Decl(lambda).Kind.(*hir.AnonymousFunctionDecl)
			if ok && f.Resolved != nil && (f.Resolved.InlineStatus == hir.InlineStatusInline || f.Resolved.InlineStatus == hir.InlineStatusCrossInline) {
				r.ReportDeprecation(source, "JVM_SERIALIZABLE_LAMBDA_ON_INLINED_FUNCTION_LITERALS", ctx.Language())
			}
		case isObject:
			r.Report(source, "WRONG_ANNOTATION_TARGET", tObjectLiteral.description(), tLambdaExpression.description())
		default:
			target := "unidentified target"
			if n := len(ctx.ContainingDeclarations); n > 0 {
				container := ctx.ContainingDeclarations[n-1]
				var owner *hir.Decl
				if n >= 2 {
					owner = ctx.ContainingDeclarations[n-2].Decl
				}
				l := actualTargetList(ctx, container.Arena, container.Decl, declPositionOf(ctx.R, owner, container.Symbol))
				target = l.firstDescription()
			}
			r.Report(source, "WRONG_ANNOTATION_TARGET", target, tLambdaExpression.description())
		}
	}
}
