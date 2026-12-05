package typesystem

import (
	"testing"

	. "github.com/agatan/ktrs/internal/sema"
)

// containsKind walks t (arguments, bounds, components, attribute types) for a type kind.
func containsKind(t TypeId, kinds ...TypeKind) bool {
	if t == 0 {
		return false
	}
	d := t.Value()
	for _, k := range kinds {
		if d.Kind == k {
			return true
		}
	}
	for _, p := range t.TypeArguments() {
		if p.Kind != ProjStar && containsKind(p.Type, kinds...) {
			return true
		}
	}
	if d.Kind == KIntersection {
		for _, x := range d.Types() {
			if containsKind(x, kinds...) {
				return true
			}
		}
	}
	if a := t.Attrs(); a != nil && (containsKind(a.Abbreviation, kinds...) || containsKind(a.RefinedTypeForDataFlow, kinds...)) {
		return true
	}
	return containsKind(d.Lower, kinds...) || containsKind(d.Upper, kinds...)
}

// TypeFlags (Wave 3 E1) say what a type contains anywhere in it, computed when it is interned;
// a substitution of type parameters skips the types without one.
func TestTypeFlags(t *testing.T) {
	fx := fixture()
	T := tpt(tp("T", Invariant))
	v := TypeVariableType(AllocTypeVar(NewName("V"), 0, 0), false)
	str := ty("kotlin/String")
	list := func(x TypeId) TypeId { return gen("kotlin/collections/List", inv(x)) }
	abbreviated := ClassTypeWithAttrs(id("kotlin/String"), nil, false, &Attrs{Abbreviation: list(T)})
	cases := []TypeId{
		str, list(str), list(T), list(list(T)), T, TypeParameterType(T.Value().Param, true), v, list(v),
		FlexibleType(str, ClassType(id("kotlin/String"), nil, true)), FlexibleType(list(T), list(T)),
		DefinitelyNotNullType(T), IntersectionType([]TypeId{list(str), list(T)}, 0), abbreviated,
		ErrorType(ErrorKind{Tag: ErrOther, Text: "x"}), gen("kotlin/collections/List", StarProjection),
	}
	for _, c := range cases {
		f := c.Flags()
		if got, want := f&TypeFlagTypeParameter != 0, containsKind(c, KTypeParameter); got != want {
			t.Errorf("%s: type parameter flag %v, want %v", RenderType(c), got, want)
		}
		if got, want := f&TypeFlagTypeVariable != 0, containsKind(c, KTypeVariable, KStub); got != want {
			t.Errorf("%s: type variable flag %v, want %v", RenderType(c), got, want)
		}
		if got, want := f&TypeFlagFlexible != 0, containsKind(c, KFlexible, KDynamic); got != want {
			t.Errorf("%s: flexible flag %v, want %v", RenderType(c), got, want)
		}
		if got, want := f&TypeFlagError != 0, containsKind(c, KError); got != want {
			t.Errorf("%s: error flag %v, want %v", RenderType(c), got, want)
		}
		// A type without a type parameter is never substituted.
		s := CreateSubstitutorByMap([]ParamSubstitution{{Param: T.Value().Param, Type: str}}, false)
		if _, ok := s.SubstituteOrNull(fx.ctx, c); ok && f&TypeFlagTypeParameter == 0 {
			t.Errorf("%s: substituted without a type parameter", RenderType(c))
		}
	}
}
