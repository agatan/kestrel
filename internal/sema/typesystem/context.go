// Package typesystem is the cone type system: FIR's ConeTypeContext/ConeInferenceContext, the
// AbstractTypeChecker, substitution, capturing, intersection, common supertype calculation and
// type approximation (port of crates/kestrel_sema/src/typesystem). Classifier facts come from
// the symbol layer through Env.
package typesystem

// Port of crates/kestrel_sema/src/typesystem/context.rs (ConeTypeContext.kt,
// ConeInferenceContext.kt and the default methods of TypeSystemContext.kt of the Kotlin
// project, Apache License 2.0). kestrel only has cone types, so the context is concrete; methods
// keep the upstream names. Where upstream has a RigidTypeMarker and a KotlinTypeMarker
// overload that differ (type alias expansion), the rigid one is suffixed Rigid.

import (
	"fmt"

	. "github.com/agatan/kestrel/internal/sema"
)

// TCKind is the kind of a ConeTypeConstructorMarker.
type TCKind uint8

const (
	// TCClass is ConeClassLikeLookupTag (class, object, type alias).
	TCClass TCKind = iota
	// TCError is ConeClassLikeErrorLookupTag (one per error type, by its id).
	TCError
	// TCTypeParameter is ConeTypeParameterLookupTag.
	TCTypeParameter
	// TCTypeVariable is ConeTypeVariableTypeConstructor.
	TCTypeVariable
	// TCCaptured is ConeCapturedTypeConstructor.
	TCCaptured
	// TCIntersection is a ConeIntersectionType (its own constructor).
	TCIntersection
	// TCIntegerLiteral is a ConeIntegerLiteralType normalized as upstream equality sees it.
	TCIntegerLiteral
	// TCStub is ConeStubTypeConstructor.
	TCStub
)

// TypeConstructor is a ConeTypeConstructorMarker (comparable).
type TypeConstructor struct {
	Kind         TCKind
	Class        ClassId
	Param        TypeParamId
	Var          TypeVarId
	Captured     CapturedConstructorId
	Type         TypeId // TCIntersection, TCIntegerLiteral
	ErrorID      uint32
	ForSubtyping bool // TCStub
}

func ClassConstructor(c ClassId) TypeConstructor { return TypeConstructor{Kind: TCClass, Class: c} }

func (c TypeConstructor) String() string {
	switch c.Kind {
	case TCClass:
		return "Class(" + c.Class.String() + ")"
	case TCError:
		return fmt.Sprintf("Error(%d)", c.ErrorID)
	case TCTypeParameter:
		return fmt.Sprintf("TypeParameter(TypeParamId(%d))", c.Param)
	case TCTypeVariable:
		return fmt.Sprintf("TypeVariable(TypeVarId(%d))", c.Var)
	case TCCaptured:
		return fmt.Sprintf("Captured(CapturedConstructorId(%d))", c.Captured)
	case TCIntersection:
		return "Intersection(" + RenderType(c.Type) + ")"
	case TCIntegerLiteral:
		return "IntegerLiteral(" + RenderType(c.Type) + ")"
	}
	return fmt.Sprintf("Stub { var: TypeVarId(%d), for_subtyping: %v }", c.Var, c.ForSubtyping)
}

// Context is the type system context: session.typeContext (a ConeInferenceContext).
type Context struct{ Env Env }

func NewContext(env Env) Context { return Context{env} }

func (c Context) Supports(f LanguageFeature) bool { return c.Env.SupportsFeature(f) }

// ------------------------------------------------------------------ builtins

func (c Context) NullableNothingType() TypeId { return standardTypes.NullableNothing }
func (c Context) NullableAnyType() TypeId     { return standardTypes.NullableAny }
func (c Context) NothingType() TypeId         { return standardTypes.Nothing }
func (c Context) AnyType() TypeId             { return standardTypes.Any }

// ------------------------------------------------------------------ type kinds

// AsRigidType is KotlinTypeMarker.asRigidType(): expands class-like types; false for flexible
// types.
func (c Context) AsRigidType(t TypeId) (TypeId, bool) {
	switch t.Kind() {
	case KClass:
		return c.FullyExpandedType(t), true
	case KFlexible, KDynamic:
		return 0, false
	}
	return t, true
}

func (c Context) asRigidOrSelf(t TypeId) TypeId {
	if r, ok := c.AsRigidType(t); ok {
		return r
	}
	return t
}

func (c Context) IsRigidType(t TypeId) bool { _, _, f := FlexibleBounds(t); return !f }
func (c Context) IsFlexible(t TypeId) bool  { _, _, f := FlexibleBounds(t); return f }

// IsError is KotlinTypeMarker.isError().
func (c Context) IsError(t TypeId) bool {
	if t.IsDirect() {
		return false
	}
	d := t.Data()
	switch d.Kind {
	case KError:
		return true
	case KDefinitelyNotNull:
		return d.Lower.IsError()
	}
	return false
}

func (c Context) IsUninferredParameter(t TypeId) bool {
	if t.IsDirect() {
		return false
	}
	d := t.Data()
	return d.Kind == KError && d.Error().Tag == ErrUninferred
}

