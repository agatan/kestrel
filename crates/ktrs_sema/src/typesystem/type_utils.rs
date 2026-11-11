//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/TypeUtils.kt,
//! compiler/fir/cones/src/org/jetbrains/kotlin/fir/types/ConeTypeUtils.kt,
//! ConeBuiltinTypeUtils.kt and compiler/fir/semantics.api/.../resolve/TypeExpansionUtils.kt
//! (`fullyExpandedType`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Representation notes (see `types.rs`):
//! - `ConeFlexibleType` and `ConeDynamicType` are `TypeKind::Flexible`/`TypeKind::Dynamic`;
//!   a flexible type's attributes are its lower bound's (the `TypeData::attrs` of a flexible
//!   type are always empty).
//! - `ConeRawType` is a flexible type whose lower bound has the `RAW` attribute (what
//!   `ConeRawType.create` guarantees).
//! - `isTrivial` is not stored; a flexible type is trivial iff its upper bound is
//!   `lower.withNullability(true)`, which is how `toTrivialFlexibleType` builds it.

use std::borrow::Cow;
use std::sync::LazyLock;

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::name::ClassId;
use crate::standard::standard_class_ids;
use crate::types::{attr_flags, Args, Attrs, Projection, TypeData, TypeId, TypeKind};

use super::attrs;
use super::context::TypeContext;
use super::env::LanguageFeature;

/// `StandardTypes` (fir/tree Primitives.kt).
pub struct StandardTypes {
    pub boolean: TypeId,
    pub char: TypeId,
    pub byte: TypeId,
    pub short: TypeId,
    pub int: TypeId,
    pub long: TypeId,
    pub float: TypeId,
    pub double: TypeId,
    pub any: TypeId,
    pub nullable_any: TypeId,
    pub nothing: TypeId,
    pub nullable_nothing: TypeId,
    pub unit: TypeId,
    pub string: TypeId,
    pub ubyte: TypeId,
    pub ushort: TypeId,
    pub uint: TypeId,
    pub ulong: TypeId,
}

static STANDARD_TYPES: LazyLock<StandardTypes> = LazyLock::new(|| {
    let ids = standard_class_ids();
    let t = |c: ClassId, n: bool| TypeId::class(c, Args::new(), n);
    StandardTypes {
        boolean: t(ids.boolean, false),
        char: t(ids.char, false),
        byte: t(ids.byte, false),
        short: t(ids.short, false),
        int: t(ids.int, false),
        long: t(ids.long, false),
        float: t(ids.float, false),
        double: t(ids.double, false),
        any: t(ids.any, false),
        nullable_any: t(ids.any, true),
        nothing: t(ids.nothing, false),
        nullable_nothing: t(ids.nothing, true),
        unit: t(ids.unit, false),
        string: t(ids.string, false),
        ubyte: t(ids.ubyte, false),
        ushort: t(ids.ushort, false),
        uint: t(ids.uint, false),
        ulong: t(ids.ulong, false),
    }
});

#[inline]
pub fn standard_types() -> &'static StandardTypes {
    &STANDARD_TYPES
}

// ------------------------------------------------------------------ structural helpers

/// Bounds of a `ConeFlexibleType` (including `ConeDynamicType`).
#[inline]
pub fn flexible_bounds(t: TypeId) -> Option<(TypeId, TypeId)> {
    match *t.kind() {
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => Some((lower, upper)),
        _ => None,
    }
}

#[inline]
pub fn is_dynamic(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Dynamic { .. })
}

/// `this is ConeClassLikeType` (class types and error types).
#[inline]
pub fn is_class_like(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { .. } | TypeKind::Error { .. })
}

/// `this is ConeLookupTagBasedType`.
#[inline]
pub fn is_lookup_tag_based(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { .. } | TypeKind::Error { .. } | TypeKind::TypeParameter { .. })
}

/// `this is ConeSimpleKotlinType` (not flexible, not DNN).
#[inline]
pub fn is_simple(t: TypeId) -> bool {
    !matches!(t.kind(), TypeKind::Flexible { .. } | TypeKind::Dynamic { .. } | TypeKind::DefinitelyNotNull { .. })
}

/// `ConeKotlinType.isRaw()`.
pub fn is_raw(t: TypeId) -> bool {
    t.lower_bound_if_flexible().attrs().flags & attr_flags::RAW != 0
}

/// `this is ConeRawType`.
pub fn is_raw_flexible(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Flexible { .. }) && is_raw(t)
}

