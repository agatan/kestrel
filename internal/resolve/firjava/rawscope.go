package firjava

// Port of ConeRawScopeSubstitutor.kt via crates/kestrel_resolve/src/java/raw_scope.rs. The member
// scope of a raw type (A for a Java class A<T>) erases every type of its members: type
// parameters to their erased upper bounds and generic class types to raw types
// (List<Map<String, T>> becomes (Mutable)List<Any?>..List<*>?).

import (
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// RawScopeSubstitutor is ConeRawScopeSubstitutor.
var RawScopeSubstitutor = ts.NewFuncSubstitutor(func(self ts.Substitutor, c ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	d := t.Data()
	switch d.Kind {
	case sema.KTypeParameter:
		nullable := d.Nullable
		erased := projectionsForRawType(c, []sema.TypeParamId{d.Param}, func(int) bool { return nullable })[0]
		return ts.SubstituteOrSelf(self, c, erased), true
	case sema.KClass:
		args := t.TypeArguments()
		if len(args) == 0 {
			return 0, false
		}
		if t.ClassId() == sema.StandardClassIDs().Array {
			a := args[0]
			erased := sema.StarProjection
			if x, ok := a.TypeOrNone(); ok {
				erased = ts.ReplaceProjectionType(a, ts.SubstituteOrSelf(self, c, x))
			}
			return ts.WithArguments(t, []sema.Projection{erased}), true
		}
		e := c.FullyExpandedType(t)
		if e.Kind() != sema.KClass {
			return 0, false
		}
		params := c.Env.ClassTypeParameters(e.ClassId())
		erasedTypes := projectionsForRawType(c, params, func(i int) bool {
			if i >= len(args) {
				return false
			}
			x, ok := args[i].TypeOrNone()
			return ok && x.IsMarkedNullable()
		})
		erased := make([]sema.Projection, len(erasedTypes))
		for i, x := range erasedTypes {
			erased[i] = sema.InvariantOf(x)
		}
		return ts.NewRaw(ts.WithArguments(t, erased), ts.ReplaceArgumentsWithStarProjections(t)), true
	case sema.KFlexible:
		lower, upper := d.Lower, d.Upper
		sl, okL := self.SubstituteOrNull(c, lower)
		su, okU := self.SubstituteOrNull(c, upper)
		if !okL && !okU {
			return 0, false
		}
		nl, nu := lower, upper
		if okL {
			nl = sl.LowerBoundIfFlexible()
		}
		if okU {
			nu = su.UpperBoundIfFlexible()
		}
		if (okL && ts.IsRawFlexible(sl)) || (okU && ts.IsRawFlexible(su)) {
			return ts.NewRaw(nl, nu), true
		}
		return sema.FlexibleType(nl, nu), true
	}
	return 0, false
})