func (c Context) IsDynamic(t TypeId) bool { return IsDynamic(t) }

func (c Context) IsCapturedDynamic(t TypeId) bool {
	r, ok := c.AsRigidType(t)
	if !ok {
		return false
	}
	cc, ok := c.AsCapturedTypeUnwrappingDnn(r)
	if !ok {
		return false
	}
	p := cc.Data().Projection
	return p.Kind != ProjStar && IsDynamic(p.Type)
}

func (c Context) IsRawType(t TypeId) bool { return IsRaw(t) }

// LowerBound is FlexibleTypeMarker.lowerBound().
func (c Context) LowerBound(t TypeId) TypeId {
	l, _, ok := FlexibleBounds(t)
	if !ok {
		panic("LowerBound of a non-flexible type")
	}
	return l
}

func (c Context) UpperBound(t TypeId) TypeId {
	_, u, ok := FlexibleBounds(t)
	if !ok {
		panic("UpperBound of a non-flexible type")
	}
	return u
}

// LowerBoundIfFlexible is KotlinTypeMarker.lowerBoundIfFlexible().
func (c Context) LowerBoundIfFlexible(t TypeId) TypeId {
	if l, _, ok := FlexibleBounds(t); ok {
		return l
	}
	return c.asRigidOrSelf(t)
}

func (c Context) UpperBoundIfFlexible(t TypeId) TypeId {
	if _, u, ok := FlexibleBounds(t); ok {
		return u
	}
	return c.asRigidOrSelf(t)
}

// AsCapturedType is SimpleTypeMarker.asCapturedType() (no DNN unwrapping).
func (c Context) AsCapturedType(t TypeId) (CapturedConstructorId, bool) {
	if t.IsDirect() {
		return 0, false
	}
	if d := t.Data(); d.Kind == KCaptured {
		return d.Constructor, true
	}
	return 0, false
}

func (c Context) AsCapturedTypeUnwrappingDnn(t TypeId) (CapturedConstructorId, bool) {
	return c.AsCapturedType(c.OriginalIfDefinitelyNotNullable(t))
}

// RigidAsCapturedTypeUnwrappingDnn is asRigidType()?.asCapturedTypeUnwrappingDnn() (an alias
// never expands to a captured type, so no expansion is needed).
func (c Context) RigidAsCapturedTypeUnwrappingDnn(t TypeId) (CapturedConstructorId, bool) {
	if _, _, f := FlexibleBounds(t); f {
		return 0, false
	}
	return c.AsCapturedTypeUnwrappingDnn(t)
}

func (c Context) IsCapturedType(t TypeId) bool {
	_, ok := c.RigidAsCapturedTypeUnwrappingDnn(t)
	return ok
}

// AsDefinitelyNotNullType returns the original type.
func (c Context) AsDefinitelyNotNullType(t TypeId) (TypeId, bool) {
	if t.IsDirect() {
		return 0, false
	}
	if d := t.Data(); d.Kind == KDefinitelyNotNull {
		return d.Lower, true
	}
	return 0, false
}

func (c Context) OriginalIfDefinitelyNotNullable(t TypeId) TypeId {
	if o, ok := c.AsDefinitelyNotNullType(t); ok {
		return o
	}
	return t
}

func (c Context) IsDefinitelyNotNullType(t TypeId) bool { return t.Kind() == KDefinitelyNotNull }

// IsMarkedNullable is KotlinTypeMarker.isMarkedNullable() (fullyExpandedType().isMarkedNullable).
func (c Context) IsMarkedNullable(t TypeId) bool { return IsMarkedNullable(c.FullyExpandedType(t)) }

// WithNullabilityRigid is RigidTypeMarker.withNullability (expands first).
func (c Context) WithNullabilityRigid(t TypeId, nullable bool) TypeId {
	return c.WithNullability(c.FullyExpandedType(t), nullable)
}

func (c Context) HasFlexibleNullability(t TypeId) bool {
	return c.IsMarkedNullable(c.LowerBoundIfFlexible(t)) != c.IsMarkedNullable(c.UpperBoundIfFlexible(t))
}

func (c Context) IsFlexibleWithDifferentTypeConstructors(t TypeId) bool {
	return c.TypeConstructorRigid(c.LowerBoundIfFlexible(t)) != c.TypeConstructorRigid(c.UpperBoundIfFlexible(t))
}

// ------------------------------------------------------------------ constructors

