package calls

// Function type helpers: the parts of FunctionalTypeUtils.kt (createFunctionType, receiverType,
// returnType, valueParameterTypesIncludingReceiver, contextParameterTypes, ...) used by call
// resolution, via crates/kestrel_resolve/src/calls/stages/function_types.rs.

import (
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func functionArgType(p sema.Projection) sema.TypeId {
	if t, ok := p.TypeOrNone(); ok {
		return t
	}
	return ts.Standard().NullableAny
}

// appendArgTypes appends the type arguments of t (star projections as Any?).
func appendArgTypes(dst []sema.TypeId, t sema.TypeId) []sema.TypeId {
	for _, p := range t.LowerBoundIfFlexible().TypeArguments() {
		dst = append(dst, functionArgType(p))
	}
	return dst
}

// contextParameterNumber is contextParameterNumberForFunctionType.
func contextParameterNumber(t sema.TypeId) int {
	return int(ts.Attributes(t.LowerBoundIfFlexible()).ContextFunctionTypeParams)
}

// functionReceiverType is receiverType(session): the receiver of an extension function type.
func functionReceiverType(x ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	t = x.FullyExpandedType(t)
	if !x.IsSomeFunctionType(t) || !x.IsExtensionFunctionType(t) {
		return 0, false
	}
	args := t.LowerBoundIfFlexible().TypeArguments()
	if n := contextParameterNumber(t); n < len(args) {
		return functionArgType(args[n]), true
	}
	return 0, false
}

// functionReturnType is returnType(session): the last type argument.
func functionReturnType(x ts.Context, t sema.TypeId) sema.TypeId {
	args := x.FullyExpandedType(t).LowerBoundIfFlexible().TypeArguments()
	if len(args) == 0 {
		panic("calls: function type has no return type argument")
	}
	return functionArgType(args[len(args)-1])
}

// valueParameterTypesIncludingReceiver is valueParameterTypesIncludingReceiver(session): all
// type arguments but the return type (context parameters and receiver included).
func valueParameterTypesIncludingReceiver(x ts.Context, t sema.TypeId) []sema.TypeId {
	args := x.FullyExpandedType(t).LowerBoundIfFlexible().TypeArguments()
	if len(args) == 0 {
		return nil
	}
	out := make([]sema.TypeId, len(args)-1)
	for i := range out {
		out[i] = functionArgType(args[i])
	}
	return out
}

// valueParameterTypesWithoutReceivers is valueParameterTypesWithoutReceivers(session).
func valueParameterTypesWithoutReceivers(x ts.Context, t sema.TypeId) []sema.TypeId {
	t = x.FullyExpandedType(t)
	v := valueParameterTypesIncludingReceiver(x, t)
	drop := contextParameterNumber(t)
	if x.IsExtensionFunctionType(t) {
		drop++
	}
	return v[min(drop, len(v)):]
}

// contextParameterTypes is contextParameterTypes(session).
func contextParameterTypes(x ts.Context, t sema.TypeId) []sema.TypeId {
	t = x.FullyExpandedType(t)
	if !x.IsSomeFunctionType(t) {
		return nil
	}
	args := t.LowerBoundIfFlexible().TypeArguments()
	n := min(contextParameterNumber(t), len(args))
	out := make([]sema.TypeId, n)
	for i := range out {
		out[i] = functionArgType(args[i])
	}
	return out
}

// createFunctionType is createFunctionType(kind, parameters, receiverType, rawReturnType,
// contextParameters, isNullable); receiver 0 for none.
func createFunctionType(kind sema.FunctionTypeKind, parameters []sema.TypeId, receiver, returnType sema.TypeId, contextParameters []sema.TypeId, nullable bool) sema.TypeId {
	n := len(contextParameters) + len(parameters) + 1
	if receiver != 0 {
		n++
	}
	args := make([]sema.Projection, 0, n)
	for _, t := range contextParameters {
		args = append(args, sema.InvariantOf(t))
	}
	if receiver != 0 {
		args = append(args, sema.InvariantOf(receiver))
	}
	for _, t := range parameters {
		args = append(args, sema.InvariantOf(t))
	}
	args = append(args, sema.InvariantOf(returnType))
	var a sema.Attrs
	a.ContextFunctionTypeParams = uint8(len(contextParameters))
	if receiver != 0 {
		a.Flags |= sema.AttrExtensionFunctionType
	}
	return sema.ClassTypeWithAttrs(kind.NumberedClassId(len(args)-1), args, nullable, &a)
}

// removeParameterNameAnnotation is removeParameterNameAnnotation().
func removeParameterNameAnnotation(t sema.TypeId) sema.TypeId {
	a := t.Attrs()
	if a.ParameterName == 0 && a.Flags&sema.AttrParameterName == 0 {
		return t
	}
	b := *a
	b.ParameterName = 0
	b.Flags &^= sema.AttrParameterName
	return t.WithAttrs(&b)
}

// customFunctionTypeToSimpleFunctionType is customFunctionTypeToSimpleFunctionType(session):
// SuspendFunctionN<...> → FunctionN<...>.
func customFunctionTypeToSimpleFunctionType(x ts.Context, t sema.TypeId) sema.TypeId {
	t = x.FullyExpandedType(t).LowerBoundIfFlexible()
	kind, ok := x.FunctionTypeKind(t)
	if !ok || t.Kind() != sema.KClass {
		return t
	}
	simple := kind.NonReflectKind()
	if simple == sema.SuspendFunctionKind {
		simple = sema.FunctionKind
	}
	args := t.TypeArguments()
	return sema.ClassTypeWithAttrs(simple.NumberedClassId(len(args)-1), args, t.IsMarkedNullable(), t.Attrs())
}
