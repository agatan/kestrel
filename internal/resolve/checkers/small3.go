package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/{confusing_when_branch,lateinit_intrinsic,
// prefix_and_suffix,optional_expectation} and types/redundant_nullable (kotlinc 2.4.21
// checkers of the same names).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

// confusingWhenBranchChecker is FirConfusingWhenBranchSyntaxChecker.
func confusingWhenBranchChecker(ctx *Context, e *ExprNode, r *Reporter) {
	w, ok := e.Expr.Kind.(*hir.When)
	if !ok || w.SubjectVariable == 0 || ctx.Tree == nil {
		return
	}
	p, ok := e.Arena.Decl(w.SubjectVariable).Kind.(*hir.PropertyDecl)
	if !ok {
		return
	}
	subjectType := e.Arena.TypeRef(p.ReturnType).Ty
	if subjectType == 0 {
		return
	}
	st := fullyExpanded(ctx, subjectType).LowerBoundIfFlexible()
	booleanSubject := st.Kind() == sema.KClass && st.ClassId() == sema.StandardClassIDs().Boolean
	if e.Expr.Source.Src.IsNone() {
		return
	}
	tree := ctx.Tree
	when := syntax.NodeID(e.Expr.Source.Src)
	if tree.Kind(when) != syntax.WHEN {
		return
	}
	for entry, ok := tree.FirstChild(when); ok; entry, ok = tree.NextSibling(entry) {
		if tree.Kind(entry) != syntax.WHEN_ENTRY {
			continue
		}
		for cond, ok := tree.FirstChild(entry); ok; cond, ok = tree.NextSibling(cond) {
			var expression syntax.NodeID
			found := false
			for c, ok := tree.FirstChild(cond); ok && !found; c, ok = tree.NextSibling(c) {
				switch tree.Kind(cond) {
				case syntax.WHEN_CONDITION_EXPRESSION:
					found = ast.IsExpressionKind(tree.Kind(c))
				case syntax.WHEN_CONDITION_IN_RANGE:
					found = tree.Kind(c) != syntax.OPERATION_REFERENCE && ast.IsExpressionKind(tree.Kind(c))
				}
				if found {
					expression = c
				}
			}
			if !found {
				continue
			}
			var factory string
			switch tree.Kind(expression) {
			case syntax.IS_EXPRESSION:
				factory = "CONFUSING_BRANCH_CONDITION_ERROR"
			case syntax.BINARY_EXPRESSION:
				op, ok := ast.KtBinaryExpression(expression).OperationToken(tree)
				if !ok {
					continue
				}
				switch {
				case op == syntax.ANDAND && !booleanSubject:
					factory = "WRONG_CONDITION_SUGGEST_GUARD"
				case op == syntax.IN_KEYWORD || op == syntax.NOT_IN || op == syntax.LT || op == syntax.LTEQ || op == syntax.GT || op == syntax.GTEQ ||
					op == syntax.EQEQ || op == syntax.EXCLEQ || op == syntax.EQEQEQ || op == syntax.EXCLEQEQEQ || op == syntax.ANDAND || op == syntax.OROR:
					factory = "CONFUSING_BRANCH_CONDITION_ERROR"
				default:
					continue
				}
			default:
				continue
			}
			r.Report(sema.RealSource(sema.Src(expression)), factory)
		}
	}
}

// lateinitIntrinsicApplicabilityChecker is FirLateinitIntrinsicApplicabilityChecker.
func lateinitIntrinsicApplicabilityChecker(ctx *Context, e *ExprNode, r *Reporter) {
	q, ok := e.Expr.Kind.(*hir.QualifiedAccess)
	if !ok || q.Callee.Kind != hir.RefResolvedNamed || q.Callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	property := q.Callee.ResolvedSymbol.Callable
	source := q.Callee.Source
	if property.Name().String() != "isInitialized" || property.Kind() != sema.CallableProperty {
		return
	}
	original := memberscope.OriginalOrSelf(property)
	if original.Data().Id.Class != 0 || original.Data().Id.Package.String() != "kotlin" {
		return
	}
	var ref *hir.CallableReference
	if q.Resolved != nil && q.Resolved.ExtensionReceiver != 0 {
		ref, _ = e.Arena.Expr(q.Resolved.ExtensionReceiver).Kind.(*hir.CallableReference)
	}
	if ref == nil {
		r.Report(source, "LATEINIT_INTRINSIC_CALL_ON_NON_LITERAL")
		return
	}
	if ref.Callee.Kind != hir.RefResolvedNamed || ref.Callee.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	variable := ref.Callee.ResolvedSymbol.Callable
	if variable.Kind() == sema.CallableFunction || variable.Kind() == sema.CallableConstructor {
		return
	}
	if !memberscope.Status(variable).Has(sema.StatusLateinit) {
		r.Report(source, "LATEINIT_INTRINSIC_CALL_ON_NON_LATEINIT")
		return
	}
	accessible := false
	if class := memberscope.OriginalOrSelf(variable).Data().DispatchClass; class != 0 {
		for _, c := range ctx.ContainingDeclarations {
			accessible = accessible || (c.Symbol.Kind == resolver.DeclClass && c.Symbol.Class.ClassId() == class)
		}
	} else {
		o := variable.Data().Origin
		accessible = (o.Kind == sema.OriginSource || o.Kind == sema.OriginLocal) && o.File == ctx.File.Id
	}
	if !accessible {
		r.Report(source, "LATEINIT_INTRINSIC_CALL_ON_NON_ACCESSIBLE_PROPERTY", resolver.RenderCallableSymbol(ctx.R, ctx.Session, variable))
		return
	}
	if n := len(ctx.ContainingDeclarations); n > 0 {
		c := ctx.ContainingDeclarations[n-1]
		if _, ok := c.Decl.Kind.(*hir.FunctionDecl); ok && c.Symbol.Kind == resolver.DeclCallable && memberscope.Status(c.Symbol.Callable).Has(sema.StatusInline) {
			r.Report(source, "LATEINIT_INTRINSIC_CALL_IN_INLINE_FUNCTION")
		}
	}
}

// prefixAndSuffixChecker is FirPrefixAndSuffixSyntaxChecker.
func prefixAndSuffixChecker(ctx *Context, e *ExprNode, r *Reporter) {
	source := e.Expr.Source
	if !source.IsReal() || source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	tree := ctx.Tree
	node := syntax.NodeID(source.Src)
	switch tree.Kind(node) {
	case syntax.STRING_TEMPLATE, syntax.CHARACTER_CONSTANT, syntax.FLOAT_CONSTANT, syntax.INTEGER_CONSTANT:
	default:
		return
	}
	for _, next := range []bool{false, true} {
		leaf, ok := adjacentLeaf(tree, node, next)
		if !ok {
			continue
		}
		k := tree.Kind(leaf)
		if k == syntax.IDENTIFIER || k == syntax.INTEGER_LITERAL || k == syntax.FLOAT_LITERAL || k == syntax.NOT_IN || k == syntax.NOT_IS || k.IsKeyword() {
			r.Report(sema.RealSource(sema.Src(leaf)), "UNSUPPORTED", "Literals must be surrounded by whitespace.")
		}
	}
}

func adjacentLeaf(tree *syntax.Tree, node syntax.NodeID, next bool) (syntax.NodeID, bool) {
	parent, ok := tree.ParentOK(node)
	if !ok {
		return 0, false
	}
	var sibling syntax.NodeID
	if next {
		sibling, ok = tree.NextSibling(node)
	} else {
		sibling, ok = tree.PrevSibling(node)
	}
	if !ok {
		if tree.Kind(parent) == syntax.BINARY_EXPRESSION {
			return adjacentLeaf(tree, parent, next)
		}
		return 0, false
	}
	leaf := sibling
	for {
		var child syntax.NodeID
		if next {
			child, ok = tree.FirstChild(leaf)
		} else {
			child, ok = tree.LastChild(leaf)
		}
		if !ok {
			return leaf, true
		}
		leaf = child
	}
}

func isOptionalAnnotationClass(ctx *Context, class sema.ClassSymbol) bool {
	optionalExpectation := sema.ParseClassId("kotlin/OptionalExpectation")
	if k, ok := ctx.R.ClassKind(class); !ok || k != sema.KindAnnotationClass || !ctx.R.ClassStatus(class).Has(sema.StatusExpect) {
		return false
	}
	as, _ := class.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == optionalExpectation {
			return true
		}
	}
	return false
}