// TypeConstructorRigid is RigidTypeMarker.typeConstructor() (no expansion).
func (c Context) TypeConstructorRigid(t TypeId) TypeConstructor {
	switch t.Tag() {
	case TypeIdTagTypeVariable:
		return TypeConstructor{Kind: TCTypeVariable, Var: t.TypeVar()}
	case TypeIdTagStub:
		v, forSubtyping, _ := t.Stub()
		return TypeConstructor{Kind: TCStub, Var: v, ForSubtyping: forSubtyping}
	}
	d := t.Value()
	switch d.Kind {
	case KClass:
		return ClassConstructor(d.Class)
	case KError:
		return TypeConstructor{Kind: TCError, ErrorID: d.ErrorID}
	case KTypeParameter:
		return TypeConstructor{Kind: TCTypeParameter, Param: d.Param}
	case KCaptured:
		return TypeConstructor{Kind: TCCaptured, Captured: d.Constructor}
	case KTypeVariable:
		return TypeConstructor{Kind: TCTypeVariable, Var: d.Var}
	case KIntersection:
		return TypeConstructor{Kind: TCIntersection, Type: t}
	case KStub:
		return TypeConstructor{Kind: TCStub, Var: d.Var, ForSubtyping: d.ForSubtyping}
	case KDefinitelyNotNull, KFlexible, KDynamic:
		return c.TypeConstructorRigid(d.Lower)
	case KIntegerLiteral:
		lit := d.Lit
		lit.Value = 0
		return TypeConstructor{Kind: TCIntegerLiteral, Type: IntegerLiteralType(lit, d.Nullable)}
	}
	panic("unreachable")
}

// TypeConstructor is KotlinTypeMarker.typeConstructor().
func (c Context) TypeConstructor(t TypeId) TypeConstructor {
	if l, _, ok := FlexibleBounds(t); ok {
		return c.TypeConstructorRigid(l)
	}
	return c.TypeConstructorRigid(c.asRigidOrSelf(t))
}

// NonClassTypeConstructor is TypeConstructor for checks against constructors a type alias
// expansion cannot produce (type variables, stubs, type parameters, captured, intersection,
// integer literal types): no class lookup. Not for class constructors.
func (c Context) NonClassTypeConstructor(t TypeId) TypeConstructor {
	if l, _, ok := FlexibleBounds(t); ok {
		return c.TypeConstructorRigid(l)
	}
	return c.TypeConstructorRigid(t)
}

func (c Context) IsIntegerLiteralTypeConstructor(tc TypeConstructor) bool {
	return tc.Kind == TCIntegerLiteral
}

func (c Context) IsIntegerLiteralConstantTypeConstructor(tc TypeConstructor) bool {
	return tc.Kind == TCIntegerLiteral && !tc.Type.Value().Lit.IsOperatorResult
}

func (c Context) IsIntegerConstantOperatorTypeConstructor(tc TypeConstructor) bool {
	return tc.Kind == TCIntegerLiteral && tc.Type.Value().Lit.IsOperatorResult
}

func (c Context) IsLocalType(tc TypeConstructor) bool {
	if tc.Kind != TCClass {
		return false
	}
	_, ok := c.Env.ClassInfo(tc.Class)
	return ok && tc.Class.IsLocal()
}

// IsAnonymous is TypeConstructorMarker.isAnonymous() (name == SpecialNames.ANONYMOUS).
func (c Context) IsAnonymous(tc TypeConstructor) bool {
	return tc.Kind == TCClass && tc.Class.ShortName() == KnownAnonymous
}

func (c Context) TypeVariableTypeParameter(v TypeVarId) TypeParamId {
	return v.Data().OriginalTypeParameter
}

func (c Context) IsIntegerLiteralType(t TypeId) bool { return t.Kind() == KIntegerLiteral }

func (c Context) PossibleIntegerTypes(t TypeId) []TypeId {
	if d := t.Value(); d.Kind == KIntegerLiteral {
		return PossibleIntegerLiteralTypes(d.Lit.Possible)
	}
	return nil
}

// FastCorrespondingSupertypes is GetCorrespondingSupertypes: the result may be the cache's
// shared slice and is read-only.
func (c Context) FastCorrespondingSupertypes(t TypeId, tc TypeConstructor) ([]TypeId, bool) {
	return GetCorrespondingSupertypes(c, t, tc)
}

// IsErrorConstructor is TypeConstructorMarker.isError(): always false for cone constructors.
func (c Context) IsErrorConstructor(TypeConstructor) bool { return false }

func (c Context) IsIntersection(tc TypeConstructor) bool { return tc.Kind == TCIntersection }

// IsClassTypeConstructor: class-like lookup tags (incl. error ones) and stub types.
func (c Context) IsClassTypeConstructor(tc TypeConstructor) bool {
	return tc.Kind == TCClass || tc.Kind == TCError || tc.Kind == TCStub
}

func (c Context) IsInterface(tc TypeConstructor) bool {
	if tc.Kind != TCClass {
		return false
	}
	i, ok := c.Env.ClassInfo(tc.Class)
	k, isClass := i.ClassKind()
	return ok && isClass && k == KindInterface
}

func (c Context) IsCapturedTypeConstructor(tc TypeConstructor) bool { return tc.Kind == TCCaptured }
func (c Context) IsTypeVariable(tc TypeConstructor) bool            { return tc.Kind == TCTypeVariable }

func (c Context) GetTypeParameterClassifier(tc TypeConstructor) (TypeParamId, bool) {
	return tc.Param, tc.Kind == TCTypeParameter
}

func (c Context) IsTypeParameterTypeConstructor(tc TypeConstructor) bool {
	return tc.Kind == TCTypeParameter
}

func (c Context) IsClassWithId(tc TypeConstructor, id ClassId) bool {
	return tc == ClassConstructor(id)
}

