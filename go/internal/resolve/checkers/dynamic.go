package checkers

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
)

// The checkers of `dynamic` types on the JVM (the Rust port has none): the type resolver reports
// UNSUPPORTED on the written `dynamic` type refs; these report what FirDynamicReceiverChecker and
// FirDynamicUnsupportedChecker add.
func init() {
	JVM.Declarations.Callable = append(JVM.Declarations.Callable, dynamicReceiverChecker)
	JVM.Types.TypeRef = append(JVM.Types.TypeRef, dynamicUnsupportedChecker)
	JVM.Expressions.QualifiedAccessExpression = append(JVM.Expressions.QualifiedAccessExpression, dynamicUnsupportedImplicitTypeArgumentChecker)
}

var dynamicExtensionAnnotation = sema.ParseClassId("kotlin/internal/DynamicExtension")

// dynamicReceiverChecker is FirDynamicReceiverChecker: a callable with a dynamic receiver needs
// @DynamicExtension (anonymous functions are not checked).
func dynamicReceiverChecker(_ *Context, d *DeclNode, r *Reporter) {
	var receiver *hir.ReceiverParameter
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		receiver = k.Receiver
	case *hir.PropertyDecl:
		receiver = k.Receiver
	}
	callable, ok := d.Callable()
	if receiver == nil || !ok {
		return
	}
	sig, ok := callable.Data().Signature.Get()
	if !ok || sig == nil || sig.Receiver == 0 || sig.Receiver.Kind() != sema.KDynamic {
		return
	}
	if as, _ := callable.Data().Annotations.Get(); hasAnnotationValue(as, dynamicExtensionAnnotation) {
		return
	}
	r.Report(d.Arena.TypeRef(receiver.TypeRef).Source, "DYNAMIC_RECEIVER_NOT_ALLOWED")
}

func hasAnnotationValue(as []sema.AnnotationValue, id sema.ClassId) bool {
	for _, a := range as {
		if a.ClassId == id {
			return true
		}
	}
	return false
}

// dynamicUnsupportedChecker is FirDynamicUnsupportedChecker on the type refs resolution creates
// (lambda receivers and parameters); the written ones are reported by the type resolver.
func dynamicUnsupportedChecker(_ *Context, t *TypeRefNode, r *Reporter) {
	if t.TypeRef.Source.IsReal() || t.Ty == 0 || t.Ty.Kind() != sema.KDynamic {
		return
	}
	r.Report(t.TypeRef.Source, "UNSUPPORTED", "Dynamic type is only supported in Kotlin JS.")
}

// dynamicUnsupportedImplicitTypeArgumentChecker is FirDynamicUnsupportedChecker on the type refs
// of the type arguments the completion results writer adds to a call (T := dynamic).
func dynamicUnsupportedImplicitTypeArgumentChecker(_ *Context, e *ExprNode, r *Reporter) {
	for _, a := range implicitTypeArguments(e) {
		if a.ty.Kind() == sema.KDynamic {
			r.Report(a.source, "UNSUPPORTED", "Dynamic type is only supported in Kotlin JS.")
		}
	}
}
