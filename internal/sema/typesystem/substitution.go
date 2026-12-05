package typesystem

// Port of crates/ktrs_sema/src/typesystem/substitution.rs (ConeSubstitutor.kt,
// AbstractConeSubstitutor.kt, ConeSubstitutorByMap.kt, ChainedSubstitutor.kt,
// ConeTypeSubstitutorByTypeConstructor.kt and SubstitutionUtilities.kt of the Kotlin project,
// Apache License 2.0). ConeSubstitutor.Empty is EmptySubstitutor; factories that may return
// Empty upstream return a nil pointer where the concrete type matters.

import (
	"fmt"
	"os"

	. "github.com/agatan/ktrs/internal/sema"
)

// Substitutor is ConeSubstitutor.
type Substitutor interface {
	// SubstituteOrNull is substituteOrNull(type): false when nothing changed.
	SubstituteOrNull(c Context, t TypeId) (TypeId, bool)
	// SubstituteArgument is substituteArgument(projection, index).
	SubstituteArgument(c Context, p Projection, index int) (Projection, bool)
	// IsEmpty is `this == ConeSubstitutor.Empty`.
	IsEmpty() bool
}

// SubstituteOrSelf is substituteOrSelf(type).
func SubstituteOrSelf(s Substitutor, c Context, t TypeId) TypeId {
	if r, ok := s.SubstituteOrNull(c, t); ok {
		return r
	}
	return t
}

// EmptySubstitutor is ConeSubstitutor.Empty.
type EmptySubstitutor struct{}

func (EmptySubstitutor) SubstituteOrNull(Context, TypeId) (TypeId, bool) { return 0, false }
func (EmptySubstitutor) SubstituteArgument(Context, Projection, int) (Projection, bool) {
	return Projection{}, false
}
func (EmptySubstitutor) IsEmpty() bool { return true }

// typeSubstituter is the one member an AbstractConeSubstitutor implements: substituteType,
// the substitution of this exact type (false to recurse).
type typeSubstituter interface {
	SubstituteType(c Context, t TypeId) (TypeId, bool)
}

// abstractSubstituteArgument and abstractSubstituteOrNull are the shared structure walk of
// AbstractConeSubstitutor; self is the substitutor recursion goes through.
func abstractSubstituteArgument(self Substitutor, c Context, p Projection) (Projection, bool) {
	if p.Kind == ProjStar {
		return p, false
	}
	n, ok := self.SubstituteOrNull(c, p.Type)
	if !ok {
		return p, false
	}
	return WrapProjection(p, n), true
}

func abstractSubstituteOrNull(self Substitutor, ts typeSubstituter, c Context, t TypeId) (TypeId, bool) {
	n, ok := ts.SubstituteType(c, t)
	if ok && t.Kind() == KDefinitelyNotNull {
		return c.MakeConeTypeDefinitelyNotNullOrNotNull(n, false, false), true
	}
	substituted, okSub := n, ok
	if !ok {
		substituted, okSub = substituteRecursive(self, c, t)
	}
	// Attributes of flexible types are not substituted: their bounds are processed.
	var attrs Attrs
	okAttrs := false
	if _, _, flex := FlexibleBounds(t); !flex {
		own := Attributes(t)
		attrs, okAttrs = TransformTypesWith(&own, func(x TypeId) (TypeId, bool) { return self.SubstituteOrNull(c, x) })
		if okAttrs && okSub {
			// ConeAttribute.add favors the right side, so the substituted attributes go there.
			attrs = AddAttrs(ptr(Attributes(substituted)), &attrs)
		}
	}
	if !okSub && !okAttrs {
		return 0, false
	}
	result := t
	if okSub {
		result = substituted
	}
	if okAttrs {
		result = WithAttributes(result, attrs)
	}
	return result, true
}

