package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/jvm_declarations (kotlinc 2.4.21
// FirSynchronizedAnnotationChecker, FirOverloadsChecker, FirJvmNameChecker, FirUpperBoundsChecker,
// FirJvmExternalDeclarationChecker, FirJvmDefaultChecker, FirStrictfpApplicabilityChecker,
// FirJvmSyntheticApplicabilityChecker, FirJvmFunctionDelegateMemberNameClashChecker,
// FirJavaSamInterfaceConstructorReferenceChecker, FirUnsupportedSyntheticCallableReferenceChecker,
// FirImplementationByDelegationWithDifferentGenericSignatureChecker).

import (
	"slices"
	"sort"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

type jvmTargetKind uint8

const (
	jkFunction jvmTargetKind = iota
	jkLocalFunction
	jkAccessor
	jkConstructor
	jkAnonymousFunction
	jkProperty
)

type jvmTarget struct {
	symbol, owner sema.CallableSymbol
	kind          jvmTargetKind
	annotation    sema.ExprId
}

var (
	synchronizedClassId     = sema.ParseClassId("kotlin/jvm/Synchronized")
	jvmOverloadsClassId     = sema.ParseClassId("kotlin/jvm/JvmOverloads")
	jvmNameClassId          = sema.ParseClassId("kotlin/jvm/JvmName")
	strictfpClassId         = sema.ParseClassId("kotlin/jvm/Strictfp")
	jvmSyntheticClassId     = sema.ParseClassId("kotlin/jvm/JvmSynthetic")
	jvmDefaultWithoutCompat = sema.ParseClassId("kotlin/jvm/JvmDefaultWithoutCompatibility")
	jvmDefaultWithCompat    = sema.ParseClassId("kotlin/jvm/JvmDefaultWithCompatibility")
)

// jvmTargets is getAnnotationByClassId(id) of the declarations d stands for.
func jvmTargets(ctx *Context, d *DeclNode, id sema.ClassId) []jvmTarget {
	symbol, ok := d.Callable()
	if !ok {
		return nil
	}
	var kind jvmTargetKind
	own := []hir.AnnotationUseSiteTarget{hir.TargetNone}
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		kind = jkFunction
		if k.IsLocal {
			kind = jkLocalFunction
		}
	case *hir.AccessorDecl:
		kind = jkAccessor
		if k.IsGetter {
			own = append(own, hir.TargetPropertyGetter)
		} else {
			own = append(own, hir.TargetPropertySetter)
		}
	case *hir.ConstructorDecl:
		kind = jkConstructor
	case *hir.AnonymousFunctionDecl:
		kind = jkAnonymousFunction
	case *hir.PropertyDecl:
		kind = jkProperty
	default:
		return nil
	}
	owner := symbol
	if kind == jkAccessor {
		if n := len(ctx.ContainingDeclarations); n > 0 && ctx.ContainingDeclarations[n-1].Symbol.Kind == resolver.DeclCallable {
			owner = ctx.ContainingDeclarations[n-1].Symbol.Callable
		}
	}
	var out []jvmTarget
	if a, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, id, own...); ok {
		out = append(out, jvmTarget{symbol, owner, kind, a})
	}
	if p, ok := d.Decl.Kind.(*hir.PropertyDecl); ok {
		accessor := func(x sema.DeclId) sema.CallableSymbol {
			if x != 0 {
				if s := ctx.SymbolOf(d.Arena, x); s.Kind == resolver.DeclCallable {
					return s.Callable
				}
			}
			return symbol
		}
		for _, t := range [2]struct {
			target hir.AnnotationUseSiteTarget
			decl   sema.DeclId
		}{{hir.TargetPropertyGetter, p.Getter}, {hir.TargetPropertySetter, p.Setter}} {
			if a, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, id, t.target); ok {
				out = append(out, jvmTarget{accessor(t.decl), symbol, jkAccessor, a})
			}
		}
	}
	return out
}

func (t *jvmTarget) status() (sema.Status, bool) {
	if s, ok := t.symbol.Data().Status.Get(); ok {
		return s, true
	}
	return t.owner.Data().Status.Get()
}

