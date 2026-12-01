package checkers

// Ports of crates/ktrs_resolve/src/checkers/{expression/java_field_shadowed,
// declaration/property_hides_java_field, expression/protected_companion,
// expression/java_annotations, expression/jvm_module_accessibility,
// types/platform_class_mapped} (kotlinc 2.4.21 JVM checkers).

import (
	"sort"
	"strings"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

// fieldAccessShadowedByInvisibleKotlinPropertyChecker is
// FirFieldAccessShadowedByInvisibleKotlinProperty / FirFieldReferenceShadowedByInvisibleKotlinProperty.
func fieldAccessShadowedByInvisibleKotlinPropertyChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var access *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		access = k.Resolved
	case *hir.CallableReference:
		access = k.Resolved
	default:
		return
	}
	field := resolvedCallable(*e)
	if field == 0 || field.Kind() != sema.CallableField || !field.Data().Origin.IsJava() {
		return
	}
	if supports(ctx, FeatureProperFieldAccessGenerationForFieldAccessShadowedByKotlinProperty) {
		return
	}
	if access == nil || access.DispatchReceiver == 0 {
		return
	}
	receiverType := e.Arena.Expr(access.DispatchReceiver).Ty
	if receiverType == 0 {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	scopes := phase.ScopeSession(ctx.Session)
	name := field.Name()
	report := func(property sema.CallableSymbol) {
		r.Report(e.Expr.Source, "JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY", resolver.RenderCallableSymbol(ctx.R, ctx.Session, property))
	}
	if scope := scopes.TypeScope(receiverType, memberscope.CalculateDeferredForceLazyResolution); scope != nil {
		var properties []sema.CallableSymbol
		scope.ProcessPropertiesByName(name, func(p sema.CallableSymbol) { properties = append(properties, p) })
		for _, p := range properties {
			if p.Kind() == sema.CallableProperty && sourcePropertyHasBackingField(ctx, p) && !isMemberVisible(ctx, p) {
				report(p)
				break
			}
		}
	}
	class, ok := regularClassOf(ctx, fullyExpanded(ctx, receiverType))
	if !ok || class.Data().Companion == 0 {
		return
	}
	companion, ok := ctx.classLike(class.ClassId().Nested(class.Data().Companion))
	if !ok {
		return
	}
	var properties []sema.CallableSymbol
	scopes.UnsubstitutedScope(companion).ProcessPropertiesByName(name, func(p sema.CallableSymbol) { properties = append(properties, p) })
	for _, p := range properties {
		if p.Kind() == sema.CallableProperty && sourcePropertyHasBackingField(ctx, p) {
			report(p)
			return
		}
	}
}

// sourcePropertyHasBackingField is FirPropertySymbol.hasBackingField of a property of a source file.
func sourcePropertyHasBackingField(ctx *Context, property sema.CallableSymbol) bool {
	property = memberscope.UnwrapFakeOverrides(property)
	o := property.Data().Origin
	if o.Kind != sema.OriginSource {
		return false
	}
	file := ctx.R.HirFile(o.File)
	p, ok := file.Arena.Decl(o.Decl).Kind.(*hir.PropertyDecl)
	if !ok {
		return false
	}
	status, ok := property.Data().Status.Get()
	if !ok {
		return false
	}
	accessors, _ := property.Data().Accessors.Get()
	field := accessors.BackingField
	phase := ctx.Bodies.Phase()
	return body.HasBackingField(p, status, file.Arena.Decl, func(code hir.Code) bool {
		if field == 0 || phase == nil {
			return false
		}
		b := phase.Resolved(o.File, code.Body)
		return b != nil && body.ArenaRefersTo(&b.Arena, field)
	})
}

// sourceInArena is the source of a declaration in arena or in the checked file.
func sourceInArena(ctx *Context, a Arena, o sema.Origin) (sema.Source, bool) {
	if o.Kind == sema.OriginLocal && o.File == ctx.File.Id && a.Body != 0 && a.Body == o.Body {
		return a.Decl(o.Decl).Source, true
	}
	return sourceInFile(ctx, o)
}

