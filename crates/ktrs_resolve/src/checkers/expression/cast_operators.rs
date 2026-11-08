//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirCastOperatorsChecker.kt, the cast part of checkers/FirCastDiagnosticsHelpers.kt
//! (`isRefinementUseless`) and `FirFunctionSymbol.isFunctionForExpectTypeFromCastFeature` of
//! checkers/FirHelpers.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, TypeOperator};
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::typesystem::type_utils::{is_marked_or_flexibly_nullable, is_nothing, is_nullable_nothing, is_primitive_number_or_unsigned_number_type};
use ktrs_sema::typesystem::AbstractTypeChecker;
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::features::{self, supports};
use crate::checkers::helpers::{fully_expanded, resolved_callable};
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::type_compat::{
    final_approximation_or_self, has_integer_literal_type_ambiguity, is_cast_erased, is_upcast, should_report_as_per_rules1, to_argument_info, to_type_info,
    ArgumentInfo, TypeInfo,
};

/// `FirCastOperatorsChecker.Applicability`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Applicability {
    Applicable,
    ImpossibleCast,
    ImpossibleIsCheck,
    UselessCast,
    UselessIsCheck,
    CastErased,
}

impl Applicability {
    fn or_if_applicable(self, other: impl FnOnce() -> Applicability) -> Applicability {
        if self == Applicability::Applicable {
            other()
        } else {
            self
        }
    }
}

/// `FirCastOperatorsChecker`.
pub fn cast_operators_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::TypeOperator { op, argument, type_ref } = &e.expr.kind else { return };
    let Some(conversion_type) = e.arena.type_ref(*type_ref).ty else { return };
    let Some(l) = to_argument_info(ctx, e.at(*argument)) else { return };
    let r = final_approximation_or_self(ctx, fully_expanded(ctx, conversion_type));
    if matches!(op, TypeOperator::Is | TypeOperator::NotIs | TypeOperator::As | TypeOperator::SafeAs) && matches!(r.kind(), TypeKind::Dynamic { .. }) {
        reporter.report(e.arena.type_ref(*type_ref).source, "DYNAMIC_NOT_ALLOWED", vec![]);
    }
    let r_user_type = final_approximation_or_self(ctx, conversion_type);
    let is_smart_cast = l.is_smart_cast();
    match check_general_applicability(ctx, e, *op, &to_type_info(ctx, l.original_type), &to_type_info(ctx, r)) {
        Applicability::Applicable => {}
        Applicability::CastErased if is_smart_cast => {}
        Applicability::UselessCast if is_smart_cast => {}
        a => return report_inapplicability(ctx, e, *op, *type_ref, a, &l, r, r_user_type, false, reporter),
    }
    if !is_smart_cast {
        return;
    }
    let a = check_general_applicability(ctx, e, *op, &to_type_info(ctx, l.smart_cast_type), &to_type_info(ctx, r));
    if a != Applicability::Applicable {
        report_inapplicability(ctx, e, *op, *type_ref, a, &l, r, r_user_type, true, reporter);
    }
}

/// `checkGeneralApplicability`.
fn check_general_applicability(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, op: TypeOperator, l: &TypeInfo, r: &TypeInfo) -> Applicability {
    match op {
        TypeOperator::Is | TypeOperator::NotIs => check_cast_erased(ctx, l, r)
            .or_if_applicable(|| check_any_applicability(ctx, e, op, l, r, Applicability::ImpossibleIsCheck, Applicability::UselessIsCheck)),
        TypeOperator::As | TypeOperator::SafeAs => {
            let nullable_nothing_with_not_null =
                !is_marked_or_flexibly_nullable(l.ty) && is_nullable_nothing(r.ty) || is_nullable_nothing(l.ty) && !is_marked_or_flexibly_nullable(r.ty);
            if is_nothing(l.ty) {
                Applicability::Applicable
            } else if is_nothing(r.ty) {
                Applicability::ImpossibleCast
            } else if nullable_nothing_with_not_null {
                if op == TypeOperator::SafeAs {
                    Applicability::UselessCast
                } else {
                    Applicability::ImpossibleCast
                }
            } else {
                check_any_applicability(ctx, e, op, l, r, Applicability::ImpossibleCast, Applicability::UselessCast)
                    .or_if_applicable(|| check_cast_erased(ctx, l, r))
            }
        }
    }
}

