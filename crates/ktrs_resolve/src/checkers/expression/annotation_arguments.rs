//! The constness checks of annotation arguments (`checkAnnotationArgumentWithSubElements`) of
//! FirAnnotationExpressionChecker.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirAnnotationExpressionChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; the other checks of the checker (versions, `DeprecatedSinceKotlin`, ...)
//! are not ported. Arguments are the written ones (ktrs does not map annotation arguments to
//! the constructor), which visits the same expressions as the vararg-grouped mapping.
//!
//! kotlinc before 2.5 reports every diagnostic of an evaluated argument on the argument (the
//! evaluator's source is used since 2.5).

use ktrs_sema::hir::{ExprKind, Source};

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter};
use crate::checkers::evaluator::{evaluate_expression, is_array_of_function, resolved_callee, unwrap_error_expression, Evaluation, Failure};

/// `FirAnnotationExpressionChecker` (argument constness).
pub fn annotation_expression_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::AnnotationCall { arguments, arguments_body, error, .. } = &e.expr.kind else { return };
    // An unresolved annotation class is reported as such.
    if error.is_some() || arguments.is_empty() || is_copied_annotation(ctx) {
        return;
    }
    let args_arena = match e.arena {
        Arena::Body(b, a) if b == *arguments_body => Arena::Body(b, a),
        _ => match ctx.bodies.resolved(*arguments_body) {
            Some((a, _)) => Arena::Body(*arguments_body, a),
            None => return,
        },
    };
    for a in arguments {
        let arg = unwrap_error_expression(ExprNode::new(args_arena, a.expr));
        if let Some((factory, source)) = check_argument(ctx, arg, reporter) {
            reporter.report(source, factory, vec![]);
        }
    }
}

/// Annotations reached through a declaration they were copied to: the property, field and
/// accessors of a `val` parameter share the parameter's annotations (which
/// `moveOrDeleteIrrelevantAnnotations` leaves on exactly one of them; all are visited on the
/// parameter), and the parameters of a data class `copy` those of the constructor.
fn is_copied_annotation(ctx: &CheckerContext<'_>) -> bool {
    use ktrs_sema::hir::{DeclOrigin, Desugaring, SrcKind};
    ctx.containing_declarations
        .iter()
        .rev()
        .take(2)
        .any(|c| c.decl.source.kind == SrcKind::Desugared(Desugaring::PropertyFromParameter) || c.decl.origin == DeclOrigin::DataClassMember)
}

/// `checkAnnotationArgumentWithSubElements`.
fn check_argument(ctx: &CheckerContext<'_>, e: ExprNode<'_>, reporter: &mut Reporter<'_>) -> Option<(&'static str, Source)> {
    match &e.expr.kind {
        ExprKind::CollectionLiteral { elements } => {
            let elements: Vec<ExprNode<'_>> = elements.iter().map(|x| e.at(*x)).collect();
            return check_elements(ctx, &elements, reporter).map(|f| (f, e.expr.source));
        }
        ExprKind::Call { callee, arguments, .. } if resolved_callee(callee).and_then(|s| s.callable()).is_some_and(is_array_of_function) => {
            let elements: Vec<ExprNode<'_>> = arguments.iter().map(|a| e.at(a.expr)).collect();
            return check_elements(ctx, &elements, reporter).map(|f| (f, e.expr.source));
        }
        _ => {}
    }
    let (failure, inner) = match evaluate_expression(ctx, e)? {
        Evaluation::Evaluated(_) => return None,
        Evaluation::NotEvaluated(f, s) => (f, s),
    };
    let source = if ctx.settings.compiler_before(2, 5) { e.expr.source } else { inner };
    Some(match failure {
        Failure::EnumNotConst => ("ANNOTATION_ARGUMENT_MUST_BE_ENUM_CONST", source),
        Failure::NotKClassLiteral => ("ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL", source),
        Failure::KClassLiteralOfTypeParameterError => ("ANNOTATION_ARGUMENT_KCLASS_LITERAL_OF_TYPE_PARAMETER_ERROR", source),
        Failure::NotConstValInConstExpression => ("NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION", source),
        Failure::ControlFlowNotSupported => ("ANNOTATION_ARGUMENT_WITH_CONTROL_FLOW_NOT_SUPPORTED", source),
        Failure::DivisionByZero => {
            reporter.report(source, "DIVISION_BY_ZERO", vec![]);
            ("ANNOTATION_ARGUMENT_MUST_BE_CONST", source)
        }
        Failure::TrimMarginBlankPrefix => {
            reporter.report(source, "TRIM_MARGIN_BLANK_PREFIX", vec![]);
            ("ANNOTATION_ARGUMENT_MUST_BE_CONST", source)
        }
        Failure::ResolutionError => {
            // Not fully resolved calls: non-constant arguments are still reported.
            let ExprKind::Call { arguments, .. } = &e.expr.kind else { return None };
            let args: Vec<ExprNode<'_>> = arguments.iter().map(|a| e.at(a.expr)).collect();
            return check_elements(ctx, &args, reporter).map(|f| (f, source));
        }
        Failure::NotConst => ("ANNOTATION_ARGUMENT_MUST_BE_CONST", source),
    })
}

/// `checkArguments`: reports the elements' diagnostics; NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION
/// for the container when an element is not constant (other than a non-class-literal).
fn check_elements(ctx: &CheckerContext<'_>, elements: &[ExprNode<'_>], reporter: &mut Reporter<'_>) -> Option<&'static str> {
    let mut used_non_const = false;
    for el in elements {
        let Some((factory, source)) = check_argument(ctx, *el, reporter) else { continue };
        if factory != "ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL" {
            used_non_const = true;
        }
        reporter.report(source, factory, vec![]);
    }
    used_non_const.then_some("NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION")
}
