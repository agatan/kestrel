//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJvmSerializableLambdaChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; checked on the annotations of expressions and of lambdas (on other
//! declarations the generic target checker reports the same WRONG_ANNOTATION_TARGET).

use ktrs_sema::hir::{ClassKind, DeclKind, ExprKind, InlineStatus};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::declaration::annotation_target::annotation_class;
use crate::checkers::targets::{actual_target_list, DeclPosition, KotlinTarget};

const JVM_SERIALIZABLE_LAMBDA: &str = "kotlin/jvm/JvmSerializableLambda";

/// `FirJvmSerializableLambdaChecker`: `@JvmSerializableLambda` only on lambdas that are not
/// inlined.
pub fn jvm_serializable_lambda_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let lambda = match &e.expr.kind {
        ExprKind::AnonymousFunction(d) => Some(*d),
        _ => None,
    };
    let lambda_annotations = lambda.map_or(&[][..], |d| &e.arena.decl(d).annotations[..]);
    let is_serializable = |a: &ktrs_sema::hir::ExprId| annotation_class(ctx, e.arena, *a).and_then(|t| t.class_id()).is_some_and(|c| c == ktrs_sema::name::ClassId::from_string(JVM_SERIALIZABLE_LAMBDA));
    for &a in e.arena.expr_annotations(e.id).iter().chain(lambda_annotations).filter(|a| is_serializable(a)) {
        let source = e.arena.expr(a).source;
        match lambda {
            Some(d) => {
                let DeclKind::AnonymousFunction(f) = &e.arena.decl(d).kind else { continue };
                if f.resolved.as_ref().is_some_and(|r| matches!(r.inline_status, InlineStatus::Inline | InlineStatus::CrossInline)) {
                    reporter.report_deprecation(source, "JVM_SERIALIZABLE_LAMBDA_ON_INLINED_FUNCTION_LITERALS", vec![], ctx.language());
                }
            }
            // The annotations of an object literal are those of the anonymous object.
            None if matches!(e.expr.kind, ExprKind::AnonymousObject(_)) => {
                let target = crate::checkers::targets::lists::object_literal().default_targets.first().map_or("unidentified target", |t| t.description());
                reporter.report(source, "WRONG_ANNOTATION_TARGET", vec![target.to_owned(), KotlinTarget::LambdaExpression.description().to_owned()]);
            }
            None => {
                // `getActualTargetList(containingDeclarations.last())`.
                let n = ctx.containing_declarations.len();
                let target = n.checked_sub(1).and_then(|i| ctx.containing_declarations.get(i)).and_then(|container| {
                    let owner_kind = n.checked_sub(2).and_then(|i| ctx.containing_declarations.get(i)).and_then(|c| match &c.decl.kind {
                        DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
                        _ => None,
                    });
                    let pos = DeclPosition { is_member: owner_kind.is_some(), in_annotation_class: owner_kind == Some(ClassKind::AnnotationClass) };
                    actual_target_list(ctx.tree, ctx.language(), container.arena, container.decl, &pos).default_targets.first().map(|t| t.description())
                });
                reporter.report(source, "WRONG_ANNOTATION_TARGET", vec![target.unwrap_or("unidentified target").to_owned(), KotlinTarget::LambdaExpression.description().to_owned()]);
            }
        }
    }
}