// propertyHidesJavaFieldChecker is FirPropertyHidesJavaFieldChecker.
func propertyHidesJavaFieldChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.ClassDecl); !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	names := make([]sema.Name, 0, len(scope.CallableNames()))
	for n := range scope.CallableNames() {
		names = append(names, n)
	}
	sort.Slice(names, func(i, j int) bool { return names[i].String() < names[j].String() })
	for _, name := range names {
		var properties, fields []sema.CallableSymbol
		scope.ProcessPropertiesByName(name, func(p sema.CallableSymbol) {
			switch p.Kind() {
			case sema.CallableProperty:
				properties = append(properties, p)
			case sema.CallableField:
				fields = append(fields, p)
			}
		})
		for _, property := range properties {
			if memberscope.ContainingClassLookupTag(property) != class.ClassId() || !property.Data().Origin.IsSource() {
				continue
			}
			sig, ok := property.Data().Signature.Get()
			if !ok || sig.Receiver != 0 || len(sig.ContextParameters) > 0 {
				continue
			}
			if dep, ok := callableDeprecation(ctx, property); ok && dep.Level == levelHidden {
				continue
			}
			propertyVisibility := memberscope.Status(property).Visibility
			var hidden sema.CallableSymbol
			for _, f := range fields {
				fv := memberscope.Status(f).Visibility
				if !f.Data().Origin.IsJava() || fv == sema.Private {
					continue
				}
				if (propertyVisibility == sema.Private || propertyVisibility == sema.PrivateToThis) && !visibleForOverriding(class.ClassId(), f, fv) {
					continue
				}
				hidden = f
				break
			}
			if hidden == 0 {
				continue
			}
			if source, ok := sourceInArena(ctx, d.Arena, property.Data().Origin); ok {
				r.Report(source, "PROPERTY_HIDES_JAVA_FIELD", resolver.RenderCallableSymbol(ctx.R, ctx.Session, hidden))
			}
		}
	}
}

func visibleForOverriding(class sema.ClassId, field sema.CallableSymbol, v sema.Visibility) bool {
	switch v {
	case sema.PackagePrivate:
		dc := field.Data().DispatchClass
		return dc != 0 && dc.Package() == class.Package()
	case sema.Private:
		return false
	}
	return true
}

func callableHasAnnotation(c sema.CallableSymbol, id sema.ClassId) bool {
	as, _ := c.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == id {
			return true
		}
	}
	return false
}

var (
	jvmFieldAnnotation  = sema.ParseClassId("kotlin/jvm/JvmField")
	jvmStaticAnnotation = sema.ParseClassId("kotlin/jvm/JvmStatic")
)

// protectedInSuperClassCompanionCallChecker is FirJvmProtectedInSuperClassCompanionCallChecker.
func protectedInSuperClassCompanionCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	target, isAssignment := *e, false
	if a, ok := e.Expr.Kind.(*hir.Assignment); ok {
		target, isAssignment = e.at(a.LValue), true
	}
	var callee *hir.Reference
	var resolved *hir.ResolvedAccess
	switch k := target.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.Call:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.CallableReference:
		callee, resolved = &k.Callee, k.Resolved
	default:
		return
	}
	if resolved == nil || resolved.DispatchReceiver == 0 {
		return
	}
	var symbol sema.CallableSymbol
	var source hir.Source
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind != hir.SymCallable {
			return
		}
		symbol, source = callee.ResolvedSymbol.Callable, callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil || callee.ResolvedError.Symbol.Kind != hir.SymCallable {
			return
		}
		symbol, source = callee.ResolvedError.Symbol.Callable, callee.ResolvedError.Source
	default:
		return
	}
	receiverType := target.Arena.Expr(resolved.DispatchReceiver).Ty
	if receiverType == 0 {
		return
	}
	id := receiverType.LowerBoundIfFlexible().ClassId()
	if id == 0 {
		return
	}
	dispatchClass, ok := ctx.classLike(id)
	if !ok {
		return
	}
	if _, ok := ctx.R.ClassKind(dispatchClass); !ok {
		return
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return
	}
	isProperty := symbol.Kind() == sema.CallableProperty
	if isProperty && supports(ctx, FeatureAllowAccessToProtectedFieldFromSuperCompanion) {
		if status.Has(sema.StatusConst) || callableHasAnnotation(symbol, jvmFieldAnnotation) {
			return
		}
	}
	visibility := status.Visibility
	if isProperty {
		accessors, _ := symbol.Data().Accessors.Get()
		accessor := accessors.Getter
		if isAssignment {
			accessor = accessors.Setter
		}
		if accessor != 0 {
			if s, ok := accessor.Data().Status.Get(); ok {
				visibility = s.Visibility
			}
		}
	}
	if visibility != sema.Protected || callableHasAnnotation(symbol, jvmStaticAnnotation) {
		return
	}
	if !ctx.R.IsCompanion(dispatchClass) {
		return
	}
	outer, ok := dispatchClass.ClassId().Outer()
	if !ok {
		return
	}
	owner, ok := ctx.classLike(outer)
	if !ok {
		return
	}
	var enclosing []sema.ClassSymbol
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		if s := ctx.ContainingDeclarations[i].Symbol; s.Kind == resolver.DeclClass {
			enclosing = append(enclosing, s.Class)
		}
	}
	derived := false
	for _, k := range enclosing {
		if isSubclass(ctx, k.ClassId(), owner.ClassId()) {
			derived = true
			break
		}
	}
	if !derived {
		return
	}
	for _, k := range enclosing {
		if k == dispatchClass || k == owner {
			return
		}
	}
	r.Report(source, "SUBCLASS_CANT_CALL_COMPANION_PROTECTED_NON_STATIC")
}