func (c Context) IsAnyConstructor(tc TypeConstructor) bool {
	return c.IsClassWithId(tc, StandardClassIDs().Any)
}

func (c Context) IsNothingConstructor(tc TypeConstructor) bool {
	return c.IsClassWithId(tc, StandardClassIDs().Nothing)
}

func (c Context) IsNonErrorConstructor(tc TypeConstructor) bool {
	return c.IsClassWithId(tc, StandardClassIDs().NonError)
}

func (c Context) IsRichErrorConstructor(tc TypeConstructor) bool {
	return c.IsClassWithId(tc, StandardClassIDs().RichError)
}

func (c Context) IsArrayConstructor(tc TypeConstructor) bool {
	return c.IsClassWithId(tc, StandardClassIDs().Array)
}

// IsRichErrorClass: rich errors are not modeled yet.
func (c Context) IsRichErrorClass(TypeConstructor) bool { return false }

func (c Context) ParametersCount(tc TypeConstructor) int {
	if tc.Kind == TCClass {
		return len(c.Env.ClassTypeParameters(tc.Class))
	}
	return 0
}

func (c Context) GetParameter(tc TypeConstructor, index int) TypeParamId {
	if tc.Kind == TCClass {
		return c.Env.ClassTypeParameters(tc.Class)[index]
	}
	panic("Unexpected FirClassLikeSymbol for " + tc.String())
}

func (c Context) GetParameters(tc TypeConstructor) []TypeParamId {
	if tc.Kind == TCClass {
		return c.Env.ClassTypeParameters(tc.Class)
	}
	return nil
}

// Supertypes is TypeConstructorMarker.supertypes() (never modify the result).
func (c Context) Supertypes(tc TypeConstructor) []TypeId {
	switch tc.Kind {
	case TCStub:
		return []TypeId{standardTypes.NullableAny}
	case TCTypeVariable:
		return nil
	case TCTypeParameter:
		return c.Env.TypeParameterBounds(tc.Param)
	case TCClass:
		if s, ok := c.Env.ClassSupertypes(tc.Class); ok {
			return s
		}
		return []TypeId{standardTypes.Any}
	case TCError:
		// An error lookup tag has no symbol.
		return []TypeId{standardTypes.Any}
	case TCCaptured:
		return tc.Captured.Supertypes()
	case TCIntersection:
		return tc.Type.Data().Types()
	}
	return IntegerLiteralSupertypes(tc.Type)
}

func (c Context) ParameterVariance(p TypeParamId) Variance { return p.Variance() }

func (c Context) UpperBoundCount(p TypeParamId) int { return len(c.Env.TypeParameterBounds(p)) }

func (c Context) GetUpperBound(p TypeParamId, index int) TypeId {
	return c.Env.TypeParameterBounds(p)[index]
}

func (c Context) GetUpperBounds(p TypeParamId) []TypeId { return c.Env.TypeParameterBounds(p) }

func (c Context) GetRepresentativeUpperBound(p TypeParamId) TypeId {
	if b := c.Env.TypeParameterBounds(p); len(b) > 0 {
		return b[0]
	}
	return standardTypes.NullableAny
}

// HasRecursiveBounds is hasRecursiveBounds(selfConstructor); self nil for none.
func (c Context) HasRecursiveBounds(p TypeParamId, self *TypeConstructor) bool {
	own := TypeConstructor{Kind: TCTypeParameter, Param: p}
	for _, bound := range c.Env.TypeParameterBounds(p) {
		if c.Contains(bound, func(x TypeId) bool { return c.TypeConstructor(x) == own }) &&
			(self == nil || c.TypeConstructor(bound) == *self) {
			return true
		}
	}
	return false
}

func (c Context) AreEqualTypeConstructors(a, b TypeConstructor) bool { return a == b }

func (c Context) IsDenotable(tc TypeConstructor) bool {
	return tc.Kind == TCClass || tc.Kind == TCTypeParameter
}

func (c Context) IsCommonFinalClassConstructor(tc TypeConstructor) bool {
	if tc.Kind != TCClass {
		return false
	}
	info, ok := c.Env.ClassInfo(tc.Class)
	if !ok {
		return false
	}
	switch info.Like.Tag {
	case LikeAnonymousObject:
		return true
	case LikeClass:
		k := info.Like.Class
		return info.Modality() == Final && k != KindEnumEntry && k != KindAnnotationClass
	}
	return false
}

func (c Context) IsFinalClassConstructor(tc TypeConstructor) bool {
	if tc.Kind != TCClass {
		return false
	}
	info, ok := c.Env.ClassInfo(tc.Class)
	if !ok {
		return false
	}
	switch info.Like.Tag {
	case LikeAnonymousObject:
		return true
	case LikeClass:
		return info.Modality() == Final
	}
	return false
}

// ------------------------------------------------------------------ arguments

func (c Context) ArgumentsCount(t TypeId) int { return len(t.TypeArguments()) }

// GetArgument is getArgument(index): a star projection out of range.
func (c Context) GetArgument(t TypeId, index int) Projection {
	if args := t.TypeArguments(); index < len(args) {
		return args[index]
	}
	return StarProjection
}

