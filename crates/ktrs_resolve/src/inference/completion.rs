//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/ConstraintSystemCompletionMode.kt
//! and the postponed-argument helpers of ConstraintSystemCompletionContext.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! The context's abstract members are implemented by `NewConstraintSystemImpl` (the only
//! implementation in K2). The `analyze*` helpers return the atom to analyze instead of taking
//! the analysis callback, so the caller can analyze it with mutable access to the system.

use ktrs_sema::typesystem::TypeConstructor;
use ktrs_sema::types::TypeId;

use crate::inference::model::constraint::{ConstraintKind, ConstraintRef};
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::postponed::{FunctionLikeAtomMarker, PostponedResolvedAtomMarker};

/// `ConstraintSystemCompletionMode` (`UNTIL_FIRST_LAMBDA` is unused in K2 since eager lambda
/// analysis but kept for completeness).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConstraintSystemCompletionMode {
    Full,
    PclaPostponedCall,
    /// Infers variables in calls which have enough type-info to be completed right-away; can
    /// trigger analysis of some postponed arguments (affects overload resolution).
    Partial,
    UntilFirstLambda,
}

impl ConstraintSystemCompletionMode {
    /// Enabled for FULL and PCLA_POSTPONED_CALL.
    pub fn all_postponed_atoms_should_be_analyzed(self) -> bool {
        matches!(self, Self::Full | Self::PclaPostponedCall)
    }
    /// Enabled for FULL and UNTIL_FIRST_LAMBDA.
    pub fn should_fork_point_constraints_be_resolved(self) -> bool {
        matches!(self, Self::Full | Self::UntilFirstLambda)
    }
    /// FULL-only.
    pub fn fix_not_inferred_type_variables_to_error_type(self) -> bool {
        matches!(self, Self::Full)
    }
    /// PARTIAL-only.
    pub fn prevent_fixing_type_variables_related_to_return_type(self) -> bool {
        matches!(self, Self::Partial)
    }
    pub fn is_until_first_lambda(self) -> bool {
        self == Self::UntilFirstLambda
    }
}

/// `findPostponedArgumentWithFixedInputTypes(postponedArguments)` (the argument
/// `analyzeArgumentWithFixedParameterTypes` analyzes).
pub fn find_postponed_argument_with_fixed_input_types<'x>(
    c: &NewConstraintSystemImpl<'_>,
    postponed_arguments: &[&'x dyn FunctionLikeAtomMarker],
) -> Option<&'x dyn FunctionLikeAtomMarker> {
    postponed_arguments.iter().copied().find(|argument| argument.input_types().into_iter().all(|it| c.contains_only_fixed_variables(it)))
}

/// `hasLambdaToAnalyze(postponedArguments)`.
pub fn has_lambda_to_analyze(c: &NewConstraintSystemImpl<'_>, postponed_arguments: &[&dyn FunctionLikeAtomMarker]) -> bool {
    find_postponed_argument_with_fixed_input_types(c, postponed_arguments).is_some()
}

/// `findPostponedArgumentWithRevisableExpectedType(postponedArguments)` (the argument
/// `analyzeNextReadyPostponedArgumentWithRevisableExpectedType` analyzes).
pub fn find_postponed_argument_with_revisable_expected_type<'x>(
    postponed_arguments: &[&'x dyn PostponedResolvedAtomMarker],
) -> Option<&'x dyn PostponedResolvedAtomMarker> {
    postponed_arguments.iter().copied().find(|argument| argument.as_revisable().is_some())
}

/// The argument `analyzeRemainingNotAnalyzedPostponedArgument` analyzes.
pub fn find_remaining_not_analyzed_postponed_argument<'x, A: ?Sized + PostponedResolvedAtomMarker>(postponed_arguments: &[&'x A]) -> Option<&'x A> {
    postponed_arguments.iter().copied().find(|it| !it.analyzed())
}

/// `List<Constraint>.extractUpperTypesToCheckIntersectionEmptiness()`.
pub fn extract_upper_types_to_check_intersection_emptiness(c: &NewConstraintSystemImpl<'_>, constraints: &[ConstraintRef]) -> Vec<TypeId> {
    let ctx = c.ctx();
    constraints
        .iter()
        .filter(|constraint| {
            constraint.kind == ConstraintKind::Upper
                && !ctx.contains(constraint.type_, &mut |it| {
                    let tc: TypeConstructor = ctx.type_constructor(it);
                    !ctx.is_class_type_constructor(tc) && !ctx.is_type_parameter_type_constructor(tc)
                })
        })
        .map(|it| it.type_)
        .collect()
}
