package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/{missing_dependency,
// missing_dependency_supertype}.rs: FirMissingDependencyClassChecker (with
// FirMissingDependencyClassProxy), FirMissingDependencyClassInTypeAliasTypeChecker,
// FirMissingDependencyClassForParameterChecker, FirMissingDependencyClassForLambdaReceiverChecker,
// FirImplicitReturnTypeAnnotationMissingDependencyChecker, FirMissingDependencySupertypeUtils,
// FirMissingDependencySupertypeIn{QualifiedAccessExpressions,Declarations}Checker and
// FirMissingDependencyStorage of kotlinc 2.4.21.
//
// A class a used declaration's signature, an expression type or a supertype names, which the
// use-site session cannot see (a dependency of a dependency that is not on the classpath).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func renderType(t sema.TypeId) string { return resolver.NewTypeRenderer([]sema.TypeId{t}).Render(t) }

func (ctx *Context) classLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	return ctx.R.ClassLike(ctx.Session, id)
}

// calleeAndResolvedOf are the callee and resolved access of a qualified access, call, callable
// reference or component call.
func calleeAndResolvedOf(kind hir.ExprKind) (*hir.Reference, *hir.ResolvedAccess, sema.ExprId, bool) {
	switch k := kind.(type) {
	case *hir.QualifiedAccess:
		return &k.Callee, k.Resolved, k.ExplicitReceiver, true
	case *hir.Call:
		return &k.Callee, k.Resolved, k.ExplicitReceiver, true
	case *hir.CallableReference:
		return &k.Callee, k.Resolved, k.ExplicitReceiver, true
	case *hir.ComponentCall:
		return &k.Callee, k.Resolved, 0, true
	}
	return nil, nil, 0, false
}

func isErrorRef(r *hir.Reference) bool {
	switch r.Kind {
	case hir.RefResolvedError, hir.RefConeError, hir.RefError:
		return true
	}
	return false
}

// missingDependencyClassChecker is FirMissingDependencyClassChecker.
func missingDependencyClassChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callee, resolved, _, ok := calleeAndResolvedOf(e.Expr.Kind)
	if !ok {
		return
	}
	_, isComponent := e.Expr.Kind.(*hir.ComponentCall)
	_, isCall := e.Expr.Kind.(*hir.Call)
	isError := isErrorRef(callee)
	var missing, missingFromExpression []sema.TypeId
	if !isError && e.Expr.Ty != 0 {
		// KT-66356: an error instead of a warning in a known corner case.
		inErroneousCall := false
		if !supports(ctx, FeatureForbidUsingExpressionTypesWithInaccessibleContent) {
			for _, c := range ctx.containingExprs {
				if call, ok := e.Arena.Expr(c).Kind.(*hir.Call); ok && call.Callee.Kind == hir.RefResolvedError {
					inErroneousCall = true
					break
				}
			}
		}
		forEachType(e.Expr.Ty, func(t sema.TypeId) {
			if inErroneousCall && t.IsError() {
				considerType(ctx, t, &missing)
			} else {
				considerType(ctx, t, &missingFromExpression)
			}
		})
	}
	// As in K1, MISSING_DEPENDENCY_CLASS is still reported on error references with a single
	// candidate (ConeDiagnosticWithSingleCandidate: a FirResolvedErrorReference).
	if isError && callee.Kind != hir.RefResolvedError && len(missingFromExpression) == 0 {
		return
	}
	// toResolvedCallableSymbol()
	var symbol sema.CallableSymbol
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind == hir.SymCallable {
			symbol = callee.ResolvedSymbol.Callable
		}
	case hir.RefResolvedError:
		if callee.ResolvedError != nil && callee.ResolvedError.Symbol.Kind == hir.SymCallable {
			symbol = callee.ResolvedError.Symbol.Callable
		}
	}
	if symbol == 0 {
		return
	}
	if t, ok := symbol.Data().ReturnType.Get(); ok {
		considerType(ctx, t, &missing)
	}
	signature, _ := symbol.Data().Signature.Get()
	var parameters []sema.ValueParam
	if signature != nil {
		parameters = signature.ValueParameters
		if receiver := signature.Receiver; receiver != 0 {
			considerType(ctx, receiver, &missing)
			array := isArrayTypeOrNullableArrayType(receiver)
			forEachType(receiver, func(t sema.TypeId) {
				if array {
					considerType(ctx, t, &missing)
				} else {
					considerType(ctx, t, &missingFromExpression)
				}
			})
		}
	}
	if isCall || isComponent {
		var visited []uint32
		if resolved != nil && resolved.HasArgumentMapping {
			for _, m := range resolved.ArgumentMapping {
				if int(m.Parameter) >= len(parameters) {
					continue
				}
				visited = append(visited, m.Parameter)
				pt := parameters[m.Parameter].Type
				considerType(ctx, pt, &missing)
				array := isArrayTypeOrNullableArrayType(pt)
				forEachType(pt, func(t sema.TypeId) {
					if array {
						considerType(ctx, t, &missing)
					} else {
						considerType(ctx, t, &missingFromExpression)
					}
				})
			}
		}
		for i, p := range parameters {
			if slices.Contains(visited, uint32(i)) || !isArrayTypeOrNullableArrayType(p.Type) {
				continue
			}
			forEachType(p.Type, func(t sema.TypeId) { considerType(ctx, t, &missing) })
		}
	}
	empty := len(missing) == 0
	reportMissingTypes(ctx, e, missing, false, r)
	if empty {
		reportMissingTypes(ctx, e, missingFromExpression, true, r)
	}
}