/// `ConeFlexibleType.isTrivial` (see the module docs): the upper bound is the nullable copy
/// of a not-null-marked lower bound, built either by `toTrivialFlexibleType` (attributes not
/// preserved) or by `mapTypesOrNull` (attributes preserved).
pub fn is_trivial_flexible(t: TypeId) -> bool {
    match *t.kind() {
        TypeKind::Flexible { lower, upper } => {
            !is_raw(t)
                && !lower.is_marked_nullable()
                && !matches!(lower.kind(), TypeKind::Intersection { .. } | TypeKind::DefinitelyNotNull { .. })
                && (upper == with_nullability_simple(lower, true, false) || upper == with_nullability_simple(lower, true, true))
        }
        _ => false,
    }
}

/// `ConeKotlinType.attributes`.
pub fn attributes(t: TypeId) -> Cow<'static, Attrs> {
    match t.kind() {
        TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => attributes(*lower),
        TypeKind::DefinitelyNotNull { original } => attributes(*original),
        TypeKind::Intersection { types, .. } => {
            let mut it = types.iter();
            let first = attributes(*it.next().expect("empty intersection"));
            let mut acc = first.into_owned();
            for x in it {
                acc = attrs::intersect(&acc, &attributes(*x));
            }
            Cow::Owned(acc)
        }
        // ConeIntegerLiteralType.attributes = Empty
        TypeKind::IntegerLiteral { .. } => Cow::Owned(Attrs::default()),
        _ => Cow::Borrowed(t.attrs()),
    }
}

/// `ConeKotlinType.typeArguments`.
#[inline]
pub fn type_arguments(t: TypeId) -> &'static [Projection] {
    t.type_arguments()
}

/// `ConeKotlinType.isMarkedNullable` (cone extension, does not expand type aliases).
pub fn is_marked_nullable(t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => is_marked_nullable(*lower) && is_marked_nullable(*upper),
        TypeKind::DefinitelyNotNull { .. } => false,
        TypeKind::Intersection { types, .. } => types.iter().all(|x| is_marked_nullable(*x)),
        _ => t.is_marked_nullable(),
    }
}

/// `ConeKotlinType.isMarkedOrFlexiblyNullable`.
pub fn is_marked_or_flexibly_nullable(t: TypeId) -> bool {
    match flexible_bounds(t) {
        Some((_, upper)) => is_marked_nullable(upper),
        None => is_marked_nullable(t),
    }
}

/// `ConeKotlinType.hasFlexibleMarkedNullability`.
pub fn has_flexible_marked_nullability(t: TypeId) -> bool {
    match flexible_bounds(t) {
        Some((lower, upper)) => is_marked_nullable(lower) != is_marked_nullable(upper),
        None => false,
    }
}

/// `ConeKotlinType.classId`.
#[inline]
pub fn class_id(t: TypeId) -> Option<ClassId> {
    match t.lower_bound_if_flexible().kind() {
        TypeKind::Class { class, .. } => Some(*class),
        _ => None,
    }
}

/// `ConeKotlinType.unwrapLowerBound()`.
pub fn unwrap_lower_bound(t: TypeId) -> TypeId {
    match *t.kind() {
        TypeKind::DefinitelyNotNull { original } => unwrap_lower_bound(original),
        TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => unwrap_lower_bound(lower),
        _ => t,
    }
}

/// `ConeKotlinType.unwrapToSimpleTypeUsingLowerBound()`.
pub fn unwrap_to_simple_type_using_lower_bound(t: TypeId) -> TypeId {
    let l = t.lower_bound_if_flexible();
    match *l.kind() {
        TypeKind::DefinitelyNotNull { original } => original,
        _ => l,
    }
}

/// `isBuiltinType(classId, isNullable)`.
fn is_builtin_type(t: TypeId, class: ClassId, nullable: Option<bool>) -> bool {
    match t.kind() {
        TypeKind::Class { class: c, nullable: n, .. } => *c == class && nullable.is_none_or(|x| x == *n),
        _ => false,
    }
}

