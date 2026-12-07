package firjava

// Port of javaTypeUtils.kt via crates/kestrel_resolve/src/java/enhancement/type_enhancement.rs.
// Upstream returns one type whose warning-level enhancements are carried by
// EnhancedTypeForWarningAttribute; there is no such type attribute here: enhance computes the
// type with error-level qualifiers only, and with forWarnings the type the attribute would hold
// (enhancedTypeForWarningOrSelf), warning-level qualifiers applied as well.

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// enhance is ConeKotlinType.enhance(session, qualifiers): ok false when nothing changes.
func enhance(ctx ts.Context, t sema.TypeId, q *indexedQualifiers, forWarnings bool) (sema.TypeId, bool) {
	e := enhancer{ctx: ctx, q: q, forWarnings: forWarnings}
	computeSubtreeSizes(t, &e.sizes)
	return e.enhanceCone(t, 0)
}

// enhancedTypeForWarning is the type EnhancedTypeForWarningAttribute would hold for the
// top-level component of t, when warning-level qualifiers change it.
func enhancedTypeForWarning(ctx ts.Context, t sema.TypeId, q *indexedQualifiers) (sema.TypeId, bool) {
	strict := enhancer{ctx: ctx, q: q}
	computeSubtreeSizes(t, &strict.sizes)
	warn := strict
	warn.forWarnings = true
	or := func(x sema.TypeId, ok bool, d sema.TypeId) sema.TypeId {
		if ok {
			return x
		}
		return d
	}
	if t.Kind() == sema.KFlexible {
		lower := t.Data().Lower
		s, ok1 := strict.enhanceInflexible(lower, FlexibleLower, 0, nil, false)
		w, ok2 := warn.enhanceInflexible(lower, FlexibleLower, 0, nil, false)
		sv, wv := or(s, ok1, lower), or(w, ok2, lower)
		return wv, sv != wv
	}
	s, ok1 := strict.enhanceCone(t, 0)
	w, ok2 := warn.enhanceCone(t, 0)
	sv, wv := or(s, ok1, t), or(w, ok2, t)
	return wv, sv != wv
}

// computeSubtreeSizes: the size of each type component's subtree in a pre-order walk.
func computeSubtreeSizes(t sema.TypeId, result *[]int) int {
	index := len(*result)
	*result = append(*result, 0)
	size := 1
	for _, a := range t.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok {
			size += computeSubtreeSizes(x, result)
		} else {
			*result = append(*result, 1)
			size++
		}
	}
	(*result)[index] = size
	return size
}

type enhancer struct {
	ctx         ts.Context
	q           *indexedQualifiers
	sizes       []int
	forWarnings bool
}

// enhanceCone is enhanceConeKotlinType.
func (e *enhancer) enhanceCone(t sema.TypeId, index int) (sema.TypeId, bool) {
	if lower, upper, ok := ts.FlexibleBounds(t); ok {
		if t.Kind() != sema.KFlexible {
			return 0, false
		}
		l, okL := e.enhanceInflexible(lower, FlexibleLower, index, nil, false)
		var precomputed []sema.Projection
		hasPre := false
		if ts.IsTrivialFlexible(t) && okL {
			precomputed, hasPre = l.TypeArguments(), true
		}
		var pre *[]sema.Projection
		if hasPre {
			pre = &precomputed
		}
		u, okU := e.enhanceInflexible(upper, FlexibleUpper, index, pre, false)
		if !okL && !okU {
			return 0, false
		}
		if !okL {
			l = lower
		}
		if !okU {
			u = upper
		}
		if ts.IsRawFlexible(t) {
			return ts.NewRaw(l, u), true
		}
		r := e.ctx.ConeFlexibleOrSimpleType(l, u, ts.IsTrivialFlexible(t))
		// withEnhancedNullabilityAttributeIfRigid.
		if _, _, flex := ts.FlexibleBounds(r); !flex {
			a := ts.Attributes(r)
			a.Flags |= sema.AttrEnhancedNullability
			r = ts.WithAttributes(r, a)
		}
		return r, true
	}
	if t.Kind() == sema.KIntersection {
		return 0, false
	}
	return e.enhanceInflexible(t, Inflexible, index, nil, false)
}

func classOf(t sema.TypeId) sema.ClassId {
	if t.Kind() == sema.KClass {
		return t.ClassId()
	}
	return 0
}

