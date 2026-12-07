package inference

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func tvConstructor(v sema.TypeVarId) ts.TypeConstructor {
	return ts.TypeConstructor{Kind: ts.TCTypeVariable, Var: v}
}

// asTypeVariable is `as? TypeVariableTypeConstructorMarker`.
func asTypeVariable(c ts.TypeConstructor) (sema.TypeVarId, bool) {
	return c.Var, c.Kind == ts.TCTypeVariable
}

// putSubstitution is Map.plus: a later entry replaces an earlier one with the same key.
func putSubstitution(m []ts.ConstructorSubstitution, k ts.TypeConstructor, t sema.TypeId) []ts.ConstructorSubstitution {
	for i := range m {
		if m[i].Constructor == k {
			m[i].Type = t
			return m
		}
	}
	return append(m, ts.ConstructorSubstitution{Constructor: k, Type: t})
}

// buildCurrentSubstitutor is ConstraintStorage.buildCurrentSubstitutor(context, additionalBindings).
func buildCurrentSubstitutor(s *Storage, additional []VarType) *ts.ConeTypeSubstitutorByTypeConstructor {
	m := make([]ts.ConstructorSubstitution, 0, s.Fixed.Len()+len(additional))
	for i, v := range s.Fixed.Keys() {
		m = append(m, ts.ConstructorSubstitution{Constructor: tvConstructor(v), Type: s.Fixed.Values()[i]})
	}
	for _, b := range additional {
		m = putSubstitution(m, tvConstructor(b.Var), b.Type)
	}
	return ts.NewConeTypeSubstitutorByTypeConstructor(m, false)
}

type VarType struct {
	Var  sema.TypeVarId
	Type sema.TypeId
}

// buildAbstractResultingSubstitutor is ConstraintStorage.buildAbstractResultingSubstitutor
// (nil: createEmptySubstitutor(), no type variables at all).
func buildAbstractResultingSubstitutor(c ts.Context, s *Storage, transformTypeVariablesToErrorTypes bool) *ts.ConeTypeSubstitutorByTypeConstructor {
	if s.AllTypeVariables.Len() == 0 {
		return nil
	}
	m := make([]ts.ConstructorSubstitution, 0, s.Fixed.Len()+s.NotFixed.Len())
	for i, v := range s.Fixed.Keys() {
		m = append(m, ts.ConstructorSubstitution{Constructor: tvConstructor(v), Type: s.Fixed.Values()[i]})
	}
	for _, v := range s.NotFixed.Keys() {
		k := tvConstructor(v)
		t := c.TypeVariableDefaultType(v)
		if transformTypeVariablesToErrorTypes {
			t = c.CreateUninferredType(k)
		}
		m = putSubstitution(m, k, t)
	}
	return ts.NewConeTypeSubstitutorByTypeConstructor(m, false)
}

// buildNotFixedVariablesToNonSubtypableTypesSubstitutor is
// ConstraintStorage.buildNotFixedVariablesToNonSubtypableTypesSubstitutor(context).
func buildNotFixedVariablesToNonSubtypableTypesSubstitutor(c ts.Context, s *Storage) *ts.ConeTypeSubstitutorByTypeConstructor {
	m := make([]ts.ConstructorSubstitution, 0, s.NotFixed.Len())
	for _, v := range s.NotFixed.Keys() {
		m = append(m, ts.ConstructorSubstitution{Constructor: tvConstructor(v), Type: c.CreateStubTypeForTypeVariablesInSubtyping(v)})
	}
	return ts.NewConeTypeSubstitutorByTypeConstructor(m, false)
}

// hasRecursiveTypeParametersWithGivenSelfType is
// TypeConstructorMarker.hasRecursiveTypeParametersWithGivenSelfType().
func hasRecursiveTypeParametersWithGivenSelfType(c ts.Context, tc ts.TypeConstructor) bool {
	for _, p := range c.GetParameters(tc) {
		if c.HasRecursiveBounds(p, &tc) {
			return true
		}
	}
	// isK2
	if tc.Kind == ts.TCCaptured || tc.Kind == ts.TCIntersection {
		for _, s := range c.Supertypes(tc) {
			if hasRecursiveTypeParametersWithGivenSelfType(c, c.TypeConstructor(s)) {
				return true
			}
		}
	}
	return false
}

// isRecursiveTypeParameter is TypeConstructorMarker.isRecursiveTypeParameter().
func isRecursiveTypeParameter(c ts.Context, tc ts.TypeConstructor) bool {
	p, ok := c.GetTypeParameterClassifier(tc)
	return ok && c.HasRecursiveBounds(p, nil)
}

