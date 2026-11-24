//! Kotlin types: the Rust counterpart of FIR's `ConeKotlinType` hierarchy
//! (compiler/fir/cones in the Kotlin project, Apache-2.0).
//!
//! Types are immutable and hash-consed into a global table; a `TypeId` is a `u32` and type
//! equality (including attributes) is id equality. Classifiers are referenced by `ClassId`
//! (like FIR lookup tags), so types never force symbol loading.

use std::fmt;
use std::sync::LazyLock;

use smallvec::SmallVec;

use crate::intern::Interner;
use crate::name::ClassId;

/// Id of a declared type parameter (global, see `symbols`).
/// Stored as `id + 1` (`Option` of it needs no extra space); order, hash and `Debug` are
/// those of the plain id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeParamId(crate::name::IdNz);

impl TypeParamId {
    #[inline]
    pub const fn new(id: u32) -> TypeParamId {
        TypeParamId(crate::name::IdNz::new(id))
    }
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0.get()
    }
}

impl std::fmt::Debug for TypeParamId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TypeParamId({})", self.raw())
    }
}

/// Id of an inference type variable (unique per constraint system creation).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct TypeVarId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Variance {
    Invariant,
    In,
    Out,
}

/// `ConeTypeProjection`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Projection {
    Star,
    Invariant(TypeId),
    In(TypeId),
    Out(TypeId),
    /// `ConeKotlinTypeConflictingProjection`.
    Conflicting(TypeId),
}

impl Projection {
    #[inline]
    pub fn type_or_none(self) -> Option<TypeId> {
        match self {
            Projection::Star => None,
            Projection::Invariant(t) | Projection::In(t) | Projection::Out(t) | Projection::Conflicting(t) => Some(t),
        }
    }
    #[inline]
    pub fn kind(self) -> Option<Variance> {
        match self {
            Projection::Star => None,
            Projection::Invariant(_) | Projection::Conflicting(_) => Some(Variance::Invariant),
            Projection::In(_) => Some(Variance::In),
            Projection::Out(_) => Some(Variance::Out),
        }
    }
}

pub type Args = SmallVec<[Projection; 2]>;

/// Error type causes (`ConeDiagnostic` subset relevant to type identity).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ErrorKind {
    UnresolvedType(Box<str>),
    UnresolvedQualifier(Box<str>),
    /// `ConeCannotInferTypeParameterType` (`isUninferredParameter`): a variable of the type
    /// parameter fixed without information.
    Uninferred(Option<TypeParamId>),
    /// `ConeCannotInferTypeParameterType` on a type that is not an uninferred parameter
    /// (`isUninferredParameter = false`): the non-projection parametrization of a SAM type whose
    /// star-projected type parameter has a cycle in its upper bounds
    /// (`buildSubstitutorWithUpperBounds`). `reason` is the type ref's text in FIR dumps.
    CannotInferTypeParameterType { parameter: TypeParamId, reason: Box<str> },
    RecursionInImplicitTypes,
    /// `ConeCannotInferValueParameterType`: the type of a lambda's value parameter (`parameter`:
    /// its name, `None` for an implicit `it`) neither declared nor known before the lambda was
    /// analyzed. `top_level_lambda`: the lambda is the argument of the synthetic call of a
    /// lambda outside any call (`isTopLevelLambda`).
    CannotInferValueParameterType { parameter: Option<crate::name::Name>, top_level_lambda: bool },
    /// The type of an access whose diagnostic ends the resolution of everything using it as a
    /// receiver (`ErrorNodeDiagnosticCollectorComponent.cannotBeResolved`: an unresolved name, an
    /// access before the super call, an ambiguous or unavailable `super`, an unresolved or
    /// ambiguous label). Carried by the variables it initializes, as `ConeErrorType.diagnostic`.
    /// Rendered as [`ErrorKind::Other`].
    CannotBeResolved(Box<str>),
    Other(Box<str>),
}

