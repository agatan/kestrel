package checkers

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

// Checkers the Rust port does not have (the registry is generated from its registration lists):
// appended to their upstream lists.
func init() {
	JVM.Expressions.FunctionCall = append(JVM.Expressions.FunctionCall, underscoredTypeArgumentSyntaxChecker)
	JVM.Expressions.QualifiedAccessExpression = append(JVM.Expressions.QualifiedAccessExpression, contextParameterInCalledSignatureChecker)
	JVM.Types.TypeRef = append(JVM.Types.TypeRef, typeArgumentsInPackagesTypeRefChecker)
	JVM.Declarations.Property = append(JVM.Declarations.Property, unnamedPropertyChecker)
	JVM.Expressions.QualifiedAccessExpression = append(JVM.Expressions.QualifiedAccessExpression, incompatibleProjectionsOnTypeArgumentChecker)
}

// incompatibleProjectionsOnTypeArgumentChecker is FirIncompatibleProjectionsOnTypeArgumentChecker:
// the modifiers of the type arguments of a qualified access (checkModifiersCompatibility).
func incompatibleProjectionsOnTypeArgumentChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var arguments []hir.TypeProjectionRef
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		arguments = k.TypeArguments
	case *hir.Call:
		arguments = k.TypeArguments
	case *hir.CallableReference:
		arguments = k.TypeArguments
	}
	for _, a := range arguments {
		checkProjectionModifiersCompatibility(ctx, a.Source, r)
	}
}

// underscoredTypeArgumentSyntaxChecker is FirUnderscoredTypeArgumentSyntaxChecker: the annotations
// of a `_` type argument of a call.
func underscoredTypeArgumentSyntaxChecker(ctx *Context, e *ExprNode, r *Reporter) {
	call, ok := e.Expr.Kind.(*hir.Call)
	if !ok || len(call.TypeArguments) == 0 || ctx.Tree == nil {
		return
	}
	tree := ctx.Tree
	for _, p := range call.TypeArguments {
		if p.Source.Src.IsNone() || !p.Source.IsReal() {
			continue
		}
		projection, ok := ast.AsKtTypeProjection(tree, syntax.NodeID(p.Source.Src))
		if !ok {
			continue
		}
		typeReference, ok := projection.TypeReference(tree)
		if !ok || !typeReference.IsPlaceholder(tree) {
			continue
		}
		for entry := range typeReference.AnnotationEntries(tree).All() {
			r.Report(sema.RealSource(sema.Src(entry)), "UNSUPPORTED", "Underscore type arguments cannot be annotated.")
		}
	}
}