// memberContainingClass is getContainingClassSymbol() of a member.
func memberContainingClass(ctx *Context, c sema.CallableSymbol) (sema.ClassSymbol, bool) {
	id := c.Data().DispatchClass
	if c.Kind() == sema.CallableConstructor {
		id = c.Data().Id.Class
	}
	if id == 0 {
		return 0, false
	}
	return ctx.classLike(id)
}

// synchronizedAnnotationChecker is FirSynchronizedAnnotationChecker.
func synchronizedAnnotationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	suspendType := false
	if f, ok := d.Decl.Kind.(*hir.AnonymousFunctionDecl); ok && f.Resolved != nil {
		suspendType = isSuspendFunctionType(ctx, f.Resolved.FunctionType)
	}
	for _, t := range jvmTargets(ctx, d, synchronizedClassId) {
		if t.kind == jkProperty {
			continue
		}
		status, ok := t.status()
		if !ok {
			continue
		}
		source := d.Arena.Expr(t.annotation).Source
		if status.Has(sema.StatusInline) {
			r.Report(source, "SYNCHRONIZED_ON_INLINE")
			continue
		}
		if status.Has(sema.StatusSuspend) || suspendType {
			r.Report(source, "SYNCHRONIZED_ON_SUSPEND_ERROR")
			continue
		}
		class, ok := memberContainingClass(ctx, t.owner)
		if !ok {
			continue
		}
		cs := ctx.R.ClassStatus(class)
		k, hasKind := ctx.R.ClassKind(class)
		switch {
		case hasKind && k == sema.KindInterface:
			r.Report(source, "SYNCHRONIZED_IN_INTERFACE")
		case hasKind && k == sema.KindAnnotationClass:
			r.ReportDeprecation(source, "SYNCHRONIZED_IN_ANNOTATION", ctx.Language())
		case cs.Has(sema.StatusValueClass) || cs.Has(sema.StatusInline):
			r.ReportDeprecation(source, "SYNCHRONIZED_ON_VALUE_CLASS", ctx.Language())
		case status.Modality == sema.Abstract:
			r.Report(source, "SYNCHRONIZED_ON_ABSTRACT")
		}
	}
}

// overloadsChecker is FirOverloadsChecker.
func overloadsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	for _, t := range jvmTargets(ctx, d, jvmOverloadsClassId) {
		if t.kind == jkProperty {
			continue
		}
		status, ok := t.status()
		if !ok || status.Has(sema.StatusActual) {
			continue
		}
		var kind sema.ClassKind
		hasKind := false
		if c, ok := memberContainingClass(ctx, t.owner); ok {
			kind, hasKind = ctx.R.ClassKind(c)
		}
		inLocalClass := false
		for _, c := range ctx.ContainingDeclarations {
			if k, ok := c.Decl.Kind.(*hir.ClassDecl); ok && (k.IsAnonymousObject || k.IsLocal) {
				inLocalClass = true
			}
		}
		hasDefault := false
		if sig, ok := t.symbol.Data().Signature.Get(); ok && sig != nil {
			for _, p := range sig.ValueParameters {
				hasDefault = hasDefault || p.HasDefault
			}
		}
		var factory string
		switch {
		case hasKind && kind == sema.KindInterface:
			factory = "OVERLOADS_INTERFACE"
		case status.Modality == sema.Abstract:
			factory = "OVERLOADS_ABSTRACT"
		case t.kind == jkLocalFunction || inLocalClass:
			factory = "OVERLOADS_LOCAL"
		case t.kind == jkConstructor && hasKind && kind == sema.KindAnnotationClass:
			factory = "OVERLOADS_ANNOTATION_CLASS_CONSTRUCTOR_ERROR"
		case status.Visibility != sema.Public && status.Visibility != sema.Protected && status.Visibility != sema.Internal:
			factory = "OVERLOADS_PRIVATE"
		case !hasDefault:
			factory = "OVERLOADS_WITHOUT_DEFAULT_ARGUMENTS"
		default:
			continue
		}
		r.Report(d.Arena.Expr(t.annotation).Source, factory)
	}
}

// isValidJvmIdentifier is Name.isValidIdentifier.
func isValidJvmIdentifier(name string) bool {
	return name != "" && !strings.HasPrefix(name, "<") && !strings.ContainsAny(name, ".;[/")
}

