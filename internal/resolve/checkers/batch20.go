package checkers

// Ports of crates/kestrel_resolve/src/checkers/expression/{qualifiers, class_literal} (kotlinc
// 2.4.21 FirPackageOnLhsQualifierChecker, FirStandaloneQualifierChecker,
// FirPropertyAccessTypeArgumentsChecker, FirVisibilityQualifierChecker, FirClassLiteralChecker).

import (
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// isStandaloneQualifier is FirResolvedQualifier.isStandalone().
func isStandaloneQualifier(ctx *Context, e *ExprNode) bool {
	if n := len(ctx.callsOrAssignments); n > 0 && ctx.callsOrAssignments[n-1].Body == e.Arena.Body {
		var explicit sema.ExprId
		var resolved *hir.ResolvedAccess
		switch k := e.Arena.Expr(ctx.callsOrAssignments[n-1].Expr).Kind.(type) {
		case *hir.QualifiedAccess:
			explicit, resolved = k.ExplicitReceiver, k.Resolved
		case *hir.Call:
			explicit, resolved = k.ExplicitReceiver, k.Resolved
		case *hir.CallableReference:
			explicit, resolved = k.ExplicitReceiver, k.Resolved
		case *hir.ComponentCall:
			explicit, resolved = k.Receiver, k.Resolved
		}
		if (explicit != 0 && explicit == e.Id) || (resolved != nil && (resolved.DispatchReceiver == e.Id || resolved.ExtensionReceiver == e.Id)) {
			return false
		}
	}
	if n := len(ctx.containingExprs); n >= 2 {
		switch k := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(type) {
		case *hir.GetClass:
			if k.Argument == e.Id {
				return false
			}
		case *hir.ResolvedQualifierExpr:
			if k.Q.ExplicitParent != 0 && k.Q.ExplicitParent == e.Id {
				return false
			}
		}
	}
	return true
}

// packageOnLhsQualifierChecker is FirPackageOnLhsQualifierChecker.
func packageOnLhsQualifierChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok || k.Q.Symbol != 0 {
		return
	}
	ofCallableReference := false
	if n := len(ctx.callsOrAssignments); n > 0 && ctx.callsOrAssignments[n-1].Body == e.Arena.Body {
		if c, ok := e.Arena.Expr(ctx.callsOrAssignments[n-1].Expr).Kind.(*hir.CallableReference); ok && c.ExplicitReceiver != 0 && c.ExplicitReceiver == e.Id {
			ofCallableReference = true
		}
	}
	ofGetClass := false
	for i := len(ctx.containingExprs) - 1; i >= 0; i-- {
		if g, ok := e.Arena.Expr(ctx.containingExprs[i]).Kind.(*hir.GetClass); ok {
			ofGetClass = g.Argument == e.Id
			break
		}
	}
	if ofCallableReference || ofGetClass {
		r.Report(e.Expr.Source, "EXPRESSION_EXPECTED_PACKAGE_FOUND")
	}
}

// expandedClassOf is qualifierSymbol?.fullyExpandedClass() (expand: expand the alias fully).
func expandedClassOf(ctx *Context, symbol sema.ClassSymbol, expand bool) (sema.ClassSymbol, bool) {
	if symbol.Data().Like.Tag != sema.LikeTypeAlias {
		return symbol, true
	}
	t, ok := ctx.R.AliasExpansion(symbol)
	if !ok {
		return 0, false
	}
	if expand {
		t = fullyExpanded(ctx, t)
	}
	return classSymbol(ctx, t)
}

// standaloneQualifierChecker is FirStandaloneQualifierChecker.
func standaloneQualifierChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok || !isStandaloneQualifier(ctx, e) {
		return
	}
	symbol := k.Q.Symbol
	if symbol == 0 {
		r.Report(e.Expr.Source, "EXPRESSION_EXPECTED_PACKAGE_FOUND")
		return
	}
	t := e.Expr.Ty
	if t == 0 {
		return
	}
	expanded, hasExpanded := expandedClassOf(ctx, symbol, false)
	withCompanion := false
	if hasExpanded {
		if name := expanded.Data().Companion; name != 0 {
			_, withCompanion = resolver.NestedClassifier(ctx.R, ctx.Session, expanded, name)
		}
	}
	isUnit := ts.IsUnit(t)
	isObject := false
	if hasExpanded {
		k, ok := ctx.R.ClassKind(expanded)
		isObject = ok && k == sema.KindObject
	}
	if isUnit && !isObject && !withCompanion {
		r.Report(e.Expr.Source, "NO_COMPANION_OBJECT", resolver.RenderClassSymbol(ctx.R, ctx.Session, symbol))
		return
	}
	if len(k.Q.TypeArgumentRefs) == 0 {
		return
	}
	factory := "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS_WARNING"
	if !isUnit || withCompanion || supports(ctx, FeatureForbidUselessTypeArgumentsIn25) {
		factory = "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS"
	}
	r.Report(e.Expr.Source, factory, "Object")
}

