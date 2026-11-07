//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirEqualityCompatibilityChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. Equality bounds (`StrictEquals`, not enabled by default) are not ported.

use ktrs_sema::hir::EqualityOperator;
use ktrs_sema::typesystem::type_utils::{is_marked_or_flexibly_nullable, is_nullable_nothing};
use ktrs_sema::types::{TypeId, TypeKind};
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::features::{self, supports};
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::type_compat::{
    are_related, is_case_missed_by_additional_k1_incompatible_enums_check, is_case_missed_by_k1_intersector, is_subtype_of_session,
    should_report_as_per_rules1, to_argument_info, to_type_info, TypeInfo,
};

/// `FirEqualityCompatibilityChecker.Applicability`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Applicability {
    Applicable,
    GenerallyInapplicable,
    InapplicableAsEnums,
    InapplicableAsIdentityLess,
    InapplicableAsStructuralClasses,
}

/// `FirEqualityCompatibilityChecker`.
pub fn equality_compatibility_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ktrs_sema::hir::ExprKind::Equality { op, left, right } = &e.expr.kind else { return };
    let (Some(l), Some(r)) = (to_argument_info(ctx, e.at(*left)), to_argument_info(ctx, e.at(*right))) else { return };
    check_senselessness(ctx, l.smart_cast_type, r.smart_cast_type, *op, e, reporter);
    let any_smart_cast = l.is_smart_cast() || r.is_smart_cast();
    let (lo, ro) = (to_type_info(ctx, l.original_type), to_type_info(ctx, r.original_type));
    let a = check_applicability(ctx, *op, &lo, &ro);
    if a != Applicability::Applicable {
        let missed_by_k1 = is_case_missed_by_k1_intersector(&lo, &ro) && is_case_missed_by_additional_k1_incompatible_enums_check(ctx, l.original_type, r.original_type);
        let replicate_k1 = !supports(ctx.language(), features::ReportErrorsForComparisonOperators);
        report_inapplicability(ctx, e, a, *op, missed_by_k1 && replicate_k1, &lo, &ro, l.user_type, r.user_type, reporter);
        return;
    }
    if !any_smart_cast {
        return;
    }
    let (ls, rs) = (to_type_info(ctx, l.smart_cast_type), to_type_info(ctx, r.smart_cast_type));
    let a = check_applicability(ctx, *op, &ls, &rs);
    if a != Applicability::Applicable {
        report_inapplicability(ctx, e, a, *op, true, &ls, &rs, l.user_type, r.user_type, reporter);
    }
}

/// `checkApplicability`.
fn check_applicability(ctx: &CheckerContext<'_>, op: EqualityOperator, l: &TypeInfo, r: &TypeInfo) -> Applicability {
    match op {
        EqualityOperator::Eq | EqualityOperator::NotEq => {
            let one_is_builtin = l.is_builtin || r.is_builtin;
            let one_is_inline_value = l.is_inline_value_class || r.is_inline_value_class;
            let one_is_structural_final = l.is_structural_class() && l.is_final || r.is_structural_class() && r.is_final;
            if (one_is_builtin || one_is_inline_value) && should_report_as_per_rules1(ctx, l, r) {
                inapplicability_for(l, r)
            } else if supports(ctx.language(), features::StrictEqualsForStructuralClasses) && one_is_structural_final && should_report_as_per_rules1(ctx, l, r) {
                Applicability::InapplicableAsStructuralClasses
            } else {
                // `checkEqualityApplicabilityByEqualityBounds`: `StrictEquals` is disabled.
                Applicability::Applicable
            }
        }
        EqualityOperator::Identity | EqualityOperator::NotIdentity => {
            let one_is_not_null = !is_marked_or_flexibly_nullable(l.ty) || !is_marked_or_flexibly_nullable(r.ty);
            if is_nullable_nothing(l.ty) || is_nullable_nothing(r.ty) {
                Applicability::Applicable
            } else if l.is_identity_less() || r.is_identity_less() {
                Applicability::InapplicableAsIdentityLess
            } else if one_is_not_null && should_report_as_per_rules1(ctx, l, r) {
                inapplicability_for(l, r)
            } else {
                Applicability::Applicable
            }
        }
    }
}

/// `getInapplicabilityFor`.
fn inapplicability_for(l: &TypeInfo, r: &TypeInfo) -> Applicability {
    if is_case_missed_by_k1_intersector(l, r) && (l.is_enum_class || r.is_enum_class) {
        Applicability::InapplicableAsEnums
    } else {
        Applicability::GenerallyInapplicable
    }
}

