//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/model/ConstraintStorage.kt
//! (`ConstraintKind`, `Constraint`, `InitialConstraint`, `checkConstraint`) from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream compares constraints and initial constraints by identity in several places
//! (`it !== constraint`, identity sets when merging systems, `IncorporationConstraintPosition`
//! equality); both are reference counted here (`ConstraintRef`, `InitialConstraintRef`) and
//! compared with `Rc::ptr_eq` where upstream uses identity.

use std::fmt;
use std::rc::Rc;

use ktrs_sema::typesystem::checker::AbstractTypeChecker;
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::{TypeId, TypeKind, TypeVarId};

use super::position::{ConstraintPosition, IncorporationConstraintPosition};

/// `ConstraintKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConstraintKind {
    Lower,
    Upper,
    Equality,
}

impl ConstraintKind {
    #[inline]
    pub fn is_lower(self) -> bool {
        self == ConstraintKind::Lower
    }
    #[inline]
    pub fn is_upper(self) -> bool {
        self == ConstraintKind::Upper
    }
    #[inline]
    pub fn is_equal(self) -> bool {
        self == ConstraintKind::Equality
    }
    /// For EQUALITY, we effectively have both directions.
    #[inline]
    pub fn implies_lower(self) -> bool {
        !self.is_upper()
    }
    /// For EQUALITY, we effectively have both directions.
    #[inline]
    pub fn implies_upper(self) -> bool {
        !self.is_lower()
    }
    pub fn opposite(self) -> ConstraintKind {
        match self {
            ConstraintKind::Lower => ConstraintKind::Upper,
            ConstraintKind::Upper => ConstraintKind::Lower,
            ConstraintKind::Equality => ConstraintKind::Equality,
        }
    }
}

/// `Constraint.derivedFrom`: the set of type variables which led to the creation of a
/// constraint via the second incorporation kind. Almost always empty; shared on clone.
#[derive(Clone, Default, Debug)]
pub struct DerivedFrom(Option<Rc<[TypeVarId]>>);

impl DerivedFrom {
    pub const EMPTY: DerivedFrom = DerivedFrom(None);

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn contains(&self, v: TypeVarId) -> bool {
        self.0.as_deref().is_some_and(|s| s.binary_search(&v).is_ok())
    }

    pub fn as_slice(&self) -> &[TypeVarId] {
        self.0.as_deref().unwrap_or(&[])
    }

    /// Set union (`derivedFrom + other.derivedFrom`).
    pub fn union(&self, other: &DerivedFrom) -> DerivedFrom {
        match (&self.0, &other.0) {
            (None, _) => other.clone(),
            (_, None) => self.clone(),
            (Some(a), Some(b)) => {
                let mut v: Vec<TypeVarId> = a.iter().chain(b.iter()).copied().collect();
                v.sort_unstable();
                v.dedup();
                DerivedFrom(Some(v.into()))
            }
        }
    }

    /// `SmartSet.create(a).also { it.addAll(b) }.also { it.add(v) }`.
    pub fn union_with(&self, other: &DerivedFrom, v: TypeVarId) -> DerivedFrom {
        let mut all: Vec<TypeVarId> = self.as_slice().iter().chain(other.as_slice()).copied().collect();
        all.push(v);
        all.sort_unstable();
        all.dedup();
        DerivedFrom(Some(all.into()))
    }
}

/// `Constraint`.
pub struct Constraint {
    pub kind: ConstraintKind,
    /// Flexible types are allowed here.
    pub type_: TypeId,
    pub position: IncorporationConstraintPosition,
    /// `typeHashCode`: upstream groups constraints by `type.hashCode()`, where a flexible
    /// type's hash is its lower bound's and a DNN type's hash is its original's. The only
    /// non-equal types whose equal hash upstream relies on are `T!!..T?` and `T..T?`
    /// (`isStrongerThanLowerAndFlexibleTypeWithDefNotNullLowerBound`), so the key is the type
    /// itself, except for flexible types: their bounds with the DNN lower bound unwrapped and
    /// without the flexible type's own attributes.
    pub type_hash_code: TypeId,
    /// Collection of all `\alpha` variables which led to the creation of this constraint via
    /// incorporation of a form "\alpha <: Number, \beta <: Inv<\alpha> => \beta <: Inv<out Number>".
    pub derived_from: DerivedFrom,
    /// True for constraints of the form `Nothing? <: Tv` created during incorporation for
    /// `Kv? <: Tv`; such constraints are not considered proper.
    pub is_nullability_constraint: bool,
    pub is_no_infer: bool,
    /// `inputTypePositionBeforeIncorporation` (an `OnlyInputTypeConstraintPosition`).
    pub input_type_position_before_incorporation: Option<ConstraintPosition>,
    /// See upstream KT-88593: `T! <: SomeType` simplified to `T <: SomeType!` from direct
    /// incorporation of two non-trivial constraints.
    pub force_inflexibility_for_upper_type_at_direct_incorporation: bool,
}

