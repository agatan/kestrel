//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/ConeTypeContext.kt and
//! ConeInferenceContext.kt, plus the default methods of
//! core/compiler.common/src/org/jetbrains/kotlin/types/model/TypeSystemContext.kt, from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream abstracts over K1/FIR/IR types with marker interfaces; ktrs only has cone types,
//! so `TypeContext` is concrete: markers are `TypeId`s, `TypeConstructor`, `TypeParamId` and
//! `Projection`. Methods keep the upstream names in snake_case. Where upstream has both a
//! `RigidTypeMarker` and a `KotlinTypeMarker` overload with different behavior (type alias
//! expansion), the rigid one is suffixed `_rigid`.

use std::borrow::Cow;

use smallvec::SmallVec;

use crate::name::{known, ClassId};
use crate::standard::{standard_class_ids, FunctionTypeKind};
use crate::types::{
    attr_flags, Args, Attrs, CaptureStatus, CapturedConstructorData, CapturedConstructorId, ErrorKind, IntegerLiteral, Projection, TypeData,
    TypeId, TypeKind, TypeParamId, TypeVarId, Variance,
};

use super::attrs;
use super::checker::{AbstractTypeChecker, NoHooks, SupertypesPolicy, TypeCheckerState};
use super::env::{LanguageFeature, TypeEnv};
use super::substitution::{ConeSubstitutor, ConeSubstitutorByMap, ConeTypeSubstitutorByTypeConstructor};
use super::type_utils::{self as tu, attributes, flexible_bounds, standard_types};
use crate::hir::{ClassKind, Modality};
use crate::symbols::ClassLikeKind;

/// `ConeTypeConstructorMarker`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum TypeConstructor {
    /// `ConeClassLikeLookupTag` (regular class, object, type alias).
    Class(ClassId),
    /// `ConeClassLikeErrorLookupTag` (one per error type; identified by the error id).
    Error(u32),
    /// `ConeTypeParameterLookupTag`.
    TypeParameter(TypeParamId),
    /// `ConeTypeVariableTypeConstructor`.
    TypeVariable(TypeVarId),
    /// `ConeCapturedTypeConstructor`.
    Captured(CapturedConstructorId),
    /// `ConeIntersectionType` (its own constructor).
    Intersection(TypeId),
    /// `ConeIntegerLiteralType` (its own constructor). Holds the literal type normalized as
    /// upstream equality sees it: the constant's value does not participate.
    IntegerLiteral(TypeId),
    /// `ConeStubTypeConstructor`.
    Stub { var: TypeVarId, for_subtyping: bool },
}

/// `TypeVariance`: we reuse `Variance` (`INV` = `Invariant`).
pub type TypeVariance = Variance;

/// The type system context: `session.typeContext` (a `ConeInferenceContext`) upstream.
#[derive(Clone, Copy)]
pub struct TypeContext<'a> {
    pub env: &'a dyn TypeEnv,
}

impl<'a> TypeContext<'a> {
    pub fn new(env: &'a dyn TypeEnv) -> Self {
        TypeContext { env }
    }

    #[inline]
    pub fn supports(self, feature: LanguageFeature) -> bool {
        self.env.supports_feature(feature)
    }

    /// `isK2`.
    pub const IS_K2: bool = true;

    // ------------------------------------------------------------------ builtins

    pub fn nullable_nothing_type(self) -> TypeId {
        standard_types().nullable_nothing
    }
    pub fn nullable_any_type(self) -> TypeId {
        standard_types().nullable_any
    }
    pub fn nothing_type(self) -> TypeId {
        standard_types().nothing
    }
    pub fn any_type(self) -> TypeId {
        standard_types().any
    }

    // ------------------------------------------------------------------ type kinds

    /// `KotlinTypeMarker.asRigidType()`: expands class-like types, `None` for flexible types.
    pub fn as_rigid_type(self, t: TypeId) -> Option<TypeId> {
        match t.kind() {
            TypeKind::Class { .. } => Some(self.fully_expanded_type(t)),
            TypeKind::Flexible { .. } | TypeKind::Dynamic { .. } => None,
            _ => Some(t),
        }
    }

    /// `isRigidType()`.
    #[inline]
    pub fn is_rigid_type(self, t: TypeId) -> bool {
        flexible_bounds(t).is_none()
    }

    #[inline]
    pub fn is_flexible(self, t: TypeId) -> bool {
        flexible_bounds(t).is_some()
    }

    /// `KotlinTypeMarker.isError()`.
    pub fn is_error(self, t: TypeId) -> bool {
        match t.kind() {
            TypeKind::Error { .. } => true,
            TypeKind::DefinitelyNotNull { original } => original.is_error(),
            // `typeConstructor().isError()` is always false for cone constructors, and the
            // lower bound of a flexible error type is checked through `typeConstructor()` of
            // ConeClassLikeErrorLookupTag, which `TypeConstructorMarker.isError` ignores.
            _ => false,
        }
    }