func substituteRecursive(s Substitutor, c Context, t TypeId) (TypeId, bool) {
	if t.IsDirect() {
		return 0, false
	}
	d := t.Data()
	switch d.Kind {
	case KClass, KError:
		return substituteArguments(s, c, t)
	case KFlexible, KDynamic:
		return c.MapTypesOrNull(t, false, func(b TypeId) (TypeId, bool) { return s.SubstituteOrNull(c, b) })
	case KCaptured:
		return SubstituteCaptured(t, func(x TypeId) (TypeId, bool) { return s.SubstituteOrNull(c, x) })
	case KDefinitelyNotNull:
		return substituteOriginal(s, c, d.Lower)
	case KIntersection:
		// substituteIntersectedTypes
		changed := false
		types := make([]TypeId, len(d.Types()))
		for i, x := range d.Types() {
			if n, ok := s.SubstituteOrNull(c, x); ok {
				changed = true
				types[i] = n
			} else {
				types[i] = x
			}
		}
		var ub TypeId
		okUB := false
		if d.Upper != 0 {
			ub, okUB = s.SubstituteOrNull(c, d.Upper)
		}
		if !changed && !okUB {
			return 0, false
		}
		if !okUB {
			ub = d.Upper
		}
		return IntersectTypes(c, types, ub), true
	}
	return 0, false
}

// substituteOriginal is ConeDefinitelyNotNullType.substituteOriginal().
func substituteOriginal(s Substitutor, c Context, original TypeId) (TypeId, bool) {
	so, ok := s.SubstituteOrNull(c, original)
	if !ok {
		return 0, false
	}
	a := AddAttrs(ptr(Attributes(so)), ptr(Attributes(original)))
	substituted := c.WithNullabilityFull(so, false, &a, true)
	if dnn, ok := c.CreateDefinitelyNotNull(substituted, true); ok {
		return dnn, true
	}
	return substituted, true
}

// substituteArguments is ConeSimpleKotlinType.substituteArguments().
func substituteArguments(s Substitutor, c Context, t TypeId) (TypeId, bool) {
	args := t.TypeArguments()
	var n []Projection
	for i, a := range args {
		if p, ok := s.SubstituteArgument(c, a, i); ok {
			if n == nil {
				n = append([]Projection(nil), args...)
			}
			n[i] = p
		}
	}
	if n == nil {
		return 0, false
	}
	return WithArguments(t, n), true
}

// WrapProjection is wrapProjection(old, newType).
func WrapProjection(old Projection, t TypeId) Projection { return ReplaceProjectionType(old, t) }

// SubstituteCaptured is ConeCapturedType.substitute(f) (SubstitutionUtilities.kt).
func SubstituteCaptured(t TypeId, f func(TypeId) (TypeId, bool)) (TypeId, bool) {
	d := t.Value()
	if d.Kind != KCaptured {
		panic("SubstituteCaptured on " + RenderType(t))
	}
	cd := d.Constructor.Data()
	inner := cd.LowerType
	if inner == 0 {
		if cd.Projection.Kind == ProjStar {
			return 0, false
		}
		inner = cd.Projection.Type
	}
	// TODO(KT-64024) upstream: this early return ignores substitution in the supertypes.
	si, ok := f(inner)
	if !ok {
		return 0, false
	}
	if si.Kind() == KCaptured {
		return si, true
	}
	lower := TypeId(0)
	if cd.LowerType != 0 {
		lower = si
	}
	cc := AllocCapturedConstructor(WrapProjection(cd.Projection, si), lower, cd.CaptureStatus, cd.TypeParameter)
	if d.Constructor.HasSupertypes() {
		old := d.Constructor.Supertypes()
		sup := make([]TypeId, len(old))
		self := d.Constructor
		for i, x := range old {
			sup[i] = x
			// A supertype that refers back to this captured type (`CAP <: F<CAP>`) would
			// substitute this type again without end: it is kept as written.
			if Contains(x, func(y TypeId) bool { return y.Kind() == KCaptured && y.Value().Constructor == self }) {
				continue
			}
			if n, ok := f(x); ok {
				sup[i] = n
			}
		}
		cc.InitSupertypes(sup)
	}
	nd := d.Spec()
	nd.Constructor = cc
	return Intern(nd), true
}

// UpdateNullabilityIfNeeded is AbstractConeSubstitutor.updateNullabilityIfNeeded(originalType).
func UpdateNullabilityIfNeeded(c Context, t, original TypeId) TypeId {
	if original.Kind() == KDefinitelyNotNull {
		return c.WithNullability(t, false)
	}
	if IsMarkedNullable(original) {
		return c.WithNullability(t, true)
	}
	return t
}

// ParamSubstitution is one entry of a ConeSubstitutorByMap.
type ParamSubstitution struct {
	Param TypeParamId
	Type  TypeId
}

