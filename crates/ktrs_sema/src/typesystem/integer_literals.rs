//! Port of compiler/fir/tree/src/org/jetbrains/kotlin/fir/types/ConeIntegerLiteralTypeImpl.kt,
//! compiler/fir/cones/.../ConeIntegerLiteralType.kt and compiler/fir/semantics.api/.../
//! ConeIntegerLiteralIntersector.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `possibleTypes` is a bitmask (see `IntegerLiteral::possible`); iterating the bits from low
//! to high yields upstream's list order (Int, Long, Byte, Short / UInt, ULong, UByte, UShort).

use smallvec::SmallVec;

use crate::standard::standard_class_ids;
use crate::types::{Args, Attrs, ErrorKind, IntegerLiteral, Projection, TypeId, TypeKind};

use super::type_utils::{self as tu, standard_types};

pub const INT: u8 = 1;
pub const LONG: u8 = 2;
pub const BYTE: u8 = 4;
pub const SHORT: u8 = 8;
pub const UINT: u8 = 16;
pub const ULONG: u8 = 32;
pub const UBYTE: u8 = 64;
pub const USHORT: u8 = 128;

fn type_of_bit(bit: u8) -> TypeId {
    let s = standard_types();
    match bit {
        INT => s.int,
        LONG => s.long,
        BYTE => s.byte,
        SHORT => s.short,
        UINT => s.uint,
        ULONG => s.ulong,
        UBYTE => s.ubyte,
        USHORT => s.ushort,
        _ => unreachable!(),
    }
}

fn bit_of_type(t: TypeId) -> Option<u8> {
    let TypeKind::Class { class, args, nullable: false } = t.kind() else { return None };
    if !args.is_empty() || !t.attrs().is_empty() {
        return None;
    }
    let ids = standard_class_ids();
    let c = *class;
    Some(if c == ids.int {
        INT
    } else if c == ids.long {
        LONG
    } else if c == ids.byte {
        BYTE
    } else if c == ids.short {
        SHORT
    } else if c == ids.uint {
        UINT
    } else if c == ids.ulong {
        ULONG
    } else if c == ids.ubyte {
        UBYTE
    } else if c == ids.ushort {
        USHORT
    } else {
        return None;
    })
}

/// `possibleTypes`.
pub fn possible_types(possible: u8) -> SmallVec<[TypeId; 4]> {
    (0..8).map(|i| 1u8 << i).filter(|b| possible & b != 0).map(type_of_bit).collect()
}

/// `ConeIntegerLiteralConstantTypeImpl.create(value, isUnsigned, isTypePresent)`.
pub fn create_constant(value: i64, is_unsigned: bool, mut is_type_present: impl FnMut(TypeId) -> bool) -> TypeId {
    let mut possible = 0u8;
    let in_range = |lo: i64, hi: i64| value >= lo && value <= hi;
    if is_unsigned {
        if in_range(0, u32::MAX as i64) {
            possible |= UINT;
        }
        possible |= ULONG;
        if in_range(0, u8::MAX as i64) {
            possible |= UBYTE;
        }
        if in_range(0, u16::MAX as i64) {
            possible |= USHORT;
        }
        if possible_types(possible).into_iter().any(|t| !is_type_present(t)) {
            return TypeId::error(ErrorKind::Other("Unsigned integers need stdlib".into()));
        }
    } else {
        if in_range(i32::MIN as i64, i32::MAX as i64) {
            possible |= INT;
        }
        possible |= LONG;
        if in_range(i8::MIN as i64, i8::MAX as i64) {
            possible |= BYTE;
        }
        if in_range(i16::MIN as i64, i16::MAX as i64) {
            possible |= SHORT;
        }
    }
    if possible.count_ones() == 1 {
        return type_of_bit(possible);
    }
    TypeId::of(TypeKind::IntegerLiteral { lit: IntegerLiteral { value, is_unsigned, is_operator_result: false, possible }, nullable: false })
}

/// `ConeIntegerConstantOperatorTypeImpl(isUnsigned, isMarkedNullable)`.
pub fn create_operator(is_unsigned: bool, nullable: bool) -> TypeId {
    let possible = if is_unsigned { UINT | ULONG } else { INT | LONG };
    TypeId::of(TypeKind::IntegerLiteral { lit: IntegerLiteral { value: 0, is_unsigned, is_operator_result: true, possible }, nullable })
}

/// `createSupertypeList(type)`.
pub fn supertypes(t: TypeId) -> SmallVec<[TypeId; 2]> {
    let TypeKind::IntegerLiteral { lit, .. } = t.kind() else { panic!("not an integer literal type: {:?}", t) };
    let ids = standard_class_ids();
    let comparable_super_type = TypeId::class(ids.comparable, smallvec::smallvec![Projection::In(t)], false);
    if !possible_types(lit.possible).iter().any(|p| tu::is_unsigned_type_or_nullable_unsigned_type(*p)) {
        smallvec::smallvec![TypeId::class(ids.number, Args::new(), false), comparable_super_type]
    } else {
        smallvec::smallvec![comparable_super_type]
    }
}