// javaAnnotationReplacement is javaToKotlinNameMap.
func javaAnnotationReplacement(java string) (string, bool) {
	switch java {
	case "java/lang/annotation/Target":
		return "kotlin.annotation.Target", true
	case "java/lang/annotation/Retention":
		return "kotlin.annotation.Retention", true
	case "java/lang/Deprecated":
		return "kotlin.Deprecated", true
	case "java/lang/annotation/Documented":
		return "kotlin.annotation.MustBeDocumented", true
	}
	return "", false
}

// javaAnnotationsChecker is FirJavaAnnotationsChecker.
func javaAnnotationsChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.AnnotationCall)
	if !ok {
		return
	}
	if n := len(ctx.ContainingDeclarations); n == 0 || ctx.ContainingDeclarations[n-1].Decl.Source.Kind != sema.SrcReal {
		return
	}
	t := AnnotationClass(ctx, e.Arena, e.Id)
	if t == 0 {
		return
	}
	if a := t.Attrs(); a != nil && a.Abbreviation != 0 {
		t = a.Abbreviation
	}
	classId := t.ClassId()
	if classId == 0 {
		return
	}
	class, ok := ctx.classLike(classId)
	if !ok || !class.Data().Origin.IsJava() {
		return
	}
	if better, ok := javaAnnotationReplacement(classId.String()); ok {
		r.Report(e.Expr.Source, "DEPRECATED_JAVA_ANNOTATION", better)
	}
	if class.Data().Origin.Kind != sema.OriginJavaSource {
		return
	}
	members, ok := class.Data().Members.Get()
	if !ok || members == nil || len(members.Constructors) == 0 {
		return
	}
	sig, ok := members.Constructors[0].Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	var args *hir.Body
	if e.Arena.Body != 0 && e.Arena.Body == k.ArgumentsBody {
		args = e.Arena.A
	} else if a, _, ok := ctx.Bodies.Resolved(k.ArgumentsBody); ok {
		args = a
	} else {
		return
	}
	var named []sema.Name
	for _, a := range k.Arguments {
		if a.Kind == hir.ArgNamed || a.Kind == hir.ArgNamedSpread {
			named = append(named, a.Name)
		}
	}
	isNamed := func(n sema.Name) bool {
		for _, x := range named {
			if x == n {
				return true
			}
		}
		return false
	}
	index := 0
	for _, a := range k.Arguments {
		if a.Kind != hir.ArgPositional && a.Kind != hir.ArgSpread {
			continue
		}
		for index < len(sig.ValueParameters) && isNamed(sig.ValueParameters[index].Name) {
			index++
		}
		if index >= len(sig.ValueParameters) {
			break
		}
		parameter := sig.ValueParameters[index]
		if parameter.VarargElement == 0 {
			index++
		}
		if a.Kind != hir.ArgPositional || a.Expr == 0 || a.Expr.Idx() >= len(args.Exprs) {
			continue
		}
		if _, isError := args.Expr(a.Expr).Kind.(*hir.ErrorExpr); isError {
			continue
		}
		if parameter.Name.String() != "value" {
			r.Report(args.Expr(a.Expr).Source, "POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION")
		}
	}
}

