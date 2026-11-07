//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! {expression/FirExpressionJavaNullabilityWarningCheckers,declaration/
//! FirDeclarationJavaNullabilityWarningCheckers}.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! Upstream reads the types enhanced for warnings from `EnhancedTypeForWarningAttribute`s on the
//! types; ktrs keeps them per Java member (`java::enhancement::enhanced_member_info`), so the
//! enhanced type of an expression is that of the Java member it calls or reads, and the
//! enhanced expected type is that of the Java parameter it is passed to. Members whose
//! enhanced types mention their own type parameters are skipped (no substitution).
//! `NULLABILITY_MISMATCH_BASED_ON_EXPLICIT_TYPE_ARGUMENTS_FOR_JAVA` and the receiver diagnostics
//! are not ported.

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::typesystem::type_utils::{contains, standard_types};
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter, Sym};
use crate::checkers::expression::type_mismatch::code_root;
use crate::checkers::helpers::{resolved_callable, unwrap_smartcast};
use crate::checkers::renderers::TypeRenderer;
use crate::java::enhancement::signature::{enhanced_member_info, EnhancementWarnings};

fn warnings(c: CallableSymbol) -> Option<&'static EnhancementWarnings> {
    enhanced_member_info(c).and_then(|i| i.warnings.as_ref())
}

fn mentions_type_parameters(t: TypeId) -> bool {
    contains(t, &mut |x| matches!(x.kind(), TypeKind::TypeParameter { .. }))
}

/// The type of `e` enhanced for warnings: the warning type of the Java member it calls or reads.
fn enhanced_actual(e: &ExprNode<'_>) -> Option<TypeId> {
    let e = unwrap_smartcast(*e);
    let c = resolved_callable(&e)?;
    let t = warnings(c)?.return_type?;
    (!mentions_type_parameters(t)).then_some(t)
}

fn is_subtype(ctx: &CheckerContext<'_>, a: TypeId, b: TypeId) -> bool {
    ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, a, b, true))
}

/// `EnhancedForWarningConeSubstitutor` on `t` whose lower bound is enhanced for warnings to `w`:
/// a flexible `t` recombines `w` with its upper bound (enhanced to not-null with `w`), so the
/// mutability flexibility of Java collections is kept.
pub(crate) fn recombine(c: TypeContext<'_>, t: TypeId, w: TypeId) -> TypeId {
    let TypeKind::Flexible { upper, .. } = t.kind() else { return w };
    let upper = if w.is_marked_nullable() { *upper } else { c.with_nullability(*upper, false) };
    c.cone_flexible_or_simple_type(w, upper, false)
}

/// `checkExpressionForEnhancedTypeMismatch` (with the parameter's warning type as the enhanced
/// expected type).
fn check_expression(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, expected: Option<TypeId>, expected_enhanced: Option<TypeId>, reporter: &mut Reporter<'_>) {
    let (Some(expected), Some(actual)) = (expected, e.ty()) else { return };
    if actual.is_error() || expected.is_error() {
        return;
    }
    let enhanced_actual = enhanced_actual(e);
    if enhanced_actual.is_none() && expected_enhanced.is_none() {
        return;
    }
    let a = enhanced_actual.map_or(actual, |w| ctx.with_types(|c| recombine(c, actual, w)));
    let x = expected_enhanced.map_or(expected, |w| ctx.with_types(|c| recombine(c, expected, w)));
    if !is_subtype(ctx, a, x) && is_subtype(ctx, actual, expected) {
        let r = TypeRenderer::new(&[a, x]);
        reporter.report(e.expr.source, "TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS", vec![r.render(a), r.render(x), String::new()]);
    }
}