// nameArgumentExpr is findArgumentByName("name") of an annotation call.
func nameArgumentExpr(ctx *Context, a Arena, call sema.ExprId) (ExprNode, bool) {
	k, ok := a.Expr(call).Kind.(*hir.AnnotationCall)
	if !ok {
		return ExprNode{}, false
	}
	var args *hir.Body
	switch {
	case a.Body != 0 && a.Body == k.ArgumentsBody:
		args = a.A
	default:
		if b, _, ok := ctx.Bodies.Resolved(k.ArgumentsBody); ok {
			args = b
		} else {
			args = ctx.File.Body(k.ArgumentsBody)
		}
	}
	var e sema.ExprId
	if k.Resolved != nil {
		for _, m := range k.Resolved.ArgumentMapping {
			if m.Name.String() == "name" {
				e = m.Expr
				break
			}
		}
	} else if len(k.Arguments) > 0 {
		e = k.Arguments[0].Expr
	}
	if e == 0 || e.Idx() >= len(args.Exprs) {
		return ExprNode{}, false
	}
	return newExprNode(Arena{A: args, Body: k.ArgumentsBody}, e), true
}

// nameArgument is the string literal of the name argument of an annotation call.
func nameArgument(ctx *Context, a Arena, call sema.ExprId) (string, bool) {
	n, ok := nameArgumentExpr(ctx, a, call)
	if !ok {
		return "", false
	}
	if t := n.Expr.Ty; t != 0 && (t.ClassId() != sema.StandardClassIDs().String || t.IsMarkedNullable()) {
		return "", false
	}
	if l, ok := n.Expr.Kind.(*hir.Literal); ok && l.Value.Kind == hir.ValString {
		return l.Value.S, true
	}
	return "", false
}

// jvmNameChecker is FirJvmNameChecker.
func jvmNameChecker(ctx *Context, d *DeclNode, r *Reporter) {
	for _, t := range jvmTargets(ctx, d, jvmNameClassId) {
		value, ok := nameArgument(ctx, d.Arena, t.annotation)
		if !ok {
			continue
		}
		source := d.Arena.Expr(t.annotation).Source
		if !isValidJvmIdentifier(value) {
			r.Report(source, "ILLEGAL_JVM_NAME")
		}
		class, hasClass := memberContainingClass(ctx, t.owner)
		renamable := hasClass || t.kind == jkFunction || t.kind == jkConstructor || t.kind == jkAccessor
		if t.kind != jkProperty && !renamable {
			r.Report(source, "INAPPLICABLE_JVM_NAME")
			continue
		}
		status, ok := t.status()
		if !ok {
			continue
		}
		overridable := status.Visibility != sema.Private && status.Modality != sema.Final
		classNotFinal := hasClass && ctx.R.ClassStatus(class).Modality != sema.Final
		mangled := hasClass && ctx.R.ClassStatus(class).Has(sema.StatusValueClass) && class.ClassId() != resultClassId
		if status.Has(sema.StatusOverride) || (classNotFinal && overridable) || mangled {
			r.Report(source, "INAPPLICABLE_JVM_NAME")
		}
	}
}

// jvmNameFileChecker is FirJvmNameChecker of a file.
func jvmNameFileChecker(ctx *Context, r *Reporter) {
	a := Arena{A: &ctx.File.Arena}
	annotation, ok := findAnnotation(ctx, a, ctx.File.FileAnnotations, jvmNameClassId, hir.TargetNone, hir.TargetFile)
	if !ok {
		return
	}
	if value, ok := nameArgument(ctx, a, annotation); ok && !isValidJvmIdentifier(value) {
		r.Report(a.Expr(annotation).Source, "ILLEGAL_JVM_NAME")
	}
}

func isArrayClassId(c sema.ClassId) bool {
	ids := sema.StandardClassIDs()
	if c == ids.Array {
		return true
	}
	for _, a := range ids.PrimitiveArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	for _, a := range ids.UnsignedArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	return false
}

// upperBoundsChecker is FirUpperBoundsChecker.
func upperBoundsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if d.Symbol.Kind != resolver.DeclTypeParameter {
		return
	}
	bounds, ok := d.Symbol.Param.Data().Bounds.Get()
	if !ok {
		return
	}
	for _, b := range bounds {
		t := fullyExpanded(ctx, b)
		if t.Kind() == sema.KFlexible {
			t = t.Value().Lower
		}
		if c := t.ClassId(); c != 0 && isArrayClassId(c) {
			r.Report(d.Decl.Source, "UPPER_BOUND_CANNOT_BE_ARRAY")
			return
		}
	}
}

