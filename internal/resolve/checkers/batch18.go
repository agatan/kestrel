package checkers

// Ports of crates/kestrel_resolve/src/checkers/expression/{java_inherits_kt_private_class,
// data_class_copy} (kotlinc 2.4.21 FirJavaClassInheritsKtPrivateClass*Checker,
// FirDataClassCopyUsageWillBecomeInaccessibleChecker, FirDataClassNonPublicConstructorChecker,
// FirDataClassConsistentDataCopyAnnotationChecker).

import (
	"github.com/agatan/kestrel/internal/resolve/library"
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// isPrivateAPI is fir.effectiveVisibility.privateApi: private or local, itself or through a container.
func isPrivateAPI(ctx *Context, class sema.ClassSymbol) bool {
	for c, ok := class, true; ok; {
		if c.ClassId().IsLocal() {
			return true
		}
		switch ctx.R.ClassStatus(c).Visibility {
		case sema.Private, sema.PrivateToThis, sema.LocalVisibility:
			return true
		}
		outer, has := c.ClassId().Outer()
		if !has {
			break
		}
		c, ok = ctx.classLike(outer)
	}
	return false
}

// privateKtSuperClass of a Java class: the first of its supertypes (transitive) that is a
// Kotlin class with a private effective visibility.
func privateKtSuperClass(ctx *Context, owner sema.ClassSymbol) (sema.TypeId, bool) {
	if !owner.Data().Origin.IsJava() {
		return 0, false
	}
	visited := []sema.ClassSymbol{owner}
	queue := []sema.ClassSymbol{owner}
	for len(queue) > 0 {
		c := queue[0]
		queue = queue[1:]
		supertypes, ok := c.Data().Supertypes.Get()
		if !ok {
			continue
		}
		for _, t := range supertypes {
			s, ok := classSymbol(ctx, t)
			if !ok || slices.Contains(visited, s) {
				continue
			}
			visited = append(visited, s)
			if !s.Data().Origin.IsJava() && isPrivateAPI(ctx, s) {
				return t, true
			}
			queue = append(queue, s)
		}
	}
	return 0, false
}

// supplyingJavaClass is the Java class whose scope supplies a member reached through class.
func supplyingJavaClass(ctx *Context, class, declaring sema.ClassSymbol, visited *[]sema.ClassSymbol) (sema.ClassSymbol, bool) {
	if slices.Contains(*visited, class) {
		return 0, false
	}
	*visited = append(*visited, class)
	if class.Data().Origin.IsJava() {
		return class, true
	}
	if class == declaring {
		return 0, false
	}
	supertypes, ok := class.Data().Supertypes.Get()
	if !ok {
		return 0, false
	}
	for _, t := range supertypes {
		if s, ok := classSymbol(ctx, t); ok {
			if j, ok := supplyingJavaClass(ctx, s, declaring, visited); ok {
				return j, true
			}
		}
	}
	return 0, false
}

func reportJavaInheritsKtPrivate(ctx *Context, e *ExprNode, callee sema.CallableSymbol, owner sema.ClassSymbol, r *Reporter) {
	private, ok := privateKtSuperClass(ctx, owner)
	if !ok {
		return
	}
	containing := memberscope.ContainingClassLookupTag(callee)
	if containing == 0 {
		containing = callee.Data().Id.Class
	}
	if containing == 0 {
		return
	}
	r.Report(e.Expr.Source, "JAVA_CLASS_INHERITS_KT_PRIVATE_CLASS", memberscope.FirClassIdString(containing), renderType(private))
}

// javaClassInheritsKtPrivateClassChecker is FirJavaClassInheritsKtPrivateClassExpressionChecker
// (and the declaration checker for delegated constructor calls).
func javaClassInheritsKtPrivateClassChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if !supports(ctx, FeatureProhibitJavaClassInheritingPrivateKotlinClass) {
		return
	}
	var callee *hir.Reference
	var explicitReceiver sema.ExprId
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, explicitReceiver, resolved = &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.Call:
		callee, explicitReceiver, resolved = &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.CallableReference:
		callee, explicitReceiver, resolved = &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.DelegatedConstructorCall:
		callee, resolved = &k.Callee, k.Resolved
	default:
		return
	}
	if callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	function := callee.ResolvedSymbol.Callable
	classOf := func(id sema.ClassId) sema.ClassSymbol {
		if id == 0 {
			return 0
		}
		c, ok := ctx.classLike(id)
		if !ok || c.Data().Like.Tag != sema.LikeClass {
			return 0
		}
		return c
	}
	switch function.Kind() {
	case sema.CallableConstructor:
		id := function.Data().DispatchClass
		if id == 0 {
			id = function.Data().Id.Class
		}
		if owner := classOf(id); owner != 0 {
			reportJavaInheritsKtPrivate(ctx, e, function, owner, r)
		}
	case sema.CallableFunction:
		id := memberscope.ContainingClassLookupTag(function)
		if id == 0 {
			id = function.Data().Id.Class
		}
		declaring := classOf(id)
		qualifierClass := func(x sema.ExprId, requireNoObject bool) sema.ClassSymbol {
			k, ok := unwrapSmartcastNode(e.at(x)).Expr.Kind.(*hir.ResolvedQualifierExpr)
			if !ok || (requireNoObject && k.Q.AccessedObject != 0) || k.Q.Symbol == 0 || k.Q.Symbol.Data().Like.Tag != sema.LikeClass {
				return 0
			}
			return k.Q.Symbol
		}
		var receiverClass sema.ClassSymbol
		if resolved != nil && resolved.DispatchReceiver != 0 {
			receiverClass = qualifierClass(resolved.DispatchReceiver, true)
			if receiverClass == 0 {
				if t := e.Arena.Expr(resolved.DispatchReceiver).Ty; t != 0 {
					receiverClass, _ = classSymbol(ctx, t)
				}
			}
		}
		if receiverClass == 0 && explicitReceiver != 0 {
			receiverClass = qualifierClass(explicitReceiver, false)
		}
		if receiverClass == 0 {
			receiverClass = declaring
		}
		if receiverClass == 0 {
			return
		}
		var visited []sema.ClassSymbol
		if owner, ok := supplyingJavaClass(ctx, receiverClass, declaring, &visited); ok {
			reportJavaInheritsKtPrivate(ctx, e, function, owner, r)
		}
	}
}