// extractTypeForGivenRecursiveTypeParameter is
// KotlinTypeMarker.extractTypeForGivenRecursiveTypeParameter(typeParameter).
func extractTypeForGivenRecursiveTypeParameter(c ts.Context, t sema.TypeId, p sema.TypeParamId) (sema.TypeId, bool) {
	for _, a := range t.TypeArguments() {
		at, ok := a.TypeOrNone()
		if !ok {
			continue
		}
		if v, ok := asTypeVariable(c.TypeConstructor(at)); ok {
			self := c.TypeConstructor(t)
			if c.TypeVariableTypeParameter(v) == p && p != 0 && c.HasRecursiveBounds(p, &self) {
				return t, true
			}
		}
		if r, ok := extractTypeForGivenRecursiveTypeParameter(c, at, p); ok {
			return r, true
		}
	}
	return 0, false
}

// extractAllContainingTypeVariables is KotlinTypeMarker.extractAllContainingTypeVariables()
// (insertion ordered).
func extractAllContainingTypeVariables(c ts.Context, t sema.TypeId) []sema.TypeVarId {
	var result []sema.TypeVarId
	result = extractTypeVariablesNoCaptureProcessing(c, t, result)
	for _, p := range extractProjectionsForAllCapturedTypes(c, t) {
		result = extractTypeVariablesNoCaptureProcessing(c, p, result)
	}
	return result
}

func extractTypeVariablesNoCaptureProcessing(c ts.Context, t sema.TypeId, result []sema.TypeVarId) []sema.TypeVarId {
	c.Contains(t, func(nested sema.TypeId) bool {
		if v, ok := asTypeVariable(c.UnwrapStubTypeVariableConstructor(c.NonClassTypeConstructor(nested))); ok && !slices.Contains(result, v) {
			result = append(result, v)
		}
		return false
	})
	return result
}

// isProperTypeForFixation is KotlinTypeMarker.isProperTypeForFixation(notFixedTypeVariables,
// isProper): false for top-level not fixed type variables (unless semi-fixation to other type
// variables is allowed).
func isProperTypeForFixation(c ts.Context, t sema.TypeId, allowSemiFixation bool, isNotFixed func(sema.TypeVarId) bool, isProper func(sema.TypeId) bool) bool {
	// T := F or T := F & Any are not allowed, even if F is proper (e.g. of an outer CS);
	// T := MutableList<F> is. Semi-fixing to other type variables is allowed during overload
	// resolution by lambda return type.
	if !allowSemiFixation {
		if v, ok := asTypeVariable(c.NonClassTypeConstructor(t)); ok && isNotFixed(v) {
			return false
		}
	}
	if !isProper(t) {
		return false
	}
	for _, p := range extractProjectionsForAllCapturedTypes(c, t) {
		if !isProper(p) {
			return false
		}
	}
	return true
}

// extractProjectionsForAllCapturedTypes is KotlinTypeMarker.extractProjectionsForAllCapturedTypes()
// (insertion ordered).
func extractProjectionsForAllCapturedTypes(c ts.Context, t sema.TypeId) []sema.TypeId {
	return extractProjectionsInternal(c, t, nil)
}

func extractProjectionsInternal(c ts.Context, t sema.TypeId, result []sema.TypeId) []sema.TypeId {
	if c.IsFlexible(t) {
		result = extractProjectionsInternal(c, c.LowerBound(t), result)
		if !c.IsTriviallyFlexible(t) {
			result = extractProjectionsInternal(c, c.UpperBound(t), result)
		}
		return result
	}
	projectionType := t
	if cc, ok := c.RigidAsCapturedTypeUnwrappingDnn(t); ok {
		at, ok := c.Projection(cc).TypeOrNone()
		if !ok || slices.Contains(result, at) {
			return result
		}
		result = append(result, at)
		projectionType = at
	}
	for i := range c.ArgumentsCount(projectionType) {
		if at, ok := c.GetArgument(projectionType, i).TypeOrNone(); ok {
			result = extractProjectionsInternal(c, at, result)
		}
	}
	return result
}

// containsTypeVariable is KotlinTypeMarker.containsTypeVariable(typeVariable).
func containsTypeVariable(c ts.Context, t sema.TypeId, v sema.TypeVarId) bool {
	target := tvConstructor(v)
	if c.Contains(t, func(x sema.TypeId) bool {
		return c.UnwrapStubTypeVariableConstructor(c.NonClassTypeConstructor(x)) == target
	}) {
		return true
	}
	for _, p := range extractProjectionsForAllCapturedTypes(c, t) {
		if c.Contains(p, func(x sema.TypeId) bool { return c.UnwrapStubTypeVariableConstructor(c.TypeConstructor(x)) == target }) {
			return true
		}
	}
	return false
}

// BuildAbstractResultingSubstitutor is buildAbstractResultingSubstitutor(typeContext,
// transformTypeVariablesToErrorTypes) of a storage (nil: no type variables).
func BuildAbstractResultingSubstitutor(c ts.Context, s *Storage, transformTypeVariablesToErrorTypes bool) *ts.ConeTypeSubstitutorByTypeConstructor {
	return buildAbstractResultingSubstitutor(c, s, transformTypeVariablesToErrorTypes)
}