// missingDependencyClassInTypeAliasTypeChecker is FirMissingDependencyClassInTypeAliasTypeChecker.
func missingDependencyClassInTypeAliasTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if t.Ty == 0 {
		return
	}
	expanded := fullyExpanded(ctx, t.Ty)
	if ts.HasError(expanded) {
		return
	}
	// Only type aliases are relevant.
	abbreviated := ts.Attributes(expanded).Abbreviation
	if abbreviated == 0 {
		return
	}
	// fullyExpandedType.toSymbol(): a type alias may expand to a type parameter
	// (TYPEALIAS_SHOULD_EXPAND_TO_CLASS), which is not missing.
	if expanded.Kind() != sema.KClass {
		return
	}
	if _, ok := ctx.classLike(expanded.ClassId()); ok {
		return
	}
	// KT-79633: an error without deprecation cycle when there are type arguments.
	if supports(ctx, FeatureForbidTypeAliasWithMissingDependencyType) || len(expanded.TypeArguments()) > 0 {
		r.Report(t.TypeRef.Source, "MISSING_DEPENDENCY_CLASS", renderType(expanded))
		return
	}
	rr := resolver.NewTypeRenderer([]sema.TypeId{expanded, abbreviated})
	r.Report(t.TypeRef.Source, "MISSING_DEPENDENCY_CLASS_IN_TYPEALIAS", rr.Render(expanded), rr.Render(abbreviated))
}

// reportMissingTypes is reportMissingTypes for the origins Other (expressionOrigin false) and
// Expression.
func reportMissingTypes(ctx *Context, e *ExprNode, missing []sema.TypeId, expressionOrigin bool, r *Reporter) {
	for _, t := range missing {
		factory := "MISSING_DEPENDENCY_CLASS"
		if expressionOrigin && !supports(ctx, FeatureForbidUsingExpressionTypesWithInaccessibleContent) {
			factory = "MISSING_DEPENDENCY_CLASS_IN_EXPRESSION_TYPE"
		}
		r.Report(e.Expr.Source, factory, renderType(t))
	}
}

// considerType is considerType: the class-like types t is made of (not its type arguments)
// whose classes the use-site session cannot find; nothing when one of them is an error type.
func considerType(ctx *Context, t sema.TypeId, missing *[]sema.TypeId) {
	hasError := false
	var classes []sema.TypeId
	forEachClassLikeType(t, func(c sema.TypeId) {
		switch c.Kind() {
		case sema.KError:
			if d := c.Value().Lower; d != 0 {
				considerType(ctx, d, missing)
			} else {
				hasError = true
			}
		case sema.KClass:
			if _, ok := ctx.classLike(c.ClassId()); !ok {
				// lookupTag.constructClassType()
				constructed := sema.ClassType(c.ClassId(), nil, false)
				if !slices.Contains(classes, constructed) {
					classes = append(classes, constructed)
				}
			}
		}
	})
	if hasError {
		return
	}
	for _, c := range classes {
		if !slices.Contains(*missing, c) {
			*missing = append(*missing, c)
		}
	}
}

