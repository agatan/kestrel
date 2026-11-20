//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {FirOptionalExpectationHelpers,expression/FirOptionalExpectationExpressionChecker,
//! type/FirOptionalExpectationTypeChecker}.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. Every module ktrs checks is a platform module (no common sources, no
//! metadata compilation), so OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE is always reported.

use ktrs_sema::hir::{ClassKind, ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags, CallableKind, ClassSymbol};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::helpers::class_symbol;

/// `FirRegularClassSymbol.isOptionalAnnotationClass`.
fn is_optional_annotation_class(ctx: &CheckerContext<'_>, class: ClassSymbol) -> bool {
    let optional_expectation = ClassId::top_level(FqName::parse("kotlin"), Name::identifier("OptionalExpectation"));
    ctx.r.class_kind(class) == Some(ClassKind::AnnotationClass)
        && ctx.r.class_status(class).has(status_flags::EXPECT)
        && class.data().annotations.get().is_some_and(|a| a.iter().any(|a| a.class_id == optional_expectation))
}

/// `FirOptionalExpectationExpressionChecker`: a constructor call of an optional annotation class.
pub fn optional_expectation_expression_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(constructor), .. }, .. } = &e.expr.kind else { return };
    if constructor.kind() != CallableKind::Constructor {
        return;
    }
    let Some(class) = constructor.data().return_type.get().and_then(|t| class_symbol(ctx, *t)) else { return };
    if !is_optional_annotation_class(ctx, class) {
        return;
    }
    reporter.report(e.expr.source, "OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE", vec![]);
    reporter.report(e.expr.source, "OPTIONAL_DECLARATION_OUTSIDE_OF_ANNOTATION_ENTRY", vec![]);
}

/// `FirOptionalExpectationTypeChecker`: a type ref of an optional annotation class; only the type
/// ref of an annotation is "inside an annotation entry".
pub fn optional_expectation_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(class) = t.ty.and_then(|ty| class_symbol(ctx, ty)) else { return };
    if !is_optional_annotation_class(ctx, class) {
        return;
    }
    reporter.report(t.type_ref.source, "OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE", vec![]);
    // `annotationContainer.annotations.any { it.annotationTypeRef == typeRef }`: the collector
    // visits an annotation's type ref with the annotation call as the innermost call.
    let is_annotation_type_ref = ctx
        .calls_or_assignments
        .last()
        .is_some_and(|(body, call)| *body == t.arena.body_id() && matches!(&t.arena.expr(*call).kind, ExprKind::AnnotationCall { type_ref, .. } if *type_ref == t.id));
    if !is_annotation_type_ref {
        reporter.report(t.type_ref.source, "OPTIONAL_DECLARATION_OUTSIDE_OF_ANNOTATION_ENTRY", vec![]);
    }
}