/// Shared constraint (identity matters, see the module docs).
pub type ConstraintRef = Rc<Constraint>;

impl Constraint {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        kind: ConstraintKind,
        type_: TypeId,
        position: IncorporationConstraintPosition,
        derived_from: DerivedFrom,
        is_nullability_constraint: bool,
        is_no_infer: bool,
        input_type_position_before_incorporation: Option<ConstraintPosition>,
        force_inflexibility_for_upper_type_at_direct_incorporation: bool,
    ) -> Constraint {
        Constraint {
            kind,
            type_,
            position,
            type_hash_code: type_hash_code(type_),
            derived_from,
            is_nullability_constraint,
            is_no_infer,
            input_type_position_before_incorporation,
            force_inflexibility_for_upper_type_at_direct_incorporation,
        }
    }

    /// `Constraint.equals` (type hash, kind, position, type).
    pub fn upstream_equals(&self, other: &Constraint) -> bool {
        self.type_hash_code == other.type_hash_code && self.kind == other.kind && self.position == other.position && self.type_ == other.type_
    }

    /// `Constraint.isExpectedTypePosition()`.
    pub fn is_expected_type_position(&self) -> bool {
        matches!(self.position.from(), ConstraintPosition::ExpectedType | ConstraintPosition::DelegatedProperty { .. })
    }
}

impl fmt::Debug for Constraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({:?}) from {:?}", self.kind, self.type_, self.position)
    }
}

/// Grouping key standing in for `type.hashCode()` (see `Constraint::type_hash_code`).
pub fn type_hash_code(t: TypeId) -> TypeId {
    match *t.kind() {
        TypeKind::Flexible { lower, upper } => {
            let lower = match *lower.kind() {
                TypeKind::DefinitelyNotNull { original } => original,
                _ => lower,
            };
            TypeId::flexible(lower, upper)
        }
        _ => t,
    }
}

/// `InitialConstraint`.
pub struct InitialConstraint {
    pub a: TypeId,
    pub b: TypeId,
    /// See `check_constraint`.
    pub constraint_kind: ConstraintKind,
    pub position: ConstraintPosition,
}

/// Shared initial constraint (identity matters, see the module docs).
pub type InitialConstraintRef = Rc<InitialConstraint>;

impl InitialConstraint {
    pub fn as_string_without_position(&self) -> String {
        let sign = match self.constraint_kind {
            ConstraintKind::Equality => "==",
            ConstraintKind::Lower => ":>",
            ConstraintKind::Upper => "<:",
        };
        format!("{:?} {} {:?}", self.a, sign, self.b)
    }
}

impl fmt::Debug for InitialConstraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} from {:?}", self.as_string_without_position(), self.position)
    }
}

/// `checkConstraint(constraintType, constraintKind, resultType)` (fresh type checker states:
/// `AbstractTypeChecker.isSubtypeOf/equalTypes(context, ...)`).
pub fn check_constraint(ctx: TypeContext<'_>, constraint_type: TypeId, constraint_kind: ConstraintKind, result_type: TypeId) -> bool {
    match constraint_kind {
        ConstraintKind::Equality => AbstractTypeChecker::equal_types_ctx(ctx, constraint_type, result_type, true, false),
        ConstraintKind::Lower => AbstractTypeChecker::is_subtype_of_ctx(ctx, constraint_type, result_type, true),
        ConstraintKind::Upper => AbstractTypeChecker::is_subtype_of_ctx(ctx, result_type, constraint_type, true),
    }
}
