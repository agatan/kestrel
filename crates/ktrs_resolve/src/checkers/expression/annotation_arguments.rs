//! FirAnnotationExpressionChecker: the constness of annotation arguments
//! (`checkAnnotationArgumentWithSubElements`), version strings, `@DeprecatedSinceKotlin`,
//! and annotations inside arguments.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirAnnotationExpressionChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; `checkErrorSuppression` is in suppression.rs; not ported:
//! `checkContextFunctionTypeParams` and `checkNotAClass` (ktrs does not resolve an annotation's type
//! to a type parameter, `@T`). The API version is the language version (ktrs does not model `-api-version`).
//! Constness checks visit the written arguments (the same expressions as the vararg-grouped
//! mapping); the version checks read the argument mapping.
//!
//! kotlinc before 2.5 reports every diagnostic of an evaluated argument on the argument (the
//! evaluator's source is used since 2.5).

use ktrs_sema::hir::{ExprKind, Source};

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter};
use crate::checkers::evaluator::{evaluate_expression, is_array_of_function, resolved_callee, unwrap_error_expression, Evaluation, Failure};

/// `FirAnnotationExpressionChecker` (argument constness).
pub fn annotation_expression_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    check_not_a_class(ctx, e, reporter);
    let ExprKind::AnnotationCall { arguments, arguments_body, error, resolved, .. } = &e.expr.kind else { return };
    if is_copied_annotation(ctx) {
        return;
    }
    let args_arena = match e.arena {
        Arena::Body(b, a) if b == *arguments_body => Some(Arena::Body(b, a)),
        _ => ctx.bodies.resolved(*arguments_body).map(|(a, _)| Arena::Body(*arguments_body, a)),
    };
    let _ = resolved;
    let annotation_class_id = crate::checkers::declaration::annotation_target::annotation_class(ctx, e.arena, e.id).and_then(|t| crate::checkers::helpers::fully_expanded(ctx, t).class_id());
    if let (Some(args_arena), Some(parameters)) = (args_arena, annotation_class_id.and_then(version_annotation_parameters)) {
        // `argumentMapping` of these annotations (string parameters, no varargs).
        let mapping: Vec<(&str, ExprNode<'_>)> = arguments
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let name = match &a.kind {
                    ktrs_sema::hir::ArgumentKind::Named(n) => parameters.iter().copied().find(|p| *p == n.as_str())?,
                    ktrs_sema::hir::ArgumentKind::Positional => *parameters.get(i)?,
                    _ => return None,
                };
                Some((name, unwrap_error_expression(ExprNode::new(args_arena, a.expr))))
            })
            .collect();
        check_annotations_with_version(ctx, annotation_class_id, &mapping, reporter);
        check_deprecated_since_kotlin(ctx, e.expr.source, annotation_class_id, &mapping, reporter);
    }
    if let Some(args_arena) = args_arena {
        let report_on_arguments = !crate::checkers::features::supports(ctx.language(), crate::checkers::features::AllowAnnotationsOnArgumentsOfAnnotations);
        let arguments: Vec<ExprNode<'_>> = arguments.iter().map(|a| ExprNode::new(args_arena, a.expr)).collect();
        check_arguments_inside_annotation_call(&arguments, report_on_arguments, reporter);
    }
    // An unresolved annotation class is reported as such.
    if error.is_some() || arguments.is_empty() {
        return;
    }
    let Some(args_arena) = args_arena else { return };
    for a in arguments {
        let arg = unwrap_error_expression(ExprNode::new(args_arena, a.expr));
        if let Some((factory, source)) = check_argument(ctx, arg, reporter) {
            reporter.report(source, factory, vec![]);
        }
    }
}

/// The parameters of the annotations whose versions are checked, in declaration order.
fn version_annotation_parameters(class_id: ktrs_sema::name::ClassId) -> Option<&'static [&'static str]> {
    match class_id.as_string().as_str() {
        "kotlin/SinceKotlin" => Some(&["version"]),
        "kotlin/internal/RequireKotlin" => Some(&["version", "message", "level", "versionKind", "errorCode"]),
        "kotlin/DeprecatedSinceKotlin" => Some(&["warningSince", "errorSince", "hiddenSince"]),
        _ => None,
    }
}

/// `parseVersionExpressionOrReport`: a string literal `major.minor[.patch]`.
fn parse_version_or_report(e: &ExprNode<'_>, reporter: &mut Reporter<'_>) -> Option<ktrs_sema::typesystem::LanguageVersion> {
    use ktrs_sema::hir::{LiteralKind, LiteralValue};
    let ExprKind::Literal { kind: LiteralKind::String, value: LiteralValue::String(v), .. } = &e.expr.kind else { return None };
    // `RequireKotlinConstants.VERSION_REGEX`: `(0|[1-9][0-9]*)` twice or three times, with dots.
    let number = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0'));
    let parts: Vec<&str> = v.split('.').collect();
    if !(2..=3).contains(&parts.len()) || !parts.iter().all(|p| number(p)) {
        reporter.report(e.expr.source, "ILLEGAL_KOTLIN_VERSION_STRING_VALUE", vec![]);
        return None;
    }
    // `ApiVersion.parse` takes any size of number: a component too large for the version type is
    // larger than any version.
    let component = |p: &str| p.parse().unwrap_or(u8::MAX);
    Some(ktrs_sema::typesystem::LanguageVersion { major: component(parts[0]), minor: component(parts[1]) })
}

