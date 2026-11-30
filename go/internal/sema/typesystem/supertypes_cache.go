package typesystem

// Port of crates/ktrs_sema/src/typesystem/supertypes_cache.rs (FirCorrespondingSupertypesCache.kt
// of the Kotlin project, Apache License 2.0): for each class, the map from every class-like
// supertype constructor to the captured, unsubstituted supertypes of the class's default type.
// Entries are computed without the lock (computation may re-enter the checker); the first
// inserted value wins, so the captured types of an entry are stable.

import (
	"sync"

	. "github.com/agatan/ktrs/go/internal/sema"
)

type supertypesMap map[ClassId][]TypeId

// CorrespondingSupertypesCache is FirCorrespondingSupertypesCache.
type CorrespondingSupertypesCache struct {
	mu    sync.RWMutex
	cache map[ClassId]supertypesMap // nil value: unresolved
}

func NewCorrespondingSupertypesCache() *CorrespondingSupertypesCache {
	return &CorrespondingSupertypesCache{cache: map[ClassId]supertypesMap{}}
}

func (s *CorrespondingSupertypesCache) getValue(c Context, class ClassId) supertypesMap {
	s.mu.RLock()
	v, ok := s.cache[class]
	s.mu.RUnlock()
	if ok {
		return v
	}
	computed := computeSupertypesMap(c, class)
	s.mu.Lock()
	defer s.mu.Unlock()
	if v, ok := s.cache[class]; ok {
		return v
	}
	s.cache[class] = computed
	return computed
}

// GetCorrespondingSupertypes is getCorrespondingSupertypes(type, supertypeConstructor); false
// for null.
func GetCorrespondingSupertypes(c Context, t TypeId, superConstructor TypeConstructor) ([]TypeId, bool) {
	d := t.Data()
	if d.Kind != KClass || superConstructor.Kind != TCClass {
		return nil, false
	}
	if d.Class == superConstructor.Class {
		return []TypeId{captureForSubtyping(c, t)}, true
	}
	m := c.Env.CorrespondingSupertypesCache().getValue(c, d.Class)
	if m == nil {
		return nil, false
	}
	results := m[superConstructor.Class]
	if len(d.Args()) == 0 {
		return append([]TypeId(nil), results...), true
	}
	policy := c.SubstitutionSupertypePolicy(captureForSubtyping(c, t))
	out := make([]TypeId, len(results))
	for i, it := range results {
		out[i] = policy.TransformType(c, it)
	}
	return out, true
}

func captureForSubtyping(c Context, t TypeId) TypeId {
	return c.CaptureFromArgumentsOrSelf(t, CaptureForSubtyping)
}

// computeSupertypesMap is computeSupertypesMap(subtypeLookupTag, state); nil when a
// supertype is unresolved.
func computeSupertypesMap(c Context, subtypeClass ClassId) supertypesMap {
	if _, ok := c.Env.ClassInfo(subtypeClass); !ok {
		return nil
	}
	result := supertypesMap{}
	params := c.Env.ClassTypeParameters(subtypeClass)
	args := make([]Projection, len(params))
	for i, p := range params {
		args[i] = InvariantOf(TypeParameterType(p, false))
	}
	defaultType := ClassType(subtypeClass, args, false)
	state := c.NewTypeCheckerState(false, true)
	unresolved := state.AnySupertype(defaultType, func(it TypeId) bool {
		d := it.Data()
		if d.Kind != KClass {
			return true
		}
		_, ok := c.Env.ClassInfo(d.Class)
		return !ok
	}, func(supertype TypeId) SupertypesPolicy {
		d := supertype.Data()
		if d.Kind != KClass {
			panic("class-like supertype expected, got " + RenderType(supertype))
		}
		captured := captureForSubtyping(c, supertype)
		result[d.Class] = append(result[d.Class], captured)
		if c.ArgumentsCount(captured) == 0 {
			return SupertypesPolicy{Kind: PolicyLowerIfFlexible}
		}
		return c.SubstitutionSupertypePolicy(captured)
	})
	if unresolved {
		return nil
	}
	// Optimization: no mapping from MyClass to MyClass itself.
	delete(result, subtypeClass)
	return result
}
