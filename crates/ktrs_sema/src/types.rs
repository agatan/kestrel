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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct TypeParamId(pub u32);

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
    Uninferred,
    RecursionInImplicitTypes,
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
    pub annotations: SmallVec<[ClassId; 1]>,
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
        self.flags == 0 && self.abbreviation.is_none() && self.context_function_type_params == 0 && self.annotations.is_empty()
    }
}

/// Integer literal type kinds (`ConeIntegerLiteralConstantType` / operator type).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct IntegerLiteral {
    pub value: i64,
    pub is_unsigned: bool,
    /// Literal written with explicit `L`/`u` suffix or result of an operator on literals.
    pub is_operator_result: bool,
    /// Bitmask of possible types: Int=1, Long=2, Byte=4, Short=8, UInt=16, ULong=32, UByte=64, UShort=128.
    pub possible: u8,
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
    /// `ConeCapturedType`. `id` makes every capture distinct.
    Captured { id: u32, projection: Projection, lower: Option<TypeId>, nullable: bool, from_type_variable: bool },
    /// `ConeTypeVariableType`.
    TypeVariable { var: TypeVarId, nullable: bool },
    /// `ConeStubType` (builder inference).
    Stub { var: TypeVarId, nullable: bool, for_subtyping: bool },
    /// `ConeIntegerLiteralType`.
    IntegerLiteral { lit: IntegerLiteral, nullable: bool },
    /// `ConeErrorType`. `id` makes every error distinct (FIR uses identity equality).
    Error { id: u32, kind: ErrorKind, delegated: Option<TypeId>, nullable: bool },
    /// `ConeDynamicType` (JS only, kept for completeness).
    Dynamic { lower: TypeId, upper: TypeId },
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct TypeData {
    pub kind: TypeKind,
    pub attrs: Attrs,
}

static TYPES: LazyLock<Interner<TypeData>> = LazyLock::new(Interner::new);
static UNIQUE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn fresh_unique() -> u32 {
    UNIQUE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(u32);

impl TypeId {
    #[inline]
    pub fn intern(data: TypeData) -> TypeId {
        TypeId(TYPES.intern(data))
    }
    #[inline]
    pub fn of(kind: TypeKind) -> TypeId {
        Self::intern(TypeData { kind, attrs: Attrs::default() })
    }
    #[inline]
    pub fn data(self) -> &'static TypeData {
        TYPES.get(self.0)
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
        self.0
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
        Self::of(TypeKind::Error { id: fresh_unique(), kind, delegated: None, nullable: false })
    }
    pub fn new_captured(projection: Projection, lower: Option<TypeId>, from_type_variable: bool) -> TypeId {
        Self::of(TypeKind::Captured { id: fresh_unique(), projection, lower, nullable: false, from_type_variable })
    }

    /// `isMarkedNullable` (does not look into flexible bounds).
    pub fn is_marked_nullable(self) -> bool {
        match *self.kind() {
            TypeKind::Class { nullable, .. }
            | TypeKind::TypeParameter { nullable, .. }
            | TypeKind::Captured { nullable, .. }
            | TypeKind::TypeVariable { nullable, .. }
            | TypeKind::Stub { nullable, .. }
            | TypeKind::IntegerLiteral { nullable, .. }
            | TypeKind::Error { nullable, .. } => nullable,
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
            TypeKind::Captured { id, projection, lower, from_type_variable, .. } => {
                TypeKind::Captured { id: *id, projection: *projection, lower: *lower, nullable, from_type_variable: *from_type_variable }
            }
            TypeKind::TypeVariable { var, .. } => TypeKind::TypeVariable { var: *var, nullable },
            TypeKind::Stub { var, for_subtyping, .. } => TypeKind::Stub { var: *var, nullable, for_subtyping: *for_subtyping },
            TypeKind::IntegerLiteral { lit, .. } => TypeKind::IntegerLiteral { lit: *lit, nullable },
            TypeKind::Error { id, kind, delegated, .. } => TypeKind::Error { id: *id, kind: kind.clone(), delegated: *delegated, nullable },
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
        let e1 = TypeId::error(ErrorKind::Uninferred);
        let e2 = TypeId::error(ErrorKind::Uninferred);
        assert_ne!(e1, e2);
    }
}