pub fn is_any(t: TypeId) -> bool {
    is_builtin_type(t, standard_class_ids().any, Some(false))
}
pub fn is_nullable_any(t: TypeId) -> bool {
    is_builtin_type(t, standard_class_ids().any, Some(true))
}
pub fn is_nothing(t: TypeId) -> bool {
    is_builtin_type(t, standard_class_ids().nothing, Some(false))
}
pub fn is_nullable_nothing(t: TypeId) -> bool {
    is_builtin_type(t, standard_class_ids().nothing, Some(true))
}
pub fn is_unit(t: TypeId) -> bool {
    is_builtin_type(t, standard_class_ids().unit, Some(false))
}
/// `isPrimitive`: primitive class type that is not marked nullable.
pub fn is_primitive(t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Class { class, nullable, .. } => standard_class_ids().is_primitive_type(*class) && !*nullable,
        _ => false,
    }
}
/// `isUnsignedTypeOrNullableUnsignedType`.
pub fn is_unsigned_type_or_nullable_unsigned_type(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, .. } if standard_class_ids().is_unsigned_type(*class))
}
/// `ConeClassLikeType.isPrimitiveNumberOrUnsignedNumberType()`.
pub fn is_primitive_number_or_unsigned_number_type(t: TypeId) -> bool {
    let ids = standard_class_ids();
    matches!(t.kind(), TypeKind::Class { class, .. }
        if ids.is_primitive_number_type(*class) || ids.is_primitive_unsigned_number_type(*class))
}

/// `ConeKotlinType.hasEnhancedNullability`.
pub fn has_enhanced_nullability(t: TypeId) -> bool {
    attributes(t).flags & attr_flags::ENHANCED_NULLABILITY != 0
}

// ------------------------------------------------------------------ construction helpers

/// `ConeIntersectionType(intersectedTypes, upperBoundForApproximation)` (delicate constructor).
pub fn new_intersection(types: impl IntoIterator<Item = TypeId>, upper_bound_for_approximation: Option<TypeId>) -> TypeId {
    TypeId::of(TypeKind::Intersection { types: types.into_iter().collect(), upper_bound_for_approximation })
}

/// `ConeIntersectionType.withUpperBound`.
pub fn intersection_with_upper_bound(t: TypeId, upper: Option<TypeId>) -> TypeId {
    match t.kind() {
        TypeKind::Intersection { types, .. } => new_intersection(types.iter().copied(), upper),
        _ => panic!("intersection_with_upper_bound on {:?}", t),
    }
}

/// `ConeIntersectionType.mapTypes`.
pub fn intersection_map_types(t: TypeId, mut f: impl FnMut(TypeId) -> TypeId) -> TypeId {
    match t.kind() {
        TypeKind::Intersection { types, upper_bound_for_approximation } => {
            let new: SmallVec<[TypeId; 2]> = types.iter().map(|x| f(*x)).collect();
            let ub = upper_bound_for_approximation.map(&mut f);
            new_intersection(new, ub)
        }
        _ => panic!("intersection_map_types on {:?}", t),
    }
}

/// `ConeFlexibleType(lower, upper, isTrivial)` (no bound equality check).
#[inline]
pub fn new_flexible(lower: TypeId, upper: TypeId) -> TypeId {
    TypeId::flexible(lower, upper)
}

/// `ConeRawType.create(lower, upper)`.
pub fn new_raw(lower: TypeId, upper: TypeId) -> TypeId {
    assert!(is_class_like(lower) && is_class_like(upper), "Raw bounds are expected to be class-like types, but {:?} and {:?} were found", lower, upper);
    let lower = if lower.attrs().flags & attr_flags::RAW == 0 {
        let mut a = lower.attrs().clone();
        a.flags |= attr_flags::RAW;
        lower.with_attrs(a)
    } else {
        lower
    };
    TypeId::flexible(lower, upper)
}

/// `ConeTypeProjection` with a replaced type (`replaceType` / `wrapProjection`).
#[inline]
pub fn replace_projection_type(p: Projection, t: TypeId) -> Projection {
    match p {
        Projection::Star => Projection::Star,
        Projection::Invariant(_) => Projection::Invariant(t),
        Projection::In(_) => Projection::In(t),
        Projection::Out(_) => Projection::Out(t),
        Projection::Conflicting(_) => Projection::Conflicting(t),
    }
}

/// `withNullability` for a rigid, non-intersection, non-DNN type (`ConeClassLikeTypeImpl`,
/// type parameter, captured, ...), with the attribute handling of the upstream function.
fn with_nullability_simple(t: TypeId, nullable: bool, preserve_attributes: bool) -> TypeId {
    with_nullability_simple_attrs(t, nullable, Cow::Borrowed(t.attrs()), preserve_attributes)
}

