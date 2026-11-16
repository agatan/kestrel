//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirWhenConditionChecker,FirLoopConditionChecker,FirLogicExpressionTypeChecker}.kt,
//! syntax/FirCommaInWhenConditionChecker.kt and `checkCondition` of checkers/FirHelpers.kt from
//! the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{CallOrigin, ClassKind, ExprKind, LiteralValue, Reference, TypeOperator};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::types::TypeId;
use ktrs_syntax::{NodeId, SyntaxKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::{fully_expanded, is_subtype_of, resolved_callable, unwrap_smartcast};
use crate::checkers::renderers::render_type;

/// `checkCondition`: a condition must be a `Boolean`.
fn check_condition(ctx: &CheckerContext<'_>, condition: ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(t) = condition.ty() else { return };
    let t = fully_expanded(ctx, t).lower_bound_if_flexible();
    let boolean = ktrs_sema::typesystem::type_utils::standard_types().boolean;
    if t.is_error() || is_subtype_of(ctx, t, boolean) {
        return;
    }
    let is_has_next = matches!(&condition.expr.kind, ExprKind::Call { origin: CallOrigin::Operator, callee, .. } if callee_name(callee).is_some_and(|n| n.as_str() == "hasNext"));
    if is_has_next {
        reporter.report(condition.expr.source, "HAS_NEXT_FUNCTION_TYPE_MISMATCH", vec![render_type(t)]);
    } else {
        let is_nullable_boolean = t.is_marked_nullable() && t.class_id() == boolean.class_id();
        reporter.report(condition.expr.source, "CONDITION_TYPE_MISMATCH", vec![render_type(t), is_nullable_boolean.to_string()]);
    }
}

fn callee_name(callee: &Reference) -> Option<ktrs_sema::name::Name> {
    match callee {
        Reference::Named { name, .. } | Reference::ConeError { name, .. } | Reference::WithCandidate { name, .. } | Reference::ResolvedNamed { name, .. } => Some(*name),
        Reference::ResolvedError(r) => Some(r.name),
        _ => None,
    }
}

/// `FirLoopConditionChecker`.
pub fn loop_condition_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::While { condition, .. } | ExprKind::DoWhile { condition, .. }) = &e.expr.kind else { return };
    check_condition(ctx, e.at(*condition), reporter);
}

/// `FirLogicExpressionTypeChecker`.
pub fn logic_expression_type_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::BooleanOperator { left, right, .. } = &e.expr.kind else { return };
    check_condition(ctx, e.at(*left), reporter);
    check_condition(ctx, e.at(*right), reporter);
}

/// A constant a `when` branch compares its subject with (`checkedConstants`: the literal's
/// value, an enum entry or an object). Floating-point values are compared as their boxed values
/// are (`Double.equals`: by bits).
#[derive(PartialEq, Eq, Hash)]
enum BranchConstant {
    Null,
    Bool(bool),
    Char(u32),
    Integer(i64),
    Float(u32),
    Double(u64),
    String(Box<str>),
    EnumEntry(CallableSymbol),
    Object(ClassId),
}

impl BranchConstant {
    fn literal(value: &LiteralValue) -> BranchConstant {
        match value {
            LiteralValue::Null => BranchConstant::Null,
            LiteralValue::Bool(b) => BranchConstant::Bool(*b),
            LiteralValue::Char(c) => BranchConstant::Char(*c),
            LiteralValue::Integer(i) => BranchConstant::Integer(*i),
            LiteralValue::Float(f) => BranchConstant::Float(f.to_bits()),
            LiteralValue::Double(d) => BranchConstant::Double(d.to_bits()),
            LiteralValue::String(s) => BranchConstant::String(s.clone()),
        }
    }
}

/// `FirCommaInWhenConditionChecker`: conditions of a `when` without subject separated by commas.
pub fn comma_in_when_condition_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::When { subject_variable: None, branches, .. } = &e.expr.kind else { return };
    if e.expr.source.node.is_none() {
        return;
    }
    for branch in branches {
        if matches!(e.at(branch.condition).expr.kind, ExprKind::ElseIfTrue) || branch.source.node.is_none() {
            continue;
        }
        let entry = NodeId(branch.source.node.0);
        if ctx.tree.kind(entry) == SyntaxKind::WHEN_ENTRY && ctx.tree.first_child_of_kind(entry, SyntaxKind::COMMA).is_some() {
            reporter.report(branch.source, "COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT", vec![]);
        }
    }
}

/// `FirWhenConditionChecker`.
pub fn when_condition_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::When { subject_variable, branches, .. } = &e.expr.kind else { return };
    for branch in branches {
        let condition = e.at(branch.condition);
        if matches!(condition.expr.kind, ExprKind::ElseIfTrue) {
            continue;
        }
        check_condition(ctx, condition, reporter);
    }
    if subject_variable.is_none() {
        return;
    }
    // `checkDuplicatedLabels`
    let is_when_subject = |argument: ExprNode<'_>| matches!(unwrap_smartcast(argument).expr.kind, ExprKind::WhenSubject { .. });
    let mut checked_types: FxHashSet<(TypeId, bool)> = FxHashSet::default();
    let mut checked_constants: FxHashSet<BranchConstant> = FxHashSet::default();
    for branch in branches {
        let condition = e.at(branch.condition);
        match &condition.expr.kind {
            ExprKind::Equality { left, right, .. } if is_when_subject(e.at(*left)) => {
                let target = unwrap_smartcast(e.at(*right));
                let value = match &target.expr.kind {
                    ExprKind::Literal { value, .. } => BranchConstant::literal(value),
                    ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. } => {
                        match resolved_callable(&target).filter(|c| c.kind() == ktrs_sema::symbols::CallableKind::EnumEntry) {
                            Some(entry) => BranchConstant::EnumEntry(entry),
                            None => continue,
                        }
                    }
                    ExprKind::ResolvedQualifier(q) => {
                        let Some(class) = q.symbol else { continue };
                        if ctx.r.class_kind(class) != Some(ClassKind::Object) {
                            continue;
                        }
                        BranchConstant::Object(class.class_id())
                    }
                    _ => continue,
                };
                if !checked_constants.insert(value) {
                    reporter.report(condition.expr.source, "DUPLICATE_BRANCH_CONDITION_IN_WHEN", vec![]);
                }
            }
            ExprKind::TypeOperator { op, argument, type_ref } if is_when_subject(e.at(*argument)) => {
                let Some(t) = condition.arena.type_ref(*type_ref).ty else { continue };
                let negated = matches!(op, TypeOperator::NotIs);
                if !matches!(op, TypeOperator::Is | TypeOperator::NotIs) {
                    continue;
                }
                if !checked_types.insert((t, negated)) {
                    reporter.report(condition.arena.type_ref(*type_ref).source, "DUPLICATE_BRANCH_CONDITION_IN_WHEN", vec![]);
                }
            }
            _ => {}
        }
    }
}