// jvmExternalDeclarationChecker is FirJvmExternalDeclarationChecker.
func jvmExternalDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.AccessorDecl); ok {
		return
	}
	if p, ok := d.Decl.Kind.(*hir.PropertyDecl); ok && p.Getter != 0 {
		var modality *sema.Modality
		if c, ok := d.Callable(); ok {
			if s, ok := c.Data().Status.Get(); ok {
				m := s.Modality
				modality = &m
			}
		}
		getter := &DeclNode{Arena: d.Arena, Id: p.Getter, Decl: d.Arena.Decl(p.Getter), Symbol: ctx.SymbolOf(d.Arena, p.Getter)}
		source := d.Decl.Source
		checkExternal(ctx, getter, &source, modality, r)
	}
	checkExternal(ctx, d, nil, nil, r)
}

func checkExternal(ctx *Context, d *DeclNode, reportSource *hir.Source, modality *sema.Modality, r *Reporter) {
	var external bool
	switch d.Symbol.Kind {
	case resolver.DeclCallable:
		s, ok := d.Symbol.Callable.Data().Status.Get()
		external = ok && s.Has(sema.StatusExternal)
	case resolver.DeclClass:
		external = ctx.R.ClassStatus(d.Symbol.Class).Has(sema.StatusExternal)
	default:
		return
	}
	if !external {
		return
	}
	source := d.Decl.Source
	if source.Src.IsNone() || source.Kind != sema.SrcReal {
		return
	}
	isFunction := false
	switch d.Decl.Kind.(type) {
	case *hir.FunctionDecl, *hir.AccessorDecl, *hir.ConstructorDecl, *hir.AnonymousFunctionDecl:
		isFunction = true
	}
	if !isFunction {
		target := "non-function declaration"
		switch k := d.Decl.Kind.(type) {
		case *hir.PropertyDecl:
			target = "property"
		case *hir.ClassDecl:
			if !k.IsAnonymousObject {
				target = "class"
			}
		}
		if m, ok := modifierKeyword(ctx, source, syntax.EXTERNAL_KEYWORD); ok {
			r.Report(m, "WRONG_MODIFIER_TARGET", "external", target)
		}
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
	if class, ok := memberContainingClass(ctx, symbol); ok {
		m := status.Modality
		if modality != nil {
			m = *modality
		}
		if k, ok := ctx.R.ClassKind(class); ok && k == sema.KindInterface {
			r.Report(source, "EXTERNAL_DECLARATION_IN_INTERFACE")
		} else if m == sema.Abstract {
			s := source
			if reportSource != nil {
				s = *reportSource
			}
			r.Report(s, "EXTERNAL_DECLARATION_CANNOT_BE_ABSTRACT")
		}
	}
	hasBody := false
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		hasBody = k.Body != nil
	case *hir.AccessorDecl:
		hasBody = k.Body != nil
	case *hir.AnonymousFunctionDecl:
		hasBody = k.Body != nil
	}
	if hasBody {
		r.Report(source, "EXTERNAL_DECLARATION_CANNOT_HAVE_BODY")
	}
	if status.Has(sema.StatusInline) {
		r.Report(source, "EXTERNAL_DECLARATION_CANNOT_BE_INLINED")
	}
}

func declAnnotationOfClass(ctx *Context, a Arena, annotations []sema.ExprId, id sema.ClassId) (sema.ExprId, bool) {
	for _, x := range annotations {
		if t := AnnotationClass(ctx, a, x); t != 0 && fullyExpanded(ctx, t).ClassId() == id {
			return x, true
		}
	}
	return 0, false
}

