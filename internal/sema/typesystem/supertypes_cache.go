package typesystem

// Port of crates/kestrel_sema/src/typesystem/supertypes_cache.rs (FirCorrespondingSupertypesCache.kt
// of the Kotlin project, Apache License 2.0): for each class, the map from every class-like
// supertype constructor to the captured, unsubstituted supertypes of the class's default type.
// Entries are computed without the lock (computation may re-enter the checker); the first
// inserted value wins, so the captured types of an entry are stable.

import (
	"fmt"
	"io"
	"slices"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/perfcount"
	. "github.com/agatan/kestrel/internal/sema"
)

type supertypesMap map[ClassId][]TypeId

// correspondingTime: GetCorrespondingSupertypes (KESTREL_PERF_COUNTERS; the Wave 2 W3 gate, times
// inclusive of the supertype maps computed on the way).
var correspondingTime perfcount.Sampled

func init() {
	perfcount.RegisterReport(51, "wave 2 gates: corresponding supertypes (sampled 1/64; times inclusive)", func(w io.Writer, cpuNanos int64) {
		fmt.Fprintf(w, "  GetCorrespondingSupertypes ~%d, %.1f ms (%.1f%% of CPU)\n", correspondingTime.Calls(),
			float64(correspondingTime.Nanos())/1e6, perfcount.Pct(correspondingTime.Nanos(), cpuNanos))
	})
}

// CorrespondingSupertypesCache is FirCorrespondingSupertypesCache: per class, its supertypes map,
// in a lock-free table by class id (Wave 2 W3a: the session's workers read it all the time;
// a shared RWMutex made them contend). An entry is published once computed (the first one
// wins) and never changes.
type CorrespondingSupertypesCache struct {
	dir atomic.Pointer[[]atomic.Pointer[[supertypesChunk]atomic.Pointer[supertypesEntry]]]
	mu  sync.Mutex
}

const supertypesChunk = 1 << 10

type supertypesEntry struct {
	m supertypesMap // nil: a supertype is unresolved
	// classes are the classes of the class and of all its supertypes (superclasses), with ok
	// false when a supertype is not a class type or is a function type (made on first use).
	classes atomic.Pointer[superclasses]
}

type superclasses struct {
	classes []ClassId
	ok      bool
}

func NewCorrespondingSupertypesCache() *CorrespondingSupertypesCache {
	return &CorrespondingSupertypesCache{}
}

func (s *CorrespondingSupertypesCache) load(class ClassId) *supertypesEntry {
	d := s.dir.Load()
	if d == nil || int(uint32(class)/supertypesChunk) >= len(*d) {
		return nil
	}
	c := (*d)[uint32(class)/supertypesChunk].Load()
	if c == nil {
		return nil
	}
	return c[uint32(class)%supertypesChunk].Load()
}

func (s *CorrespondingSupertypesCache) entry(c Context, class ClassId) *supertypesEntry {
	if e := s.load(class); e != nil {
		return e
	}
	// Computed without the lock (the computation may re-enter the checker).
	computed := &supertypesEntry{m: computeSupertypesMap(c, class)}
	s.mu.Lock()
	defer s.mu.Unlock()
	ci := int(uint32(class) / supertypesChunk)
	d := s.dir.Load()
	if d == nil || ci >= len(*d) {
		n := max(ci+1, 64)
		if d != nil {
			n = max(n, 2*len(*d))
		}
		grown := make([]atomic.Pointer[[supertypesChunk]atomic.Pointer[supertypesEntry]], n)
		if d != nil {
			for i := range *d {
				grown[i].Store((*d)[i].Load())
			}
		}
		d = &grown
		s.dir.Store(d)
	}
	ch := (*d)[ci].Load()
	if ch == nil {
		ch = new([supertypesChunk]atomic.Pointer[supertypesEntry])
		(*d)[ci].Store(ch)
	}
	slot := &ch[uint32(class)%supertypesChunk]
	if e := slot.Load(); e != nil {
		return e
	}
	slot.Store(computed)
	return computed
}

func (s *CorrespondingSupertypesCache) getValue(c Context, class ClassId) supertypesMap {
	return s.entry(c, class).m
}