/// Special attributes of a type (`ConeAttributes`). Kept as a small sorted set so that
/// interning stays structural.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Attrs {
    pub flags: u16,
    /// Abbreviated (type alias) form, used for rendering and some checkers.
    pub abbreviation: Option<TypeId>,
    /// Number of context parameters for context function types.
    pub context_function_type_params: u8,
    /// Type-use annotations (by class id), e.g. `@Composable`, kept for checkers.
    pub annotations: thin_vec::ThinVec<ClassId>,
    /// `@ParameterName("x")` on function type parameters.
    pub parameter_name: Option<crate::name::Name>,
    /// `RefinedTypeForDataFlowTypeAttribute`: the type smart casts use for the value of a
    /// synthetic call whose expected type was added as an equality constraint.
    pub refined_type_for_data_flow: Option<TypeId>,
    /// `SourceAttribute` (FirUpperBoundViolatedHelpers.kt): the written type argument a type
    /// comes from, kept through type alias expansion. Only the upper bound checkers set it.
    pub source: Option<TypeArgumentSource>,
}

/// `FirTypeRefSource`: the type ref of a written type argument (`None` for a star projection or
/// a fallback) and where to report. The ids belong to the arena the checker runs on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TypeArgumentSource {
    pub type_ref: Option<crate::hir::TypeRefId>,
    pub source: crate::hir::Source,
    /// An inferred type argument of a call (`computeTypeArguments`): `source` is the callee's
    /// (`KtFakeSourceElementKind.ImplicitTypeArgument`) and upstream's type ref is a resolved
    /// one without a written type (`type_ref` is `None`).
    pub implicit: bool,
}

pub mod attr_flags {
    pub const EXTENSION_FUNCTION_TYPE: u16 = 1 << 0;
    pub const UNSAFE_VARIANCE: u16 = 1 << 1;
    pub const EXACT: u16 = 1 << 2;
    pub const NO_INFER: u16 = 1 << 3;
    /// Nullability enhanced from Java annotations.
    pub const ENHANCED_NULLABILITY: u16 = 1 << 4;
    pub const RAW: u16 = 1 << 5;
    pub const PARAMETER_NAME: u16 = 1 << 6;
    pub const IMPLICIT_FLEXIBLE: u16 = 1 << 7;
}

impl Attrs {
    pub fn is_empty(&self) -> bool {
        self.flags == 0 && self.abbreviation.is_none() && self.context_function_type_params == 0 && self.annotations.is_empty() && self.parameter_name.is_none() && self.refined_type_for_data_flow.is_none() && self.source.is_none()
    }
}

/// Integer literal type kinds (`ConeIntegerLiteralConstantType` / operator type).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct IntegerLiteral {
    /// Value of a `ConeIntegerLiteralConstantType` (0 for operator types).
    pub value: i64,
    pub is_unsigned: bool,
    /// `ConeIntegerConstantOperatorType`: result of an operator call on integer literals.
    pub is_operator_result: bool,
    /// Bitmask of possible types: Int=1, Long=2, Byte=4, Short=8, UInt=16, ULong=32, UByte=64, UShort=128.
    /// Iterating bits from low to high yields upstream's `possibleTypes` order.
    pub possible: u8,
}

/// `org.jetbrains.kotlin.types.model.CaptureStatus`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CaptureStatus {
    ForSubtyping,
    ForIncorporation,
    FromExpression,
}

/// Id of a `ConeCapturedTypeConstructor`. Every capture creates a fresh constructor, and
/// captured types are equal iff their constructors (and nullability) are, as in FIR.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct CapturedConstructorId(pub u32);

/// `ConeCapturedTypeConstructor`.
pub struct CapturedConstructorData {
    pub projection: Projection,
    pub lower_type: Option<TypeId>,
    pub capture_status: CaptureStatus,
    /// `supertypes` is a `var` upstream: it is assigned once right after creation because
    /// the supertypes may refer to the captured type itself. `None` (unset) means `null`.
    pub supertypes: std::sync::OnceLock<Box<[TypeId]>>,
    pub type_parameter: Option<TypeParamId>,
}

static CAPTURED_CONSTRUCTORS: LazyLock<crate::intern::Arena<CapturedConstructorData>> = LazyLock::new(crate::intern::Arena::new);

