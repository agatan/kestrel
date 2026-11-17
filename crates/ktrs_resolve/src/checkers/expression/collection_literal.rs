//! Port of `FirUnsupportedCollectionLiteralWithArrayLiteralResolutionChecker` of
//! compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirUnsupportedCollectionLiteralChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. Not ported: `isInDefinitelyFailingPosition`, which only matters for a
//! literal in the arguments of a call returning an annotation before language version 2.4;
//! such a literal is not reported.

use ktrs_sema::hir::{ClassKind, DeclKind, ExprKind};
use ktrs_sema::types::TypeId;
use ktrs_sema::typesystem::LanguageFeature;

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter};
use crate::checkers::declaration::operator_modifier::unsupported_feature_message;
use crate::checkers::factory::choose_deprecation_factory;

enum ContainingCallKind {
    NotFound,
    FunctionReturningAnnotation,
    Annotation,
}

/// `FirUnsupportedCollectionLiteralWithArrayLiteralResolutionChecker`: `[1, 2]` outside the
/// arguments of an annotation.
pub fn unsupported_collection_literal_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::CollectionLiteral { .. } = &e.expr.kind else { return };
    let language = ctx.language();
    // `useArrayLiteralResolution()`: collection literals are resolved as array literals unless
    // the collection-literal resolution is enabled.
    if language.supports(LanguageFeature::CollectionLiterals) || crate::checkers::features::supports(language, crate::checkers::features::CollectionLiteralsBasedAnnotationResolution) {
        return;
    }
    if is_inside_annotation_constructor(ctx) {
        return;
    }
    let factory = choose_deprecation_factory("UNSUPPORTED_ARRAY_LITERAL_OUTSIDE_OF_ANNOTATION", language);
    let forbidden = factory.name.ends_with("_ERROR");
    let force_error = match containing_call_kind(ctx, e) {
        ContainingCallKind::Annotation => return,
        ContainingCallKind::FunctionReturningAnnotation if !forbidden => return,
        ContainingCallKind::FunctionReturningAnnotation => false,
        ContainingCallKind::NotFound => true,
    };
    let name = if force_error { "UNSUPPORTED_ARRAY_LITERAL_OUTSIDE_OF_ANNOTATION_ERROR" } else { factory.name };
    reporter.report(e.expr.source, name, vec![]);
    reporter.report(e.expr.source, "UNSUPPORTED_FEATURE", vec![unsupported_feature_message(LanguageFeature::CollectionLiterals)]);
}

/// `containingCallKind` (KT-81141): the innermost annotation call, or a call whose type is an
/// annotation class.
fn containing_call_kind(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> ContainingCallKind {
    let mut found = ContainingCallKind::NotFound;
    for &(body, id) in ctx.calls_or_assignments.iter().rev() {
        let arena = if body == e.arena.body_id() {
            Some(e.arena)
        } else {
            match body {
                None => Some(Arena::File(ctx.file)),
                Some(b) => ctx.bodies.resolved(b).map(|(a, _)| Arena::Body(b, a)),
            }
        };
        let Some(arena) = arena else { continue };
        let call = arena.expr(id);
        match &call.kind {
            ExprKind::AnnotationCall { .. } => return ContainingCallKind::Annotation,
            ExprKind::Call { .. } if call.ty.is_some_and(|t| is_annotation_class(ctx, t)) => found = ContainingCallKind::FunctionReturningAnnotation,
            _ => {}
        }
    }
    found
}

/// `isInsideAnnotationConstructor`: the closest containing constructor constructs an annotation
/// class (default values of annotation parameters).
fn is_inside_annotation_constructor(ctx: &CheckerContext<'_>) -> bool {
    let Some(i) = ctx.containing_declarations.iter().rposition(|c| matches!(c.decl.kind, DeclKind::Constructor(_))) else { return false };
    i > 0 && matches!(&ctx.containing_declarations[i - 1].decl.kind, DeclKind::Class(k) if k.class_kind == ClassKind::AnnotationClass)
}

fn is_annotation_class(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).is_some_and(|k| ctx.r.class_kind(k) == Some(ClassKind::AnnotationClass))
}