// propertyAccessTypeArgumentsChecker is FirPropertyAccessTypeArgumentsChecker.
func propertyAccessTypeArgumentsChecker(_ *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.QualifiedAccess)
	if !ok {
		return
	}
	switch k.Callee.Kind {
	case hir.RefResolvedNamed:
	case hir.RefResolvedError:
		if k.Callee.ResolvedError != nil && k.Callee.ResolvedError.Source.IsDesugared(sema.DImplicitInvokeCall) {
			return
		}
	default:
		return
	}
	if e.Expr.Source.Kind != sema.SrcReal || len(k.TypeArguments) == 0 {
		return
	}
	r.Report(e.Expr.Source, "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS", "Property")
}

// visibilityQualifierChecker is FirVisibilityQualifierChecker.
func visibilityQualifierChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok || k.Q.Symbol == 0 {
		return
	}
	q := k.Q
	symbol := q.Symbol
	hasVisibilityError := false
	if q.Error != 0 && e.Arena.Body != 0 {
		if c := ctx.Bodies.Cone(e.Arena.Body, q.Error); c != nil && c.Kind == body.ConeCall && c.Call != nil && c.Call.Factory == "INVISIBLE_REFERENCE" {
			hasVisibilityError = true
		}
	}
	isImplicitReceiver := e.Expr.Source.Src.IsNone() || e.Expr.Source.Kind == sema.SrcImplicit
	var containing []sema.ClassSymbol
	for _, c := range ctx.ContainingDeclarations {
		if c.Symbol.Kind == resolver.DeclClass {
			containing = append(containing, c.Symbol.Class)
		}
	}
	isVisible := func(c sema.ClassSymbol) bool {
		return resolver.IsClassVisible(ctx.R, ctx.Session, ctx.File.Id, containing, c)
	}
	parentIsInvisible := false
	for p := q.ExplicitParent; p != 0; {
		pq, ok := e.Arena.Expr(p).Kind.(*hir.ResolvedQualifierExpr)
		if !ok {
			break
		}
		if pq.Q.Symbol != 0 && !isVisible(pq.Q.Symbol) {
			parentIsInvisible = true
			break
		}
		p = pq.Q.ExplicitParent
	}
	report := func(c sema.ClassSymbol) {
		if !hasVisibilityError && !parentIsInvisible {
			r.Report(e.Expr.Source, "INVISIBLE_REFERENCE", resolver.InvisibleReferenceArgs(ctx.R, ctx.Session, resolver.ClassSym(c))...)
		}
	}
	class, standalone := symbol, isStandaloneQualifier(ctx, e)
	for {
		if !isImplicitReceiver && !isVisible(class) {
			report(class)
			return
		}
		var expansion sema.ClassSymbol
		if class.Data().Like.Tag == sema.LikeTypeAlias {
			if t, ok := ctx.R.AliasExpansion(class); ok {
				expansion, _ = classSymbol(ctx, t)
			}
		}
		if standalone {
			if expanded, ok := expandedClassOf(ctx, symbol, true); ok {
				if n := expanded.Data().Companion; n != 0 {
					if companion, ok := ctx.classLike(expanded.ClassId().Nested(n)); ok && !isVisible(companion) {
						report(companion)
						return
					}
				}
			}
		}
		if expansion != 0 {
			class = expansion
			continue
		}
		outer, ok := class.ClassId().Outer()
		if !ok {
			return
		}
		if class, ok = ctx.classLike(outer); !ok {
			return
		}
		standalone = false
	}
}

var (
	optInClassId         = sema.ParseClassId("kotlin/OptIn")
	requiresOptInClassId = sema.ParseClassId("kotlin/RequiresOptIn")
	arrayClassId         = sema.ParseClassId("kotlin/Array")
)

