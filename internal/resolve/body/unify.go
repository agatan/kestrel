package body

// FirSession.doUnify (crates/kestrel_resolve/src/checkers/type_compat.rs).

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func normalizeProjection(p sema.Projection) sema.Projection {
	if p.Kind == sema.ProjConflicting {
		return sema.Projection{Kind: sema.ProjInvariant, Type: p.Type}
	}
	return p
}

func projectionKindEq(a, b sema.Projection) bool {
	return normalizeProjection(a).Kind == normalizeProjection(b).Kind
}

func replaceProjectionType(p sema.Projection, t sema.TypeId) sema.Projection {
	p = normalizeProjection(p)
	if p.Kind == sema.ProjStar {
		panic("body: should not be a star projection")
	}
	return sema.Projection{Kind: p.Kind, Type: t}
}

// DoUnify is FirSession.doUnify.
func DoUnify(c ts.Context, original, withParams sema.Projection, targets []sema.TypeParamId, result map[sema.TypeParamId]sema.Projection) bool {
	expand := func(p sema.Projection) sema.TypeId {
		if p.Kind == sema.ProjStar {
			return 0
		}
		return c.FullyExpandedType(p.Type.LowerBoundIfFlexible())
	}
	originalType, withParamsType := expand(original), expand(withParams)
	if withParamsType != 0 && withParamsType.IsError() {
		return true
	}
	if originalType != 0 && originalType.Kind() == sema.KIntersection {
		intersectionResult := map[sema.TypeParamId]sema.Projection{}
		for _, x := range originalType.Data().Types() {
			local := map[sema.TypeParamId]sema.Projection{}
			if !DoUnify(c, sema.InvariantOf(x), withParams, targets, local) {
				return false
			}
			keys := make([]sema.TypeParamId, 0, len(local))
			for k := range local {
				keys = append(keys, k)
			}
			slices.Sort(keys)
			for _, k := range keys {
				v := local[k]
				existing, ok := intersectionResult[k]
				replace := !ok
				if ok && v.Kind != sema.ProjStar && existing.Kind != sema.ProjStar {
					replace = ts.IsSubtypeOfCtx(c, v.Type, existing.Type, true)
				}
				if replace {
					intersectionResult[k] = v
				}
			}
		}
		for k, v := range intersectionResult {
			result[k] = v
		}
		return true
	}
	on, wn := normalizeProjection(original), normalizeProjection(withParams)
	if projectionKindEq(on, wn) && (on.Kind == sema.ProjIn || on.Kind == sema.ProjOut) {
		return DoUnify(c, sema.InvariantOf(originalType), sema.InvariantOf(withParamsType), targets, result)
	}
	if originalType != 0 && ts.IsMarkedNullable(originalType) && withParamsType != 0 && ts.IsMarkedNullable(withParamsType) {
		o := replaceProjectionType(on, c.WithNullability(originalType, false))
		w := replaceProjectionType(wn, c.WithNullability(withParamsType, false))
		return DoUnify(c, o, w, targets, result)
	}
	if !projectionKindEq(on, wn) && wn.Kind != sema.ProjInvariant {
		return true
	}
	if withParamsType != 0 && withParamsType.Kind() == sema.KDefinitelyNotNull {
		return DoUnify(c, original, replaceProjectionType(wn, withParamsType.Data().Original()), targets, result)
	}
	if on.Kind != sema.ProjStar && !(originalType != 0 && ts.IsMarkedNullable(originalType)) && withParamsType != 0 && ts.IsMarkedNullable(withParamsType) {
		return true
	}
	if withParamsType != 0 && withParamsType.Kind() == sema.KTypeParameter {
		param := withParamsType.Value().Param
		if slices.Contains(targets, param) {
			if existing, ok := result[param]; ok && existing != original {
				return false
			}
			result[param] = original
			return true
		}
	}
	if originalType == 0 || withParamsType == 0 {
		return true
	}
	ot, wt := originalType, withParamsType
	if ts.IsMarkedNullable(ot) != ts.IsMarkedNullable(wt) || !projectionKindEq(on, wn) || ot.ClassId() != wt.ClassId() || ot.ClassId() == 0 {
		return true
	}
	oa, wa := ot.TypeArguments(), wt.TypeArguments()
	if len(oa) != len(wa) || len(oa) == 0 {
		return true
	}
	for i := range oa {
		if !DoUnify(c, oa[i], wa[i], targets, result) {
			return false
		}
	}
	return true
}