impl CapturedConstructorId {
    pub fn alloc(data: CapturedConstructorData) -> CapturedConstructorId {
        CapturedConstructorId(CAPTURED_CONSTRUCTORS.alloc(data))
    }
    #[inline]
    pub fn data(self) -> &'static CapturedConstructorData {
        CAPTURED_CONSTRUCTORS.get(self.0)
    }
    /// Supertypes, empty when never initialized (`supertypes.orEmpty()`).
    #[inline]
    pub fn supertypes(self) -> &'static [TypeId] {
        self.data().supertypes.get().map(|s| &s[..]).unwrap_or(&[])
    }
    /// Initializes the supertypes (the `supertypes = ...` assignment upstream). Panics if
    /// they were already set: upstream assigns them exactly once.
    pub fn init_supertypes(self, supertypes: Box<[TypeId]>) {
        if self.data().supertypes.set(supertypes).is_err() {
            panic!("supertypes of captured type constructor {:?} initialized twice", self);
        }
    }
}

/// Which `ConeTypeVariable` subclass a type variable is (fir/semantics.api
/// .../resolve/inference/ConeTypeVariables.kt).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TypeVarKind {
    /// Plain `ConeTypeVariable` (e.g. synthetic calls, PCLA).
    Plain,
    /// `ConeTypeParameterBasedTypeVariable`: `original_type_parameter` is the type parameter.
    TypeParameterBased,
    /// `ConeTypeVariableForPostponedAtom` (lambda / callable reference return and callable
    /// reference parameter types created by `PostponedArgumentInputTypesResolver`).
    PostponedAtom,
    /// `ConeTypeVariableForLambdaParameterType`.
    LambdaParameterType,
    /// `ConeTypeVariableForLambdaReturnType` (its anonymous function is tracked by the atom).
    LambdaReturnType,
}

/// `ConeTypeVariableTypeConstructor` data.
pub struct TypeVarData {
    pub debug_name: crate::name::Name,
    pub original_type_parameter: Option<TypeParamId>,
    /// `isContainedInInvariantOrContravariantPositions` (mutable upstream).
    pub contained_in_invariant_or_contravariant_positions: std::sync::atomic::AtomicBool,
    pub kind: TypeVarKind,
}

static TYPE_VARS: LazyLock<crate::intern::Arena<TypeVarData>> = LazyLock::new(crate::intern::Arena::new);

impl TypeVarId {
    pub fn alloc(data: TypeVarData) -> TypeVarId {
        TypeVarId(TYPE_VARS.alloc(data))
    }
    #[inline]
    pub fn data(self) -> &'static TypeVarData {
        TYPE_VARS.get(self.0)
    }
}

/// `ConeKotlinType` variants.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum TypeKind {
    /// `ConeClassLikeTypeImpl`.
    Class { class: ClassId, args: Args, nullable: bool },
    /// `ConeTypeParameterType`.
    TypeParameter { param: TypeParamId, nullable: bool },
    /// `ConeFlexibleType` (and `ConeRawType` when `attrs` has RAW).
    Flexible { lower: TypeId, upper: TypeId },
    /// `ConeDefinitelyNotNullType`.
    DefinitelyNotNull { original: TypeId },
    /// `ConeIntersectionType`.
    Intersection { types: SmallVec<[TypeId; 2]>, upper_bound_for_approximation: Option<TypeId> },
    /// `ConeCapturedType`. The constructor id makes every capture distinct.
    Captured { constructor: CapturedConstructorId, nullable: bool },
    /// `ConeTypeVariableType`.
    TypeVariable { var: TypeVarId, nullable: bool },
    /// `ConeStubType` (builder inference).
    Stub { var: TypeVarId, nullable: bool, for_subtyping: bool },
    /// `ConeIntegerLiteralType`.
    IntegerLiteral { lit: IntegerLiteral, nullable: bool },
    /// `ConeErrorType`. `id` makes every error distinct (FIR uses identity equality).
    /// `nullable` is `Boolean?` upstream: `None` means unknown (`canBeNull` is then true).
    Error { id: u32, kind: Box<ErrorKind>, delegated: Option<TypeId>, nullable: Option<bool> },
    /// `ConeDynamicType` (JS only, kept for completeness).
    Dynamic { lower: TypeId, upper: TypeId },
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct TypeData {
    pub kind: TypeKind,
    pub attrs: Attrs,
}

