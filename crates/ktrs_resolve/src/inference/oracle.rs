//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/TrivialConstraintTypeInferenceOracle.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::TypeId;

use crate::inference::model::constraint::{Constraint, ConstraintKind};

/// `TrivialConstraintTypeInferenceOracle` (stateless over the type context).
#[derive(Clone, Copy)]
pub struct TrivialConstraintTypeInferenceOracle<'a> {
    pub ctx: TypeContext<'a>,
}

impl<'a> TrivialConstraintTypeInferenceOracle<'a> {
    /// `isNotInterestingConstraint(constraint)`: `Nothing(?) <: T` is not proper, it's fine to
    /// resolve postponed arguments without fixing `T` to `Nothing(?)`.
    pub fn is_not_interesting_constraint(self, constraint: &Constraint) -> bool {
        constraint.kind == ConstraintKind::Lower && self.ctx.is_nothing_constructor(self.ctx.type_constructor(constraint.type_))
    }

    /// `isSuitableResultedType(resultType)`: `Nothing(?)` is discriminated in favor of the
    /// supertype.
    pub fn is_suitable_resulted_type(self, result_type: TypeId) -> bool {
        !self.ctx.is_nothing_constructor(self.ctx.type_constructor(result_type)) || self.ctx.is_dynamic(result_type)
    }

    /// `isGeneratedConstraintTrivial(baseConstraint, otherConstraint, generatedConstraintType, isSubtype)`
    /// (only without EliminateSecondKindIncorporation).
    pub fn is_generated_constraint_trivial(self, base_constraint: &Constraint, other_constraint: &Constraint, generated_constraint_type: TypeId, is_subtype: bool) -> bool {
        let c = self.ctx;
        if is_subtype && (c.is_nothing_marker(generated_constraint_type) || c.is_flexible_nothing(generated_constraint_type)) {
            return true;
        }
        if !is_subtype && c.is_nullable_any_marker(generated_constraint_type) {
            return true;
        }
        // If types from constraints that will be used to generate new constraint already contains `Nothing(?)`,
        // then we can't decide that resulting constraint will be useless
        if c.contains(base_constraint.type_, &mut |it| self.is_nothing_or_nullable_nothing(it)) {
            return false;
        }
        if c.contains(other_constraint.type_, &mut |it| self.is_nothing_or_nullable_nothing(it)) {
            return false;
        }
        // It's important to preserve constraints with nullable Nothing: `Nothing? <: T` (see implicitNothingConstraintFromReturn.kt test)
        if self.contains_only_non_nullable_nothing(generated_constraint_type) {
            return true;
        }
        false
    }

    fn is_nothing_or_nullable_nothing(self, t: TypeId) -> bool {
        self.ctx.is_nothing_constructor(self.ctx.type_constructor(t))
    }

    fn contains_only_non_nullable_nothing(self, t: TypeId) -> bool {
        let c = self.ctx;
        c.contains(t, &mut |it| {
            (c.is_nothing_marker(it) || c.is_flexible_nothing(it))
                && !(c.is_rigid_type(it) && c.is_nothing_constructor(c.type_constructor(it)) && c.is_marked_nullable(it))
        })
    }
}