fn compute_nullability_attrs(attrs: &Attrs, nullable: bool, preserve_attributes: bool) -> Attrs {
    if preserve_attributes {
        return attrs.clone();
    }
    // `.remove(EnhancedNullability).remove(ExplicitTypeArgumentIfMadeFlexibleSynthetically...)`
    let without_enhanced = attrs::remove_flags(attrs, attr_flags::ENHANCED_NULLABILITY);
    attrs::transform_types_with(&without_enhanced, |x| Some(with_nullability_simple(x, nullable, false))).unwrap_or(without_enhanced)
}

fn with_nullability_simple_attrs(t: TypeId, nullable: bool, attrs: Cow<'_, Attrs>, preserve_attributes: bool) -> TypeId {
    let the_attrs = compute_nullability_attrs(&attrs, nullable, preserve_attributes);
    let d = t.data();
    if is_marked_nullable(t) == nullable && d.attrs == the_attrs {
        return t;
    }
    let kind = match &d.kind {
        TypeKind::Class { class, args, .. } => TypeKind::Class { class: *class, args: args.clone(), nullable },
        TypeKind::TypeParameter { param, .. } => TypeKind::TypeParameter { param: *param, nullable },
        TypeKind::Captured { constructor, .. } => TypeKind::Captured { constructor: *constructor, nullable },
        TypeKind::TypeVariable { var, .. } => TypeKind::TypeVariable { var: *var, nullable },
        TypeKind::Stub { var, for_subtyping, .. } => {
            // ConeStubTypeForTypeVariableInSubtyping(constructor, nullable): attributes unsupported.
            return TypeId::of(TypeKind::Stub { var: *var, nullable, for_subtyping: *for_subtyping });
        }
        TypeKind::IntegerLiteral { lit, .. } => {
            // ConeIntegerLiteral*TypeImpl(..., nullable): attributes are always empty.
            return TypeId::of(TypeKind::IntegerLiteral { lit: *lit, nullable });
        }
        TypeKind::Error { id, kind, delegated, .. } => {
            TypeKind::Error { id: *id, kind: kind.clone(), delegated: *delegated, nullable: Some(nullable) }
        }
        other => panic!("with_nullability_simple on {:?}", other),
    };
    TypeId::intern(TypeData { kind, attrs: the_attrs })
}

/// `ConeKotlinType.withArguments(arguments)`.
pub fn with_arguments(t: TypeId, arguments: &[Projection]) -> TypeId {
    if type_arguments(t) == arguments {
        return t;
    }
    let d = t.data();
    match &d.kind {
        TypeKind::Class { class, nullable, .. } => {
            TypeId::intern(TypeData { kind: TypeKind::Class { class: *class, args: arguments.into(), nullable: *nullable }, attrs: d.attrs.clone() })
        }
        TypeKind::DefinitelyNotNull { original } => TypeId::definitely_not_null(with_arguments(*original, arguments)),
        TypeKind::Flexible { lower, upper } if is_raw(t) => new_raw(with_arguments(*lower, arguments), with_arguments(*upper, arguments)),
        TypeKind::Flexible { lower, upper } => new_flexible(with_arguments(*lower, arguments), with_arguments(*upper, arguments)),
        // ConeErrorType keeps its identity; our error types carry no arguments.
        TypeKind::Error { .. } => t,
        _ => panic!("Not supported: with_arguments on {:?}", t),
    }
}

/// `ConeKotlinType.withArguments { replacement }`.
pub fn with_arguments_by(t: TypeId, mut replacement: impl FnMut(Projection) -> Projection) -> TypeId {
    let args = type_arguments(t);
    if args.is_empty() {
        return t;
    }
    let new: SmallVec<[Projection; 4]> = args.iter().map(|a| replacement(*a)).collect();
    with_arguments(t, &new)
}

/// `ConeKotlinType.withAttributes(attributes)`.
pub fn with_attributes(t: TypeId, a: Attrs) -> TypeId {
    if *attributes(t) == a {
        return t;
    }
    match t.kind() {
        TypeKind::Class { .. } | TypeKind::Error { .. } | TypeKind::TypeParameter { .. } | TypeKind::TypeVariable { .. } | TypeKind::Captured { .. } => {
            t.with_attrs(a)
        }
        TypeKind::DefinitelyNotNull { original } => TypeId::definitely_not_null(with_attributes(*original, a)),
        TypeKind::Flexible { lower, upper } if is_raw(t) => new_raw(with_attributes(*lower, a.clone()), with_attributes(*upper, a)),
        TypeKind::Flexible { lower, upper } => new_flexible(with_attributes(*lower, a.clone()), with_attributes(*upper, a)),
        TypeKind::Dynamic { lower, upper } => TypeId::of(TypeKind::Dynamic { lower: with_attributes(*lower, a.clone()), upper: with_attributes(*upper, a) }),
        // TODO upstream: attributes of intersection, stub and ILT types are not applied.
        TypeKind::Intersection { .. } | TypeKind::Stub { .. } | TypeKind::IntegerLiteral { .. } => t,
    }
}