// jvmDefaultChecker is FirJvmDefaultChecker.
func jvmDefaultChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if len(d.Decl.Annotations) == 0 {
		return
	}
	mode := ctx.Language().JvmDefaultMode
	if a, ok := declAnnotationOfClass(ctx, d.Arena, d.Decl.Annotations, jvmDefaultWithoutCompat); ok && mode != resolver.JvmDefaultEnable {
		r.Report(d.Arena.Expr(a).Source, "JVM_DEFAULT_WITHOUT_COMPATIBILITY_NOT_IN_ENABLE_MODE")
	}
	if a, ok := declAnnotationOfClass(ctx, d.Arena, d.Decl.Annotations, jvmDefaultWithCompat); ok && mode != resolver.JvmDefaultNoCompatibility {
		r.Report(d.Arena.Expr(a).Source, "JVM_DEFAULT_WITH_COMPATIBILITY_NOT_IN_NO_COMPATIBILITY_MODE")
	}
}

// strictfpApplicabilityChecker is FirStrictfpApplicabilityChecker.
func strictfpApplicabilityChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.ClassDecl); !ok {
		return
	}
	if a, ok := declAnnotationOfClass(ctx, d.Arena, d.Decl.Annotations, strictfpClassId); ok {
		r.Report(d.Arena.Expr(a).Source, "STRICTFP_ON_CLASS")
	}
}

// jvmSyntheticApplicabilityChecker is FirJvmSyntheticApplicabilityChecker.
func jvmSyntheticApplicabilityChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.BackingField == 0 {
		return
	}
	if a, ok := findAnnotation(ctx, d.Arena, d.Arena.Decl(p.BackingField).Annotations, jvmSyntheticClassId, hir.TargetPropertyDelegateField); ok {
		r.Report(d.Arena.Expr(a).Source, "JVM_SYNTHETIC_ON_DELEGATE")
	}
}

// strictfpObjectLiteralChecker is FirStrictfpApplicabilityChecker for an object literal.
func strictfpObjectLiteralChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if _, ok := e.Expr.Kind.(*hir.AnonymousObjectExpr); !ok {
		return
	}
	if a, ok := declAnnotationOfClass(ctx, e.Arena, e.Arena.ExprAnnotations(e.Id), strictfpClassId); ok {
		r.Report(e.Arena.Expr(a).Source, "STRICTFP_ON_CLASS")
	}
}

// functionDelegateMemberNameClashChecker is FirJvmFunctionDelegateMemberNameClashChecker.
func functionDelegateMemberNameClashChecker(ctx *Context, d *DeclNode, r *Reporter) {
	clashes := false
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		clashes = d.Decl.Name.String() == "getFunctionDelegate" && len(k.ValueParameters) == 0 && k.Receiver == nil
	case *hir.PropertyDecl:
		clashes = d.Decl.Name.String() == "functionDelegate" && k.Receiver == nil
	}
	n := len(ctx.ContainingDeclarations)
	if !clashes || n == 0 || ctx.ContainingDeclarations[n-1].Symbol.Kind != resolver.DeclClass {
		return
	}
	class := ctx.ContainingDeclarations[n-1].Symbol.Class
	if class.Data().Like.Tag == sema.LikeClass && ctx.R.ClassStatus(class).Has(sema.StatusFunInterface) {
		r.Report(d.Decl.Source, "FUNCTION_DELEGATE_MEMBER_NAME_CLASH")
	}
}

// javaSamInterfaceConstructorReferenceChecker is FirJavaSamInterfaceConstructorReferenceChecker.
func javaSamInterfaceConstructorReferenceChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.CallableReference)
	if !ok || k.Callee.Kind != hir.RefResolvedNamed || k.Callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	function := k.Callee.ResolvedSymbol.Callable
	if o := function.Data().Origin; o.Kind != sema.OriginSynthetic || o.Synthetic != sema.SynSamConstructor {
		return
	}
	t, ok := function.Data().ReturnType.Get()
	if !ok {
		return
	}
	class, ok := classSymbol(ctx, t)
	if ok && ctx.R.ClassStatus(class).Has(sema.StatusFunInterface) && class.Data().Origin.IsJava() {
		r.Report(k.Callee.Source, "JAVA_SAM_INTERFACE_CONSTRUCTOR_REFERENCE")
	}
}

