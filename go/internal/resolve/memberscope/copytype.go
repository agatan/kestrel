package memberscope

// Port of CallableCopyTypeCalculator.kt, the deferred return types of
// FirClassSubstitutionScope.kt (DeferredReturnTypeOfSubstitution) and
// FirTypeIntersectionScopeContext.kt (DeferredReturnTypeOfIntersection, intersectReturnTypes),
// and ReturnTypeCalculatorForFullBodyResolve.Status via scopes/member/copy_type.rs. A callable
// copy whose base has an implicit (not yet computed) return type is created with an unset return
// type and a DeferredReturnType; the first calculation sets it (and the accessor types of
// properties); concurrent calculations compute the same type and the first publication wins.

import (
	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// DeferredReturnType is DeferredCallableCopyReturnType: DeferredReturnTypeOfSubstitution
// (Substitutor, Base) or, with MostSpecific, DeferredReturnTypeOfIntersection.
type DeferredReturnType struct {
	Substitutor  *Substitutor
	Base         sema.CallableSymbol
	MostSpecific []sema.CallableSymbol
	// JavaEnhancement is the deferred return type of an enhanced Java member whose overridden
	// members had implicit types (FirSignatureEnhancement, ReturnPossiblyDeferred).
	JavaEnhancement firjava.DeferredEnhancedReturnType
}

func (d *DeferredReturnType) compute(env Env, calc CallableCopyTypeCalculator) (sema.TypeId, bool) {
	if d.JavaEnhancement != nil {
		// calc.computeReturnType(member) of each overridden member (an error type when it cannot
		// be computed: then it is not consulted).
		return d.JavaEnhancement(func(o sema.CallableSymbol) (sema.TypeId, bool) { return calc.ComputeReturnType(env, o) }), true
	}
	if d.MostSpecific != nil {
		return IntersectReturnTypes(env, d.MostSpecific, func(s sema.CallableSymbol) (sema.TypeId, bool) { return calc.ComputeReturnType(env, s) })
	}
	t, ok := calc.ComputeReturnType(env, d.Base)
	if !ok {
		return 0, false
	}
	return d.Substitutor.SubstituteOrSelf(typeContext(env), t), true
}

// IntersectReturnTypes is intersectReturnTypes(overrides, session, getReturnType): remaps type
// parameters to the first declaration's and intersects.
func IntersectReturnTypes(env Env, overrides []sema.CallableSymbol, getReturnType func(sema.CallableSymbol) (sema.TypeId, bool)) (sema.TypeId, bool) {
	if len(overrides) == 0 {
		return 0, false
	}
	key := overrides[0]
	ctx := typeContext(env)
	var substituted []sema.TypeId
	for _, it := range overrides {
		rt, ok := getReturnType(it)
		if !ok {
			continue
		}
		if it == key {
			substituted = append(substituted, rt)
			continue
		}
		s := buildSubstitutorForOverridesCheck(it, key)
		if s == nil {
			continue
		}
		substituted = append(substituted, s.SubstituteOrSelf(ctx, rt))
	}
	if len(substituted) == 0 {
		return 0, false
	}
	return ts.IntersectTypes(ctx, substituted, 0), true
}

// HasDeferredReturnType: s has a deferred return type calculation (deferredCallableCopyReturnType).
func HasDeferredReturnType(s sema.CallableSymbol) bool {
	e := CopyExtrasOf(s)
	return e != nil && e.DeferredReturnType != nil
}

// CallableCopyTypeCalculator is CallableCopyTypeCalculator.
type CallableCopyTypeCalculator uint8

const (
	// CalculatorDoNothing returns the return type as is (none while implicit).
	CalculatorDoNothing CallableCopyTypeCalculator = iota
	// CalculateDeferredForceLazyResolution runs deferred computations and forces implicit type
	// resolution of overridden declarations.
	CalculateDeferredForceLazyResolution
	// CalculateDeferredWhenPossible runs deferred computations but never forces implicit type
	// resolution (safe during STATUS).
	CalculateDeferredWhenPossible
)

// ComputeReturnType is computeReturnTypeOrNull(declaration).
func (c CallableCopyTypeCalculator) ComputeReturnType(env Env, s sema.CallableSymbol) (sema.TypeId, bool) {
	d := s.Data()
	if t, ok := d.ReturnType.Get(); ok {
		return t, true
	}
	if c == CalculatorDoNothing {
		return 0, false
	}
	e := CopyExtrasOf(s)
	if e == nil || e.DeferredReturnType == nil {
		if c == CalculateDeferredForceLazyResolution {
			return env.ResolveImplicitReturnType(s)
		}
		return 0, false
	}
	rt, ok := e.DeferredReturnType.compute(env, c)
	if !ok {
		return 0, false
	}
	return publishReturnType(s, rt), true
}

// publishReturnType sets the computed return type of a copy and of its accessors; it returns the
// published type (another goroutine may have computed the same type first).
func publishReturnType(s sema.CallableSymbol, rt sema.TypeId) sema.TypeId {
	d := s.Data()
	published := d.ReturnType.GetOrInit(func() sema.TypeId { return rt })
	if acc, ok := d.Accessors.Get(); ok {
		if acc.Getter != 0 {
			acc.Getter.Data().ReturnType.GetOrInit(func() sema.TypeId { return published })
		}
		if acc.Setter != 0 {
			initSetterSignature(acc.Setter, published)
		}
	}
	return published
}

// initSetterSignature gives the setter of a property copy its signature (value: T) once the
// property type is known.
func initSetterSignature(setter sema.CallableSymbol, propertyType sema.TypeId) {
	d := setter.Data()
	d.Signature.GetOrInit(func() *sema.Signature {
		name := sema.KnownValue
		if o := d.Original; o != 0 {
			if os, ok := o.Data().Signature.Get(); ok && os != nil && len(os.ValueParameters) > 0 {
				name = os.ValueParameters[0].Name
			}
		}
		return &sema.Signature{ValueParameters: []sema.ValueParam{{Name: name, Type: propertyType}}}
	})
}

// canHaveDeferredReturnTypeCalculation is canHaveDeferredReturnTypeCalculation.
func canHaveDeferredReturnTypeCalculation(s sema.CallableSymbol) bool {
	return IsFromSupertypes(s) || IsDelegated(s)
}

// TryCalculateReturnTypeForStatus is ReturnTypeCalculatorForFullBodyResolve.Status
// .tryCalculateReturnTypeOrNull: the resolved return type, a deferred copy type when computable,
// or an error type for implicit types (never forces implicit type resolution).
func TryCalculateReturnTypeForStatus(env Env, s sema.CallableSymbol) (sema.TypeId, bool) {
	if t, ok := s.Data().ReturnType.Get(); ok {
		return t, true
	}
	if canHaveDeferredReturnTypeCalculation(s) {
		return CalculateDeferredWhenPossible.ComputeReturnType(env, s)
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrRecursionInImplicitTypes}), true
}