/// `FirQualifiedAccessJavaNullabilityWarningChecker` (value arguments).
pub fn qualified_access_java_nullability_warning_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { resolved: Some(res), .. } = &e.expr.kind else { return };
    let Some(callee) = resolved_callable(e) else { return };
    let Some(mapping) = &res.argument_mapping else { return };
    let Some(sig) = callee.data().signature.get() else { return };
    let param_warnings = warnings(callee);
    for m in mapping {
        let arg = e.at(m.expr);
        if let ExprKind::AnonymousFunction(d) = arg.expr.kind {
            if matches!(&arg.arena.decl(d).kind, DeclKind::AnonymousFunction(f) if f.is_lambda) {
                continue;
            }
        }
        let Some(p) = sig.value_parameters.get(m.parameter as usize) else { continue };
        let expected_enhanced = param_warnings.and_then(|w| w.value_parameters.get(m.parameter as usize).copied().flatten()).filter(|t| !mentions_type_parameters(*t));
        // Parameter types with type parameters would need the call's substitution.
        let expected = Some(p.ty).filter(|t| !mentions_type_parameters(*t));
        check_expression(ctx, &arg, expected, expected_enhanced, reporter);
    }
}

/// `FirThrowJavaNullabilityWarningChecker`.
pub fn throw_java_nullability_warning_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Throw { exception } = &e.expr.kind else { return };
    let throwable = TypeId::class(ktrs_sema::standard::standard_class_ids().throwable, smallvec::SmallVec::new(), false);
    check_expression(ctx, &e.at(*exception), Some(throwable), None, reporter);
}

/// `FirAssignmentJavaNullabilityWarningChecker`.
pub fn assignment_java_nullability_warning_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Assignment { lvalue, rvalue } = &e.expr.kind else { return };
    check_expression(ctx, &e.at(*rvalue), e.at(*lvalue).ty(), None, reporter);
}

/// Conditions of loops, `when` branches and boolean operators (`checkConditionForEnhancedTypeMismatch`).
pub fn condition_java_nullability_warning_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let boolean = standard_types().boolean;
    match &e.expr.kind {
        ExprKind::BooleanOperator { left, right, .. } => {
            check_expression(ctx, &e.at(*left), Some(boolean), None, reporter);
            check_expression(ctx, &e.at(*right), Some(boolean), None, reporter);
        }
        ExprKind::While { condition, .. } | ExprKind::DoWhile { condition, .. } => check_expression(ctx, &e.at(*condition), Some(boolean), None, reporter),
        ExprKind::When { branches, .. } => {
            for b in branches {
                let c = e.at(b.condition);
                if !matches!(c.expr.kind, ExprKind::ElseIfTrue) {
                    check_expression(ctx, &c, Some(boolean), None, reporter);
                }
            }
        }
        _ => {}
    }
}

/// `FirReturnJavaNullabilityWarningChecker`.
pub fn return_java_nullability_warning_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Return { target, result } = &e.expr.kind else { return };
    let r = match target {
        ktrs_sema::hir::ReturnTarget::Function(r) | ktrs_sema::hir::ReturnTarget::AnonymousFunction(r) => *r,
        ktrs_sema::hir::ReturnTarget::Error(_) => return,
    };
    let (arena, id) = match r {
        ktrs_sema::hir::DeclRef::Local(d) => (e.arena, d),
        ktrs_sema::hir::DeclRef::File(d) => (crate::checkers::context::Arena::File(ctx.file), d),
    };
    let expected = match &arena.decl(id).kind {
        DeclKind::AnonymousFunction(f) => f.resolved.as_deref().and_then(|r| r.function_type.type_arguments().last().and_then(|p| p.type_or_none())),
        _ => match ctx.symbol_of(arena, id) {
            Some(Sym::Callable(c)) => c.data().return_type.get().copied(),
            _ => None,
        },
    };
    check_expression(ctx, &e.at(*result), expected, None, reporter);
}

/// `FirPropertyJavaNullabilityWarningChecker`.
pub fn property_java_nullability_warning_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    if !d.arena.type_ref(p.return_type).source.is_real() {
        return;
    }
    let Some(code) = p.initializer else { return };
    let Some(init) = code_root(ctx, d.arena, code) else { return };
    let expected = d.callable().and_then(|c| c.data().return_type.get().copied()).or(d.arena.type_ref(p.return_type).ty);
    check_expression(ctx, &init, expected, None, reporter);
}
