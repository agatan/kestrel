package typesystem

// Port of crates/ktrs_sema/src/typesystem/inference_context.rs (the inference-only members of
// ConeInferenceContext.kt and ConeTypeContext.kt, TypeSystemContext.kt's extractTypeOf and
// anySuperTypeConstructor, and TypeUtils.kt's eraseToUpperBoundsAssociated for
// FOR_EMPTY_INTERSECTION_CHECK, of the Kotlin project, Apache License 2.0).

import (
	"strconv"

	. "github.com/agatan/ktrs/go/internal/sema"
)

// UnwrapStubTypeVariableConstructor is TypeConstructorMarker.unwrapStubTypeVariableConstructor().
func (c Context) UnwrapStubTypeVariableConstructor(tc TypeConstructor) TypeConstructor {
	if tc.Kind == TCStub && !tc.ForSubtyping {
		return TypeConstructor{Kind: TCTypeVariable, Var: tc.Var}
	}
	return tc
}

// TypeVariableDefaultType is TypeVariableMarker.defaultType().
func (c Context) TypeVariableDefaultType(v TypeVarId) TypeId { return TypeVariableType(v, false) }

func (c Context) CreateStubTypeForTypeVariablesInSubtyping(v TypeVarId) TypeId {
	return StubType(v, false, true)
}

// GetOriginalTypeVariable is StubTypeMarker.getOriginalTypeVariable().
func (c Context) GetOriginalTypeVariable(stub TypeId) TypeVarId {
	d := stub.Data()
	if d.Kind != KStub {
		panic("not a stub type: " + RenderType(stub))
	}
	return d.Var
}

// IsStubTypeForVariableInSubtypingOrCaptured is RigidTypeMarker.isStubTypeForVariableInSubtypingOrCaptured().
func (c Context) IsStubTypeForVariableInSubtypingOrCaptured(t TypeId) bool {
	d := t.Data()
	switch d.Kind {
	case KStub:
		return d.ForSubtyping
	case KCaptured:
		p := d.Constructor.Data().Projection
		if p.Kind == ProjStar {
			return false
		}
		r, ok := c.AsRigidType(p.Type)
		return ok && c.IsStubTypeForVariableInSubtypingOrCaptured(r)
	}
	return false
}

// AnySuperTypeConstructor is KotlinTypeMarker.anySuperTypeConstructor(predicate).
func (c Context) AnySuperTypeConstructor(t TypeId, predicate func(TypeId) bool) bool {
	s := c.NewTypeCheckerState(false, true)
	return s.AnySupertype(c.LowerBoundIfFlexible(t), predicate, func(TypeId) SupertypesPolicy { return SupertypesPolicy{Kind: PolicyLowerIfFlexible} })
}

// ContextParameterCount is KotlinTypeMarker.contextParameterCount().
func (c Context) ContextParameterCount(t TypeId) int {
	simple := UnwrapToSimpleTypeUsingLowerBound(t)
	if !c.IsSomeFunctionType(simple) {
		return 0
	}
	expanded := c.FullyExpandedType(simple)
	return min(int(Attributes(expanded).ContextFunctionTypeParams), len(expanded.TypeArguments()))
}

// GetFunctionTypeFromSupertypes is KotlinTypeMarker.getFunctionTypeFromSupertypes().
func (c Context) GetFunctionTypeFromSupertypes(t TypeId) TypeId {
	if !c.IsBuiltinFunctionTypeOrSubtype(t) {
		panic("Not a function type or subtype: " + RenderType(t))
	}
	rigid := c.LowerBoundIfFlexible(c.FullyExpandedType(t))
	if c.IsSomeFunctionType(rigid) {
		return t
	}
	firstOf := func(ts []TypeId) (TypeId, bool) {
		for _, s := range ts {
			if c.IsBuiltinFunctionTypeOrSubtype(s) {
				return c.GetFunctionTypeFromSupertypes(s), true
			}
		}
		return 0, false
	}
	var result TypeId
	found := false
	d := rigid.Data()
	switch d.Kind {
	case KCaptured:
		result, found = firstOf(d.Constructor.Supertypes())
	case KTypeParameter:
		result, found = firstOf(c.GetUpperBounds(d.Param))
	case KIntersection:
		result, found = firstOf(d.Types())
	default:
		c.AnySuperTypeConstructor(rigid, func(x TypeId) bool {
			supers, ok := c.FastCorrespondingSupertypes(rigid, c.TypeConstructorRigid(x))
			if !ok {
				return false
			}
			for _, st := range supers {
				if c.IsSomeFunctionType(st) {
					result, found = st, true
					return true
				}
			}
			return false
		})
	}
	if !found {
		panic("Failed to find functional supertype for " + RenderType(rigid))
	}
	return result
}

// ExtractArgumentsForFunctionTypeOrSubtype is
// KotlinTypeMarker.extractArgumentsForFunctionTypeOrSubtype() (without the return type).
func (c Context) ExtractArgumentsForFunctionTypeOrSubtype(t TypeId) []TypeId {
	ft := c.GetFunctionTypeFromSupertypes(t)
	n := c.ArgumentsCount(ft)
	if n == 0 {
		return nil
	}
	out := make([]TypeId, n-1)
	for i := range n - 1 {
		a := c.GetArgument(ft, i)
		out[i] = standardTypes.NullableAny
		if a.Kind != ProjStar {
			out[i] = a.Type
		}
	}
	return out
}

// FunctionTypeKindOf is KotlinTypeMarker.functionTypeKind().
func (c Context) FunctionTypeKindOf(t TypeId) (FunctionTypeKind, bool) {
	return c.FunctionTypeKind(c.LowerBoundIfFlexible(t))
}