func (c Context) GetArgumentOrNull(t TypeId, index int) (Projection, bool) {
	if args := t.TypeArguments(); index < len(args) {
		return args[index], true
	}
	return Projection{}, false
}

// ProjectionVariance is TypeArgumentMarker.getVariance().
func (c Context) ProjectionVariance(p Projection) Variance {
	v, ok := p.Variance()
	if !ok {
		panic("Nekorrektno (c) Stas: variance of a star projection")
	}
	return v
}

func (c Context) IdenticalArguments(a, b TypeId) bool {
	return projectionsEqual(a.TypeArguments(), b.TypeArguments())
}

func (c Context) CreateTypeArgument(t TypeId, v Variance) Projection {
	switch v {
	case In:
		return InOf(t)
	case Out:
		return OutOf(t)
	}
	return InvariantOf(t)
}

func (c Context) CreateStarProjection() Projection { return StarProjection }

// ------------------------------------------------------------------ captured types

func (c Context) CaptureStatus(cc CapturedConstructorId) CaptureStatus {
	return cc.Data().CaptureStatus
}
func (c Context) Projection(cc CapturedConstructorId) Projection { return cc.Data().Projection }
func (c Context) LowerType(cc CapturedConstructorId) TypeId      { return cc.Data().LowerType }
func (c Context) CapturedTypeParameter(cc CapturedConstructorId) TypeParamId {
	return cc.Data().TypeParameter
}

// CreateCapturedType is createCapturedType(projection, supertypes, lowerType, captureStatus).
func (c Context) CreateCapturedType(p Projection, supertypes []TypeId, lower TypeId, status CaptureStatus) TypeId {
	return NewCapturedTypeWithSupertypes(p, supertypes, lower, status)
}

// HasRawSuperTypeRecursive is hasRawSuperTypeRecursive().
func (c Context) HasRawSuperTypeRecursive(cc CapturedConstructorId) bool {
	return c.hasRawSuperTypeInternal(cc, map[TypeId]struct{}{})
}

func (c Context) hasRawSuperTypeInternal(cc CapturedConstructorId, seen map[TypeId]struct{}) bool {
	if !cc.HasSupertypes() {
		return false
	}
	for _, s := range cc.Supertypes() {
		if IsRaw(s) || c.Contains(s, func(x TypeId) bool {
			d := x.Value()
			if d.Kind != KCaptured {
				return false
			}
			if _, ok := seen[x]; ok {
				return false
			}
			seen[x] = struct{}{}
			return c.hasRawSuperTypeInternal(d.Constructor, seen)
		}) {
			return true
		}
	}
	return false
}

// ------------------------------------------------------------------ predicates

// IsNullableType is KotlinTypeMarker.isNullableType() (canBeNull).
func (c Context) IsNullableType(t TypeId) bool { return c.CanBeNull(t, true) }

func (c Context) IsNullableAnyMarker(t TypeId) bool {
	return c.IsAnyConstructor(c.TypeConstructor(t)) && c.IsNullableType(t)
}

func (c Context) IsNothingMarker(t TypeId) bool {
	return c.IsNothingConstructor(c.TypeConstructor(t)) && !c.IsNullableType(t)
}

func (c Context) IsNullableNothingMarker(t TypeId) bool {
	return c.IsNothingConstructor(c.TypeConstructor(t)) && c.IsNullableType(t)
}

func (c Context) IsFlexibleNothing(t TypeId) bool {
	l, u, ok := FlexibleBounds(t)
	return ok && c.IsNothingMarker(l) && c.IsNullableNothingMarker(u)
}

func (c Context) IsClassType(t TypeId) bool {
	return c.IsClassTypeConstructor(c.TypeConstructorRigid(t))
}

func (c Context) IsSingleClassifierType(t TypeId) bool {
	if c.IsError(t) {
		return false
	}
	switch t.Kind() {
	case KTypeVariable, KIntersection, KFlexible, KDynamic:
		return false
	}
	return true
}

func (c Context) IsPrimitiveType(t TypeId) bool { return IsPrimitive(t) }
func (c Context) IsStubType(t TypeId) bool      { return t.Kind() == KStub }

func (c Context) IsStubTypeForVariableInSubtyping(t TypeId) bool {
	d := t.Value()
	return d.Kind == KStub && d.ForSubtyping
}

// IsStubTypeForBuilderInference: PCLA does not use stub types for builder inference.
func (c Context) IsStubTypeForBuilderInference(TypeId) bool { return false }

func (c Context) IsTypeVariableType(t TypeId) bool { return t.Kind() == KTypeVariable }

func (c Context) CanHaveUndefinedNullability(t TypeId) bool {
	k := t.Kind()
	return k == KCaptured || k == KTypeVariable || k == KTypeParameter
}

func (c Context) IsExtensionFunction(t TypeId) bool {
	return Attributes(t).Flags&AttrExtensionFunctionType != 0
}

func (c Context) IsUnit(t TypeId) bool {
	return c.TypeConstructor(t) == ClassConstructor(StandardClassIDs().Unit) && !IsMarkedOrFlexiblyNullable(t)
}

