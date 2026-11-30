package checkers

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// contextParameterInCalledSignatureChecker is FirContextParameterInCalledSignatureChecker: without
// context parameters, a call of a declaration with a context function type in its signature.
func contextParameterInCalledSignatureChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if supports(ctx, FeatureContextParameters) || supports(ctx, FeatureContextReceivers) {
		return
	}
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.Call:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	default:
		return
	}
	if s := resolvedCallableOfRef(callee); s != 0 && hasContextualFunctionTypeInSignature(ctx, s) {
		r.Report(e.Expr.Source, "UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL")
	}
}

func hasContextualFunctionTypeInSignature(ctx *Context, s sema.CallableSymbol) bool {
	hasContext := func(t sema.TypeId) bool {
		return t != 0 && ts.Contains(fullyExpanded(ctx, t), func(x sema.TypeId) bool { return calls.ContextParameterNumber(x) > 0 })
	}
	sig := SignatureOfCallable(s)
	// Context parameters of the declaration itself are reported by the resolution
	// (UnsupportedContextualDeclarationCall).
	if sig != nil && hasContext(sig.Receiver) {
		return true
	}
	if t, ok := s.Data().ReturnType.Get(); ok && hasContext(t) {
		return true
	}
	for _, p := range s.Data().TypeParameters {
		if bounds, ok := p.Data().Bounds.Get(); ok {
			for _, b := range bounds {
				if hasContext(b) {
					return true
				}
			}
		}
	}
	if sig == nil {
		return false
	}
	switch s.Kind() {
	case sema.CallableFunction, sema.CallableConstructor, sema.CallableAnonymousFunction:
	default:
		return false
	}
	for _, p := range sig.ValueParameters {
		if hasContext(p.Type) {
			return true
		}
	}
	return false
}