// forEachClassLikeType is forEachClassLikeType: type parameters and captured types are ignored.
func forEachClassLikeType(t sema.TypeId, action func(sema.TypeId)) {
	switch t.Kind() {
	case sema.KFlexible:
		forEachClassLikeType(t.Value().Lower, action)
		forEachClassLikeType(t.Value().Upper, action)
	case sema.KDefinitelyNotNull:
		forEachClassLikeType(t.Value().Lower, action)
	case sema.KIntersection:
		for _, x := range t.Data().Types() {
			forEachClassLikeType(x, action)
		}
	case sema.KClass, sema.KError:
		action(t)
	}
}

// forEachType is ConeKotlinType.forEachType: the type and every type nested in it.
func forEachType(t sema.TypeId, action func(sema.TypeId)) {
	switch t.Kind() {
	case sema.KFlexible:
		forEachType(t.Value().Lower, action)
		forEachType(t.Value().Upper, action)
	case sema.KDefinitelyNotNull:
		forEachType(t.Value().Lower, action)
	case sema.KIntersection:
		for _, x := range t.Data().Types() {
			forEachType(x, action)
		}
	case sema.KClass:
		for _, a := range t.TypeArguments() {
			if x, ok := a.TypeOrNone(); ok {
				forEachType(x, action)
			}
		}
	}
	action(t)
}

// isArrayTypeOrNullableArrayType: Array or a primitive array.
func isArrayTypeOrNullableArrayType(t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	ids := sema.StandardClassIDs()
	c := t.ClassId()
	if c == ids.Array {
		return true
	}
	for _, a := range ids.PrimitiveArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	return false
}

// implicitReturnTypeAnnotationMissingDependencyChecker is
// FirImplicitReturnTypeAnnotationMissingDependencyChecker: a type annotation of an inferred type
// whose class the use-site session cannot see. The implicit type ref has the source of the
// expression it was inferred from (the single expression of a body, an initializer), or of the
// lambda parameter.
func implicitReturnTypeAnnotationMissingDependencyChecker(ctx *Context, d *DeclNode, r *Reporter) {
	callable, ok := d.Callable()
	if !ok {
		return
	}
	var source sema.Source
	switch k := d.Decl.Kind.(type) {
	case *hir.ValueParameterDecl:
		// An implicitly typed parameter of a lambda.
		if !inLambda(ctx) || d.Arena.TypeRef(k.TypeRef).Source.IsReal() {
			return
		}
		source = d.Decl.Source
	case *hir.FunctionDecl:
		if k.IsLocal || !k.HasExpressionBody || !isImplicitTypeRef(d.Arena.TypeRef(k.ReturnType)) {
			return
		}
		source = d.Decl.Source
		if k.Body != nil {
			if s, ok := singleResultSource(ctx, d.Arena, *k.Body); ok {
				source = s
			}
		}
	case *hir.PropertyDecl:
		if k.IsLocal || !isImplicitTypeRef(d.Arena.TypeRef(k.ReturnType)) || k.Initializer == nil {
			return
		}
		root, ok := codeRoot(ctx, d.Arena, *k.Initializer)
		if !ok {
			return
		}
		source = root.Expr.Source
	default:
		return
	}
	ty, ok := callable.Data().ReturnType.Get()
	if !ok {
		return
	}
	for _, a := range ts.Attributes(ty).Annotations {
		if _, ok := ctx.classLike(a); !ok {
			r.ReportDeprecation(source, "MISSING_DEPENDENCY_IN_INFERRED_TYPE_ANNOTATION", ctx.Language(), renderType(sema.ClassType(a, nil, false)))
		}
	}
}