// optionalExpectationExpressionChecker is FirOptionalExpectationExpressionChecker.
func optionalExpectationExpressionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok {
		return
	}
	constructor := resolvedCallee(k)
	if constructor == 0 || constructor.Kind() != sema.CallableConstructor {
		return
	}
	t, ok := constructor.Data().ReturnType.Get()
	if !ok {
		return
	}
	class, ok := classSymbol(ctx, t)
	if !ok || !isOptionalAnnotationClass(ctx, class) {
		return
	}
	r.Report(e.Expr.Source, "OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE")
	r.Report(e.Expr.Source, "OPTIONAL_DECLARATION_OUTSIDE_OF_ANNOTATION_ENTRY")
}

// optionalExpectationTypeChecker is FirOptionalExpectationTypeChecker.
func optionalExpectationTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if t.Ty == 0 {
		return
	}
	class, ok := classSymbol(ctx, t.Ty)
	if !ok || !isOptionalAnnotationClass(ctx, class) {
		return
	}
	r.Report(t.TypeRef.Source, "OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE")
	isAnnotationTypeRef := false
	if n := len(ctx.callsOrAssignments); n > 0 {
		c := ctx.callsOrAssignments[n-1]
		if c.Body == t.Arena.Body {
			if call, ok := t.Arena.Expr(c.Expr).Kind.(*hir.AnnotationCall); ok && call.TypeRef == t.Id {
				isAnnotationTypeRef = true
			}
		}
	}
	if !isAnnotationTypeRef {
		r.Report(t.TypeRef.Source, "OPTIONAL_DECLARATION_OUTSIDE_OF_ANNOTATION_ENTRY")
	}
}