    /// `isUninferredParameter()`.
    pub fn is_uninferred_parameter(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::Error { kind, .. } if matches!(**kind, ErrorKind::Uninferred(_)))
    }

    #[inline]
    pub fn is_dynamic(self, t: TypeId) -> bool {
        tu::is_dynamic(t)
    }

    /// `isCapturedDynamic()`.
    pub fn is_captured_dynamic(self, t: TypeId) -> bool {
        match self.as_rigid_type(t).and_then(|r| self.as_captured_type_unwrapping_dnn(r)) {
            Some(c) => c.data().projection.type_or_none().is_some_and(tu::is_dynamic),
            None => false,
        }
    }

    #[inline]
    pub fn is_raw_type(self, t: TypeId) -> bool {
        tu::is_raw(t)
    }

    /// `FlexibleTypeMarker.lowerBound()`.
    #[inline]
    pub fn lower_bound(self, t: TypeId) -> TypeId {
        flexible_bounds(t).expect("lower_bound of a non-flexible type").0
    }

    /// `FlexibleTypeMarker.upperBound()`.
    #[inline]
    pub fn upper_bound(self, t: TypeId) -> TypeId {
        flexible_bounds(t).expect("upper_bound of a non-flexible type").1
    }

    /// `KotlinTypeMarker.lowerBoundIfFlexible()` (the flexible bound or `asRigidType()!!`).
    pub fn lower_bound_if_flexible(self, t: TypeId) -> TypeId {
        match flexible_bounds(t) {
            Some((l, _)) => l,
            None => self.as_rigid_type(t).unwrap_or(t),
        }
    }

    /// `KotlinTypeMarker.upperBoundIfFlexible()`.
    pub fn upper_bound_if_flexible(self, t: TypeId) -> TypeId {
        match flexible_bounds(t) {
            Some((_, u)) => u,
            None => self.as_rigid_type(t).unwrap_or(t),
        }
    }

    /// `SimpleTypeMarker.asCapturedType()` (no DNN unwrapping).
    #[inline]
    pub fn as_captured_type(self, t: TypeId) -> Option<CapturedConstructorId> {
        match *t.kind() {
            TypeKind::Captured { constructor, .. } => Some(constructor),
            _ => None,
        }
    }

    /// `RigidTypeMarker.asCapturedTypeUnwrappingDnn()`.
    #[inline]
    pub fn as_captured_type_unwrapping_dnn(self, t: TypeId) -> Option<CapturedConstructorId> {
        self.as_captured_type(self.original_if_definitely_not_nullable(t))
    }

    /// `asRigidType()?.asCapturedTypeUnwrappingDnn()`. A type alias expands to a class or
    /// error type, never to a captured type, so no expansion (class lookup) is needed.
    #[inline]
    pub fn rigid_as_captured_type_unwrapping_dnn(self, t: TypeId) -> Option<CapturedConstructorId> {
        if flexible_bounds(t).is_some() {
            return None;
        }
        self.as_captured_type_unwrapping_dnn(t)
    }

    /// `isCapturedType()`.
    pub fn is_captured_type(self, t: TypeId) -> bool {
        self.rigid_as_captured_type_unwrapping_dnn(t).is_some()
    }

    /// `asDefinitelyNotNullType()`; returns the original type.
    #[inline]
    pub fn as_definitely_not_null_type(self, t: TypeId) -> Option<TypeId> {
        match *t.kind() {
            TypeKind::DefinitelyNotNull { original } => Some(original),
            _ => None,
        }
    }

    /// `RigidTypeMarker.originalIfDefinitelyNotNullable()`.
    #[inline]
    pub fn original_if_definitely_not_nullable(self, t: TypeId) -> TypeId {
        self.as_definitely_not_null_type(t).unwrap_or(t)
    }

    /// `isDefinitelyNotNullType()` (`asRigidType()` is not needed: an expanded alias is never a
    /// definitely-not-null type).
    pub fn is_definitely_not_null_type(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::DefinitelyNotNull { .. })
    }

    /// `KotlinTypeMarker.isMarkedNullable()`: `fullyExpandedType().isMarkedNullable`.
    pub fn is_marked_nullable(self, t: TypeId) -> bool {
        tu::is_marked_nullable(self.fully_expanded_type(t))
    }

    /// `RigidTypeMarker.withNullability(nullable)`: expands the type first.
    pub fn with_nullability_rigid(self, t: TypeId, nullable: bool) -> TypeId {
        self.with_nullability(self.fully_expanded_type(t), nullable)
    }

    /// `hasFlexibleNullability()`.
    pub fn has_flexible_nullability(self, t: TypeId) -> bool {
        self.is_marked_nullable(self.lower_bound_if_flexible(t)) != self.is_marked_nullable(self.upper_bound_if_flexible(t))
    }

    /// `isFlexibleWithDifferentTypeConstructors()`.
    pub fn is_flexible_with_different_type_constructors(self, t: TypeId) -> bool {
        self.type_constructor_rigid(self.lower_bound_if_flexible(t)) != self.type_constructor_rigid(self.upper_bound_if_flexible(t))
    }

    // ------------------------------------------------------------------ constructors

    /// `RigidTypeMarker.typeConstructor()` (`ConeRigidType.getConstructor()`, no expansion).
    pub fn type_constructor_rigid(self, t: TypeId) -> TypeConstructor {
        match t.kind() {
            TypeKind::Class { class, .. } => TypeConstructor::Class(*class),
            TypeKind::Error { id, .. } => TypeConstructor::Error(*id),
            TypeKind::TypeParameter { param, .. } => TypeConstructor::TypeParameter(*param),
            TypeKind::Captured { constructor, .. } => TypeConstructor::Captured(*constructor),
            TypeKind::TypeVariable { var, .. } => TypeConstructor::TypeVariable(*var),
            TypeKind::Intersection { .. } => TypeConstructor::Intersection(t),
            TypeKind::Stub { var, for_subtyping, .. } => TypeConstructor::Stub { var: *var, for_subtyping: *for_subtyping },
            TypeKind::DefinitelyNotNull { original } => self.type_constructor_rigid(*original),
            TypeKind::IntegerLiteral { lit, nullable } => TypeConstructor::IntegerLiteral(TypeId::of(TypeKind::IntegerLiteral {
                lit: IntegerLiteral { value: 0, ..*lit },
                nullable: *nullable,
            })),
            TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => self.type_constructor_rigid(*lower),
        }
    }

    /// `KotlinTypeMarker.typeConstructor()`: `(asRigidType() ?: lowerBoundIfFlexible()).typeConstructor()`.
    pub fn type_constructor(self, t: TypeId) -> TypeConstructor {
        match flexible_bounds(t) {
            Some((lower, _)) => self.type_constructor_rigid(lower),
            None => self.type_constructor_rigid(self.as_rigid_type(t).unwrap_or(t)),
        }
    }

    /// [`Self::type_constructor`] for checks against constructors that a type alias expansion
    /// cannot produce: type variables, stubs, type parameters, captured, intersection and
    /// integer literal types. An alias expands to a class or error type, so it only differs from
    /// `typeConstructor()` by keeping an alias's own class constructor, without a class lookup.
    /// Not for class constructors (`Nothing`, `Any`, ...), which an alias can stand for.
    #[inline]
    pub fn non_class_type_constructor(self, t: TypeId) -> TypeConstructor {
        match flexible_bounds(t) {
            Some((lower, _)) => self.type_constructor_rigid(lower),
            None => self.type_constructor_rigid(t),
        }
    }

    pub fn is_integer_literal_type_constructor(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::IntegerLiteral(_))
    }
    pub fn is_integer_literal_constant_type_constructor(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::IntegerLiteral(t) if matches!(t.kind(), TypeKind::IntegerLiteral { lit, .. } if !lit.is_operator_result))
    }
    pub fn is_integer_constant_operator_type_constructor(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::IntegerLiteral(t) if matches!(t.kind(), TypeKind::IntegerLiteral { lit, .. } if lit.is_operator_result))
    }

    /// `TypeConstructorMarker.isLocalType()`.
    pub fn is_local_type(self, c: TypeConstructor) -> bool {
        match c {
            TypeConstructor::Class(id) => self.env.class_info(id).is_some() && id.is_local(),
            _ => false,
        }
    }

    /// `TypeConstructorMarker.isAnonymous()` (`name == SpecialNames.ANONYMOUS`).
    pub fn is_anonymous(self, c: TypeConstructor) -> bool {
        match c {
            TypeConstructor::Class(id) => id.short_name() == known::ANONYMOUS,
            _ => false,
        }
    }

    /// `TypeVariableTypeConstructorMarker.typeParameter`.
    pub fn type_variable_type_parameter(self, v: TypeVarId) -> Option<TypeParamId> {
        v.data().original_type_parameter
    }

    /// `RigidTypeMarker.isIntegerLiteralType()`.
    #[inline]
    pub fn is_integer_literal_type(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::IntegerLiteral { .. })
    }

    /// `RigidTypeMarker.possibleIntegerTypes()`.
    pub fn possible_integer_types(self, t: TypeId) -> SmallVec<[TypeId; 4]> {
        match t.kind() {
            TypeKind::IntegerLiteral { lit, .. } => super::integer_literals::possible_types(lit.possible),
            _ => SmallVec::new(),
        }
    }

    /// `RigidTypeMarker.fastCorrespondingSupertypes(constructor)`.
    pub fn fast_corresponding_supertypes(self, t: TypeId, c: TypeConstructor) -> Option<SmallVec<[TypeId; 2]>> {
        super::supertypes_cache::get_corresponding_supertypes(self, t, c)
    }

    /// `TypeConstructorMarker.isError()`: always false for cone type constructors.
    pub fn is_error_constructor(self, _c: TypeConstructor) -> bool {
        false
    }

    pub fn is_intersection(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::Intersection(_))
    }

    /// `isClassTypeConstructor()`: class-like lookup tags (incl. error ones) and stub types.
    pub fn is_class_type_constructor(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::Class(_) | TypeConstructor::Error(_) | TypeConstructor::Stub { .. })
    }

    pub fn is_interface(self, c: TypeConstructor) -> bool {
        match c {
            TypeConstructor::Class(id) => self.env.class_info(id).is_some_and(|i| i.class_kind() == Some(ClassKind::Interface)),
            _ => false,
        }
    }

    pub fn is_captured_type_constructor(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::Captured(_))
    }

    pub fn is_type_variable(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::TypeVariable(_))
    }

    /// `getTypeParameterClassifier()`.
    pub fn get_type_parameter_classifier(self, c: TypeConstructor) -> Option<TypeParamId> {
        match c {
            TypeConstructor::TypeParameter(p) => Some(p),
            _ => None,
        }
    }

    pub fn is_type_parameter_type_constructor(self, c: TypeConstructor) -> bool {
        self.get_type_parameter_classifier(c).is_some()
    }

    /// `isClassWithId(classId)`.
    #[inline]
    pub fn is_class_with_id(self, c: TypeConstructor, id: ClassId) -> bool {
        c == TypeConstructor::Class(id)
    }
    pub fn is_any_constructor(self, c: TypeConstructor) -> bool {
        self.is_class_with_id(c, standard_class_ids().any)
    }
    pub fn is_nothing_constructor(self, c: TypeConstructor) -> bool {
        self.is_class_with_id(c, standard_class_ids().nothing)
    }
    pub fn is_non_error_constructor(self, c: TypeConstructor) -> bool {
        self.is_class_with_id(c, standard_class_ids().non_error)
    }
    pub fn is_rich_error_constructor(self, c: TypeConstructor) -> bool {
        self.is_class_with_id(c, standard_class_ids().rich_error)
    }
    pub fn is_array_constructor(self, c: TypeConstructor) -> bool {
        self.is_class_with_id(c, standard_class_ids().array)
    }
    /// `isRichErrorClass()`: rich errors are not modeled yet (no `isRichError` class flag).
    pub fn is_rich_error_class(self, _c: TypeConstructor) -> bool {
        false
    }

    /// `parametersCount()`.
    pub fn parameters_count(self, c: TypeConstructor) -> usize {
        match c {
            TypeConstructor::Class(id) => self.env.class_type_parameters(id).len(),
            _ => 0,
        }
    }

    /// `getParameter(index)`.
    pub fn get_parameter(self, c: TypeConstructor, index: usize) -> TypeParamId {
        match c {
            TypeConstructor::Class(id) => self.env.class_type_parameters(id)[index],
            _ => panic!("Unexpected FirClassLikeSymbol for {:?}", c),
        }
    }

    /// `getParameters()`.
    pub fn get_parameters(self, c: TypeConstructor) -> &'static [TypeParamId] {
        match c {
            TypeConstructor::Class(id) => self.env.class_type_parameters(id),
            _ => &[],
        }
    }

    /// `TypeConstructorMarker.supertypes()`.
    pub fn supertypes(self, c: TypeConstructor) -> Cow<'static, [TypeId]> {
        match c {
            TypeConstructor::Stub { .. } => Cow::Owned(vec![standard_types().nullable_any]),
            TypeConstructor::TypeVariable(_) => Cow::Borrowed(&[]),
            TypeConstructor::TypeParameter(p) => Cow::Borrowed(self.env.type_parameter_bounds(p)),
            TypeConstructor::Class(id) => match self.env.class_supertypes(id) {
                Some(s) => Cow::Borrowed(s),
                None => Cow::Owned(vec![standard_types().any]),
            },
            // An error lookup tag has no symbol.
            TypeConstructor::Error(_) => Cow::Owned(vec![standard_types().any]),
            TypeConstructor::Captured(cc) => Cow::Borrowed(cc.supertypes()),
            TypeConstructor::Intersection(t) => match t.kind() {
                TypeKind::Intersection { types, .. } => Cow::Borrowed(&types[..]),
                _ => unreachable!(),
            },
            TypeConstructor::IntegerLiteral(t) => Cow::Owned(super::integer_literals::supertypes(t).into_vec()),
        }
    }

    /// `TypeParameterMarker.getVariance()`.
    #[inline]
    pub fn parameter_variance(self, p: TypeParamId) -> TypeVariance {
        p.variance()
    }

    /// `upperBoundCount()`.
    pub fn upper_bound_count(self, p: TypeParamId) -> usize {
        self.env.type_parameter_bounds(p).len()
    }

    /// `getUpperBound(index)`.
    pub fn get_upper_bound(self, p: TypeParamId, index: usize) -> TypeId {
        self.env.type_parameter_bounds(p)[index]
    }

    /// `getUpperBounds()`.
    pub fn get_upper_bounds(self, p: TypeParamId) -> &'static [TypeId] {
        self.env.type_parameter_bounds(p)
    }

    /// `getRepresentativeUpperBound()`.
    pub fn get_representative_upper_bound(self, p: TypeParamId) -> TypeId {
        self.env.type_parameter_bounds(p).first().copied().unwrap_or(standard_types().nullable_any)
    }

    /// `hasRecursiveBounds(selfConstructor)`.
    pub fn has_recursive_bounds(self, p: TypeParamId, self_constructor: Option<TypeConstructor>) -> bool {
        let own = TypeConstructor::TypeParameter(p);
        self.env.type_parameter_bounds(p).iter().any(|&bound| {
            self.contains(bound, &mut |x| self.type_constructor(x) == own)
                && self_constructor.is_none_or(|sc| self.type_constructor(bound) == sc)
        })
    }

    /// `areEqualTypeConstructors(c1, c2)`.
    #[inline]
    pub fn are_equal_type_constructors(self, a: TypeConstructor, b: TypeConstructor) -> bool {
        a == b
    }

    /// `isDenotable()`.
    pub fn is_denotable(self, c: TypeConstructor) -> bool {
        matches!(c, TypeConstructor::Class(_) | TypeConstructor::TypeParameter(_))
    }

    /// `isCommonFinalClassConstructor()`.
    pub fn is_common_final_class_constructor(self, c: TypeConstructor) -> bool {
        let TypeConstructor::Class(id) = c else { return false };
        let Some(info) = self.env.class_info(id) else { return false };
        match info.like {
            ClassLikeKind::AnonymousObject => true,
            ClassLikeKind::Class(kind) => info.modality() == Modality::Final && kind != ClassKind::EnumEntry && kind != ClassKind::AnnotationClass,
            ClassLikeKind::TypeAlias => false,
        }
    }

    /// `isFinalClassConstructor()`.
    pub fn is_final_class_constructor(self, c: TypeConstructor) -> bool {
        let TypeConstructor::Class(id) = c else { return false };
        let Some(info) = self.env.class_info(id) else { return false };
        match info.like {
            ClassLikeKind::AnonymousObject => true,
            ClassLikeKind::Class(_) => info.modality() == Modality::Final,
            ClassLikeKind::TypeAlias => false,
        }
    }

    // ------------------------------------------------------------------ arguments

    /// `argumentsCount()`.
    #[inline]
    pub fn arguments_count(self, t: TypeId) -> usize {
        t.type_arguments().len()
    }

    /// `getArgument(index)`: star projection when out of range.
    #[inline]
    pub fn get_argument(self, t: TypeId, index: usize) -> Projection {
        t.type_arguments().get(index).copied().unwrap_or(Projection::Star)
    }

    /// `getArgumentOrNull(index)`.
    #[inline]
    pub fn get_argument_or_null(self, t: TypeId, index: usize) -> Option<Projection> {
        t.type_arguments().get(index).copied()
    }

    /// `TypeArgumentMarker.getVariance()`.
    pub fn projection_variance(self, p: Projection) -> TypeVariance {
        p.kind().unwrap_or_else(|| panic!("Nekorrektno (c) Stas: variance of a star projection"))
    }

    /// `identicalArguments(a, b)`.
    #[inline]
    pub fn identical_arguments(self, a: TypeId, b: TypeId) -> bool {
        a.type_arguments() == b.type_arguments()
    }

    /// `createTypeArgument(type, variance)`.
    pub fn create_type_argument(self, t: TypeId, variance: TypeVariance) -> Projection {
        match variance {
            Variance::Invariant => Projection::Invariant(t),
            Variance::In => Projection::In(t),
            Variance::Out => Projection::Out(t),
        }
    }

    /// `createStarProjection(typeParameter)`.
    #[inline]
    pub fn create_star_projection(self) -> Projection {
        Projection::Star
    }

    // ------------------------------------------------------------------ captured types

    /// `CapturedTypeMarker.captureStatus()`.
    pub fn capture_status(self, c: CapturedConstructorId) -> CaptureStatus {
        c.data().capture_status
    }

    /// `CapturedTypeConstructorMarker.projection()`.
    pub fn projection(self, c: CapturedConstructorId) -> Projection {
        c.data().projection
    }

    /// `CapturedTypeMarker.lowerType()`.
    pub fn lower_type(self, c: CapturedConstructorId) -> Option<TypeId> {
        c.data().lower_type
    }

    /// `CapturedTypeMarker.typeParameter()`.
    pub fn captured_type_parameter(self, c: CapturedConstructorId) -> Option<TypeParamId> {
        c.data().type_parameter
    }

    /// `createCapturedType(constructorProjection, constructorSupertypes, lowerType, captureStatus)`.
    pub fn create_captured_type(self, projection: Projection, supertypes: Vec<TypeId>, lower_type: Option<TypeId>, status: CaptureStatus) -> TypeId {
        let data = CapturedConstructorData {
            projection,
            lower_type,
            capture_status: status,
            supertypes: std::sync::OnceLock::from(supertypes.into_boxed_slice()),
            type_parameter: None,
        };
        TypeId::new_captured(data)
    }

    /// `createCapturedTypeForSelfReferentialSupertypes(typeVariable, supertypes, status)`.
    pub fn create_captured_type_for_self_referential_supertypes(self, var: TypeVarId, supertypes: &[TypeId], status: CaptureStatus) -> Option<TypeId> {
        let type_parameter = self.type_variable_type_parameter(var)?;
        let captured = TypeId::new_captured(CapturedConstructorData {
            projection: Projection::Star,
            lower_type: None,
            capture_status: status,
            supertypes: std::sync::OnceLock::new(),
            type_parameter: Some(type_parameter),
        });
        let substitutor = ConeTypeSubstitutorByTypeConstructor::new(vec![(TypeConstructor::TypeVariable(var), captured)], false);
        let substituted: Box<[TypeId]> = supertypes.iter().map(|s| substitutor.substitute_or_self(self, *s)).collect();
        self.as_captured_type(captured).expect("captured").init_supertypes(substituted);
        Some(captured)
    }

    /// `hasRawSuperTypeRecursive()`.
    pub fn has_raw_super_type_recursive(self, c: CapturedConstructorId) -> bool {
        let mut seen = rustc_hash::FxHashSet::default();
        self.has_raw_super_type_internal(c, &mut seen)
    }

    fn has_raw_super_type_internal(self, c: CapturedConstructorId, seen: &mut rustc_hash::FxHashSet<TypeId>) -> bool {
        let Some(supertypes) = c.data().supertypes.get() else { return false };
        supertypes.iter().any(|&s| {
            tu::is_raw(s)
                || self.contains(s, &mut |x| match *x.kind() {
                    TypeKind::Captured { constructor, .. } => seen.insert(x) && self.has_raw_super_type_internal(constructor, seen),
                    _ => false,
                })
        })
    }

    // ------------------------------------------------------------------ predicates

    /// `KotlinTypeMarker.isNullableType()` (`canBeNull`).
    #[inline]
    pub fn is_nullable_type(self, t: TypeId) -> bool {
        self.can_be_null(t, true)
    }

    /// `isNullableAny()`.
    pub fn is_nullable_any_marker(self, t: TypeId) -> bool {
        self.is_any_constructor(self.type_constructor(t)) && self.is_nullable_type(t)
    }

    /// `KotlinTypeMarker.isNothing()`.
    pub fn is_nothing_marker(self, t: TypeId) -> bool {
        self.is_nothing_constructor(self.type_constructor(t)) && !self.is_nullable_type(t)
    }

    /// `isNullableNothing()`.
    pub fn is_nullable_nothing_marker(self, t: TypeId) -> bool {
        self.is_nothing_constructor(self.type_constructor(t)) && self.is_nullable_type(t)
    }

    /// `isFlexibleNothing()`.
    pub fn is_flexible_nothing(self, t: TypeId) -> bool {
        match flexible_bounds(t) {
            Some((l, u)) => self.is_nothing_marker(l) && self.is_nullable_nothing_marker(u),
            None => false,
        }
    }

    /// `RigidTypeMarker.isClassType()`.
    #[inline]
    pub fn is_class_type(self, t: TypeId) -> bool {
        self.is_class_type_constructor(self.type_constructor_rigid(t))
    }

    /// `isSingleClassifierType()`.
    pub fn is_single_classifier_type(self, t: TypeId) -> bool {
        if self.is_error(t) {
            return false;
        }
        match t.kind() {
            TypeKind::Class { .. } | TypeKind::TypeParameter { .. } | TypeKind::Error { .. } => true,
            TypeKind::Captured { .. } | TypeKind::IntegerLiteral { .. } | TypeKind::Stub { .. } | TypeKind::DefinitelyNotNull { .. } => true,
            TypeKind::TypeVariable { .. } | TypeKind::Intersection { .. } => false,
            TypeKind::Flexible { .. } | TypeKind::Dynamic { .. } => false,
        }
    }

    /// `SimpleTypeMarker.isPrimitiveType()`.
    pub fn is_primitive_type(self, t: TypeId) -> bool {
        tu::is_primitive(t)
    }

    pub fn is_stub_type(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::Stub { .. })
    }
    pub fn is_stub_type_for_variable_in_subtyping(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::Stub { for_subtyping: true, .. })
    }
    /// PCLA does not use stub types for builder inference.
    pub fn is_stub_type_for_builder_inference(self, _t: TypeId) -> bool {
        false
    }

    pub fn is_type_variable_type(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::TypeVariable { .. })
    }

    /// `canHaveUndefinedNullability()`.
    pub fn can_have_undefined_nullability(self, t: TypeId) -> bool {
        matches!(t.kind(), TypeKind::Captured { .. } | TypeKind::TypeVariable { .. } | TypeKind::TypeParameter { .. })
    }

    /// `RigidTypeMarker.isExtensionFunction()`.
    pub fn is_extension_function(self, t: TypeId) -> bool {
        attributes(t).flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0
    }

    /// `KotlinTypeMarker.isUnit()`.
    pub fn is_unit(self, t: TypeId) -> bool {
        self.type_constructor(t) == TypeConstructor::Class(standard_class_ids().unit) && !tu::is_marked_or_flexibly_nullable(t)
    }

    pub fn has_exact_annotation(self, t: TypeId) -> bool {
        attributes(t).flags & attr_flags::EXACT != 0
    }
    pub fn has_no_infer_annotation(self, t: TypeId) -> bool {
        attributes(t).flags & attr_flags::NO_INFER != 0
    }
    pub fn has_enhanced_nullability(self, t: TypeId) -> bool {
        tu::has_enhanced_nullability(t)
    }

    /// `isSignedOrUnsignedNumberType()`.
    pub fn is_signed_or_unsigned_number_type(self, t: TypeId) -> bool {
        match t.kind() {
            TypeKind::IntegerLiteral { .. } => true,
            TypeKind::Class { .. } => tu::is_primitive_number_or_unsigned_number_type(t),
            _ => false,
        }
    }

    // ------------------------------------------------------------------ construction

    /// `makeDefinitelyNotNullOrNotNull(preserveAttributes)`.
    pub fn make_definitely_not_null_or_not_null(self, t: TypeId, preserve_attributes: bool) -> TypeId {
        self.make_cone_type_definitely_not_null_or_not_null(t, false, preserve_attributes)
    }

    /// `createFlexibleType(lowerBound, upperBound)`.
    pub fn create_flexible_type(self, lower: TypeId, upper: TypeId) -> TypeId {
        self.cone_flexible_or_simple_type(lower, upper, false)
    }

    /// `createTrivialFlexibleTypeOrSelf(lowerBound)`.
    pub fn create_trivial_flexible_type_or_self(self, t: TypeId) -> TypeId {
        if self.is_rigid_type(t) && !tu::is_marked_nullable(t) && !t.is_error() {
            self.to_trivial_flexible_type(t)
        } else {
            t
        }
    }

    /// `isTriviallyFlexible(flexibleType)`.
    pub fn is_trivially_flexible(self, t: TypeId) -> bool {
        tu::is_trivial_flexible(t)
    }

    /// `makeLowerBoundDefinitelyNotNullOrNotNull(flexibleType)`.
    pub fn make_lower_bound_definitely_not_null_or_not_null(self, t: TypeId) -> TypeId {
        let (lower, upper) = flexible_bounds(t).expect("flexible");
        tu::new_flexible(self.make_cone_type_definitely_not_null_or_not_null(lower, false, true), upper)
    }

    /// `createSimpleType(constructor, arguments, nullable, isExtensionFunction, contextParameterCount, attributes)`.
    pub fn create_simple_type(
        self,
        c: TypeConstructor,
        arguments: &[Projection],
        nullable: bool,
        is_extension_function: bool,
        context_parameter_count: u8,
        attributes_list: Option<Attrs>,
    ) -> TypeId {
        let mut cone_attrs = attributes_list.unwrap_or_default();
        if is_extension_function || context_parameter_count > 0 {
            assert!(matches!(c, TypeConstructor::Class(_) | TypeConstructor::Error(_)));
            if is_extension_function {
                cone_attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE;
            }
            if context_parameter_count > 0 {
                cone_attrs.context_function_type_params = context_parameter_count;
            }
        }
        match c {
            TypeConstructor::Class(id) => TypeId::intern(TypeData { kind: TypeKind::Class { class: id, args: arguments.into(), nullable }, attrs: cone_attrs }),
            TypeConstructor::TypeParameter(p) => TypeId::intern(TypeData { kind: TypeKind::TypeParameter { param: p, nullable }, attrs: cone_attrs }),
            TypeConstructor::Intersection(t) => {
                if *attributes(t) == cone_attrs {
                    t
                } else {
                    tu::intersection_map_types(t, |x| tu::with_attributes(x, cone_attrs.clone()))
                }
            }
            _ => panic!("Unsupported type constructor: {:?}", c),
        }
    }

    /// `createErrorType(debugName, delegatedType)`.
    pub fn create_error_type(self, debug_name: &str, delegated: Option<TypeId>) -> TypeId {
        TypeId::error_with(ErrorKind::Other(debug_name.into()), delegated, None)
    }

    /// `createUninferredType(constructor)`.
    pub fn create_uninferred_type(self, c: TypeConstructor) -> TypeId {
        TypeId::error(ErrorKind::Other(format!("Uninferred type c: {:?}", c).into()))
    }

    /// `TypeConstructorMarker.toErrorType()`.
    pub fn to_error_type(self, c: TypeConstructor) -> TypeId {
        match c {
            TypeConstructor::Class(id) => self.create_error_type(&format!("Not found classifier: {}", id.as_string()), None),
            _ => self.create_error_type("Unknown reason", None),
        }
    }

    /// `removeAnnotations()` (ConeInferenceContext: drops all attributes).
    pub fn remove_annotations(self, t: TypeId) -> TypeId {
        tu::with_attributes(t, Attrs::default())
    }

    /// `removeExactAnnotation()`.
    pub fn remove_exact_annotation(self, t: TypeId) -> TypeId {
        tu::with_attributes(t, attrs::remove_flags(&attributes(t), attr_flags::EXACT))
    }

    /// `RigidTypeMarker.replaceArguments(newArguments)`.
    pub fn replace_arguments(self, t: TypeId, new_arguments: &[Projection]) -> TypeId {
        tu::with_arguments(t, new_arguments)
    }

    /// `KotlinTypeMarker.replaceArguments(replacement)`.
    pub fn replace_arguments_by(self, t: TypeId, mut replacement: impl FnMut(Projection) -> Projection) -> TypeId {
        match flexible_bounds(t) {
            None => tu::with_arguments_by(t, replacement),
            Some((l, u)) => {
                let nl = tu::with_arguments_by(l, &mut replacement);
                let nu = tu::with_arguments_by(u, &mut replacement);
                self.create_flexible_type(nl, nu)
            }
        }
    }

    /// `replaceArgumentsDeeply(replacement)`.
    pub fn replace_arguments_deeply(self, t: TypeId, replacement: &mut dyn FnMut(Projection) -> Projection) -> TypeId {
        match flexible_bounds(t) {
            None => self.replace_arguments_deeply_rigid(t, replacement),
            Some((l, u)) => {
                let nl = self.replace_arguments_deeply_rigid(l, replacement);
                let nu = self.replace_arguments_deeply_rigid(u, replacement);
                self.create_flexible_type(nl, nu)
            }
        }
    }

    fn replace_arguments_deeply_rigid(self, t: TypeId, replacement: &mut dyn FnMut(Projection) -> Projection) -> TypeId {
        tu::with_arguments_by(t, |arg| {
            let Some(ty) = arg.type_or_none() else { return arg };
            let new_projection =
                if self.arguments_count(ty) > 0 { tu::replace_projection_type(arg, self.replace_arguments_deeply(ty, replacement)) } else { arg };
            replacement(new_projection)
        })
    }

    /// `createTypeWithUpperBoundForIntersectionResult(firstCandidate, secondCandidate)`.
    pub fn create_type_with_upper_bound_for_intersection_result(self, first: TypeId, second: TypeId) -> TypeId {
        let l = first.lower_bound_if_flexible();
        assert!(matches!(l.kind(), TypeKind::Intersection { .. }), "Expected type is intersection, found {:?}", first);
        tu::intersection_with_upper_bound(l, Some(second))
    }

    /// `getUpperBoundForApproximationOfIntersectionType()`.
    pub fn get_upper_bound_for_approximation_of_intersection_type(self, t: TypeId) -> Option<TypeId> {
        match t.kind() {
            TypeKind::Intersection { upper_bound_for_approximation, .. } => *upper_bound_for_approximation,
            _ => None,
        }
    }

    /// `convertToNonRaw()`.
    pub fn convert_to_non_raw(self, t: TypeId) -> TypeId {
        tu::convert_to_non_raw_version(t)
    }

    /// `intersectTypes(types)`.
    pub fn intersect_types(self, types: &[TypeId]) -> TypeId {
        super::intersector::intersect_types(self, types, None)
    }

    /// `findCommonIntegerLiteralTypesSuperType(explicitSupertypes)`.
    pub fn find_common_integer_literal_types_super_type(self, types: &[TypeId]) -> Option<TypeId> {
        super::integer_literals::find_common_super_type(types)
    }

    /// `TypeConstructorMarker.getApproximatedIntegerLiteralType(expectedType)`.
    pub fn get_approximated_integer_literal_type(self, c: TypeConstructor, expected: Option<TypeId>) -> TypeId {
        match c {
            TypeConstructor::IntegerLiteral(t) => super::integer_literals::get_approximated_type(t, expected),
            _ => panic!("not an integer literal type constructor: {:?}", c),
        }
    }

    /// `unionTypeAttributes(types)`.
    pub fn union_type_attributes(self, types: &[TypeId]) -> Attrs {
        let mut it = types.iter();
        let mut acc = attributes(*it.next().expect("empty")).into_owned();
        for t in it {
            acc = attrs::union(&acc, &attributes(*t));
        }
        acc
    }

    /// `replaceCustomAttributes(newAttributes)`.
    pub fn replace_custom_attributes(self, t: TypeId, new_attributes: &Attrs) -> TypeId {
        let (new_custom, _) = attrs::split_custom(new_attributes);
        let (_, keep) = attrs::split_custom(&attributes(t));
        tu::with_attributes(t, attrs::add(&new_custom, &keep))
    }

    /// `supportsImprovedVarianceInCst()`.
    pub fn supports_improved_variance_in_cst(self) -> bool {
        self.supports(LanguageFeature::ImprovedVarianceInCst)
    }

    // ------------------------------------------------------------------ depth / contains

    /// `RigidTypeMarker.typeDepth()` / `KotlinTypeMarker.typeDepth()`.
    pub fn type_depth(self, t: TypeId) -> usize {
        match t.kind() {
            TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => self.type_depth(*lower).max(self.type_depth(*upper)),
            TypeKind::DefinitelyNotNull { original } => self.type_depth(*original),
            TypeKind::Class { .. } => {
                let expanded = self.fully_expanded_type(t);
                if expanded != t {
                    return self.type_depth(expanded);
                }
                self.type_depth_of_arguments(t)
            }
            _ => self.type_depth_of_arguments(t),
        }
    }

    fn type_depth_of_arguments(self, t: TypeId) -> usize {
        let mut max_argument_depth = 0;
        for arg in t.type_arguments() {
            let current = match arg.type_or_none() {
                None => 1,
                Some(x) => self.type_depth(x),
            };
            max_argument_depth = max_argument_depth.max(current);
        }
        max_argument_depth + 1
    }

    /// `typeDepthForApproximation()`.
    pub fn type_depth_for_approximation(self, t: TypeId) -> usize {
        match t.kind() {
            TypeKind::Captured { constructor, .. } => constructor.data().projection.type_or_none().map(|x| self.type_depth(x)).unwrap_or(1),
            _ => self.type_depth(t),
        }
    }

    /// `KotlinTypeMarker.contains(predicate)` (ConeInferenceContext.containsInternal).
    pub fn contains(self, t: TypeId, predicate: &mut dyn FnMut(TypeId) -> bool) -> bool {
        if predicate(t) {
            return true;
        }
        if let Some((l, u)) = flexible_bounds(t) {
            if self.contains(l, predicate) {
                return true;
            }
            if !tu::is_trivial_flexible(t) && self.contains(u, predicate) {
                return true;
            }
        }
        match t.kind() {
            TypeKind::DefinitelyNotNull { original } => {
                if self.contains(*original, predicate) {
                    return true;
                }
            }
            TypeKind::Intersection { types, .. } => return types.iter().any(|x| self.contains(*x, predicate)),
            TypeKind::Captured { constructor, .. } => {
                return constructor.data().projection.type_or_none().is_some_and(|x| self.contains(x, predicate));
            }
            _ => {}
        }
        for arg in t.type_arguments() {
            if let Some(x) = arg.type_or_none() {
                if self.contains(x, predicate) {
                    return true;
                }
            }
        }
        false
    }

    /// `singleBestRepresentative()`.
    pub fn single_best_representative(self, types: &[TypeId]) -> Option<TypeId> {
        if types.len() == 1 {
            return Some(types[0]);
        }
        let mut state = self.new_type_checker_state(true, true);
        types.iter().copied().find(|&candidate| {
            types.iter().all(|&other| candidate == other || AbstractTypeChecker::equal_types(&mut state, candidate, other))
        })
    }

    // ------------------------------------------------------------------ type checker states

    /// `newTypeCheckerState(errorTypesEqualToAnything, stubTypesEqualToAnything, dnnTypesEqualToFlexible = false)`.
    pub fn new_type_checker_state(self, error_types_equal_to_anything: bool, stub_types_equal_to_anything: bool) -> TypeCheckerState<'a, NoHooks> {
        TypeCheckerState::new(self, error_types_equal_to_anything, stub_types_equal_to_anything, false, NoHooks)
    }

    /// `substitutionSupertypePolicy(type)`.
    pub fn substitution_supertype_policy(self, t: TypeId) -> SupertypesPolicy {
        if self.arguments_count(t) == 0 {
            return SupertypesPolicy::LowerIfFlexible;
        }
        let substitutor = match t.kind() {
            TypeKind::Class { class, args, .. } => {
                let params = self.env.class_type_parameters(*class);
                let substitution: SmallVec<[(TypeParamId, TypeId); 4]> = params
                    .iter()
                    .zip(args.iter())
                    .map(|(p, a)| (*p, if matches!(a, Projection::Star) { standard_types().nullable_any } else { a.type_or_none().unwrap() }))
                    .collect();
                ConeSubstitutorByMap::create(substitution, false)
            }
            _ => None,
        };
        SupertypesPolicy::Substitute(substitutor)
    }

    /// `typeSubstitutorByTypeConstructor(map)`.
    pub fn type_substitutor_by_type_constructor(self, map: Vec<(TypeConstructor, TypeId)>) -> ConeTypeSubstitutorByTypeConstructor {
        ConeTypeSubstitutorByTypeConstructor::new(map, false)
    }

    /// `createSubstitutorForSuperTypes(baseType)` (`createSubstitutionForSupertype`).
    pub fn create_substitutor_for_super_types(self, base: TypeId) -> Option<Option<ConeSubstitutorByMap>> {
        if !tu::is_lookup_tag_based(base) {
            return None;
        }
        let TypeKind::Class { class, args, .. } = base.kind() else { return Some(None) };
        let Some(info) = self.env.class_info(*class) else { return Some(None) };
        if !matches!(info.like, ClassLikeKind::Class(_)) {
            return Some(None);
        }
        let mapping: SmallVec<[(TypeParamId, TypeId); 4]> = self
            .env
            .class_type_parameters(*class)
            .iter()
            .zip(args.iter())
            .map(|(p, a)| {
                let t = match a {
                    Projection::Invariant(t) => *t,
                    _ => TypeId::error(ErrorKind::Other("illegal projection usage".into())),
                };
                (*p, t)
            })
            .collect();
        Some(ConeSubstitutorByMap::create(mapping, false))
    }

    // ------------------------------------------------------------------ function types

    /// `ConeKotlinType.functionTypeKind(session)`.
    pub fn function_type_kind(self, t: TypeId) -> Option<FunctionTypeKind> {
        let l = t.lower_bound_if_flexible();
        if !tu::is_class_like(l) {
            return None;
        }
        let expanded = self.fully_expanded_type(l);
        match expanded.kind() {
            TypeKind::Class { class, .. } => FunctionTypeKind::of_class_id(*class),
            _ => None,
        }
    }

    /// `isSomeFunctionType(session)` / `isFunctionOrKFunctionWithAnySuspendability()`.
    pub fn is_some_function_type(self, t: TypeId) -> bool {
        self.function_type_kind(t).is_some()
    }

    /// `isExtensionFunctionType()`.
    pub fn is_extension_function_type(self, t: TypeId) -> bool {
        self.is_extension_function_type_cone(t)
    }

    /// `ConeKotlinType.isTypeOrSubtypeOf(predicate)` (DFS over unsubstituted supertypes).
    pub fn is_type_or_subtype_of(self, t: TypeId, predicate: &mut dyn FnMut(TypeId) -> bool) -> bool {
        if predicate(t) {
            return true;
        }
        let mut visited = rustc_hash::FxHashSet::default();
        let mut stack = vec![t];
        while let Some(current) = stack.pop() {
            if !visited.insert(current) {
                continue;
            }
            if current != t && predicate(current) {
                return true;
            }
            let supers = self.supertypes(self.type_constructor(current));
            for s in supers.iter().rev() {
                stack.push(*s);
            }
        }
        false
    }

    /// `isBuiltinFunctionTypeOrSubtype()`.
    pub fn is_builtin_function_type_or_subtype(self, t: TypeId) -> bool {
        self.is_type_or_subtype_of(t, &mut |x| self.is_some_function_type(x.lower_bound_if_flexible()))
    }

    /// `getNonReflectFunctionTypeConstructor(parametersNumber, kind)`.
    pub fn get_non_reflect_function_type_constructor(self, parameters_number: usize, kind: FunctionTypeKind) -> TypeConstructor {
        TypeConstructor::Class(kind.non_reflect_kind().numbered_class_id(parameters_number))
    }

    /// `getReflectFunctionTypeConstructor(parametersNumber, kind)`.
    pub fn get_reflect_function_type_constructor(self, parameters_number: usize, kind: FunctionTypeKind) -> TypeConstructor {
        TypeConstructor::Class(kind.reflect_kind().numbered_class_id(parameters_number))
    }

    /// `nullableAnyType` etc. as `ConeClassLikeType` with given nullability.
    pub fn class_type(self, id: ClassId, nullable: bool) -> TypeId {
        TypeId::class(id, Args::new(), nullable)
    }
}
