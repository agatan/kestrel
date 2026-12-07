package typesystem

// Port of crates/kestrel_sema/src/typesystem/integer_literals.rs (ConeIntegerLiteralTypeImpl.kt,
// ConeIntegerLiteralType.kt and ConeIntegerLiteralIntersector.kt of the Kotlin project, Apache
// License 2.0). possibleTypes is a bitmask; bits from low to high are upstream's list order.

import (
	"math"
	"math/bits"

	. "github.com/agatan/kestrel/internal/sema"
)

const (
	LitInt uint8 = 1 << iota
	LitLong
	LitByte
	LitShort
	LitUInt
	LitULong
	LitUByte
	LitUShort
)

func typeOfBit(b uint8) TypeId {
	s := standardTypes
	switch b {
	case LitInt:
		return s.Int
	case LitLong:
		return s.Long
	case LitByte:
		return s.Byte
	case LitShort:
		return s.Short
	case LitUInt:
		return s.UInt
	case LitULong:
		return s.ULong
	case LitUByte:
		return s.UByte
	}
	return s.UShort
}

func bitOfType(t TypeId) (uint8, bool) {
	d := t.Value()
	if d.Kind != KClass || d.Nullable || len(d.Args()) > 0 || !d.Attrs().IsEmpty() {
		return 0, false
	}
	ids := StandardClassIDs()
	switch d.Class {
	case ids.Int:
		return LitInt, true
	case ids.Long:
		return LitLong, true
	case ids.Byte:
		return LitByte, true
	case ids.Short:
		return LitShort, true
	case ids.UInt:
		return LitUInt, true
	case ids.ULong:
		return LitULong, true
	case ids.UByte:
		return LitUByte, true
	case ids.UShort:
		return LitUShort, true
	}
	return 0, false
}

// PossibleIntegerLiteralTypes is possibleTypes.
func PossibleIntegerLiteralTypes(possible uint8) []TypeId {
	var out []TypeId
	for i := range 8 {
		if b := uint8(1) << i; possible&b != 0 {
			out = append(out, typeOfBit(b))
		}
	}
	return out
}

// CreateIntegerLiteralConstant is ConeIntegerLiteralConstantTypeImpl.create(value, isUnsigned,
// isTypePresent).
func CreateIntegerLiteralConstant(value int64, isUnsigned bool, isTypePresent func(TypeId) bool) TypeId {
	var possible uint8
	in := func(lo, hi int64) bool { return value >= lo && value <= hi }
	if isUnsigned {
		if in(0, math.MaxUint32) {
			possible |= LitUInt
		}
		possible |= LitULong
		if in(0, math.MaxUint8) {
			possible |= LitUByte
		}
		if in(0, math.MaxUint16) {
			possible |= LitUShort
		}
		for _, t := range PossibleIntegerLiteralTypes(possible) {
			if !isTypePresent(t) {
				return ErrorType(ErrorKind{Tag: ErrOther, Text: "Unsigned integers need stdlib"})
			}
		}
	} else {
		if in(math.MinInt32, math.MaxInt32) {
			possible |= LitInt
		}
		possible |= LitLong
		if in(math.MinInt8, math.MaxInt8) {
			possible |= LitByte
		}
		if in(math.MinInt16, math.MaxInt16) {
			possible |= LitShort
		}
	}
	if bits.OnesCount8(possible) == 1 {
		return typeOfBit(possible)
	}
	return IntegerLiteralType(IntegerLiteral{Value: value, IsUnsigned: isUnsigned, Possible: possible}, false)
}

// CreateIntegerLiteralOperator is ConeIntegerConstantOperatorTypeImpl(isUnsigned, isMarkedNullable).
func CreateIntegerLiteralOperator(isUnsigned, nullable bool) TypeId {
	possible := LitInt | LitLong
	if isUnsigned {
		possible = LitUInt | LitULong
	}
	return IntegerLiteralType(IntegerLiteral{IsUnsigned: isUnsigned, IsOperatorResult: true, Possible: possible}, nullable)
}

// IntegerLiteralSupertypes is createSupertypeList(type).
func IntegerLiteralSupertypes(t TypeId) []TypeId {
	d := t.Value()
	if d.Kind != KIntegerLiteral {
		panic("not an integer literal type: " + RenderType(t))
	}
	ids := StandardClassIDs()
	comparable := ClassType(ids.Comparable, []Projection{InOf(t)}, false)
	for _, p := range PossibleIntegerLiteralTypes(d.Lit.Possible) {
		if IsUnsignedTypeOrNullableUnsignedType(p) {
			return []TypeId{comparable}
		}
	}
	return []TypeId{ClassType(ids.Number, nil, false), comparable}
}