// ConeSubstitutorByMap substitutes type parameters. Lookups are linear: the maps are the type
// parameters of one declaration.
type ConeSubstitutorByMap struct {
	Substitution []ParamSubstitution
}

// CreateSubstitutorByMap is ConeSubstitutorByMap.create(substitution, session,
// allowIdenticalSubstitution); nil is ConeSubstitutor.Empty.
func CreateSubstitutorByMap(substitution []ParamSubstitution, allowIdenticalSubstitution bool) *ConeSubstitutorByMap {
	if len(substitution) == 0 {
		return nil
	}
	if !allowIdenticalSubstitution {
		// If all arguments match their parameters, no substitutor is needed.
		identical := true
		for _, e := range substitution {
			if e.Type.IsDirect() {
				identical = false
				break
			}
			d := e.Type.Data()
			if d.Kind != KTypeParameter || d.Nullable || d.Param != e.Param {
				identical = false
				break
			}
		}
		if identical {
			return nil
		}
	}
	return &ConeSubstitutorByMap{Substitution: substitution}
}

func (s *ConeSubstitutorByMap) Get(p TypeParamId) (TypeId, bool) {
	for _, e := range s.Substitution {
		if e.Param == p {
			return e.Type, true
		}
	}
	return 0, false
}

func (s *ConeSubstitutorByMap) SubstituteType(c Context, t TypeId) (TypeId, bool) {
	if t.IsDirect() {
		return 0, false
	}
	d := t.Data()
	if d.Kind != KTypeParameter {
		return 0, false
	}
	n, ok := s.Get(d.Param)
	if !ok {
		return 0, false
	}
	return WithCombinedAttributesFrom(UpdateNullabilityIfNeeded(c, n, t), t), true
}

func (s *ConeSubstitutorByMap) SubstituteOrNull(c Context, t TypeId) (TypeId, bool) {
	// A type without a type parameter anywhere in it has nothing this substitutor replaces
	// (Wave 3 E1): the walk below would find nothing.
	if t.Flags()&TypeFlagTypeParameter == 0 {
		if VerifyTypeFlags {
			if n, ok := abstractSubstituteOrNull(s, s, c, t); ok {
				panic(fmt.Sprintf("KTRS_VERIFY_TYPE_FLAGS: %s has no type parameter but substitutes to %s", RenderType(t), RenderType(n)))
			}
		}
		return 0, false
	}
	return abstractSubstituteOrNull(s, s, c, t)
}

// VerifyTypeFlags (KTRS_VERIFY_TYPE_FLAGS) checks every substitution skipped by TypeFlags.
var VerifyTypeFlags = os.Getenv("KTRS_VERIFY_TYPE_FLAGS") != ""

func (s *ConeSubstitutorByMap) SubstituteArgument(c Context, p Projection, _ int) (Projection, bool) {
	return abstractSubstituteArgument(s, c, p)
}
func (s *ConeSubstitutorByMap) IsEmpty() bool { return false }

// SubstituteOrSelf substitutes with s (nil is Empty).
func (s *ConeSubstitutorByMap) SubstituteOrSelf(c Context, t TypeId) TypeId {
	if s == nil {
		return t
	}
	return SubstituteOrSelf(s, c, t)
}

// SubstitutorByMap is substitutorByMap(substitution, session, allowIdenticalSubstitution).
func SubstitutorByMap(substitution []ParamSubstitution, allowIdenticalSubstitution bool) Substitutor {
	if s := CreateSubstitutorByMap(substitution, allowIdenticalSubstitution); s != nil {
		return s
	}
	return EmptySubstitutor{}
}

// ChainedSubstitutor is ChainedSubstitutor.
type ChainedSubstitutor struct{ First, Second Substitutor }

// Chain is ChainedSubstitutor(first, second) / first.chain(second).
func Chain(first, second Substitutor) Substitutor {
	if first.IsEmpty() {
		return second
	}
	if second.IsEmpty() {
		return first
	}
	return &ChainedSubstitutor{first, second}
}

func (s *ChainedSubstitutor) SubstituteOrNull(c Context, t TypeId) (TypeId, bool) {
	if r, ok := s.First.SubstituteOrNull(c, t); ok {
		return SubstituteOrSelf(s.Second, c, r), true
	}
	return s.Second.SubstituteOrNull(c, t)
}