func (c Context) HasExactAnnotation(t TypeId) bool   { return Attributes(t).Flags&AttrExact != 0 }
func (c Context) HasNoInferAnnotation(t TypeId) bool { return Attributes(t).Flags&AttrNoInfer != 0 }
func (c Context) HasEnhancedNullability(t TypeId) bool {
	return HasEnhancedNullability(t)
}

func (c Context) IsSignedOrUnsignedNumberType(t TypeId) bool {
	switch t.Kind() {
	case KIntegerLiteral:
		return true
	case KClass:
		return IsPrimitiveNumberOrUnsignedNumberType(t)
	}
	return false
}

// ------------------------------------------------------------------ construction

func (c Context) MakeDefinitelyNotNullOrNotNull(t TypeId, preserveAttributes bool) TypeId {
	return c.MakeConeTypeDefinitelyNotNullOrNotNull(t, false, preserveAttributes)
}

func (c Context) CreateFlexibleType(lower, upper TypeId) TypeId {
	return c.ConeFlexibleOrSimpleType(lower, upper, false)
}

func (c Context) CreateTrivialFlexibleTypeOrSelf(t TypeId) TypeId {
	if c.IsRigidType(t) && !IsMarkedNullable(t) && !t.IsError() {
		return c.ToTrivialFlexibleType(t)
	}
	return t
}

func (c Context) IsTriviallyFlexible(t TypeId) bool { return IsTrivialFlexible(t) }

func (c Context) MakeLowerBoundDefinitelyNotNullOrNotNull(t TypeId) TypeId {
	l, u, ok := FlexibleBounds(t)
	if !ok {
		panic("MakeLowerBoundDefinitelyNotNullOrNotNull: not flexible")
	}
	return NewFlexible(c.MakeConeTypeDefinitelyNotNullOrNotNull(l, false, true), u)
}

// CreateSimpleType is createSimpleType(constructor, arguments, nullable, isExtensionFunction,
// contextParameterCount, attributes); attrs nil for none.
func (c Context) CreateSimpleType(tc TypeConstructor, arguments []Projection, nullable, isExtensionFunction bool, contextParameterCount uint8, attrs *Attrs) TypeId {
	var a Attrs
	if attrs != nil {
		a = *attrs
	}
	if isExtensionFunction || contextParameterCount > 0 {
		if tc.Kind != TCClass && tc.Kind != TCError {
			panic("CreateSimpleType: extension function type of " + tc.String())
		}
		if isExtensionFunction {
			a.Flags |= AttrExtensionFunctionType
		}
		if contextParameterCount > 0 {
			a.ContextFunctionTypeParams = contextParameterCount
		}
	}
	switch tc.Kind {
	case TCClass:
		return ClassTypeWithAttrs(tc.Class, arguments, nullable, &a)
	case TCTypeParameter:
		return TypeParameterType(tc.Param, false).WithMarkedNullable(nullable).WithAttrs(&a)
	case TCIntersection:
		own := Attributes(tc.Type)
		if own.Equal(&a) {
			return tc.Type
		}
		return IntersectionMapTypes(tc.Type, func(x TypeId) TypeId { return WithAttributes(x, a) })
	}
	panic("Unsupported type constructor: " + tc.String())
}

// CreateErrorType is createErrorType(debugName, delegatedType).
func (c Context) CreateErrorType(debugName string, delegated TypeId) TypeId {
	return ErrorTypeWith(ErrorKind{Tag: ErrOther, Text: debugName}, delegated, BoolUnknown)
}

func (c Context) CreateUninferredType(tc TypeConstructor) TypeId {
	return ErrorType(ErrorKind{Tag: ErrOther, Text: "Uninferred type c: " + tc.String()})
}

func (c Context) ToErrorType(tc TypeConstructor) TypeId {
	if tc.Kind == TCClass {
		return c.CreateErrorType("Not found classifier: "+tc.Class.String(), 0)
	}
	return c.CreateErrorType("Unknown reason", 0)
}

// RemoveAnnotations drops all attributes (ConeInferenceContext).
func (c Context) RemoveAnnotations(t TypeId) TypeId { return WithAttributes(t, Attrs{}) }

func (c Context) RemoveExactAnnotation(t TypeId) TypeId {
	return WithAttributes(t, RemoveFlags(ptr(Attributes(t)), AttrExact))
}

func (c Context) ReplaceArguments(t TypeId, args []Projection) TypeId { return WithArguments(t, args) }

// ReplaceArgumentsBy is KotlinTypeMarker.replaceArguments(replacement).
func (c Context) ReplaceArgumentsBy(t TypeId, replacement func(Projection) Projection) TypeId {
	l, u, ok := FlexibleBounds(t)
	if !ok {
		return WithArgumentsBy(t, replacement)
	}
	return c.CreateFlexibleType(WithArgumentsBy(l, replacement), WithArgumentsBy(u, replacement))
}

func (c Context) ReplaceArgumentsDeeply(t TypeId, replacement func(Projection) Projection) TypeId {
	l, u, ok := FlexibleBounds(t)
	if !ok {
		return c.replaceArgumentsDeeplyRigid(t, replacement)
	}
	return c.CreateFlexibleType(c.replaceArgumentsDeeplyRigid(l, replacement), c.replaceArgumentsDeeplyRigid(u, replacement))
}