/// `ConeKotlinType.equals`: structural equality in which only the attributes that implement
/// equality upstream take part (`@EnhancedNullability`, `@ParameterName`). An abbreviated type
/// (`typealias Text = String`) equals its expansion, a type with type-use annotations the type
/// without them. `TypeId` equality is stricter: it distinguishes all attributes.
pub fn cone_equals(a: TypeId, b: TypeId) -> bool {
    if a == b {
        return true;
    }
    let equal_attributes = || {
        let (x, y) = (&a.data().attrs, &b.data().attrs);
        (x.flags & attr_flags::ENHANCED_NULLABILITY) == (y.flags & attr_flags::ENHANCED_NULLABILITY) && x.parameter_name == y.parameter_name
    };
    let equal_projections = |x: &Projection, y: &Projection| match (x, y) {
        (Projection::Star, Projection::Star) => true,
        (Projection::Invariant(x), Projection::Invariant(y))
        | (Projection::In(x), Projection::In(y))
        | (Projection::Out(x), Projection::Out(y))
        | (Projection::Conflicting(x), Projection::Conflicting(y)) => cone_equals(*x, *y),
        _ => false,
    };
    match (a.kind(), b.kind()) {
        (TypeKind::Class { class: c1, args: a1, nullable: n1 }, TypeKind::Class { class: c2, args: a2, nullable: n2 }) => {
            c1 == c2 && n1 == n2 && a1.len() == a2.len() && equal_attributes() && a1.iter().zip(a2.iter()).all(|(x, y)| equal_projections(x, y))
        }
        (TypeKind::TypeParameter { param: p1, nullable: n1 }, TypeKind::TypeParameter { param: p2, nullable: n2 }) => p1 == p2 && n1 == n2 && equal_attributes(),
        (TypeKind::TypeVariable { var: v1, nullable: n1 }, TypeKind::TypeVariable { var: v2, nullable: n2 }) => v1 == v2 && n1 == n2 && equal_attributes(),
        (TypeKind::Flexible { lower: l1, upper: u1 }, TypeKind::Flexible { lower: l2, upper: u2 })
        | (TypeKind::Dynamic { lower: l1, upper: u1 }, TypeKind::Dynamic { lower: l2, upper: u2 }) => {
            cone_equals(*l1, *l2) && ((is_trivial_flexible(a) && is_trivial_flexible(b)) || cone_equals(*u1, *u2))
        }
        (TypeKind::DefinitelyNotNull { original: o1 }, TypeKind::DefinitelyNotNull { original: o2 }) => cone_equals(*o1, *o2),
        (TypeKind::Intersection { types: t1, .. }, TypeKind::Intersection { types: t2, .. }) => {
            t1.len() == t2.len() && t1.iter().all(|x| t2.iter().any(|y| cone_equals(*x, *y)))
        }
        // Captured, stub, integer literal and error types: identity.
        _ => false,
    }
}

/// `ConeKotlinType.withCombinedAttributesFrom(other)` (LookupTagUtils.kt).
pub fn with_combined_attributes_from(t: TypeId, other: TypeId) -> TypeId {
    let o = attributes(other);
    if o.is_empty() {
        return t;
    }
    let combined = attrs::add(&attributes(t), &o);
    with_attributes(t, combined)
}

/// `ConeKotlinType.contains(predicate)` (ConeTypeUtils.kt, with a visited set).
pub fn contains(t: TypeId, predicate: &mut dyn FnMut(TypeId) -> bool) -> bool {
    let mut visited = FxHashSet::default();
    contains_rec(t, predicate, &mut visited)
}

fn contains_rec(t: TypeId, predicate: &mut dyn FnMut(TypeId) -> bool, visited: &mut FxHashSet<TypeId>) -> bool {
    if visited.contains(&t) {
        return false;
    }
    if predicate(t) {
        return true;
    }
    visited.insert(t);
    match t.kind() {
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => {
            contains_rec(*lower, predicate, visited) || (!is_trivial_flexible(t) && contains_rec(*upper, predicate, visited))
        }
        TypeKind::DefinitelyNotNull { original } => contains_rec(*original, predicate, visited),
        TypeKind::Intersection { types, .. } => types.iter().any(|x| contains_rec(*x, predicate, visited)),
        TypeKind::Class { args, .. } => args.iter().any(|a| a.type_or_none().is_some_and(|x| contains_rec(x, predicate, visited))),
        _ => false,
    }
}