func isImplicitTypeRef(t *hir.TypeRef) bool {
	_, ok := t.Kind.(*hir.ImplicitTypeRef)
	return ok
}

func inLambda(ctx *Context) bool {
	if n := len(ctx.ContainingDeclarations); n > 0 {
		_, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.AnonymousFunctionDecl)
		return ok
	}
	return false
}

// singleResultSource is the source of the result of the single return of an expression body.
func singleResultSource(ctx *Context, a Arena, code hir.Code) (sema.Source, bool) {
	root, ok := codeRoot(ctx, a, code)
	if !ok {
		return sema.Source{}, false
	}
	b, ok := root.Expr.Kind.(*hir.Block)
	if !ok {
		return root.Expr.Source, true
	}
	if len(b.Statements) != 1 || b.Statements[0].IsDecl {
		return sema.Source{}, false
	}
	st := root.Arena.Expr(b.Statements[0].Expr)
	if ret, ok := st.Kind.(*hir.Return); ok {
		return root.Arena.Expr(ret.Result).Source, true
	}
	return st.Source, true
}

// reportLambdaMissingTypes is reportMissingTypes for the origins LambdaParameter(name) and
// LambdaReceiver: an error since ForbidLambdaParameterWithMissingDependencyType (2.1), else a
// warning for a type without arguments.
func reportLambdaMissingTypes(ctx *Context, source sema.Source, missing []sema.TypeId, parameterName string, isParameter bool, r *Reporter) {
	forbidden := supports(ctx, FeatureForbidLambdaParameterWithMissingDependencyType)
	for _, t := range missing {
		rendered := renderType(t)
		switch {
		case !forbidden && len(t.TypeArguments()) == 0 && isParameter:
			r.Report(source, "MISSING_DEPENDENCY_CLASS_IN_LAMBDA_PARAMETER", rendered, parameterName)
		case !forbidden && len(t.TypeArguments()) == 0:
			r.Report(source, "MISSING_DEPENDENCY_CLASS_IN_LAMBDA_RECEIVER", rendered)
		default:
			r.Report(source, "MISSING_DEPENDENCY_CLASS", rendered)
		}
	}
}

// missingDependencyClassForLambdaParameterChecker is
// FirMissingDependencyClassForParameterChecker.checkLambdaParameter.
func missingDependencyClassForLambdaParameterChecker(ctx *Context, d *DeclNode, r *Reporter) {
	vp, ok := d.Decl.Kind.(*hir.ValueParameterDecl)
	if !ok || !inLambda(ctx) || d.Arena.TypeRef(vp.TypeRef).Source.IsReal() {
		return
	}
	c, ok := d.Callable()
	if !ok {
		return
	}
	t, ok := c.Data().ReturnType.Get()
	if !ok {
		return
	}
	var missing []sema.TypeId
	considerType(ctx, t, &missing)
	name := d.Decl.Name.String()
	if strings.HasPrefix(name, "<") {
		name = "_"
	}
	reportLambdaMissingTypes(ctx, d.Decl.Source, missing, name, true, r)
}

// missingDependencyClassForLambdaReceiverChecker is
// FirMissingDependencyClassForLambdaReceiverChecker.
func missingDependencyClassForLambdaReceiverChecker(ctx *Context, d *DeclNode, r *Reporter) {
	f, ok := d.Decl.Kind.(*hir.AnonymousFunctionDecl)
	if !ok || !f.IsLambda {
		return
	}
	// receiverType: of the symbol, or the receiver of the lambda's extension function type.
	var receiver sema.TypeId
	if c, ok := d.Callable(); ok {
		if s, ok := c.Data().Signature.Get(); ok && s != nil {
			receiver = s.Receiver
		}
	}
	if receiver == 0 && f.Resolved != nil && f.Resolved.FunctionType != 0 {
		ft := f.Resolved.FunctionType
		if ts.Attributes(ft).Flags&sema.AttrExtensionFunctionType != 0 {
			if args := ft.TypeArguments(); len(args) > 0 {
				receiver, _ = args[0].TypeOrNone()
			}
		}
	}
	if receiver == 0 {
		return
	}
	var missing []sema.TypeId
	considerType(ctx, receiver, &missing)
	reportLambdaMissingTypes(ctx, d.Decl.Source, missing, "", false, r)
}