// unsupportedSyntheticCallableReferenceChecker is FirUnsupportedSyntheticCallableReferenceChecker.
func unsupportedSyntheticCallableReferenceChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.CallableReference)
	if !ok || k.Callee.Kind != hir.RefResolvedNamed || k.Callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	if !memberscope.IsSimpleSyntheticProperty(k.Callee.ResolvedSymbol.Callable) {
		return
	}
	if n := len(ctx.ContainingDeclarations); n > 0 {
		if p, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.PropertyDecl); ok && p.Delegate != nil {
			if root, ok := codeRoot(ctx, e.Arena, *p.Delegate); ok && (root.Id == e.Id || root.Expr.Source.Src == e.Expr.Source.Src) {
				return
			}
		}
	}
	if !supports(ctx, FeatureReferencesToSyntheticJavaProperties) {
		r.Report(k.Callee.Source, "UNSUPPORTED_FEATURE", "The feature \"references to synthetic java properties\" is unsupported.")
	}
}

// classReachesItself: the class is among its own transitive supertypes.
func classReachesItself(ctx *Context, class sema.ClassSymbol) bool {
	seen := []sema.ClassSymbol{class}
	stack := []sema.ClassSymbol{class}
	for len(stack) > 0 {
		c := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		supers, ok := c.Data().Supertypes.Get()
		if !ok {
			continue
		}
		for _, t := range supers {
			id := t.ClassId()
			if id == 0 {
				continue
			}
			s, ok := ctx.classLike(id)
			if !ok {
				continue
			}
			if s == class {
				return true
			}
			if !slices.Contains(seen, s) {
				seen = append(seen, s)
				stack = append(stack, s)
			}
		}
	}
	return false
}

// sortedCallableNames are the callable names of scope in name order, computed once per scope and
// file run (several class checkers walk the same member scope; shared, do not modify).
func (ctx *Context) sortedCallableNames(scope memberscope.TypeScope) []sema.Name {
	if names, ok := ctx.sortedNames[scope]; ok {
		return names
	}
	names := sortedCallableNames(scope)
	if ctx.sortedNames == nil {
		ctx.sortedNames = map[memberscope.TypeScope][]sema.Name{}
	}
	ctx.sortedNames[scope] = names
	return names
}

func sortedCallableNames(scope memberscope.TypeScope) []sema.Name {
	names := make([]sema.Name, 0, len(scope.CallableNames()))
	for n := range scope.CallableNames() {
		names = append(names, n)
	}
	sort.Slice(names, func(i, j int) bool { return names[i].String() < names[j].String() })
	return names
}

// implementationByDelegationWithDifferentGenericSignatureChecker is
// FirImplementationByDelegationWithDifferentGenericSignatureChecker.
func implementationByDelegationWithDifferentGenericSignatureChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || len(k.DelegateFields) == 0 {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil || classReachesItself(ctx, class) {
		return
	}
	ss := phase.ScopeSession(ctx.Session)
	scope := ss.UnsubstitutedScope(class)
	type fieldScope struct {
		scope  memberscope.TypeScope
		source hir.Source
	}
	var fields []fieldScope
	for _, df := range k.DelegateFields {
		f, ok := d.Arena.Decl(df.Field).Kind.(*hir.FieldDecl)
		if !ok {
			continue
		}
		root, ok := codeRoot(ctx, d.Arena, f.Initializer)
		if !ok || root.Expr.Ty == 0 {
			continue
		}
		delegateClass, ok := classSymbol(ctx, root.Expr.Ty)
		if !ok || int(df.Index) >= len(k.SuperTypes) {
			continue
		}
		fields = append(fields, fieldScope{ss.UnsubstitutedScope(delegateClass), d.Arena.TypeRef(k.SuperTypes[df.Index]).Source})
	}
	render := func(c sema.CallableSymbol) string {
		return resolver.RenderSymbolWithContainingDeclaration(ctx.R, ctx.Session, resolver.CallableSym(c))
	}
	for _, name := range ctx.sortedCallableNames(scope) {
		var delegated []sema.CallableSymbol
		memberscope.ProcessCallablesByNameOnce(scope, name, func(s sema.CallableSymbol) {
			if s.Kind() == sema.CallableFunction && memberscope.IsDelegated(s) && !memberscope.IsIntersectionOverride(s) {
				delegated = append(delegated, s)
			}
		})
		for _, symbol := range delegated {
			wrapped := symbol.Data().Original
			if wrapped == 0 || len(wrapped.Data().TypeParameters) == 0 {
				continue
			}
			generic := memberscope.UnwrapFakeOverrides(wrapped)
			reported := false
			for _, fs := range fields {
				if reported {
					break
				}
				var candidates []sema.CallableSymbol
				memberscope.ProcessCallablesByNameOnce(fs.scope, name, func(c sema.CallableSymbol) {
					if c.Kind() == sema.CallableFunction && len(c.Data().TypeParameters) == 0 {
						candidates = append(candidates, c)
					}
				})
				for _, clashed := range candidates {
					if reported {
						break
					}
					memberscope.Prewarm(fs.scope, memberscope.OverriddenFunction, name)
					memberscope.ProcessAllOverridden(fs.scope, memberscope.OverriddenFunction, clashed, func(o sema.CallableSymbol) memberscope.ProcessorAction {
						if memberscope.UnwrapFakeOverrides(o) == generic {
							reported = true
							return memberscope.Stop
						}
						return memberscope.Next
					})
					if reported {
						r.ReportDeprecation(fs.source, "IMPLEMENTATION_BY_DELEGATION_WITH_DIFFERENT_GENERIC_SIGNATURE", ctx.Language(), render(wrapped), render(clashed))
					}
				}
			}
		}
	}
}