// enhanceInflexible is ConeRigidType.enhanceInflexibleType.
func (e *enhancer) enhanceInflexible(t sema.TypeId, position TypeComponentPosition, index int, precomputed *[]sema.Projection, fromDnn bool) (sema.TypeId, bool) {
	if t.Kind() == sema.KDefinitelyNotNull {
		return e.enhanceInflexible(t.Data().Lower, position, index, precomputed, true)
	}
	should := position.shouldEnhance()
	lookupTagBased := t.Kind() == sema.KClass || t.Kind() == sema.KTypeParameter
	if (!should && len(t.TypeArguments()) == 0) || !lookupTagBased {
		return 0, false
	}
	q := e.q.get(index)
	// Warning-level qualifiers only apply to the type kept for warnings; the actual type keeps
	// its head and gets its arguments enhanced.
	applyN := !q.IsNullabilityQualifierForWarning || e.forWarnings
	applyM := !q.IsMutabilityQualifierForWarning || e.forWarnings
	tag := classOf(t)
	enhancedTag := tag
	if applyM {
		enhancedTag = enhanceMutability(tag, q.Mutability, position)
	}
	nullability := NullabilityNone
	if should && applyN {
		nullability = q.Nullability
	}
	return e.enhanceLookupTagBased(t, index, fromDnn, applyN && q.DefinitelyNotNull, nullability, enhancedTag, precomputed)
}

// enhanceLookupTagBased is ConeLookupTagBasedType.enhanceInflexibleType.
func (e *enhancer) enhanceLookupTagBased(t sema.TypeId, index int, fromDnn, definitelyNotNull bool, nullability NullabilityQualifier,
	enhancedTag sema.ClassId, precomputed *[]sema.Projection) (sema.TypeId, bool) {
	isMarkedNullable := t.IsMarkedNullable()
	enhancedNullable := isMarkedNullable
	switch nullability {
	case Nullable:
		enhancedNullable = true
	case NotNull:
		enhancedNullable = false
	}
	args := t.TypeArguments()
	var merged []sema.Projection
	if precomputed != nil {
		merged = *precomputed
	} else {
		merged = make([]sema.Projection, 0, len(args))
		global := index + 1
		for local, arg := range args {
			current := global
			global += e.sizes[current]
			a, has := arg.TypeOrNone()
			if !has && e.q.get(current).Nullability == ForceFlexibility {
				if class := classOf(t); class != 0 {
					if params := e.ctx.Env.ClassTypeParameters(class); len(params) > 0 {
						merged = append(merged, e.forcedFlexibleOutProjectionInsteadOfStar(params, local))
						continue
					}
				}
			}
			if has {
				if en, ok := e.enhanceCone(a, current); ok {
					switch arg.Kind {
					case sema.ProjIn:
						merged = append(merged, sema.InOf(en))
					case sema.ProjOut:
						merged = append(merged, sema.OutOf(en))
					default:
						merged = append(merged, sema.InvariantOf(en))
					}
					continue
				}
			}
			merged = append(merged, arg)
		}
	}
	shouldAddAttribute := nullability == NotNull && !ts.HasEnhancedNullability(t)
	if enhancedTag == classOf(t) && enhancedNullable == isMarkedNullable && !shouldAddAttribute && slices.Equal(merged, args) {
		return 0, false
	}
	attrs := *t.Attrs()
	if shouldAddAttribute {
		attrs.Flags |= sema.AttrEnhancedNullability
	}
	var r sema.TypeId
	if t.Kind() == sema.KClass {
		r = sema.ClassTypeWithAttrs(enhancedTag, merged, enhancedNullable, &attrs)
	} else {
		r = sema.TypeParameterType(t.Data().Param, enhancedNullable).WithAttrs(&attrs)
	}
	if definitelyNotNull || (fromDnn && nullability == NullabilityNone) {
		if d, ok := e.ctx.CreateDefinitelyNotNull(r, false); ok {
			return d, true
		}
	}
	return r, true
}

// forcedFlexibleOutProjectionInsteadOfStar is createForcedFlexibleOutProjectionInsteadOfStar.
func (e *enhancer) forcedFlexibleOutProjectionInsteadOfStar(params []sema.TypeParamId, argIndex int) sema.Projection {
	if argIndex >= len(params) {
		return sema.StarProjection
	}
	bounds := e.ctx.GetUpperBounds(params[argIndex])
	refers := false
	for _, b := range bounds {
		if ts.Contains(b, func(x sema.TypeId) bool {
			return x.Kind() == sema.KTypeParameter && slices.Contains(params, x.Data().Param)
		}) {
			refers = true
			break
		}
	}
	if refers || len(bounds) == 0 {
		return sema.OutOf(anyFlexible())
	}
	f := bounds[0]
	return sema.OutOf(ts.NewFlexible(e.ctx.WithNullability(f.LowerBoundIfFlexible(), false), e.ctx.WithNullability(f.UpperBoundIfFlexible(), true)))
}

// enhanceMutability is enhanceMutability (type parameters have no tag to change).
func enhanceMutability(tag sema.ClassId, m MutabilityQualifier, position TypeComponentPosition) sema.ClassId {
	if tag == 0 || !position.shouldEnhance() {
		return tag
	}
	cm := JavaToKotlin()
	switch {
	case m == ReadOnly && position == FlexibleLower:
		if r, ok := cm.MutableToReadOnly(tag); ok {
			return r
		}
	case m == Mutable && position == FlexibleUpper:
		if r, ok := cm.ReadOnlyToMutable(tag); ok {
			return r
		}
	}
	return tag
}