func (c Context) replaceArgumentsDeeplyRigid(t TypeId, replacement func(Projection) Projection) TypeId {
	return WithArgumentsBy(t, func(arg Projection) Projection {
		if arg.Kind == ProjStar {
			return arg
		}
		np := arg
		if c.ArgumentsCount(arg.Type) > 0 {
			np = ReplaceProjectionType(arg, c.ReplaceArgumentsDeeply(arg.Type, replacement))
		}
		return replacement(np)
	})
}

func (c Context) CreateTypeWithUpperBoundForIntersectionResult(first, second TypeId) TypeId {
	l := first.LowerBoundIfFlexible()
	if l.Kind() != KIntersection {
		panic("Expected type is intersection, found " + RenderType(first))
	}
	return IntersectionWithUpperBound(l, second)
}

func (c Context) GetUpperBoundForApproximationOfIntersectionType(t TypeId) TypeId {
	if d := t.Value(); d.Kind == KIntersection {
		return d.Upper
	}
	return 0
}

func (c Context) ConvertToNonRaw(t TypeId) TypeId { return ConvertToNonRawVersion(t) }

func (c Context) IntersectTypes(types []TypeId) TypeId { return IntersectTypes(c, types, 0) }

func (c Context) FindCommonIntegerLiteralTypesSuperType(types []TypeId) (TypeId, bool) {
	return FindCommonIntegerLiteralSuperType(types)
}

func (c Context) GetApproximatedIntegerLiteralType(tc TypeConstructor, expected TypeId) TypeId {
	if tc.Kind != TCIntegerLiteral {
		panic("not an integer literal type constructor: " + tc.String())
	}
	return GetApproximatedIntegerLiteralType(tc.Type, expected)
}

func (c Context) UnionTypeAttributes(types []TypeId) Attrs {
	acc := Attributes(types[0])
	for _, t := range types[1:] {
		acc = UnionAttrs(&acc, ptr(Attributes(t)))
	}
	return acc
}

func (c Context) ReplaceCustomAttributes(t TypeId, a *Attrs) TypeId {
	custom, _ := SplitCustom(a)
	_, keep := SplitCustom(ptr(Attributes(t)))
	return WithAttributes(t, AddAttrs(&custom, &keep))
}

func (c Context) SupportsImprovedVarianceInCst() bool { return c.Supports(ImprovedVarianceInCst) }

// ------------------------------------------------------------------ depth / contains

// TypeDepth is typeDepth().
func (c Context) TypeDepth(t TypeId) int {
	if t.IsDirect() {
		return 1 // no arguments
	}
	d := t.Data()
	switch d.Kind {
	case KFlexible, KDynamic:
		return max(c.TypeDepth(d.Lower), c.TypeDepth(d.Upper))
	case KDefinitelyNotNull:
		return c.TypeDepth(d.Lower)
	case KClass:
		if e := c.FullyExpandedType(t); e != t {
			return c.TypeDepth(e)
		}
	}
	return c.typeDepthOfArguments(t)
}

func (c Context) typeDepthOfArguments(t TypeId) int {
	m := 0
	for _, a := range t.TypeArguments() {
		cur := 1
		if a.Kind != ProjStar {
			cur = c.TypeDepth(a.Type)
		}
		m = max(m, cur)
	}
	return m + 1
}

func (c Context) TypeDepthForApproximation(t TypeId) int {
	if d := t.Value(); d.Kind == KCaptured {
		if p := d.Constructor.Data().Projection; p.Kind != ProjStar {
			return c.TypeDepth(p.Type)
		}
		return 1
	}
	return c.TypeDepth(t)
}

// Contains is KotlinTypeMarker.contains(predicate) (ConeInferenceContext.containsInternal).
func (c Context) Contains(t TypeId, predicate func(TypeId) bool) bool {
	if predicate(t) {
		return true
	}
	if l, u, ok := FlexibleBounds(t); ok {
		if c.Contains(l, predicate) {
			return true
		}
		if !IsTrivialFlexible(t) && c.Contains(u, predicate) {
			return true
		}
	}
	if t.IsDirect() {
		return false
	}
	d := t.Data()
	switch d.Kind {
	case KDefinitelyNotNull:
		if c.Contains(d.Lower, predicate) {
			return true
		}
	case KIntersection:
		for _, x := range d.Types() {
			if c.Contains(x, predicate) {
				return true
			}
		}
		return false
	case KCaptured:
		p := d.Constructor.Data().Projection
		return p.Kind != ProjStar && c.Contains(p.Type, predicate)
	}
	for _, a := range t.TypeArguments() {
		if a.Kind != ProjStar && c.Contains(a.Type, predicate) {
			return true
		}
	}
	return false
}

// SingleBestRepresentative is singleBestRepresentative().
func (c Context) SingleBestRepresentative(types []TypeId) (TypeId, bool) {
	if len(types) == 1 {
		return types[0], true
	}
	state := c.NewTypeCheckerState(true, true)
	for _, candidate := range types {
		all := true
		for _, other := range types {
			if candidate != other && !EqualTypes(state, candidate, other) {
				all = false
				break
			}
		}
		if all {
			return candidate, true
		}
	}
	return 0, false
}