var jvmExposeBoxedClassId = sema.ParseClassId("kotlin/jvm/JvmExposeBoxed")

// jvmExposeBoxedChecker is FirJvmExposeBoxedChecker.
func jvmExposeBoxedChecker(ctx *Context, d *DeclNode, r *Reporter) {
	own := []hir.AnnotationUseSiteTarget{hir.TargetNone}
	if a, ok := d.Decl.Kind.(*hir.AccessorDecl); ok {
		if a.IsGetter {
			own = append(own, hir.TargetPropertyGetter)
		} else {
			own = append(own, hir.TargetPropertySetter)
		}
	}
	annotation, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmExposeBoxedClassId, own...)
	if !ok {
		return
	}
	annotationSource := d.Arena.Expr(annotation).Source
	nameNode, hasName := nameArgumentExpr(ctx, d.Arena, annotation)
	value, hasValue := "", false
	if hasName {
		value, hasValue = stringLiteralOf(ctx, nameNode)
	}
	isFunction := false
	switch d.Decl.Kind.(type) {
	case *hir.FunctionDecl, *hir.ConstructorDecl, *hir.AccessorDecl, *hir.AnonymousFunctionDecl:
		isFunction = true
	}
	if hasName {
		switch d.Decl.Kind.(type) {
		case *hir.ClassDecl, *hir.ConstructorDecl:
			r.Report(nameNode.Expr.Source, "INAPPLICABLE_JVM_EXPOSE_BOXED_WITH_NAME")
		}
		if hasValue && !isValidJvmIdentifier(value) {
			r.Report(nameNode.Expr.Source, "ILLEGAL_JVM_NAME")
		}
		if c, ok := d.Callable(); isFunction && hasValue && ok && c.Data().Id.Name.String() == value {
			r.Report(nameNode.Expr.Source, "JVM_EXPOSE_BOXED_CANNOT_BE_THE_SAME")
		}
	}
	privateAPI := func(v effectiveVisibility, ok bool) bool {
		return ok && (v.Kind == evPrivateInClass || v.Kind == evPrivateInFile)
	}
	if class, ok := d.Class(); ok {
		if k, ok := ctx.R.ClassKind(class); ok && k == sema.KindInterface {
			r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_OPEN_ABSTRACT")
		}
		if privateAPI(classEffectiveVisibility(ctx, class)) {
			r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_PRIVATE")
		}
	}
	callable, ok := d.Callable()
	if !ok {
		return
	}
	property := callable
	if _, ok := d.Decl.Kind.(*hir.AccessorDecl); ok {
		if n := len(ctx.ContainingDeclarations); n > 0 && ctx.ContainingDeclarations[n-1].Symbol.Kind == resolver.DeclCallable {
			property = ctx.ContainingDeclarations[n-1].Symbol.Callable
		}
	}
	containingClass, hasClass := memberContainingClass(ctx, callable)
	if !hasClass {
		containingClass, hasClass = memberContainingClass(ctx, property)
	}
	overloadable := canBeOverloadedByExposed(ctx, callable, containingClass, hasClass)
	returnsInline := false
	if t, ok := callable.Data().ReturnType.Get(); ok {
		returnsInline = isInlineType(ctx, t)
	}
	if !(overloadable || returnsInline) {
		r.Report(annotationSource, "USELESS_JVM_EXPOSE_BOXED")
	} else if !hasName && isFunction && !(overloadable || (hasClass && returnsInline)) {
		r.Report(annotationSource, "JVM_EXPOSE_BOXED_REQUIRES_NAME")
	}
	if _, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmSyntheticClassId, own...); ok {
		r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_SYNTHETIC")
	}
	status, hasStatus := callable.Data().Status.Get()
	if !hasStatus {
		status, hasStatus = property.Data().Status.Get()
	}
	isFinal := hasStatus && status.Modality == sema.Final
	if !isFinal && hasClass && ctx.R.ClassStatus(containingClass).Modality != sema.Final {
		r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_OPEN_ABSTRACT")
	}
	if !overloadable && hasValue {
		if jvmName, ok := jvmNameValue(ctx, d, own); ok && jvmName == value {
			source := annotationSource
			if hasName {
				source = nameNode.Expr.Source
			}
			r.Report(source, "JVM_EXPOSE_BOXED_CANNOT_BE_THE_SAME_AS_JVM_NAME")
		}
	}
	for _, t := range property.Data().TypeParameters {
		if t.Data().IsReified {
			r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_REIFIED")
			break
		}
	}
	if isFunction && hasStatus && status.Has(sema.StatusSuspend) {
		r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_SUSPEND")
	}
	local := false
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		local = k.IsLocal
	case *hir.PropertyDecl:
		local = k.IsLocal
	case *hir.ConstructorDecl:
		local = k.IsLocal
	}
	if local {
		r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_LOCALS")
	}
	v, ok := callableEffectiveVisibility(ctx, callable)
	if !ok {
		v, ok = callableEffectiveVisibility(ctx, property)
	}
	if privateAPI(v, ok) {
		r.Report(annotationSource, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_PRIVATE")
	}
}