func (s *ChainedSubstitutor) SubstituteArgument(c Context, p Projection, index int) (Projection, bool) {
	first, okFirst := s.First.SubstituteArgument(c, p, index)
	in := p
	if okFirst {
		in = first
	}
	if r, ok := s.Second.SubstituteArgument(c, in, index); ok {
		return r, true
	}
	return first, okFirst
}

func (s *ChainedSubstitutor) IsEmpty() bool { return false }

// ConstructorSubstitution is one entry of a ConeTypeSubstitutorByTypeConstructor.
type ConstructorSubstitution struct {
	Constructor TypeConstructor
	Type        TypeId
}

// ConeTypeSubstitutorByTypeConstructor is createTypeSubstitutorByTypeConstructor's result.
type ConeTypeSubstitutorByTypeConstructor struct {
	m                          []ConstructorSubstitution
	approximateIntegerLiterals bool
	// keyFlags: every key is a type variable, stub or type parameter constructor, and a type
	// without these TypeFlags has nothing to substitute (0: some key is another constructor).
	keyFlags uint8
}

func NewConeTypeSubstitutorByTypeConstructor(m []ConstructorSubstitution, approximateIntegerLiterals bool) *ConeTypeSubstitutorByTypeConstructor {
	var flags uint8
	for _, e := range m {
		switch e.Constructor.Kind {
		case TCTypeVariable, TCStub:
			flags |= TypeFlagTypeVariable
		case TCTypeParameter:
			flags |= TypeFlagTypeParameter
		default:
			return &ConeTypeSubstitutorByTypeConstructor{m, approximateIntegerLiterals, 0}
		}
	}
	return &ConeTypeSubstitutorByTypeConstructor{m, approximateIntegerLiterals, flags}
}

// CreateTypeSubstitutorByTypeConstructor is createTypeSubstitutorByTypeConstructor(map, context,
// approximateIntegerLiterals).
func CreateTypeSubstitutorByTypeConstructor(m []ConstructorSubstitution, approximateIntegerLiterals bool) Substitutor {
	if len(m) == 0 {
		return EmptySubstitutor{}
	}
	return NewConeTypeSubstitutorByTypeConstructor(m, approximateIntegerLiterals)
}

func (s *ConeTypeSubstitutorByTypeConstructor) SubstituteType(c Context, t TypeId) (TypeId, bool) {
	if k := t.Kind(); !IsLookupTagBased(t) && k != KStub && k != KTypeVariable {
		return 0, false
	}
	// Only class and error keys can match the constructor of an expanded type alias.
	classKeys := false
	for _, e := range s.m {
		if e.Constructor.Kind == TCClass || e.Constructor.Kind == TCError {
			classKeys = true
			break
		}
	}
	tc := c.NonClassTypeConstructor(t)
	if classKeys {
		tc = c.TypeConstructor(t)
	}
	for _, e := range s.m {
		if e.Constructor == tc {
			n := e.Type
			if s.approximateIntegerLiterals {
				n = ApproximateIntegerLiteralType(n, 0)
			}
			return WithCombinedAttributesFrom(UpdateNullabilityIfNeeded(c, n, t), t), true
		}
	}
	return 0, false
}

func (s *ConeTypeSubstitutorByTypeConstructor) SubstituteOrNull(c Context, t TypeId) (TypeId, bool) {
	if s.keyFlags != 0 && t.Flags()&s.keyFlags == 0 {
		if VerifyTypeFlags {
			if n, ok := abstractSubstituteOrNull(s, s, c, t); ok {
				panic(fmt.Sprintf("KTRS_VERIFY_TYPE_FLAGS: %s has none of the keys' types but substitutes to %s", RenderType(t), RenderType(n)))
			}
		}
		return 0, false
	}
	return abstractSubstituteOrNull(s, s, c, t)
}
func (s *ConeTypeSubstitutorByTypeConstructor) SubstituteArgument(c Context, p Projection, _ int) (Projection, bool) {
	return abstractSubstituteArgument(s, c, p)
}
func (s *ConeTypeSubstitutorByTypeConstructor) IsEmpty() bool { return false }

