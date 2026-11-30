package calls

// Helpers of call resolution that body resolution uses too (crate-visible in the Rust port).

import (
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

func IsInnerClass(c sema.ClassSymbol) bool                      { return isInnerClass(c) }
func IsLocalSymbol(s sema.CallableSymbol) bool                  { return isLocalSymbol(s) }
func SignatureOfCallable(s sema.CallableSymbol) *sema.Signature { return signatureOf(s) }

func FunctionReceiverType(x ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	return functionReceiverType(x, t)
}
func FunctionReturnType(x ts.Context, t sema.TypeId) sema.TypeId { return functionReturnType(x, t) }
func ContextParameterNumber(t sema.TypeId) int                   { return contextParameterNumber(t) }
func ValueParameterTypesIncludingReceiver(x ts.Context, t sema.TypeId) []sema.TypeId {
	return valueParameterTypesIncludingReceiver(x, t)
}
func RemoveParameterNameAnnotation(t sema.TypeId) sema.TypeId {
	return removeParameterNameAnnotation(t)
}
func IsWrappedIntegerOperator(s sema.CallableSymbol) bool { return isWrappedIntegerOperator(s) }
func IsWrappedIntegerOperatorForUnsignedType(s sema.CallableSymbol) bool {
	return isWrappedIntegerOperatorForUnsignedType(s)
}

func IsUsedAsExpressionReceiverIn(h Host, qualifier ExprRef, c *Candidate) bool {
	return isUsedAsExpressionReceiverIn(h, qualifier, c)
}
func QualifierReceiver(h Host, r *ExplicitReceiver) (ExprRef, *ResolvedQualifier, bool) {
	return qualifierReceiver(h, r)
}
func IsSetterVisible(h Host, property sema.CallableSymbol, c *Candidate) bool {
	return isSetterVisible(h, property, c)
}
func ExplicitBackingField(h Host, s sema.CallableSymbol) sema.CallableSymbol {
	return explicitBackingField(h, s)
}
func IsTypeMismatchDueToNullability(h Host, actual, expected sema.TypeId) bool {
	return isTypeMismatchDueToNullability(h, actual, expected)
}

func CreateRawAtom(h Host, a *CallArgument) *Atom { return createRawAtom(h, a) }

// TypeAliasOfConstructor is the type alias a constructor copy of TypeAliasConstructorsSubstitutingScope
// belongs to (0: none).
func TypeAliasOfConstructor(s sema.CallableSymbol) sema.ClassSymbol { return typeAliasOfConstructor(s) }

func IsJavaOrEnhancement(s sema.CallableSymbol) bool { return isJavaOrEnhancement(s) }
func TypeParametersOf(s sema.CallableSymbol, classOf func(sema.ClassId) (sema.ClassSymbol, bool)) []sema.TypeParamId {
	return typeParametersOf(s, classOf)
}
func IsStatic(s sema.CallableSymbol) bool { return isStatic(s) }
func IsInnerConstructor(s sema.CallableSymbol, classOf func(sema.ClassId) (sema.ClassSymbol, bool)) bool {
	return isInnerConstructor(s, classOf)
}