/// `checkCastErased`.
fn check_cast_erased(ctx: &CheckerContext<'_>, l: &TypeInfo, r: &TypeInfo) -> Applicability {
    let allowed_in_contract = ctx.is_contract_body && supports(ctx.language(), features::AllowCheckForErasedTypesInContracts);
    if !allowed_in_contract && is_cast_erased(ctx, l.direct_type, r.direct_type) {
        Applicability::CastErased
    } else {
        Applicability::Applicable
    }
}

/// `checkAnyApplicability`.
fn check_any_applicability(
    ctx: &CheckerContext<'_>,
    e: &ExprNode<'_>,
    op: TypeOperator,
    l: &TypeInfo,
    r: &TypeInfo,
    impossible: Applicability,
    useless: Applicability,
) -> Applicability {
    if is_refinement_useless(ctx, e, op, l.direct_type.upper_bound_if_flexible(), r.direct_type) {
        useless
    } else if should_report_as_per_rules1(ctx, l, r) {
        impossible
    } else {
        Applicability::Applicable
    }
}

/// `isRefinementUseless`.
fn is_refinement_useless(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, op: TypeOperator, lhs: TypeId, target: TypeId) -> bool {
    if lhs.is_error() || target.is_error() {
        return false;
    }
    let ExprKind::TypeOperator { argument, .. } = &e.expr.kind else { return false };
    match op {
        TypeOperator::As | TypeOperator::SafeAs => {
            let arg = e.at(*argument);
            if let ExprKind::Call { .. } = arg.expr.kind {
                if resolved_callable(&arg).is_some_and(is_function_for_expect_type_from_cast_feature) {
                    return false;
                }
            }
            let refined = if op == TypeOperator::SafeAs && is_marked_or_flexibly_nullable(lhs) { ctx.with_types(|c| c.with_nullability(target, true)) } else { target };
            ctx.with_types(|c| AbstractTypeChecker::equal_types_ctx(c, lhs, refined, false, false))
        }
        TypeOperator::Is | TypeOperator::NotIs => is_upcast(ctx, lhs, target),
    }
}

/// `FirFunctionSymbol.isFunctionForExpectTypeFromCastFeature`: `fun <T> f(...): T` where `T` is
/// not used in the parameters (`T` is inferred from the cast).
fn is_function_for_expect_type_from_cast_feature(f: CallableSymbol) -> bool {
    let d = f.data();
    let [param] = &d.type_parameters[..] else { return false };
    let Some(ret) = d.return_type.get() else { return false };
    if !matches!(ret.lower_bound_if_flexible().kind(), TypeKind::TypeParameter { param: p, .. } if p == param) {
        return false;
    }
    let mentions = |t: TypeId| ktrs_sema::typesystem::type_utils::contains(t, &mut |x| matches!(x.lower_bound_if_flexible().kind(), TypeKind::TypeParameter { param: p, .. } if p == param));
    let Some(sig) = d.signature.get() else { return false };
    !sig.value_parameters.iter().any(|p| mentions(p.ty)) && !sig.receiver.is_some_and(mentions) && !sig.context_parameters.iter().any(|p| mentions(p.ty))
}