// withNullabilityAndAttributes is ConeClassLikeType.withNullabilityAndAttributes.
func withNullabilityAndAttributes(t TypeId, nullable bool, a Attrs) TypeId {
	if t.IsMarkedNullable() == nullable && t.Attrs().Equal(&a) {
		return t
	}
	if t.IsError() {
		return t
	}
	return t.WithMarkedNullable(nullable).WithAttrs(&a)
}

// GetApproximatedIntegerLiteralType is ConeIntegerLiteralType.getApproximatedType(expectedType)
// (expected 0: none).
func GetApproximatedIntegerLiteralType(t TypeId, expected TypeId) TypeId {
	d := t.Value()
	if d.Kind != KIntegerLiteral {
		panic("not an integer literal type: " + RenderType(t))
	}
	possible := PossibleIntegerLiteralTypes(d.Lit.Possible)
	approximated := possible[0]
	if expected != 0 {
		if e := expected.LowerBoundIfFlexible(); IsClassLike(e) {
			if e = withNullabilityAndAttributes(e, false, Attrs{}); containsType(possible, e) {
				approximated = e
			}
		}
	}
	// ILT attributes are always empty.
	return withNullabilityAndAttributes(approximated, d.Nullable, Attrs{})
}

// ApproximateIntegerLiteralType is ConeKotlinType.approximateIntegerLiteralType(expectedType).
func ApproximateIntegerLiteralType(t TypeId, expected TypeId) TypeId {
	d := t.Value()
	switch d.Kind {
	case KIntegerLiteral:
		return GetApproximatedIntegerLiteralType(t, expected)
	case KFlexible:
		// approximateIntegerLiteralBounds
		nl, nu := ApproximateIntegerLiteralType(d.Lower, expected), ApproximateIntegerLiteralType(d.Upper, expected)
		if nl != d.Lower || nu != d.Upper {
			return NewFlexible(nl.LowerBoundIfFlexible(), nu.UpperBoundIfFlexible())
		}
	}
	return t
}

// FindCommonIntegerLiteralSuperType is ConeIntegerLiteralType.findCommonSuperType(types).
func FindCommonIntegerLiteralSuperType(types []TypeId) (TypeId, bool) {
	if len(types) == 0 {
		return 0, false
	}
	acc := types[0]
	for _, t := range types[1:] {
		var ok bool
		if acc, ok = iltCommonSuperType(acc, t); !ok {
			return 0, false
		}
	}
	return acc, true
}

func iltCommonSuperType(left, right TypeId) (TypeId, bool) {
	l, r := left.Value(), right.Value()
	switch {
	case l.Kind == KIntegerLiteral && r.Kind == KIntegerLiteral:
	case l.Kind == KIntegerLiteral:
		return iltCommonSuperTypeWithRegular(left, right)
	case r.Kind == KIntegerLiteral:
		return iltCommonSuperTypeWithRegular(right, left)
	default:
		return 0, false
	}
	if !l.Lit.IsOperatorResult && !r.Lit.IsOperatorResult {
		// commonSuperTypeBetweenTwoConstantTypes
		lit := l.Lit
		lit.Possible = l.Lit.Possible & r.Lit.Possible
		return IntegerLiteralType(lit, l.Nullable), true
	}
	if l.Lit.IsOperatorResult {
		return left, true
	}
	return right, true
}

func iltCommonSuperTypeWithRegular(ilt, regular TypeId) (TypeId, bool) {
	if containsType(PossibleIntegerLiteralTypes(ilt.Value().Lit.Possible), regular) {
		return regular, true
	}
	return 0, false
}

// FindCommonIntegerLiteralIntersectionType is
// ConeIntegerLiteralIntersector.findCommonIntersectionType(types).
func FindCommonIntegerLiteralIntersectionType(types []TypeId) (TypeId, bool) {
	if len(types) == 0 {
		return 0, false
	}
	acc := types[0]
	for _, t := range types[1:] {
		var ok bool
		if acc, ok = iltFold(acc, t); !ok {
			return 0, false
		}
	}
	return acc, true
}

func iltFold(left, right TypeId) (TypeId, bool) {
	l, r := left.Value(), right.Value()
	switch {
	case l.Kind == KIntegerLiteral && r.Kind == KIntegerLiteral:
		if l.Lit.Possible&r.Lit.Possible == r.Lit.Possible {
			return right, true
		}
		if l.Lit.Possible&r.Lit.Possible == l.Lit.Possible {
			return left, true
		}
		return 0, false
	case l.Kind == KIntegerLiteral:
		return right, containsPossible(l.Lit.Possible, right)
	case r.Kind == KIntegerLiteral:
		return left, containsPossible(r.Lit.Possible, left)
	}
	return 0, false
}

func containsPossible(possible uint8, t TypeId) bool {
	b, ok := bitOfType(t)
	return ok && possible&b != 0
}