// modulePathModule is the module on the module path of the dependency session a declaration
// comes from.
func modulePathModule(ctx *Context, o sema.Origin) *resolver.ModulePathModule {
	switch o.Kind {
	case sema.OriginSource, sema.OriginJavaSource, sema.OriginSynthetic, sema.OriginPlugin:
	default:
		return nil
	}
	mp := ctx.R.Session(ctx.Session).Providers.JavaModulePath
	for i := range mp {
		if mp[i].Session == o.Session {
			return &mp[i]
		}
	}
	return nil
}

func checkModulePathPackage(m *resolver.ModulePathModule, pkg sema.FqName, source hir.Source, r *Reporter) {
	p := pkg.String()
	for _, x := range m.ExportedPackages {
		if x == p {
			return
		}
	}
	r.Report(source, "JAVA_MODULE_DOES_NOT_EXPORT_PACKAGE", m.Name, p)
}

func checkClassAccess(ctx *Context, class sema.ClassSymbol, source hir.Source, r *Reporter) {
	o := class.Data().Origin
	if m := modulePathModule(ctx, o); m != nil {
		checkModulePathPackage(m, class.ClassId().Package(), source, r)
		return
	}
	if o.Kind != sema.OriginJava && o.Kind != sema.OriginLibrary {
		return
	}
	library := ctx.R.Session(ctx.Session).Providers.Library
	if library == nil {
		return
	}
	pkg := class.ClassId().Package().String()
	if module, exported, ok := library.JdkModuleOfPackage(o.Root, strings.ReplaceAll(pkg, ".", "/")); ok && !exported {
		r.Report(source, "JAVA_MODULE_DOES_NOT_EXPORT_PACKAGE", module, pkg)
	}
}

// jvmModuleAccessibilityTypeChecker is FirJvmModuleAccessibilityTypeChecker.
func jvmModuleAccessibilityTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if t.Ty == 0 {
		return
	}
	if class, ok := classSymbol(ctx, t.Ty); ok {
		checkClassAccess(ctx, class, t.TypeRef.Source, r)
	}
}

// jvmModuleAccessibilityQualifiedAccessChecker is FirJvmModuleAccessibilityQualifiedAccessChecker.
func jvmModuleAccessibilityQualifiedAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.Call:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	case *hir.ComponentCall:
		callee = &k.Callee
	default:
		return
	}
	if callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	callable := callee.ResolvedSymbol.Callable
	source := callee.Source
	if source.Src.IsNone() {
		source = e.Expr.Source
	}
	module := modulePathModule(ctx, callable.Data().Origin)
	if callable.Data().Origin.IsSource() && module == nil {
		return
	}
	var class sema.ClassSymbol
	if id := memberscope.ContainingClassLookupTag(callable); id != 0 {
		class, _ = ctx.classLike(id)
	}
	if class == 0 {
		if module != nil {
			checkModulePathPackage(module, callable.Data().Id.Package, source, r)
		}
		return
	}
	if class.Data().Like.Tag != sema.LikeClass {
		return
	}
	checkClassAccess(ctx, class, source, r)
}

// jvmModuleAccessibilityResolvedQualifierChecker is FirJvmModuleAccessibilityResolvedQualifierChecker.
func jvmModuleAccessibilityResolvedQualifierChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok || k.Q.Symbol == 0 || k.Q.Symbol.Data().Like.Tag != sema.LikeClass {
		return
	}
	checkClassAccess(ctx, k.Q.Symbol, e.Expr.Source, r)
}