// NewFuncSubstitutor is an AbstractConeSubstitutor whose substituteType is f (self is the
// substitutor, for recursive substitution).
func NewFuncSubstitutor(f func(self Substitutor, c Context, t TypeId) (TypeId, bool)) Substitutor {
	return &funcSubstitutor{f}
}

// funcSubstitutor is an AbstractConeSubstitutor from a substituteType function.
type funcSubstitutor struct {
	f func(self Substitutor, c Context, t TypeId) (TypeId, bool)
}

func (s *funcSubstitutor) SubstituteType(c Context, t TypeId) (TypeId, bool) { return s.f(s, c, t) }
func (s *funcSubstitutor) SubstituteOrNull(c Context, t TypeId) (TypeId, bool) {
	return abstractSubstituteOrNull(s, s, c, t)
}
func (s *funcSubstitutor) SubstituteArgument(c Context, p Projection, _ int) (Projection, bool) {
	return abstractSubstituteArgument(s, c, p)
}
func (s *funcSubstitutor) IsEmpty() bool { return false }

// StubTypesToTypeVariablesSubstitutor is createSubstitutionFromSubtypingStubTypesToTypeVariables().
var StubTypesToTypeVariablesSubstitutor Substitutor = &funcSubstitutor{func(_ Substitutor, c Context, t TypeId) (TypeId, bool) {
	if v, forSubtyping, ok := t.Stub(); ok && forSubtyping {
		return c.WithNullabilityOf(TypeVariableType(v, false), t), true
	}
	return 0, false
}}

// RemoveTypeVariableTypesToTypeParameters is removeTypeVariableTypes(typeContext,
// TypeVariableReplacement.TypeParameter): type variables become their type parameters, others
// error types.
func RemoveTypeVariableTypesToTypeParameters(c Context, t TypeId) TypeId {
	return SubstituteOrSelf(typeVariableTypeRemovingSubstitutor, c, t)
}

var typeVariableTypeRemovingSubstitutor Substitutor = &funcSubstitutor{func(_ Substitutor, c Context, t TypeId) (TypeId, bool) {
	if t.Kind() != KTypeVariable {
		return 0, false
	}
	if p := t.TypeVar().Data().OriginalTypeParameter; p != 0 {
		return WithAttributes(TypeParameterType(p, t.IsMarkedNullable()), Attributes(t)), true
	}
	// ConeUnknownLambdaParameterTypeDiagnostic
	return ErrorType(ErrorKind{Tag: ErrOther, Text: "Unknown lambda parameter type"}), true
}}

// RemoveTypeVariableTypesToErrors is removeTypeVariableTypes(typeContext,
// TypeVariableReplacement.ErrorType, skipped): variables of type parameters become uninferred
// error types of their parameter, others error types of an unknown lambda parameter or return
// type (by the variable's name: returnTypeVariableName); variables in skipped stay.
func RemoveTypeVariableTypesToErrors(c Context, t TypeId, returnTypeVariableName string, skipped []TypeVarId) TypeId {
	s := &funcSubstitutor{func(self Substitutor, c Context, t TypeId) (TypeId, bool) {
		if t.IsDirect() && t.Kind() != KTypeVariable {
			return 0, false
		}
		d := t.Value()
		switch d.Kind {
		case KTypeVariable:
			for _, v := range skipped {
				if v == d.Var {
					return 0, false
				}
			}
			if p := d.Var.Data().OriginalTypeParameter; p != 0 {
				// ConeCannotInferTypeParameterType, isUninferredParameter = true
				delegated := WithAttributes(TypeParameterType(p, d.Nullable), Attributes(t))
				return ErrorTypeWith(ErrorKind{Tag: ErrUninferred, Param: p}, delegated, BoolUnknown), true
			}
			reason := "Unknown lambda parameter type"
			if d.Var.Data().DebugName.String() == returnTypeVariableName {
				reason = "Unknown lambda return type"
			}
			return ErrorType(ErrorKind{Tag: ErrOther, Text: reason}), true
		case KDefinitelyNotNull:
			// Tv & Any with Tv replaced by an uninferred type parameter stays definitely not null.
			sub := SubstituteOrSelf(self, c, d.Lower)
			if sd := sub.Value(); sd.Kind == KError && sd.Error().Tag == ErrUninferred {
				return DefinitelyNotNullType(sub), true
			}
		}
		return 0, false
	}}
	return SubstituteOrSelf(s, c, t)
}
