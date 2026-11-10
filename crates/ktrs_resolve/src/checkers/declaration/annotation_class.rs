//! ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT of FirAnnotationClassDeclarationChecker.
//!
//! Port of a part of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/
//! checkers/declaration/FirAnnotationClassDeclarationChecker.kt and `canBeEvaluated` of
//! FirHelpers.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust; run as
//! a value parameter checker of the primary constructor parameters of annotation classes (the
//! upstream checker iterates them from the class).

use ktrs_sema::hir::{ClassKind, DeclKind};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::evaluator::{evaluate_expression, Evaluation, Failure};
use crate::checkers::expression::type_mismatch::code_root;

/// The default value of an annotation class parameter must be a constant.
pub fn annotation_parameter_default_value_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::ValueParameter(p) = &d.decl.kind else { return };
    let Some(default) = p.default_value else { return };
    let [.., class, constructor] = ctx.containing_declarations.as_slice() else { return };
    let DeclKind::Constructor(c) = &constructor.decl.kind else { return };
    let DeclKind::Class(k) = &class.decl.kind else { return };
    if !c.is_primary || k.class_kind != ClassKind::AnnotationClass {
        return;
    }
    let Some(root) = code_root(ctx, d.arena, default) else { return };
    // `canBeEvaluated`: evaluated, or a resolution error (reported elsewhere).
    if let Some(Evaluation::NotEvaluated(f, _)) = evaluate_expression(ctx, root) {
        if f != Failure::ResolutionError {
            reporter.report(root.expr.source, "ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT", vec![]);
        }
    }
}