// classLiteralChecker is FirClassLiteralChecker.
func classLiteralChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.GetClass)
	if !ok {
		return
	}
	source := e.Expr.Source
	if source.Kind != sema.SrcReal || source.Src.IsNone() {
		return
	}
	argument := e.at(k.Argument)
	var qualifier *hir.ResolvedQualifier
	if q, ok := argument.Expr.Kind.(*hir.ResolvedQualifierExpr); ok {
		qualifier = q.Q
	}
	if qualifier != nil && qualifier.ClassId != 0 && (qualifier.ClassId == requiresOptInClassId || qualifier.ClassId == optInClassId) {
		r.Report(argument.Expr.Source, "OPT_IN_CAN_ONLY_BE_USED_AS_ANNOTATION")
	}
	markedNullable := false
	if ctx.Tree != nil {
		_, markedNullable = ctx.Tree.FindChild(syntax.NodeID(source.Src), syntax.QUEST)
	}
	ty := argument.Expr.Ty
	if ty == 0 {
		return
	}
	expanded := fullyExpanded(ctx, ty)
	typeParameter := typeParameterSymbolOf(argument)
	_, isReified := argument.Expr.Kind.(*hir.ResolvedReifiedParameterReference)
	canBeLhsAsType := qualifier != nil || isReified || typeParameter != 0
	isNullable := markedNullable || (qualifier != nil && qualifier.IsNullableLhsForCallableReference) || expanded.IsMarkedNullable() ||
		isNullableTypeParameter(ctx, expanded, !canBeLhsAsType)
	if isNullable {
		if canBeLhsAsType {
			r.Report(source, "NULLABLE_TYPE_IN_CLASS_LITERAL_LHS")
		} else {
			r.Report(argument.Expr.Source, "EXPRESSION_OF_NULLABLE_TYPE_IN_CLASS_LITERAL_LHS", renderType(ty))
		}
		return
	}
	if !canBeLhsAsType && !supports(ctx, FeatureForbidClassLiteralWithPotentiallyNullableReifiedLhs) &&
		expanded.Kind() == sema.KTypeParameter && expanded.Value().Param.Data().IsReified && !expanded.IsMarkedNullable() && ctx.Types().CanBeNull(expanded, false) {
		r.Report(argument.Expr.Source, "EXPRESSION_OF_NULLABLE_TYPE_IN_CLASS_LITERAL_LHS_WARNING", renderType(ty))
	}
	if typeParameter != 0 && !typeParameter.Data().IsReified {
		r.Report(source, "TYPE_PARAMETER_AS_REIFIED", typeParameter.Data().Name.String())
	}
	reportClassLiteralTypeArguments(ctx, argument, qualifier, expanded, source, r)
}

// typeParameterSymbolOf is safeAsTypeParameterSymbol.
func typeParameterSymbolOf(e ExprNode) sema.TypeParamId {
	q, ok := e.Expr.Kind.(*hir.QualifiedAccess)
	if !ok {
		return 0
	}
	switch q.Callee.Kind {
	case hir.RefResolvedNamed:
		if q.Callee.ResolvedSymbol.Kind == hir.SymTypeParameter {
			return q.Callee.ResolvedSymbol.TypeParam
		}
	case hir.RefResolvedError:
		if q.Callee.ResolvedError != nil && q.Callee.ResolvedError.Symbol.Kind == hir.SymTypeParameter {
			return q.Callee.ResolvedError.Symbol.TypeParam
		}
	}
	return 0
}

// isNullableTypeParameter is isNullableTypeParameter(isExpression).
func isNullableTypeParameter(ctx *Context, t sema.TypeId, isExpression bool) bool {
	if t.Kind() != sema.KTypeParameter {
		return false
	}
	return ctx.Types().CanBeNull(t, false) && (!t.Value().Param.Data().IsReified || (isExpression && supports(ctx, FeatureForbidClassLiteralWithPotentiallyNullableReifiedLhs)))
}