// extractTypeOf is extractTypeOf(to, getIfApplicable) over the type arguments (not the type).
func (c Context) extractTypeOf(t TypeId, add func(TypeConstructor) bool) {
	for i := range c.ArgumentsCount(t) {
		a := c.GetArgument(t, i)
		if a.Kind == ProjStar {
			continue
		}
		if !add(c.TypeConstructor(a.Type)) && c.ArgumentsCount(a.Type) != 0 {
			c.extractTypeOf(a.Type, add)
		}
	}
}

// ExtractTypeVariables is KotlinTypeMarker.extractTypeVariables() (an insertion-ordered set of
// the nested arguments' variables).
func (c Context) ExtractTypeVariables(t TypeId) []TypeVarId {
	var out []TypeVarId
	c.extractTypeOf(t, func(tc TypeConstructor) bool {
		if tc.Kind != TCTypeVariable {
			return false
		}
		for _, v := range out {
			if v == tc.Var {
				return true
			}
		}
		out = append(out, tc.Var)
		return true
	})
	return out
}

// ExtractTypeParameters is KotlinTypeMarker.extractTypeParameters().
func (c Context) ExtractTypeParameters(t TypeId) []TypeParamId {
	var out []TypeParamId
	if p, ok := c.GetTypeParameterClassifier(c.TypeConstructor(t)); ok {
		out = append(out, p)
	}
	c.extractTypeOf(t, func(tc TypeConstructor) bool {
		p, ok := c.GetTypeParameterClassifier(tc)
		if !ok {
			return false
		}
		for _, q := range out {
			if q == p {
				return true
			}
		}
		out = append(out, p)
		return true
	})
	return out
}

// EraseContainingTypeParameters is KotlinTypeMarker.eraseContainingTypeParameters().
func (c Context) EraseContainingTypeParameters(t TypeId) TypeId {
	e := &upperBoundEraser{c: c, cache: map[TypeParamId]TypeId{}, markers: map[uint32]struct{}{}}
	params := c.ExtractTypeParameters(t)
	pairs := make([]ParamSubstitution, len(params))
	for i, p := range params {
		pairs[i] = ParamSubstitution{p, e.eraseToUpperBound(p)}
	}
	s := CreateSubstitutorByMap(pairs, false)
	if c.ArgumentsCount(t) != 0 {
		return c.ReplaceArgumentsDeeply(t, func(a Projection) Projection {
			if a.Kind == ProjStar {
				return a
			}
			if _, ok := c.GetTypeParameterClassifier(c.TypeConstructor(a.Type)); ok {
				return OutOf(s.SubstituteOrSelf(c, a.Type))
			}
			return a
		})
	}
	if c.IsTypeParameterTypeConstructor(c.TypeConstructor(t)) {
		return s.SubstituteOrSelf(c, t)
	}
	return t
}

// upperBoundEraser is FirTypeParameter.eraseToUpperBound(session, cache,
// FOR_EMPTY_INTERSECTION_CHECK) with its cache. A parameter being erased is marked with an
// error type (ConeRecursiveTypeParameterDuringErasureError), remembered by its error id.
type upperBoundEraser struct {
	c       Context
	cache   map[TypeParamId]TypeId
	markers map[uint32]struct{}
}

func (e *upperBoundEraser) eraseToUpperBound(p TypeParamId) TypeId {
	if t, ok := e.cache[p]; ok {
		return t
	}
	// Marked against loops.
	marker := ErrorType(ErrorKind{Tag: ErrOther, Text: "Recursive type parameter during erasure: " + p.Name().String()})
	e.markers[marker.Data().ErrorID] = struct{}{}
	e.cache[p] = marker
	bounds := e.c.GetUpperBounds(p)
	erased := make([]TypeId, len(bounds))
	for i, b := range bounds {
		erased[i] = e.eraseAsUpperBound(b)
	}
	r := e.c.IntersectTypes(erased)
	e.cache[p] = r
	return r
}

func (e *upperBoundEraser) isRecursionMarker(t TypeId) bool {
	d := t.Data()
	if d.Kind != KError {
		return false
	}
	_, ok := e.markers[d.ErrorID]
	return ok
}

func (e *upperBoundEraser) eraseAsUpperBound(t TypeId) TypeId {
	c := e.c
	d := t.Data()
	switch d.Kind {
	case KClass, KError:
		return e.eraseArgumentsDeeply(t)
	case KFlexible:
		return c.ConeFlexibleOrSimpleType(e.eraseAsUpperBound(d.Lower), e.eraseAsUpperBound(d.Upper), false)
	case KTypeParameter:
		erased := e.eraseToUpperBound(d.Param)
		if d.Nullable {
			return c.WithNullability(erased, true)
		}
		return erased
	case KDefinitelyNotNull:
		return c.MakeConeTypeDefinitelyNotNullOrNotNull(e.eraseAsUpperBound(d.Lower), false, false)
	}
	panic("unexpected Java type parameter upper bound kind: " + RenderType(t) + " (" + strconv.Itoa(int(d.Kind)) + ")")
}

func (e *upperBoundEraser) eraseArgumentsDeeply(t TypeId) TypeId {
	c := e.c
	return c.ReplaceArgumentsDeeply(t, func(a Projection) Projection {
		if a.Kind == ProjStar {
			return a
		}
		p, ok := c.GetTypeParameterClassifier(c.TypeConstructor(a.Type))
		if !ok {
			return a
		}
		erased := e.eraseToUpperBound(p)
		if e.isRecursionMarker(erased) {
			return StarProjection
		}
		return OutOf(erased)
	})
}