/// `checkAnnotationsWithVersion`: the `version` of `@SinceKotlin` and `@RequireKotlin`.
fn check_annotations_with_version(ctx: &CheckerContext<'_>, class_id: Option<ktrs_sema::name::ClassId>, mapping: &[(&str, ExprNode<'_>)], reporter: &mut Reporter<'_>) {
    let since_kotlin = ktrs_sema::class_id!("kotlin/SinceKotlin");
    let require_kotlin = ktrs_sema::class_id!("kotlin/internal/RequireKotlin");
    if class_id != Some(since_kotlin) && class_id != Some(require_kotlin) {
        return;
    }
    let Some((_, version)) = mapping.iter().find(|(n, _)| *n == "version") else { return };
    let Some(v) = parse_version_or_report(version, reporter) else { return };
    let specified = ctx.language().language_version;
    if class_id == Some(since_kotlin) && v > specified {
        reporter.report(version.expr.source, "NEWER_VERSION_IN_SINCE_KOTLIN", vec![format!("{}.{}", specified.major, specified.minor)]);
    }
}

/// `checkDeprecatedSinceKotlin`.
fn check_deprecated_since_kotlin(_ctx: &CheckerContext<'_>, source: Source, class_id: Option<ktrs_sema::name::ClassId>, mapping: &[(&str, ExprNode<'_>)], reporter: &mut Reporter<'_>) {
    if class_id != Some(ktrs_sema::class_id!("kotlin/DeprecatedSinceKotlin")) {
        return;
    }
    if mapping.is_empty() {
        reporter.report(source, "DEPRECATED_SINCE_KOTLIN_WITHOUT_ARGUMENTS", vec![]);
    }
    let (mut warning, mut error, mut hidden) = (None, None, None);
    for (name, argument) in mapping {
        let slot = match *name {
            "warningSince" => &mut warning,
            "errorSince" => &mut error,
            "hiddenSince" => &mut hidden,
            _ => continue,
        };
        if let Some(v) = parse_version_or_report(argument, reporter) {
            *slot = Some(v);
        }
    }
    let unordered = |a: Option<ktrs_sema::typesystem::LanguageVersion>, b: Option<ktrs_sema::typesystem::LanguageVersion>| matches!((a, b), (Some(a), Some(b)) if a > b);
    if unordered(warning, error) || unordered(warning, hidden) || unordered(error, hidden) {
        reporter.report(source, "DEPRECATED_SINCE_KOTLIN_WITH_UNORDERED_VERSIONS", vec![]);
    }
}

/// `checkArgumentsInsideAnnotationCall`: annotations on the arguments (ANNOTATION_ON_ANNOTATION_
/// ARGUMENT before AllowAnnotationsOnArgumentsOfAnnotations), or an annotation written as an
/// argument (`@B(@A(1))`, an error expression: ANNOTATION_USED_AS_ANNOTATION_ARGUMENT).
fn check_arguments_inside_annotation_call(arguments: &[ExprNode<'_>], report_on_arguments: bool, reporter: &mut Reporter<'_>) {
    for arg in arguments {
        let unwrapped = unwrap_error_expression(*arg);
        if let ExprKind::VarargArguments { arguments, .. } = &unwrapped.expr.kind {
            let nested: Vec<ExprNode<'_>> = arguments.iter().map(|x| unwrapped.at(*x)).collect();
            check_arguments_inside_annotation_call(&nested, false, reporter);
            continue;
        }
        let factory = if matches!(arg.expr.kind, ExprKind::Error { expression: None, .. }) {
            Some("ANNOTATION_USED_AS_ANNOTATION_ARGUMENT")
        } else {
            report_on_arguments.then_some("ANNOTATION_ON_ANNOTATION_ARGUMENT")
        };
        if let Some(factory) = factory {
            for &a in unwrapped.arena.expr_annotations(unwrapped.id) {
                reporter.report(unwrapped.arena.expr(a).source, factory, vec![]);
            }
        }
        if let ExprKind::CollectionLiteral { elements } = &unwrapped.expr.kind {
            let nested: Vec<ExprNode<'_>> = elements.iter().map(|x| unwrapped.at(*x)).collect();
            check_arguments_inside_annotation_call(&nested, report_on_arguments, reporter);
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
        Failure::NotConst | Failure::DivisionByZero => ("ANNOTATION_ARGUMENT_MUST_BE_CONST", source),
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

/// `checkNotAClass`: the annotation type ref resolved to a type that is not a class (a type
/// parameter), so the constructor call has an error reference.
fn check_not_a_class(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ktrs_sema::hir::ExprKind::AnnotationCall { type_ref, resolved, .. } = &e.expr.kind else { return };
    let ty = match resolved {
        Some(r) => Some(r.ty),
        None if e.arena.is_file() => ctx.r.session(ctx.session).aliased_annotation_types[ctx.file_idx as usize].get().and_then(|m| m.get(&e.id)).copied(),
        None => e.expr.ty,
    };
    if ty.is_some_and(|t| matches!(t.kind(), ktrs_sema::types::TypeKind::TypeParameter { .. })) {
        reporter.report(e.arena.type_ref(*type_ref).source, "NOT_A_CLASS", vec![]);
    }
}