// dataClassCopyUsageChecker is FirDataClassCopyUsageWillBecomeInaccessibleChecker.
func dataClassCopyUsageChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.Call:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	default:
		return
	}
	var copy sema.CallableSymbol
	var source hir.Source
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind != hir.SymCallable {
			return
		}
		copy, source = callee.ResolvedSymbol.Callable, callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil || callee.ResolvedError.Symbol.Kind != hir.SymCallable {
			return
		}
		copy, source = callee.ResolvedError.Symbol.Callable, callee.ResolvedError.Source
	default:
		return
	}
	copy = memberscope.OriginalOrSelf(copy)
	if copy.Name().String() != "copy" || copy.Kind() != sema.CallableFunction {
		return
	}
	dc := copy.Data().DispatchClass
	if dc == 0 {
		return
	}
	class, ok := ctx.classLike(dc)
	if !ok || !isDataClassCopy(ctx, copy, class) {
		return
	}
	constructor := primaryConstructorOf(ctx, class)
	if constructor == 0 || !isMemberVisible(ctx, copy) {
		return
	}
	if !isMemberVisible(ctx, constructor) {
		r.ReportDeprecation(source, "DATA_CLASS_INVISIBLE_COPY_USAGE", ctx.Language())
	}
}

var (
	consistentCopyVisibility = sema.ParseClassId("kotlin/ConsistentCopyVisibility")
	exposedCopyVisibility    = sema.ParseClassId("kotlin/ExposedCopyVisibility")
)

// dataClassNonPublicConstructorChecker is FirDataClassNonPublicConstructorChecker.
func dataClassNonPublicConstructorChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if supports(ctx, FeatureDataClassCopyRespectsConstructorVisibility) {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	if k, ok := ctx.R.ClassKind(class); !ok || k != sema.KindClass || !ctx.R.ClassStatus(class).Has(sema.StatusData) {
		return
	}
	constructor := primaryConstructorOf(ctx, class)
	if constructor == 0 {
		return
	}
	st, ok := constructor.Data().Status.Get()
	if !ok {
		panic("checkers: constructor status is not resolved")
	}
	if st.Visibility == sema.Public {
		return
	}
	as, _ := class.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == consistentCopyVisibility || a.ClassId == exposedCopyVisibility {
			return
		}
	}
	// primaryConstructor.source: the declaration in the class's own arena (also for a local class).
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	for _, m := range k.Declarations {
		if c, ok := d.Arena.Decl(m).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
			r.ReportDeprecation(d.Arena.Decl(m).Source, "DATA_CLASS_COPY_VISIBILITY_WILL_BE_CHANGED", ctx.Language())
			return
		}
	}
}