func reportPlatformClassMapped(class sema.ClassId, source hir.Source, r *Reporter) {
	if kotlin, ok := firjava.JavaToKotlin().MapJavaToKotlin(class.FqName()); ok {
		r.Report(source, "PLATFORM_CLASS_MAPPED_TO_KOTLIN", resolver.RenderClassId(kotlin))
	}
}

// platformClassMappedToKotlinTypeRefChecker is PlatformClassMappedToKotlinTypeRefChecker.
func platformClassMappedToKotlinTypeRefChecker(_ *Context, t *TypeRefNode, r *Reporter) {
	if t.Ty == 0 {
		return
	}
	if class := t.Ty.LowerBoundIfFlexible().ClassId(); class != 0 {
		reportPlatformClassMapped(class, t.TypeRef.Source, r)
	}
}

// implicitTypeArgument is a type argument the completion results writer adds to a call (one that
// was not written, or a placeholder), with the source of its resolved type ref.
type implicitTypeArgument struct {
	ty     sema.TypeId
	source hir.Source
}

// implicitTypeArguments are the implicit type arguments of a call.
func implicitTypeArguments(e *ExprNode) []implicitTypeArgument {
	var callee *hir.Reference
	var written []hir.TypeProjectionRef
	var access *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, written, access = &k.Callee, k.TypeArguments, k.Resolved
	case *hir.Call:
		callee, written, access = &k.Callee, k.TypeArguments, k.Resolved
	case *hir.CallableReference:
		callee, written, access = &k.Callee, k.TypeArguments, k.Resolved
	default:
		return nil
	}
	if access == nil {
		return nil
	}
	var calleeSource hir.Source
	switch callee.Kind {
	case hir.RefResolvedNamed:
		calleeSource = callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil {
			return nil
		}
		calleeSource = callee.ResolvedError.Source
	default:
		return nil
	}
	var out []implicitTypeArgument
	for index, argument := range access.TypeArguments {
		var source hir.Source
		switch {
		case index >= len(written):
			source = calleeSource
		case written[index].Kind == hir.ProjPlaceholder:
			source = written[index].Source
		default:
			continue
		}
		if t, ok := argument.TypeOrNone(); ok && !source.Src.IsNone() {
			out = append(out, implicitTypeArgument{t, source})
		}
	}
	return out
}

// platformClassMappedToKotlinImplicitTypeArgumentChecker checks the type arguments the
// completion results writer adds to a call.
func platformClassMappedToKotlinImplicitTypeArgumentChecker(_ *Context, e *ExprNode, r *Reporter) {
	for _, a := range implicitTypeArguments(e) {
		if l := a.ty.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
			reportPlatformClassMapped(l.Data().Class, a.source, r)
		}
	}
}

// platformClassMappedToKotlinConstructorCallChecker is PlatformClassMappedToKotlinConstructorCallChecker.
func platformClassMappedToKotlinConstructorCallChecker(_ *Context, e *ExprNode, r *Reporter) {
	if _, ok := e.Expr.Kind.(*hir.Call); !ok {
		return
	}
	constructor := resolvedCallable(*e)
	if constructor == 0 || constructor.Kind() != sema.CallableConstructor {
		return
	}
	t, ok := constructor.Data().ReturnType.Get()
	if !ok {
		return
	}
	if class := t.LowerBoundIfFlexible().ClassId(); class != 0 {
		reportPlatformClassMapped(class, e.Expr.Source, r)
	}
}

// platformClassMappedToKotlinImportsChecker is PlatformClassMappedToKotlinImportsChecker.
func platformClassMappedToKotlinImportsChecker(ctx *Context, r *Reporter) {
	imports := resolver.FileImportsOf(ctx.R, ctx.Session, ctx.FileIdx)
	for i := range imports.Imports {
		imp := &imports.Imports[i]
		if !imp.Source.IsReal() {
			continue
		}
		if imp.ImportedFqName.IsRoot() {
			return
		}
		class, ok := imp.ResolvedParentClassId()
		if !ok {
			pkg, ok := imp.ImportedFqName.Parent()
			if !ok {
				return
			}
			class = sema.TopLevelClassId(pkg, imp.ImportedFqName.ShortName())
		}
		if class.FqName() != imp.ImportedFqName {
			return
		}
		reportPlatformClassMapped(class, imp.Source, r)
	}
}