// redundantNullableChecker is RedundantNullableChecker.
func redundantNullableChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if t.Ty == 0 {
		return
	}
	abbreviated := t.Ty
	if a := t.Ty.Attrs(); a != nil && a.Abbreviation != 0 {
		abbreviated = a.Abbreviation
	}
	if !abbreviated.IsMarkedNullable() || !t.TypeRef.Source.IsReal() {
		return
	}
	var symbol sema.ClassSymbol
	if abbreviated.Kind() == sema.KClass {
		symbol, _ = ctx.classLike(abbreviated.ClassId())
	}
	if symbol != 0 && symbol.Data().Like.Tag == sema.LikeTypeAlias {
		alias := symbol
		for {
			expanded, ok := ctx.R.AliasExpansion(alias)
			if !ok {
				return
			}
			if expanded.IsMarkedNullable() {
				r.Report(t.TypeRef.Source, "REDUNDANT_NULLABLE")
				return
			}
			if expanded.Kind() != sema.KClass {
				return
			}
			next, ok := ctx.classLike(expanded.ClassId())
			if !ok || next.Data().Like.Tag != sema.LikeTypeAlias {
				return
			}
			alias = next
		}
	}
	if isRedundantNullable(ctx, t) {
		r.Report(t.TypeRef.Source, "REDUNDANT_NULLABLE")
	}
}

func isRedundantNullable(ctx *Context, t *TypeRefNode) bool {
	src := t.TypeRef.Source.Src
	if src.IsNone() || ctx.Tree == nil {
		return false
	}
	tree := ctx.Tree
	node := syntax.NodeID(src)
	if tree.Kind(node) != syntax.TYPE_REFERENCE {
		return false
	}
	element, ok := firstChildNode(tree, node, func(k syntax.Kind) bool { return k != syntax.MODIFIER_LIST })
	if !ok || tree.Kind(element) != syntax.NULLABLE_TYPE {
		return false
	}
	inner, ok := firstChildNode(tree, element, func(k syntax.Kind) bool { return k != syntax.QUEST && k != syntax.MODIFIER_LIST })
	return ok && tree.Kind(inner) == syntax.NULLABLE_TYPE
}

// firstChildNode is the first non-trivia child of n matching pred.
func firstChildNode(tree *syntax.Tree, n syntax.NodeID, pred func(syntax.Kind) bool) (syntax.NodeID, bool) {
	for c, ok := tree.FirstChild(n); ok; c, ok = tree.NextSibling(c) {
		if k := tree.Kind(c); !k.IsTrivia() && pred(k) {
			return c, true
		}
	}
	return 0, false
}