// Superclasses are the class and the classes of all its supertypes (ok false: a supertype is
// unresolved, not a class type, or a function type), computed once per class.
//
// Read-only: the slice is the cache's own, shared by every caller and goroutine; writing to it
// (or sorting it in place) corrupts later answers. Copy it to modify it.
func Superclasses(c Context, class ClassId) ([]ClassId, bool) {
	e := c.Env.CorrespondingSupertypesCache().entry(c, class)
	if sc := e.classes.Load(); sc != nil {
		return sc.classes, sc.ok
	}
	sc := &superclasses{}
	if e.m != nil {
		sc.ok = true
		sc.classes = append(sc.classes, class)
		for super, types := range e.m {
			for _, t := range types {
				if x := c.FullyExpandedType(t); x.Kind() != KClass || c.IsSomeFunctionType(x) {
					sc.ok = false
				}
			}
			sc.classes = append(sc.classes, super)
		}
		slices.Sort(sc.classes)
	}
	e.classes.CompareAndSwap(nil, sc)
	return e.classes.Load().classes, e.classes.Load().ok
}

// GetCorrespondingSupertypes is getCorrespondingSupertypes(type, supertypeConstructor); false
// for null.
//
// Read-only: for a type without arguments the result is the cache's own slice, shared by every
// caller and goroutine (capped at its length, so an append copies). Writing to an element, or
// sorting it in place, corrupts later answers; copy it to modify it.
func GetCorrespondingSupertypes(c Context, t TypeId, superConstructor TypeConstructor) ([]TypeId, bool) {
	if start, ok := correspondingTime.Start(); ok {
		defer correspondingTime.Stop(start)
	}
	d := t.Value()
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
		// Shared with the cache (read-only, see above; a full slice: an append copies).
		return results[:len(results):len(results)], true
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
		d := it.Value()
		if d.Kind != KClass {
			return true
		}
		_, ok := c.Env.ClassInfo(d.Class)
		return !ok
	}, func(supertype TypeId) SupertypesPolicy {
		d := supertype.Value()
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

// HasSuperclass reports whether class super is class sub or the class of one of its supertypes
// (resolved false: a supertype of sub is unresolved, the cache knows nothing then).
func HasSuperclass(c Context, sub, super ClassId) (has, resolved bool) {
	if sub == super {
		return true, true
	}
	m := c.Env.CorrespondingSupertypesCache().getValue(c, sub)
	if m == nil {
		return false, false
	}
	_, has = m[super]
	return has, true
}

// StarProjectedSubtypeByHierarchy decides e <: R<*, ..., *>? (r: the class type R) by the class
// hierarchy, when it can (decided false otherwise, for the subtype checker to decide):
//   - not when r is a type alias: the star projection of an alias keeps the arguments it fixes
//     (Alias<T> = Pair<String, T> gives Pair<String, *>);
//   - not when e does not expand to a class type, or a supertype of its class is unresolved.
//
// Otherwise e is a subtype iff its class is Nothing, R is Any, or R is e's class or the class of
// one of its supertypes (a star projection accepts any argument), with as many arguments as R
// has parameters: the subtype checker compares the counts (isSubtypeForSameConstructor), so a
// count that differs in r, in e of class R or in a supertype of class R leaves it undecided.
func StarProjectedSubtypeByHierarchy(c Context, e, r TypeId) (subtype, decided bool) {
	if r.Kind() != KClass || c.FullyExpandedType(r) != r {
		return false, false
	}
	ee := c.FullyExpandedType(e)
	if ee.Kind() != KClass {
		return false, false
	}
	ids := StandardClassIDs()
	if ee.ClassId() == ids.Nothing || r.ClassId() == ids.Any {
		return true, true
	}
	n := len(c.Env.ClassTypeParameters(r.ClassId()))
	if len(r.TypeArguments()) != n {
		return false, false
	}
	if ee.ClassId() == r.ClassId() {
		return true, len(ee.TypeArguments()) == n
	}
	m := c.Env.CorrespondingSupertypesCache().getValue(c, ee.ClassId())
	if m == nil {
		return false, false
	}
	supers, has := m[r.ClassId()]
	if !has {
		return false, true
	}
	for _, s := range supers {
		if len(s.TypeArguments()) != n {
			return false, false
		}
	}
	return true, true
}