/// `ConeClassLikeType.withNullabilityAndAttributes(isMarkedNullable, attributes)`.
fn with_nullability_and_attributes(t: TypeId, nullable: bool, attrs: Attrs) -> TypeId {
    if t.is_marked_nullable() == nullable && *t.attrs() == attrs {
        return t;
    }
    match t.kind() {
        TypeKind::Error { .. } => t,
        _ => t.with_marked_nullable(nullable).with_attrs(attrs),
    }
}

/// `ConeIntegerLiteralType.getApproximatedType(expectedType)`.
pub fn get_approximated_type(t: TypeId, expected: Option<TypeId>) -> TypeId {
    let TypeKind::IntegerLiteral { lit, nullable } = *t.kind() else { panic!("not an integer literal type: {:?}", t) };
    let expected_for_approximation = expected
        .map(|e| e.lower_bound_if_flexible())
        .filter(|e| tu::is_class_like(*e))
        .map(|e| with_nullability_and_attributes(e, false, Attrs::default()));
    let possible = possible_types(lit.possible);
    let approximated = match expected_for_approximation {
        Some(e) if possible.contains(&e) => e,
        _ => possible[0],
    };
    // ILT attributes are always empty.
    with_nullability_and_attributes(approximated, nullable, Attrs::default())
}

/// `ConeKotlinType.approximateIntegerLiteralType(expectedType)`.
pub fn approximate_integer_literal_type(t: TypeId, expected: Option<TypeId>) -> TypeId {
    match *t.kind() {
        TypeKind::IntegerLiteral { .. } => get_approximated_type(t, expected),
        TypeKind::Flexible { lower, upper } => {
            // `approximateIntegerLiteralBounds`
            let new_lower = approximate_integer_literal_type(lower, expected);
            let new_upper = approximate_integer_literal_type(upper, expected);
            if new_lower != lower || new_upper != upper {
                return tu::new_flexible(new_lower.lower_bound_if_flexible(), new_upper.upper_bound_if_flexible());
            }
            t
        }
        _ => t,
    }
}

/// `ConeIntegerLiteralType.findCommonSuperType(types)`.
pub fn find_common_super_type(types: &[TypeId]) -> Option<TypeId> {
    let mut it = types.iter().copied();
    let first = it.next()?;
    it.try_fold(first, common_super_type)
}

fn common_super_type(left: TypeId, right: TypeId) -> Option<TypeId> {
    match (left.kind(), right.kind()) {
        (TypeKind::IntegerLiteral { .. }, TypeKind::IntegerLiteral { .. }) => {}
        (TypeKind::IntegerLiteral { .. }, _) => return common_super_type_between_integer_type_and_regular_type(left, right),
        (_, TypeKind::IntegerLiteral { .. }) => return common_super_type_between_integer_type_and_regular_type(right, left),
        _ => return None,
    }
    let (TypeKind::IntegerLiteral { lit: l, nullable }, TypeKind::IntegerLiteral { lit: r, .. }) = (left.kind(), right.kind()) else { unreachable!() };
    if !l.is_operator_result && !r.is_operator_result {
        // commonSuperTypeBetweenTwoConstantTypes
        let possible = l.possible & r.possible;
        return Some(TypeId::of(TypeKind::IntegerLiteral { lit: IntegerLiteral { possible, ..*l }, nullable: *nullable }));
    }
    if l.is_operator_result {
        return Some(left);
    }
    if r.is_operator_result {
        return Some(right);
    }
    None
}

fn common_super_type_between_integer_type_and_regular_type(integer_literal_type: TypeId, regular_type: TypeId) -> Option<TypeId> {
    let TypeKind::IntegerLiteral { lit, .. } = integer_literal_type.kind() else { unreachable!() };
    if possible_types(lit.possible).contains(&regular_type) {
        Some(regular_type)
    } else {
        None
    }
}

/// `ConeIntegerLiteralIntersector.findCommonIntersectionType(types)`.
pub fn find_common_intersection_type(types: &[TypeId]) -> Option<TypeId> {
    let mut it = types.iter().copied();
    let first = it.next()?;
    it.try_fold(first, fold)
}

fn fold(left: TypeId, right: TypeId) -> Option<TypeId> {
    match (left.kind(), right.kind()) {
        (TypeKind::IntegerLiteral { lit: l, .. }, TypeKind::IntegerLiteral { lit: r, .. }) => {
            if l.possible & r.possible == r.possible {
                Some(right)
            } else if l.possible & r.possible == l.possible {
                Some(left)
            } else {
                None
            }
        }
        (TypeKind::IntegerLiteral { lit, .. }, _) => contains_possible(lit.possible, right).then_some(right),
        (_, TypeKind::IntegerLiteral { lit, .. }) => contains_possible(lit.possible, left).then_some(left),
        _ => None,
    }
}

fn contains_possible(possible: u8, t: TypeId) -> bool {
    bit_of_type(t).is_some_and(|b| possible & b != 0)
}