// ------------------------------------------------------------------ supertypes

// missingSuperTypes is FirMissingDependencyStorage.getMissingSuperTypes: the supertypes,
// transitively, whose classes the use-site session cannot find (error types excluded).
func missingSuperTypes(ctx *Context, class sema.ClassSymbol) []sema.TypeId {
	var seen, missing []sema.TypeId
	stack := []sema.ClassSymbol{class}
	visited := []sema.ClassSymbol{class}
	anyId := sema.StandardClassIDs().Any
	for len(stack) > 0 {
		k := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if k.Data().Like.Tag == sema.LikeTypeAlias {
			continue
		}
		for _, t := range ctx.R.Supertypes(k) {
			lower := t
			if t.Kind() == sema.KFlexible {
				lower = t.Value().Lower
			}
			if lower.Kind() != sema.KClass {
				continue
			}
			if lower.ClassId() == anyId || slices.Contains(seen, t) {
				continue
			}
			seen = append(seen, t)
			s, ok := ctx.classLike(lower.ClassId())
			switch {
			case !ok:
				missing = append(missing, lower)
			case !slices.Contains(visited, s):
				visited = append(visited, s)
				stack = append(stack, s)
			}
		}
	}
	return missing
}

// checkMissingSupertypes is checkMissingDependencySuperTypes(declaration, source, isEagerCheck).
func checkMissingSupertypes(ctx *Context, class sema.ClassSymbol, source sema.Source, isEagerCheck bool, r *Reporter) bool {
	if class == 0 || class.Data().Like.Tag == sema.LikeTypeAlias {
		return false
	}
	missing := missingSuperTypes(ctx, class)
	factory := "MISSING_DEPENDENCY_SUPERCLASS"
	if isEagerCheck && !supports(ctx, FeatureAllowEagerSupertypeAccessibilityChecks) {
		factory = "MISSING_DEPENDENCY_SUPERCLASS_WARNING"
	}
	for _, t := range missing {
		id := t.ClassId()
		r.Report(source, factory, id.Package().Concat(id.Relative()).String(), class.ClassId().Package().Concat(class.ClassId().Relative()).String())
	}
	return len(missing) > 0
}

// classOfType is ConeKotlinType.toSymbol() as a class (0: none).
func classOfType(ctx *Context, t sema.TypeId) sema.ClassSymbol {
	switch t.Kind() {
	case sema.KFlexible, sema.KDefinitelyNotNull:
		t = t.Value().Lower
	}
	if t.Kind() != sema.KClass {
		return 0
	}
	s, _ := ctx.classLike(t.ClassId())
	return s
}