// isDataClassCopy: the generated copy of a data class.
func isDataClassCopy(ctx *Context, copy sema.CallableSymbol, class sema.ClassSymbol) bool {
	if !ctx.R.ClassStatus(class).Has(sema.StatusData) {
		return false
	}
	o := copy.Data().Origin
	if o.Kind == sema.OriginSynthetic {
		return o.Synthetic == sema.SynDataClassMember
	}
	if o.IsSource() || o.Kind == sema.OriginLocal {
		decl := sourceOrLocalDecl(ctx, o)
		return decl != nil && decl.Origin == hir.OriginDataClassMember
	}
	// A deserialized copy: FirCallableSymbol.isDataClassCopy by its shape.
	if k, ok := ctx.R.ClassKind(class); !ok || k != sema.KindClass {
		return false
	}
	constructor := primaryConstructorOf(ctx, class)
	if constructor == 0 || len(copy.Data().TypeParameters) != 0 {
		return false
	}
	if t, ok := copy.Data().ReturnType.Get(); !ok || t.ClassId() != class.ClassId() {
		return false
	}
	sig, ok1 := copy.Data().Signature.Get()
	csig, ok2 := constructor.Data().Signature.Get()
	if !ok1 || !ok2 || sig == nil || csig == nil || sig.Receiver != 0 || len(sig.ContextParameters) != 0 || len(sig.ValueParameters) != len(csig.ValueParameters) {
		return false
	}
	for i, p := range sig.ValueParameters {
		q := csig.ValueParameters[i]
		if (p.VarargElement != 0) != (q.VarargElement != 0) || p.Type != q.Type {
			return false
		}
	}
	return true
}

// sourceOrLocalDecl is the declaration of a source symbol, or of a local one of this file (its
// resolved body); nil for others.
func sourceOrLocalDecl(ctx *Context, o sema.Origin) *hir.Decl {
	switch o.Kind {
	case sema.OriginSource:
		return ctx.R.HirFile(o.File).Arena.Decl(o.Decl)
	case sema.OriginLocal:
		if b, _, ok := ctx.Bodies.Resolved(o.Body); ok && o.File == ctx.File.Id {
			return b.Decl(o.Decl)
		}
	}
	return nil
}

// isDataClassCopyOf is FirCallableSymbol.isDataClassCopy(containingClass).
func isDataClassCopyOf(ctx *Context, symbol sema.CallableSymbol, class sema.ClassSymbol) bool {
	copy := memberscope.UnwrapSubstitutionOverrides(symbol)
	if copy.Name().String() != "copy" || copy.Kind() != sema.CallableFunction || copy.Data().DispatchClass != class.ClassId() {
		return false
	}
	k, ok := ctx.R.ClassKind(class)
	return ok && k == sema.KindClass && isDataClassCopy(ctx, copy, class)
}

// primaryConstructorOf is the primary constructor of a class (primaryConstructorIfAny).
func primaryConstructorOf(ctx *Context, class sema.ClassSymbol) sema.CallableSymbol {
	members, ok := class.Data().Members.Get()
	if !ok || members == nil {
		return 0
	}
	for _, c := range members.Constructors {
		if e := library.CallableExtrasOf(c); e != nil && e.IsPrimaryConstructor {
			return c
		}
		// A constructor of a local class is declared in the resolved body.
		decl := sourceOrLocalDecl(ctx, c.Data().Origin)
		if decl == nil {
			continue
		}
		if k, ok := decl.Kind.(*hir.ConstructorDecl); ok && k.IsPrimary {
			return c
		}
	}
	return 0
}