#[allow(clippy::too_many_arguments)]
fn report_inapplicability(
    ctx: &CheckerContext<'_>,
    e: &ExprNode<'_>,
    op: TypeOperator,
    type_ref: ktrs_sema::hir::TypeRefId,
    a: Applicability,
    l: &ArgumentInfo<'_>,
    r: TypeId,
    r_user_type: TypeId,
    force_warning: bool,
    reporter: &mut Reporter<'_>,
) {
    let both_nullable = ctx.with_types(|c| c.can_be_null(l.smart_cast_type, false) && c.can_be_null(r, false));
    let dfa_warnings = supports(ctx.language(), features::EnableDfaWarningsInK2);
    let source = e.expr.source;
    match a {
        Applicability::ImpossibleCast => {
            if !dfa_warnings {
                return;
            }
            if both_nullable {
                reporter.report(source, if op == TypeOperator::SafeAs { "SAFE_CAST_RELYING_ON_NULL" } else { "UNSAFE_CAST_RELYING_ON_NULL" }, vec![]);
            } else if is_class_like_primitive_number(l.user_type) && is_class_like_primitive_number(r) {
                reporter.report(source, "NUMERIC_CAST_NEVER_SUCCEEDS_BUT_CAN_BE_REPLACED_WITH_TO_CALL", vec![TypeRenderer::new(&[r]).render(r)]);
            } else {
                reporter.report(source, "CAST_NEVER_SUCCEEDS", vec![]);
            }
        }
        Applicability::UselessCast => {
            if !dfa_warnings {
                return;
            }
            if has_integer_literal_type_ambiguity(l.argument) {
                reporter.report(source, "INTEGER_LITERAL_CAST_INSTEAD_OF_TO_CALL", vec![TypeRenderer::new(&[r]).render(r)]);
            } else {
                reporter.report(source, "USELESS_CAST", vec![]);
            }
        }
        // Compilers before 2.4 report impossible checks found only through smart casts as
        // `USELESS_IS_CHECK` (`forceWarning -> USELESS_IS_CHECK(operation != IS)`).
        Applicability::ImpossibleIsCheck if force_warning && reporter.settings.compiler_before(2, 4) => {
            reporter.report(source, "USELESS_IS_CHECK", vec![(op != TypeOperator::Is).to_string()]);
        }
        Applicability::ImpossibleIsCheck => {
            let is_always_true = op != TypeOperator::Is;
            let value = if both_nullable { !is_always_true } else { is_always_true };
            let name = if force_warning {
                if both_nullable {
                    "IMPOSSIBLE_IS_CHECK_RELYING_ON_NULL_WARNING"
                } else {
                    "IMPOSSIBLE_IS_CHECK_WARNING"
                }
            } else if supports(ctx.language(), features::TurnTypeCheckWarningsIntoErrors) {
                if both_nullable {
                    "IMPOSSIBLE_IS_CHECK_RELYING_ON_NULL_ERROR"
                } else {
                    "IMPOSSIBLE_IS_CHECK_ERROR"
                }
            } else if both_nullable {
                "IMPOSSIBLE_IS_CHECK_RELYING_ON_NULL_DEPRECATION_WARNING"
            } else {
                "IMPOSSIBLE_IS_CHECK_DEPRECATION_WARNING"
            };
            reporter.report(source, name, vec![value.to_string()]);
        }
        Applicability::UselessIsCheck => {
            if !is_last_branch_of_exhaustive_when(ctx, e, l) {
                reporter.report(source, "USELESS_IS_CHECK", vec![(op == TypeOperator::Is).to_string()]);
            }
        }
        Applicability::CastErased => {
            if matches!(op, TypeOperator::As | TypeOperator::SafeAs) {
                let rr = TypeRenderer::new(&[l.user_type, r_user_type]);
                reporter.report(source, "UNCHECKED_CAST", vec![rr.render(l.user_type), rr.render(r_user_type)]);
            } else {
                reporter.report(e.arena.type_ref(type_ref).source, "CANNOT_CHECK_FOR_ERASED", vec![TypeRenderer::new(&[r_user_type]).render(r_user_type)]);
            }
        }
        Applicability::Applicable => unreachable!("applicable casts are not reported"),
    }
}

fn is_class_like_primitive_number(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { .. }) && is_primitive_number_or_unsigned_number_type(t)
}

/// `isLastBranchOfExhaustiveWhen`: the check is the condition of the last branch of an exhaustive
/// `when` with more than one branch.
fn is_last_branch_of_exhaustive_when(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, l: &ArgumentInfo<'_>) -> bool {
    let n = ctx.containing_exprs.len();
    if n < 2 {
        return false;
    }
    let parent = e.at(ctx.containing_exprs[n - 2]);
    let ExprKind::When { branches, exhaustiveness, .. } = &parent.expr.kind else { return false };
    let exhaustive = exhaustiveness.as_deref().is_some_and(|s| s.is_exhaustive());
    exhaustive
        && branches.last().is_some_and(|b| b.condition == e.id)
        && !l.argument.ty().is_some_and(is_nothing)
        && branches.len() > 1
}