func isInlineClassSymbol(ctx *Context, k sema.ClassSymbol) bool {
	s := ctx.R.ClassStatus(k)
	return s.Has(sema.StatusValueClass) || s.Has(sema.StatusInline)
}

// isInlineType is FirTypeRef.isInline.
func isInlineType(ctx *Context, t sema.TypeId) bool {
	id := fullyExpanded(ctx, t).ClassId()
	if id == 0 {
		return false
	}
	k, ok := ctx.classLike(id)
	return ok && isInlineClassSymbol(ctx, k)
}

// canBeOverloadedByExposed is canBeOverloadedByExposed.
func canBeOverloadedByExposed(ctx *Context, c sema.CallableSymbol, class sema.ClassSymbol, hasClass bool) bool {
	if sig, ok := c.Data().Signature.Get(); ok && sig != nil {
		if sig.Receiver != 0 && isInlineType(ctx, sig.Receiver) {
			return true
		}
		for _, p := range sig.ContextParameters {
			if isInlineType(ctx, p.Type) {
				return true
			}
		}
		if c.Kind() != sema.CallableProperty {
			for _, p := range sig.ValueParameters {
				if isInlineType(ctx, p.Type) {
					return true
				}
			}
		}
	}
	return c.Kind() != sema.CallableConstructor && hasClass && isInlineClassSymbol(ctx, class)
}

func jvmNameValue(ctx *Context, d *DeclNode, own []hir.AnnotationUseSiteTarget) (string, bool) {
	a, ok := findAnnotation(ctx, d.Arena, d.Decl.Annotations, jvmNameClassId, own...)
	if !ok {
		return "", false
	}
	n, ok := nameArgumentExpr(ctx, d.Arena, a)
	if !ok {
		return "", false
	}
	return stringLiteralOf(ctx, n)
}

// stringLiteralOf is (it as? FirLiteralExpression)?.value as? String of an annotation argument.
func stringLiteralOf(ctx *Context, e ExprNode) (string, bool) {
	if l, ok := e.Expr.Kind.(*hir.Literal); ok && l.Value.Kind == hir.ValString {
		return l.Value.S, true
	}
	res, ok := evaluateExpression(ctx, e)
	if ok && res.Evaluated && res.Value.Kind == valLiteral && res.Value.HasLit && res.Value.Lit.Kind == sema.ConstString {
		return res.Value.Lit.S, true
	}
	return "", false
}