// ------------------------------------------------------------------ type checker states

// NewTypeCheckerState is newTypeCheckerState(errorTypesEqualToAnything,
// stubTypesEqualToAnything, dnnTypesEqualToFlexible = false).
func (c Context) NewTypeCheckerState(errorTypesEqualToAnything, stubTypesEqualToAnything bool) *TypeCheckerState {
	return NewTypeCheckerState(c, errorTypesEqualToAnything, stubTypesEqualToAnything, false, NoHooks{})
}

// SubstitutionSupertypePolicy is substitutionSupertypePolicy(type).
func (c Context) SubstitutionSupertypePolicy(t TypeId) SupertypesPolicy {
	if c.ArgumentsCount(t) == 0 {
		return SupertypesPolicy{Kind: PolicyLowerIfFlexible}
	}
	var sub *ConeSubstitutorByMap
	if d := t.Value(); d.Kind == KClass {
		params := c.Env.ClassTypeParameters(d.Class)
		n := min(len(params), len(d.Args()))
		pairs := make([]ParamSubstitution, n)
		for i := range n {
			a := d.Args()[i]
			x := standardTypes.NullableAny
			if a.Kind != ProjStar {
				x = a.Type
			}
			pairs[i] = ParamSubstitution{params[i], x}
		}
		sub = CreateSubstitutorByMap(pairs, false)
	}
	return SupertypesPolicy{Kind: PolicySubstitute, Substitutor: sub}
}

func (c Context) TypeSubstitutorByTypeConstructor(m []ConstructorSubstitution) *ConeTypeSubstitutorByTypeConstructor {
	return NewConeTypeSubstitutorByTypeConstructor(m, false)
}

// CreateSubstitutorForSuperTypes is createSubstitutorForSuperTypes(baseType): ok false for
// null; a nil substitutor for an empty one.
func (c Context) CreateSubstitutorForSuperTypes(base TypeId) (*ConeSubstitutorByMap, bool) {
	if !IsLookupTagBased(base) {
		return nil, false
	}
	d := base.Value()
	if d.Kind != KClass {
		return nil, true
	}
	info, ok := c.Env.ClassInfo(d.Class)
	if !ok || info.Like.Tag != LikeClass {
		return nil, true
	}
	params := c.Env.ClassTypeParameters(d.Class)
	n := min(len(params), len(d.Args()))
	pairs := make([]ParamSubstitution, n)
	for i := range n {
		a := d.Args()[i]
		x := a.Type
		if a.Kind != ProjInvariant {
			x = ErrorType(ErrorKind{Tag: ErrOther, Text: "illegal projection usage"})
		}
		pairs[i] = ParamSubstitution{params[i], x}
	}
	return CreateSubstitutorByMap(pairs, false), true
}

// ------------------------------------------------------------------ function types

// FunctionTypeKind is ConeKotlinType.functionTypeKind(session).
func (c Context) FunctionTypeKind(t TypeId) (FunctionTypeKind, bool) {
	l := t.LowerBoundIfFlexible()
	if !IsClassLike(l) {
		return 0, false
	}
	if d := c.FullyExpandedType(l).Value(); d.Kind == KClass {
		return FunctionTypeKindOf(d.Class)
	}
	return 0, false
}

func (c Context) IsSomeFunctionType(t TypeId) bool { _, ok := c.FunctionTypeKind(t); return ok }

func (c Context) IsExtensionFunctionType(t TypeId) bool { return c.IsExtensionFunctionTypeCone(t) }

// IsTypeOrSubtypeOf is ConeKotlinType.isTypeOrSubtypeOf(predicate) (DFS over unsubstituted
// supertypes).
func (c Context) IsTypeOrSubtypeOf(t TypeId, predicate func(TypeId) bool) bool {
	if predicate(t) {
		return true
	}
	visited := map[TypeId]struct{}{}
	stack := []TypeId{t}
	for len(stack) > 0 {
		cur := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if _, ok := visited[cur]; ok {
			continue
		}
		visited[cur] = struct{}{}
		if cur != t && predicate(cur) {
			return true
		}
		supers := c.Supertypes(c.TypeConstructor(cur))
		for i := len(supers) - 1; i >= 0; i-- {
			stack = append(stack, supers[i])
		}
	}
	return false
}

func (c Context) IsBuiltinFunctionTypeOrSubtype(t TypeId) bool {
	return c.IsTypeOrSubtypeOf(t, func(x TypeId) bool { return c.IsSomeFunctionType(x.LowerBoundIfFlexible()) })
}

func (c Context) GetNonReflectFunctionTypeConstructor(n int, k FunctionTypeKind) TypeConstructor {
	return ClassConstructor(k.NonReflectKind().NumberedClassId(n))
}

func (c Context) GetReflectFunctionTypeConstructor(n int, k FunctionTypeKind) TypeConstructor {
	return ClassConstructor(k.ReflectKind().NumberedClassId(n))
}

func (c Context) ClassType(id ClassId, nullable bool) TypeId { return ClassType(id, nil, nullable) }