// reportClassLiteralTypeArguments is reportTypeArguments.
func reportClassLiteralTypeArguments(ctx *Context, argument ExprNode, q *hir.ResolvedQualifier, expanded sema.TypeId, getClass hir.Source, r *Reporter) {
	forbidden := supports(ctx, FeatureForbidUselessTypeArgumentsIn25)
	if _, ok := argument.Expr.Kind.(*hir.ResolvedReifiedParameterReference); ok {
		if ctx.Tree == nil {
			return
		}
		list, ok := ctx.Tree.FindDescendant(syntax.NodeID(getClass.Src), syntax.TYPE_ARGUMENT_LIST)
		if !ok {
			return
		}
		factory := "TYPE_ARGUMENTS_NOT_ALLOWED_WARNING"
		if forbidden {
			factory = "TYPE_ARGUMENTS_NOT_ALLOWED"
		}
		r.Report(sema.RealSource(sema.Src(list)), factory, "for type parameters")
		return
	}
	if q == nil || q.Symbol == 0 || allTypeArgumentCount(argument, q) == 0 {
		return
	}
	symbol := q.Symbol
	isTypeAlias := symbol.Data().Like.Tag == sema.LikeTypeAlias
	allowedGenericArray := isAllowedGenericArray(expanded)
	isTypeAliasToAllowedArray := isTypeAlias && allowedGenericArray
	toNonGeneric := false
	if isTypeAlias {
		if t, ok := ctx.R.AliasExpansion(symbol); ok {
			toNonGeneric = len(fullyExpanded(ctx, t).TypeArguments()) == 0
		}
	}
	deprecation := toNonGeneric || isTypeAliasToAllowedArray
	if !reportWrongNumberOfTypeArguments(ctx, argument, q, deprecation && !forbidden, r) && (!allowedGenericArray || isTypeAliasToAllowedArray) {
		factory := "CLASS_LITERAL_LHS_NOT_A_CLASS"
		if deprecation && !forbidden {
			factory = "CLASS_LITERAL_LHS_NOT_A_CLASS_WARNING"
		}
		r.Report(getClass, factory)
	}
}

// reportWrongNumberOfTypeArguments is reportWrongNumberOfTypeArguments.
func reportWrongNumberOfTypeArguments(ctx *Context, node ExprNode, q *hir.ResolvedQualifier, warning bool, r *Reporter) bool {
	if q == nil || q.Symbol == 0 {
		return false
	}
	symbol := q.Symbol
	own := len(symbol.Data().TypeParameters)
	if symbol.Data().Like.Tag != sema.LikeTypeAlias {
		own = ctx.R.OwnTypeParameterCount(symbol)
	}
	if own != len(q.TypeArgumentRefs) {
		factory := "WRONG_NUMBER_OF_TYPE_ARGUMENTS"
		if warning {
			factory = "WRONG_NUMBER_OF_TYPE_ARGUMENTS_IN_GET_CLASS_WARNING"
		}
		r.ReportStrategy(node.Expr.Source, factory, resolver.StrategyTypeArgumentListOrWithoutReceiver, strconv.Itoa(own), resolver.RenderClassSymbol(ctx.R, ctx.Session, symbol))
		return true
	}
	if !ctx.R.IsInner(symbol) || q.ExplicitParent == 0 {
		return false
	}
	parent := node.at(q.ExplicitParent)
	var pq *hir.ResolvedQualifier
	if x, ok := parent.Expr.Kind.(*hir.ResolvedQualifierExpr); ok {
		pq = x.Q
	}
	return reportWrongNumberOfTypeArguments(ctx, parent, pq, warning, r)
}

func allTypeArgumentCount(node ExprNode, q *hir.ResolvedQualifier) int {
	n := len(q.TypeArgumentRefs)
	if q.ExplicitParent != 0 {
		parent := node.at(q.ExplicitParent)
		if pq, ok := parent.Expr.Kind.(*hir.ResolvedQualifierExpr); ok {
			n += allTypeArgumentCount(parent, pq.Q)
		}
	}
	return n
}

// isAllowedGenericArray is isAllowedGenericArrayTypeInClassLiteral.
func isAllowedGenericArray(t sema.TypeId) bool {
	if t.Kind() != sema.KClass || t.Value().Class != arrayClassId {
		return false
	}
	for _, a := range t.TypeArguments() {
		if a.Kind == sema.ProjStar || !isAllowedTypeArgument(a.Type) {
			return false
		}
	}
	return true
}

// isAllowedTypeArgument is isAllowedTypeArgumentInClassLiteral.
func isAllowedTypeArgument(t sema.TypeId) bool {
	switch t.Kind() {
	case sema.KClass:
		if len(t.TypeArguments()) == 0 {
			return true
		}
	case sema.KError:
		return true
	case sema.KTypeParameter:
		return t.Value().Param.Data().IsReified
	}
	return isAllowedGenericArray(t)
}