/// Sized for large projects (millions of types; a project of 15k files interns ~5M): the
/// tables' control bytes are 1 byte per slot, untouched slots are not resident.
static TYPES: LazyLock<Interner<TypeData>> = LazyLock::new(|| Interner::with_capacity(4 << 20));
static UNIQUE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn fresh_unique() -> u32 {
    UNIQUE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(crate::name::IdNz);

impl TypeId {
    #[inline]
    pub fn intern(data: TypeData) -> TypeId {
        TypeId(crate::name::IdNz::new(TYPES.intern(data)))
    }
    #[inline]
    pub fn of(kind: TypeKind) -> TypeId {
        Self::intern(TypeData { kind, attrs: Attrs::default() })
    }
    #[inline]
    pub fn data(self) -> &'static TypeData {
        TYPES.get(self.0.get())
    }
    #[inline]
    pub fn kind(self) -> &'static TypeKind {
        &self.data().kind
    }
    #[inline]
    pub fn attrs(self) -> &'static Attrs {
        &self.data().attrs
    }
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0.get()
    }
    /// The type whose [`TypeId::raw`] is `raw` (handles given out to lint rules).
    #[inline]
    pub const fn from_raw(raw: u32) -> TypeId {
        TypeId(crate::name::IdNz::new(raw))
    }

    pub fn class(class: ClassId, args: impl Into<Args>, nullable: bool) -> TypeId {
        Self::of(TypeKind::Class { class, args: args.into(), nullable })
    }
    pub fn class_with_attrs(class: ClassId, args: impl Into<Args>, nullable: bool, attrs: Attrs) -> TypeId {
        Self::intern(TypeData { kind: TypeKind::Class { class, args: args.into(), nullable }, attrs })
    }
    pub fn type_parameter(param: TypeParamId, nullable: bool) -> TypeId {
        Self::of(TypeKind::TypeParameter { param, nullable })
    }
    pub fn flexible(lower: TypeId, upper: TypeId) -> TypeId {
        Self::of(TypeKind::Flexible { lower, upper })
    }
    pub fn definitely_not_null(original: TypeId) -> TypeId {
        Self::of(TypeKind::DefinitelyNotNull { original })
    }
    pub fn error(kind: ErrorKind) -> TypeId {
        Self::of(TypeKind::Error { id: fresh_unique(), kind: Box::new(kind), delegated: None, nullable: None })
    }
    pub fn error_with(kind: ErrorKind, delegated: Option<TypeId>, nullable: Option<bool>) -> TypeId {
        Self::of(TypeKind::Error { id: fresh_unique(), kind: Box::new(kind), delegated, nullable })
    }
    /// `ConeCapturedType(constructor = ConeCapturedTypeConstructor(...))`.
    pub fn new_captured(data: CapturedConstructorData) -> TypeId {
        Self::of(TypeKind::Captured { constructor: CapturedConstructorId::alloc(data), nullable: false })
    }

    /// `isMarkedNullable` (does not look into flexible bounds).
    pub fn is_marked_nullable(self) -> bool {
        match *self.kind() {
            TypeKind::Class { nullable, .. }
            | TypeKind::TypeParameter { nullable, .. }
            | TypeKind::Captured { nullable, .. }
            | TypeKind::TypeVariable { nullable, .. }
            | TypeKind::Stub { nullable, .. }
            | TypeKind::IntegerLiteral { nullable, .. } => nullable,
            TypeKind::Error { nullable, .. } => nullable == Some(true),
            _ => false,
        }
    }

    /// Lower bound for flexible types, self otherwise (`lowerBoundIfFlexible`).
    #[inline]
    pub fn lower_bound_if_flexible(self) -> TypeId {
        match *self.kind() {
            TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => lower,
            _ => self,
        }
    }
    #[inline]
    pub fn upper_bound_if_flexible(self) -> TypeId {
        match *self.kind() {
            TypeKind::Flexible { upper, .. } | TypeKind::Dynamic { upper, .. } => upper,
            _ => self,
        }
    }
    #[inline]
    pub fn is_flexible(self) -> bool {
        matches!(self.kind(), TypeKind::Flexible { .. } | TypeKind::Dynamic { .. })
    }
    #[inline]
    pub fn is_error(self) -> bool {
        matches!(self.kind(), TypeKind::Error { .. })
    }
    /// Class id of a class-like type (after unwrapping flexibility and DNN).
    pub fn class_id(self) -> Option<ClassId> {
        match self.lower_bound_if_flexible().kind() {
            TypeKind::Class { class, .. } => Some(*class),
            TypeKind::DefinitelyNotNull { original } => original.class_id(),
            _ => None,
        }
    }
    /// Type arguments (of the lower bound for flexible types), empty for others.
    pub fn type_arguments(self) -> &'static [Projection] {
        match self.lower_bound_if_flexible().kind() {
            TypeKind::Class { args, .. } => args,
            _ => &[],
        }
    }

    /// `refinedTypeForDataFlowOrSelf`.
    #[inline]
    pub fn refined_type_for_data_flow_or_self(self) -> TypeId {
        self.attrs().refined_type_for_data_flow.unwrap_or(self)
    }

    /// Same type with replaced attributes.
    pub fn with_attrs(self, attrs: Attrs) -> TypeId {
        let d = self.data();
        if d.attrs == attrs {
            return self;
        }
        Self::intern(TypeData { kind: d.kind.clone(), attrs })
    }

    /// `withNullability(nullable)` for a type that carries a nullability flag; flexible and
    /// intersection types are handled by the type context (`typecontext` module).
    pub fn with_marked_nullable(self, nullable: bool) -> TypeId {
        if self.is_marked_nullable() == nullable {
            return self;
        }
        let d = self.data();
        let kind = match &d.kind {
            TypeKind::Class { class, args, .. } => TypeKind::Class { class: *class, args: args.clone(), nullable },
            TypeKind::TypeParameter { param, .. } => TypeKind::TypeParameter { param: *param, nullable },
            TypeKind::Captured { constructor, .. } => TypeKind::Captured { constructor: *constructor, nullable },
            TypeKind::TypeVariable { var, .. } => TypeKind::TypeVariable { var: *var, nullable },
            TypeKind::Stub { var, for_subtyping, .. } => TypeKind::Stub { var: *var, nullable, for_subtyping: *for_subtyping },
            TypeKind::IntegerLiteral { lit, .. } => TypeKind::IntegerLiteral { lit: *lit, nullable },
            TypeKind::Error { id, kind, delegated, .. } => TypeKind::Error { id: *id, kind: kind.clone(), delegated: *delegated, nullable: Some(nullable) },
            other => panic!("with_marked_nullable on {:?}", other),
        };
        Self::intern(TypeData { kind, attrs: d.attrs.clone() })
    }
}

impl fmt::Debug for TypeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", crate::render::render_type(*self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::name::ClassId;

    #[test]
    fn hash_consing() {
        let string = ClassId::from_string("kotlin/String");
        let list = ClassId::from_string("kotlin/collections/List");
        let s = TypeId::class(string, Args::new(), false);
        let a = TypeId::class(list, smallvec::smallvec![Projection::Out(s)], false);
        let b = TypeId::class(list, smallvec::smallvec![Projection::Out(s)], false);
        assert_eq!(a, b);
        assert_ne!(a, a.with_marked_nullable(true));
        assert_eq!(a.with_marked_nullable(true).with_marked_nullable(false), a);
        assert_eq!(a.class_id(), Some(list));
        let e1 = TypeId::error(ErrorKind::Uninferred(None));
        let e2 = TypeId::error(ErrorKind::Uninferred(None));
        assert_ne!(e1, e2);
    }
}
