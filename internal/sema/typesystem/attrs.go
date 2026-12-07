package typesystem

// The ConeAttributes combination rules (port of crates/kestrel_sema/src/typesystem/attrs.rs;
// compiler/fir/cones .../ConeAttributes.kt, CompilerConeAttributes.kt and friends of the
// Kotlin project, Apache License 2.0). Upstream combines attribute sets key by key; Attrs is a
// fixed struct, so each key's union/intersect/add is spelled out.

import . "github.com/agatan/kestrel/internal/sema"

const (
	// unionAnd: union keeps the attribute only when both sides have it.
	unionAnd = AttrExtensionFunctionType | AttrEnhancedNullability | AttrRaw
	// intersectOr: intersect keeps the attribute when either side has it.
	intersectOr = AttrExtensionFunctionType | AttrEnhancedNullability
	// intersectAnd: intersect keeps it only when both sides have it.
	intersectAnd = AttrRaw
)

func orSource(b, a *TypeArgumentSource) *TypeArgumentSource {
	if b != nil {
		return b
	}
	return a
}

func orType(b, a TypeId) TypeId {
	if b != 0 {
		return b
	}
	return a
}

// UnionAttrs is ConeAttributes.union.
func UnionAttrs(a, b *Attrs) Attrs {
	if a.IsEmpty() && b.IsEmpty() {
		return *a
	}
	r := Attrs{Flags: a.Flags & b.Flags & unionAnd, Source: orSource(b.Source, a.Source)}
	// ContextFunctionTypeParams: union = other.
	if a.ContextFunctionTypeParams > 0 {
		r.ContextFunctionTypeParams = b.ContextFunctionTypeParams
	}
	return r
}

// IntersectAttrs is ConeAttributes.intersect.
func IntersectAttrs(a, b *Attrs) Attrs {
	if a.IsEmpty() && b.IsEmpty() {
		return *a
	}
	r := Attrs{Flags: ((a.Flags | b.Flags) & intersectOr) | (a.Flags & b.Flags & intersectAnd), Source: orSource(b.Source, a.Source)}
	// ContextFunctionTypeParams: intersect = this.
	r.ContextFunctionTypeParams = a.ContextFunctionTypeParams
	if r.ContextFunctionTypeParams == 0 {
		r.ContextFunctionTypeParams = b.ContextFunctionTypeParams
	}
	return r
}

// AddAttrs is ConeAttributes.add.
func AddAttrs(a, b *Attrs) Attrs {
	if b.IsEmpty() {
		return *a
	}
	if a.IsEmpty() {
		return *b
	}
	r := Attrs{
		Flags:                     (a.Flags | b.Flags) &^ AttrExplicitTypeArgumentFeature,
		Abbreviation:              orType(b.Abbreviation, a.Abbreviation),
		ContextFunctionTypeParams: a.ContextFunctionTypeParams,
		RefinedTypeForDataFlow:    orType(b.RefinedTypeForDataFlow, a.RefinedTypeForDataFlow),
		Source:                    orSource(b.Source, a.Source),
		ParameterName:             a.ParameterName,
	}
	if r.ContextFunctionTypeParams == 0 {
		r.ContextFunctionTypeParams = b.ContextFunctionTypeParams
	}
	if r.ParameterName == 0 {
		r.ParameterName = b.ParameterName
	}
	r.BoundClass = a.BoundClass
	if r.BoundClass == 0 {
		r.BoundClass = b.BoundClass
	}
	// ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute.add: other ?: this.
	switch {
	case b.ExplicitTypeArgument != 0:
		r.ExplicitTypeArgument, r.Flags = b.ExplicitTypeArgument, r.Flags|b.Flags&AttrExplicitTypeArgumentFeature
	case a.ExplicitTypeArgument != 0:
		r.ExplicitTypeArgument, r.Flags = a.ExplicitTypeArgument, r.Flags|a.Flags&AttrExplicitTypeArgumentFeature
	}
	if len(a.Annotations)+len(b.Annotations) > 0 {
		r.Annotations = append(append(make([]ClassId, 0, len(a.Annotations)+len(b.Annotations)), a.Annotations...), b.Annotations...)
	}
	return r
}

// RemoveExplicitTypeArgument is attributes.remove(ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute::class).
func RemoveExplicitTypeArgument(a *Attrs) Attrs {
	r := *a
	r.ExplicitTypeArgument = 0
	r.Flags &^= AttrExplicitTypeArgumentFeature
	return r
}

// RemoveFlags is attributes.remove(<flag attribute>).
func RemoveFlags(a *Attrs, flags uint16) Attrs {
	r := *a
	r.Flags &^= flags
	return r
}

// TransformTypesWith is ConeAttributes.transformTypesWith: transform applies to the attributes
// carrying a type; false when nothing was transformed.
func TransformTypesWith(a *Attrs, transform func(TypeId) (TypeId, bool)) (Attrs, bool) {
	r := *a
	changed := false
	if ab := a.Abbreviation; ab != 0 {
		if t, ok := transform(ab); ok {
			changed = true
			if t != ab {
				// transformOrNull: flatten a nested abbreviation against exponential growth.
				r.Abbreviation = orType(t.Attrs().Abbreviation, t)
			}
		}
	}
	if rf := a.RefinedTypeForDataFlow; rf != 0 {
		if t, ok := transform(rf); ok {
			changed = true
			r.RefinedTypeForDataFlow = t
		}
	}
	return r, changed
}

// FilterNecessaryToKeep is filterNecessaryToKeep (keepInInferredDeclarationType).
func FilterNecessaryToKeep(a *Attrs) Attrs {
	r := *a
	r.Flags &^= AttrExact | AttrNoInfer | AttrUnsafeVariance
	r.Source = nil
	return r
}

// SplitCustom splits off the "custom" attributes (ConeInferenceContext.isCustomAttribute): of
// our model, the abbreviation, the implicit-flexible marker, the refined type for data flow and
// the explicit type argument of a synthetically flexible type.
func SplitCustom(a *Attrs) (custom, rest Attrs) {
	const customFlags = AttrImplicitFlexible | AttrExplicitTypeArgumentFeature
	custom = Attrs{Flags: a.Flags & customFlags, Abbreviation: a.Abbreviation, RefinedTypeForDataFlow: a.RefinedTypeForDataFlow, Source: a.Source,
		ExplicitTypeArgument: a.ExplicitTypeArgument, BoundClass: a.BoundClass}
	rest = Attrs{Flags: a.Flags &^ customFlags, ContextFunctionTypeParams: a.ContextFunctionTypeParams, Annotations: a.Annotations, ParameterName: a.ParameterName}
	return custom, rest
}