// dataClassConsistentCopyAnnotationChecker is FirDataClassConsistentDataCopyAnnotationChecker.
func dataClassConsistentCopyAnnotationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || len(d.Decl.Annotations) == 0 {
		return
	}
	find := func(id sema.ClassId) sema.ExprId {
		for _, a := range d.Decl.Annotations {
			if t := AnnotationClass(ctx, d.Arena, a); t != 0 && fullyExpanded(ctx, t).ClassId() == id {
				return a
			}
		}
		return 0
	}
	consistent, exposed := find(consistentCopyVisibility), find(exposedCopyVisibility)
	if consistent == 0 && exposed == 0 {
		return
	}
	source := func(a sema.ExprId) hir.Source { return d.Arena.Expr(a).Source }
	class, hasClass := d.Class()
	isData := !k.IsAnonymousObject && hasClass && ctx.R.ClassStatus(class).Has(sema.StatusData)
	if !isData {
		a := consistent
		if a == 0 {
			a = exposed
		}
		r.Report(source(a), "DATA_CLASS_CONSISTENT_COPY_WRONG_ANNOTATION_TARGET")
		return
	}
	if consistent != 0 && exposed != 0 {
		r.Report(source(exposed), "DATA_CLASS_CONSISTENT_COPY_AND_EXPOSED_COPY_ARE_INCOMPATIBLE_ANNOTATIONS")
		r.Report(source(consistent), "DATA_CLASS_CONSISTENT_COPY_AND_EXPOSED_COPY_ARE_INCOMPATIBLE_ANNOTATIONS")
	}
	primaryIsPublic := false
	if c := primaryConstructorOf(ctx, class); c != 0 {
		primaryIsPublic = resolver.CallableVisibility(ctx.R, c) == sema.Public
	}
	if consistent != 0 && (primaryIsPublic || supports(ctx, FeatureDataClassCopyRespectsConstructorVisibility)) {
		r.Report(source(consistent), "REDUNDANT_ANNOTATION", "kotlin.ConsistentCopyVisibility")
	}
	if exposed != 0 && primaryIsPublic {
		r.Report(source(exposed), "REDUNDANT_ANNOTATION", "kotlin.ExposedCopyVisibility")
	}
}

// privateToThisAccessChecker is FirPrivateToThisAccessChecker.
func privateToThisAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	symbol, unbound, ok := symbolIfInvisibleAccess(ctx, e)
	if !ok {
		return
	}
	factory := "INVISIBLE_REFERENCE"
	if unbound && !supports(ctx, FeatureForbidPrivateToThisUnboundCallableReferences) {
		factory = "INVISIBLE_REFERENCE_WARNING"
	}
	r.Report(e.Expr.Source, factory, resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol),
		resolver.RenderVisibility(sema.PrivateToThis), resolver.NameOfDeclarationOrFile(symbol.Data().Id.Class))
}

// symbolIfInvisibleAccess is getSymbolAndQualifierIfInvisibleAccess.
func symbolIfInvisibleAccess(ctx *Context, e *ExprNode) (sema.CallableSymbol, bool, bool) {
	var callee *hir.Reference
	var explicitReceiver sema.ExprId
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, explicitReceiver, resolved = &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.Call:
		callee, explicitReceiver, resolved = &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.CallableReference:
		callee, explicitReceiver, resolved = &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.ComponentCall:
		callee, resolved = &k.Callee, k.Resolved
	default:
		return 0, false, false
	}
	if callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable {
		return 0, false, false
	}
	symbol := callee.ResolvedSymbol.Callable
	var dispatchReceiver sema.ExprId
	if resolved != nil {
		dispatchReceiver = resolved.DispatchReceiver
	}
	unbound := false
	if _, isRef := e.Expr.Kind.(*hir.CallableReference); isRef && explicitReceiver != 0 {
		_, unbound = unwrapSmartcastNode(e.at(explicitReceiver)).Expr.Kind.(*hir.ResolvedQualifierExpr)
	}
	if dispatchReceiver == 0 && !unbound {
		return 0, false, false
	}
	if resolver.CallableVisibility(ctx.R, symbol) != sema.Private {
		return 0, false, false
	}
	id := memberscope.ContainingClassLookupTag(symbol)
	if id == 0 {
		return 0, false, false
	}
	containing, ok := ctx.classLike(id)
	if !ok {
		return 0, false, false
	}
	unwrapped := memberscope.UnwrapFakeOverrides(symbol)
	if isDataClassCopyOf(ctx, unwrapped, containing) || !body.IsPrivateToThisBySignature(ctx.R, ctx.Session, unwrapped, containing) {
		return 0, false, false
	}
	if dispatchReceiver != 0 {
		receiver := unwrapSmartcastNode(e.at(dispatchReceiver))
		if q, ok := receiver.Expr.Kind.(*hir.QualifiedAccess); ok && q.Callee.Kind == hir.RefBoundThis {
			b := q.Callee.BoundThis
			if b != nil && b.HasBound && b.Bound.Kind == hir.ThisClass && b.Bound.Class == containing {
				return 0, false, false
			}
		}
	}
	return symbol, unbound, true
}