/// `ConeKotlinType.hasError()`.
pub fn has_error(t: TypeId) -> bool {
    contains(t, &mut |x| x.is_error())
}

/// `ConeKotlinType.hasCapture()`.
pub fn has_capture(t: TypeId) -> bool {
    contains(t, &mut |x| matches!(x.kind(), TypeKind::Captured { .. }))
}

/// `ConeKotlinType.convertToNonRawVersion()`.
pub fn convert_to_non_raw_version(t: TypeId) -> TypeId {
    if !is_raw(t) {
        return t;
    }
    if let TypeKind::Flexible { lower, upper } = *t.kind() {
        let a = attrs::remove_flags(&attributes(t), attr_flags::RAW);
        return new_flexible(with_attributes(lower, a), upper);
    }
    with_attributes(t, attrs::remove_flags(&attributes(t), attr_flags::RAW))
}

/// `replaceArgumentsWithStarProjections`.
pub fn replace_arguments_with_star_projections(t: TypeId) -> TypeId {
    let n = type_arguments(t).len();
    if n == 0 {
        return t;
    }
    let stars: SmallVec<[Projection; 4]> = (0..n).map(|_| Projection::Star).collect();
    with_arguments(t, &stars)
}

impl TypeContext<'_> {
    /// `ConeKotlinType.fullyExpandedType(session)`.
    pub fn fully_expanded_type(self, t: TypeId) -> TypeId {
        match t.kind() {
            TypeKind::Dynamic { .. } => t,
            TypeKind::Flexible { .. } => self.map_types_or_self(t, true, |b| Some(self.fully_expanded_type(b))),
            TypeKind::Class { .. } => self.env.expand_type_alias(t).unwrap_or(t),
            _ => t,
        }
    }

    /// `withNullability(nullable, typeContext, attributes, preserveAttributes)`.
    pub fn with_nullability_full(self, t: TypeId, nullable: bool, attrs_override: Option<Attrs>, preserve_attributes: bool) -> TypeId {
        let own = attributes(t);
        let base_attrs: Cow<'_, Attrs> = match &attrs_override {
            Some(a) => Cow::Borrowed(a),
            None => Cow::Borrowed(&*own),
        };
        let the_attrs = compute_nullability_attrs(&base_attrs, nullable, preserve_attributes);
        if !has_flexible_marked_nullability(t)
            && is_marked_nullable(t) == nullable
            && *own == the_attrs
            && !matches!(t.lower_bound_if_flexible().kind(), TypeKind::Intersection { .. })
        {
            return t;
        }
        match t.kind() {
            TypeKind::Dynamic { .. } => t,
            TypeKind::Flexible { lower, upper } => {
                if is_trivial_flexible(t) {
                    self.with_nullability_full(*lower, nullable, None, preserve_attributes)
                } else {
                    self.cone_flexible_or_simple_type(
                        self.with_nullability_full(*lower, nullable, None, preserve_attributes),
                        self.with_nullability_full(*upper, nullable, None, preserve_attributes),
                        false,
                    )
                }
            }
            TypeKind::Intersection { types, .. } => {
                if nullable {
                    intersection_map_types(t, |x| self.with_nullability_full(x, true, None, preserve_attributes))
                } else if types.iter().any(|x| !is_marked_or_flexibly_nullable(*x)) {
                    t
                } else {
                    intersection_map_types(t, |x| self.with_nullability_full(x, false, None, preserve_attributes))
                }
            }
            TypeKind::DefinitelyNotNull { original } => {
                if nullable {
                    self.with_nullability_full(*original, true, None, preserve_attributes)
                } else {
                    t
                }
            }
            _ => with_nullability_simple_attrs(t, nullable, base_attrs, preserve_attributes),
        }
    }

    /// `withNullability(nullable, typeContext)`.
    #[inline]
    pub fn with_nullability(self, t: TypeId, nullable: bool) -> TypeId {
        self.with_nullability_full(t, nullable, None, false)
    }

    /// `withNullabilityOf(otherType)`.
    pub fn with_nullability_of(self, t: TypeId, other: TypeId) -> TypeId {
        if has_flexible_marked_nullability(t) && has_flexible_marked_nullability(other) {
            return t;
        }
        self.with_nullability(t, is_marked_nullable(other))
    }

    /// `withNullabilityOfCanBeNull(otherType)`.
    pub fn with_nullability_of_can_be_null(self, t: TypeId, other: TypeId) -> TypeId {
        if has_flexible_marked_nullability(t) && has_flexible_marked_nullability(other) {
            return t;
        }
        self.with_nullability(t, self.can_be_null(other, true))
    }

    /// `coneFlexibleOrSimpleType(typeContext, lowerBound, upperBound, isTrivial)`.
    pub fn cone_flexible_or_simple_type(self, lower: TypeId, upper: TypeId, is_trivial: bool) -> TypeId {
        if let Some((l, _)) = flexible_bounds(lower) {
            return self.cone_flexible_or_simple_type(l, upper, is_trivial);
        }
        if let Some((_, u)) = flexible_bounds(upper) {
            return self.cone_flexible_or_simple_type(lower, u, is_trivial);
        }
        let are_bounds_equal =
            if is_trivial { lower == upper } else { super::strict_equality::strict_equal_types(self, lower, upper) };
        if are_bounds_equal {
            lower
        } else {
            new_flexible(lower, upper)
        }
    }

    /// `ConeRigidType.toTrivialFlexibleType(typeContext)`.
    pub fn to_trivial_flexible_type(self, t: TypeId) -> TypeId {
        new_flexible(t, self.with_nullability(t, true))
    }

    /// `ConeFlexibleType.mapTypesOrNull(typeContext, dropIdentity, f)`.
    pub fn map_types_or_null(self, t: TypeId, drop_identity: bool, mut f: impl FnMut(TypeId) -> Option<TypeId>) -> Option<TypeId> {
        let (lower, upper) = flexible_bounds(t).expect("map_types_or_null on a non-flexible type");
        let mapped_lower = f(lower).filter(|m| !drop_identity || *m != lower);
        if is_trivial_flexible(t) {
            match mapped_lower {
                None => return None,
                Some(m) if flexible_bounds(m).is_none() => {
                    return Some(self.cone_flexible_or_simple_type(m, self.with_nullability_full(m, true, None, true), true));
                }
                Some(m) => {
                    if attributes(m).is_empty() {
                        return Some(m);
                    }
                }
            }
        }
        let mapped_upper = f(upper).filter(|m| !drop_identity || *m != upper);
        match (mapped_lower, mapped_upper) {
            (None, None) => None,
            _ if !is_raw_flexible(t) => {
                Some(self.cone_flexible_or_simple_type(mapped_lower.unwrap_or(lower), mapped_upper.unwrap_or(upper), false))
            }
            _ => Some(new_raw(
                mapped_lower.map(|m| m.lower_bound_if_flexible()).unwrap_or(lower),
                mapped_upper.map(|m| m.upper_bound_if_flexible()).unwrap_or(upper),
            )),
        }
    }

    /// `ConeFlexibleType.mapTypesOrSelf`.
    pub fn map_types_or_self(self, t: TypeId, drop_identity: bool, f: impl FnMut(TypeId) -> Option<TypeId>) -> TypeId {
        self.map_types_or_null(t, drop_identity, f).unwrap_or(t)
    }

    /// `makesSenseToBeDefinitelyNotNull`.
    fn makes_sense_to_be_definitely_not_null(self, t: TypeId, avoid_comprehensive_check: bool) -> bool {
        match t.kind() {
            TypeKind::TypeParameter { .. } => avoid_comprehensive_check || self.is_nullable_type(t),
            TypeKind::TypeVariable { .. } | TypeKind::Captured { .. } => {
                avoid_comprehensive_check || {
                    let mut state = self.new_type_checker_state(false, false);
                    !super::checker::AbstractNullabilityChecker::is_subtype_of_any(&mut state, t)
                }
            }
            _ => false,
        }
    }

    /// `ConeDefinitelyNotNullType.create(original, typeContext, avoidComprehensiveCheck)`.
    pub fn create_definitely_not_null(self, original: TypeId, avoid_comprehensive_check: bool) -> Option<TypeId> {
        match *original.kind() {
            TypeKind::DefinitelyNotNull { .. } => Some(original),
            TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => self.create_definitely_not_null(lower, avoid_comprehensive_check),
            _ => {
                if self.makes_sense_to_be_definitely_not_null(original, avoid_comprehensive_check) {
                    Some(TypeId::definitely_not_null(self.with_nullability_full(original, false, None, true)))
                } else {
                    None
                }
            }
        }
    }

    /// `ConeKotlinType.makeConeTypeDefinitelyNotNullOrNotNull(typeContext, avoidComprehensiveCheck, preserveAttributes)`.
    pub fn make_cone_type_definitely_not_null_or_not_null(self, t: TypeId, avoid_comprehensive_check: bool, preserve_attributes: bool) -> TypeId {
        let expanded = self.fully_expanded_type(t);
        if expanded != t {
            return self.make_cone_type_definitely_not_null_or_not_null(expanded, avoid_comprehensive_check, preserve_attributes);
        }
        if matches!(t.kind(), TypeKind::Intersection { .. }) {
            let r = intersection_map_types(t, |x| self.make_cone_type_definitely_not_null_or_not_null(x, avoid_comprehensive_check, false));
            return if !self.env.supports_feature(LanguageFeature::FixesForIntersectionTypesIn25) { intersection_with_upper_bound(r, None) } else { r };
        }
        self.create_definitely_not_null(t, avoid_comprehensive_check)
            .unwrap_or_else(|| self.with_nullability_full(t, false, None, preserve_attributes))
    }

    /// `ConeKotlinType.canBeNull(session, considerTypeVariableBounds)`.
    pub fn can_be_null(self, t: TypeId, consider_type_variable_bounds: bool) -> bool {
        let mut visited = FxHashSet::default();
        self.can_be_null_rec(t, consider_type_variable_bounds, &mut visited)
    }

    fn can_be_null_rec(self, t: TypeId, consider: bool, visited: &mut FxHashSet<TypeId>) -> bool {
        if !visited.insert(t) {
            return false;
        }
        match t.kind() {
            TypeKind::Flexible { upper, .. } | TypeKind::Dynamic { upper, .. } => self.can_be_null_rec(*upper, consider, visited),
            TypeKind::DefinitelyNotNull { .. } => false,
            TypeKind::TypeParameter { param, nullable } => {
                *nullable || self.env.type_parameter_bounds(*param).iter().all(|b| self.can_be_null_rec(*b, consider, visited))
            }
            TypeKind::Stub { var, nullable, .. } => {
                *nullable || self.can_be_null_rec(TypeId::of(TypeKind::TypeVariable { var: *var, nullable: false }), consider, visited)
            }
            TypeKind::Intersection { types, .. } => types.iter().all(|x| self.can_be_null_rec(*x, consider, visited)),
            TypeKind::Captured { constructor, nullable } => {
                *nullable
                    || constructor
                        .data()
                        .supertypes
                        .get()
                        .is_some_and(|s| s.iter().all(|x| self.can_be_null_rec(*x, consider, visited)))
            }
            TypeKind::Error { nullable, .. } => *nullable != Some(false),
            TypeKind::Class { nullable, .. } => *nullable || is_marked_nullable(self.fully_expanded_type(t)),
            TypeKind::IntegerLiteral { nullable, .. } => *nullable,
            TypeKind::TypeVariable { var, nullable } => {
                *nullable
                    || consider
                        && match var.data().original_type_parameter {
                            None => true,
                            // allBoundsAreNullableOrUnresolved
                            Some(p) => self.env.type_parameter_bounds(p).iter().all(|b| self.can_be_null(*b, true)),
                        }
            }
        }
    }

    /// `ConeKotlinType.isExtensionFunctionType(session)`.
    pub fn is_extension_function_type_cone(self, t: TypeId) -> bool {
        let x = self.fully_expanded_type(unwrap_to_simple_type_using_lower_bound(t));
        attributes(x).flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0
    }

    /// `ConeKotlinType.isSubtypeOf(superType, session, errorTypesEqualToAnything)`.
    pub fn is_subtype_of_types(self, sub: TypeId, sup: TypeId, error_types_equal_to_anything: bool) -> bool {
        let mut state = self.new_type_checker_state(error_types_equal_to_anything, false);
        super::checker::AbstractTypeChecker::is_subtype_of(&mut state, sub, sup)
    }

    /// `ConeKotlinType.equalTypes(otherType, session, errorTypesEqualToAnything)`.
    pub fn equal_types_with(self, a: TypeId, b: TypeId, error_types_equal_to_anything: bool) -> bool {
        let mut state = self.new_type_checker_state(error_types_equal_to_anything, false);
        super::checker::AbstractTypeChecker::equal_types(&mut state, a, b)
    }
}