// missingDependencySupertypeInQualifiedAccessChecker is
// FirMissingDependencySupertypeInQualifiedAccessExpressionsChecker.
func missingDependencySupertypeInQualifiedAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callee, resolved, explicitReceiver, ok := calleeAndResolvedOf(e.Expr.Kind)
	if !ok {
		return
	}
	if _, isComponent := e.Expr.Kind.(*hir.ComponentCall); isComponent {
		return
	}
	source := e.Expr.Source
	var symbol sema.CallableSymbol
	if callee.Kind == hir.RefResolvedNamed && callee.ResolvedSymbol.Kind == hir.SymCallable {
		symbol = callee.ResolvedSymbol.Callable
	}
	if symbol == 0 {
		// An unresolved callee: the explicit receiver's type, fully expanded; for a qualifier
		// resolvedLhsTypeForCallableReferenceOrNull first (not recorded here: the class the
		// qualifier names, which is that type's class).
		var receiverClass sema.ClassSymbol
		if explicitReceiver != 0 {
			re := e.Arena.Expr(explicitReceiver)
			if q, ok := re.Kind.(*hir.ResolvedQualifierExpr); ok {
				if t := q.Q.ResolvedLhsTypeForCallableReference; t != 0 {
					receiverClass = classOfType(ctx, t)
				}
				if _, isRef := e.Expr.Kind.(*hir.CallableReference); receiverClass == 0 && isRef && q.Q.Symbol != 0 && q.Q.Symbol.Data().Like.Tag != sema.LikeTypeAlias {
					receiverClass = q.Q.Symbol
				}
			}
			if receiverClass == 0 && re.Ty != 0 {
				receiverClass = classOfType(ctx, fullyExpanded(ctx, re.Ty))
			}
		}
		checkMissingSupertypes(ctx, receiverClass, source, false, r)
		return
	}
	var checked []sema.ClassSymbol
	var dispatchReceiverClass sema.ClassSymbol
	if resolved != nil && resolved.DispatchReceiver != 0 {
		if t := e.Arena.Expr(resolved.DispatchReceiver).Ty; t != 0 {
			dispatchReceiverClass = classOfType(ctx, t)
		}
	}
	missing := checkMissingSupertypes(ctx, dispatchReceiverClass, source, false, r)
	if dispatchReceiverClass != 0 {
		checked = append(checked, dispatchReceiverClass)
	}
	isConstructor := symbol.Kind() == sema.CallableConstructor
	isEagerCheck := isConstructor || missing
	// getOwnerLookupTag(): the class of a member or constructor.
	ownerId := symbol.Data().DispatchClass
	if isConstructor {
		ownerId = symbol.Data().Id.Class
	}
	if ownerId != 0 {
		if owner, ok := ctx.classLike(ownerId); ok && !slices.Contains(checked, owner) {
			checked = append(checked, owner)
			checkMissingSupertypes(ctx, owner, source, isEagerCheck, r)
		}
	}
	if s, ok := symbol.Data().Signature.Get(); ok && s != nil && s.Receiver != 0 {
		if rc := classOfType(ctx, s.Receiver); rc != 0 && !slices.Contains(checked, rc) {
			checkMissingSupertypes(ctx, rc, source, isEagerCheck, r)
		}
	}
}

// missingDependencySupertypeInDeclarationsChecker is
// FirMissingDependencySupertypeInDeclarationsChecker (classes), and the data class part of
// FirMissingDependencyClassForParameterChecker.
func missingDependencySupertypeInDeclarationsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		class, _ := d.Class()
		checkMissingSupertypes(ctx, class, d.Decl.Source, false, r)
	case *hir.TypeParameterDecl:
		if d.Symbol.Kind != resolver.DeclTypeParameter {
			return
		}
		for _, b := range collectUpperBounds(d.Symbol.Param) {
			checkMissingSupertypes(ctx, classOfType(ctx, b), d.Decl.Source, false, r)
		}
	case *hir.ValueParameterDecl:
		if !k.HasValOrVar {
			return
		}
		n := len(ctx.ContainingDeclarations)
		if n < 2 {
			return
		}
		outer := ctx.ContainingDeclarations[n-2]
		c, isClass := outer.Decl.Kind.(*hir.ClassDecl)
		dataClass := isClass && !c.IsAnonymousObject && outer.Decl.Modifiers.Has(hir.ModData)
		ctor, isCtor := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ConstructorDecl)
		if !dataClass || !isCtor || !ctor.IsPrimary {
			return
		}
		p, ok := d.Callable()
		if !ok {
			return
		}
		if t, ok := p.Data().ReturnType.Get(); ok {
			checkMissingSupertypes(ctx, classOfType(ctx, t), d.Decl.Source, false, r)
		}
	}
}

// collectUpperBounds are the bounds of a type parameter, through type parameter bounds.
func collectUpperBounds(p sema.TypeParamId) []sema.TypeId {
	var out []sema.TypeId
	stack := []sema.TypeParamId{p}
	visited := []sema.TypeParamId{p}
	for len(stack) > 0 {
		x := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		bounds, _ := x.Data().Bounds.Get()
		for _, b := range bounds {
			if b.Kind() == sema.KTypeParameter {
				if q := b.Value().Param; !slices.Contains(visited, q) {
					visited = append(visited, q)
					stack = append(stack, q)
				}
				continue
			}
			out = append(out, b)
		}
	}
	return out
}