fn operator_text(op: EqualityOperator) -> &'static str {
    match op {
        EqualityOperator::Eq => "==",
        EqualityOperator::NotEq => "!=",
        EqualityOperator::Identity => "===",
        EqualityOperator::NotIdentity => "!==",
    }
}

#[allow(clippy::too_many_arguments)]
fn report_inapplicability(
    ctx: &CheckerContext<'_>,
    e: &ExprNode<'_>,
    a: Applicability,
    op: EqualityOperator,
    force_warning: bool,
    l: &TypeInfo,
    r: &TypeInfo,
    l_user: TypeId,
    r_user: TypeId,
    reporter: &mut Reporter<'_>,
) {
    let rr = TypeRenderer::new(&[l_user, r_user]);
    let types = vec![rr.render(l_user), rr.render(r_user)];
    let source = e.expr.source;
    let report_errors = supports(ctx.language(), features::ReportErrorsForComparisonOperators);
    match a {
        Applicability::InapplicableAsIdentityLess => {
            let both_primitives = l.is_not_null_primitive() && r.is_not_null_primitive();
            let same_types = l.ty.class_id() == r.ty.class_id();
            let relax = (l.is_primitive || r.is_primitive) && are_related(ctx, l, r) && !report_errors;
            let boxing = |a: &TypeInfo, b: &TypeInfo| a.is_not_null_primitive() && !b.is_not_null_primitive() && is_subtype_of_session(ctx, a.ty, b.ty);
            let name = if same_types && both_primitives {
                "DEPRECATED_IDENTITY_EQUALS"
            } else if boxing(l, r) || boxing(r, l) {
                "IMPLICIT_BOXING_IN_IDENTITY_EQUALS"
            } else if force_warning || relax {
                "FORBIDDEN_IDENTITY_EQUALS_WARNING"
            } else {
                "FORBIDDEN_IDENTITY_EQUALS"
            };
            reporter.report(source, name, types);
        }
        Applicability::InapplicableAsEnums => {
            let both_nullable_enums = l.is_nullable_enum() && r.is_nullable_enum();
            let intersections = matches!(l.ty.kind(), TypeKind::Intersection { .. }) || matches!(r.ty.kind(), TypeKind::Intersection { .. });
            let relax = (both_nullable_enums || intersections) && !report_errors;
            reporter.report(source, if force_warning || relax { "INCOMPATIBLE_ENUM_COMPARISON" } else { "INCOMPATIBLE_ENUM_COMPARISON_ERROR" }, types);
        }
        Applicability::InapplicableAsStructuralClasses => reporter.report(source, "INCOMPATIBLE_STRUCTURAL_CLASS_COMPARISON", types),
        Applicability::GenerallyInapplicable if !source.is_real() => {
            reporter.report(source, if force_warning { "INCOMPATIBLE_TYPES_WARNING" } else { "INCOMPATIBLE_TYPES" }, types);
        }
        Applicability::GenerallyInapplicable => {
            let mut args = vec![operator_text(op).to_string()];
            args.extend(types);
            reporter.report(source, if force_warning { "EQUALITY_NOT_APPLICABLE_WARNING" } else { "EQUALITY_NOT_APPLICABLE" }, args);
        }
        Applicability::Applicable => unreachable!("applicable comparisons are not reported"),
    }
}

/// `checkSenselessness`.
fn check_senselessness(ctx: &CheckerContext<'_>, l: TypeId, r: TypeId, op: EqualityOperator, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ty = if is_nullable_nothing(r) {
        l
    } else if is_nullable_nothing(l) {
        r
    } else {
        return;
    };
    if ty.is_error() {
        return;
    }
    let positive = matches!(op, EqualityOperator::Eq | EqualityOperator::Identity);
    let compare_result = if is_nullable_nothing(ty) {
        positive
    } else if !ctx.with_types(|c| c.is_nullable_type(ty)) {
        !positive
    } else {
        return;
    };
    let src = e.expr.source.node;
    let is_binary = !src.is_none() && ctx.tree.kind(NodeId(src.0)) == SyntaxKind::BINARY_EXPRESSION;
    if !is_binary && ty == l && !compare_result {
        reporter.report(e.expr.source, "SENSELESS_NULL_IN_WHEN", vec![]);
    } else {
        reporter.report(e.expr.source, "SENSELESS_COMPARISON", vec![compare_result.to_string()]);
    }
}
