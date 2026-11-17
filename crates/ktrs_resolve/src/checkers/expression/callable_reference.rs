//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirCallableReferenceChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust.

use ktrs_sema::hir::{ClassKind, ExprKind, Reference, ResolvedSymbol, SrcKind, Visibility};
use ktrs_sema::symbols::CallableKind;
use ktrs_sema::types::TypeKind;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, CallableReferencesToContextual, ContextParameters};
use crate::checkers::helpers::unwrap_smartcast;

/// `FirCallableReferenceChecker`.
pub fn callable_reference_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::CallableReference { callee, explicit_receiver, has_question_mark_at_lhs, .. } = &e.expr.kind else { return };
    if *has_question_mark_at_lhs && !explicit_receiver.is_some_and(|r| matches!(unwrap_smartcast(e.at(r)).expr.kind, ExprKind::ResolvedQualifier(_))) {
        reporter.report(e.expr.source, "SAFE_CALLABLE_REFERENCE_CALL", vec![]);
    }
    // `calleeReference.resolved` (UNRESOLVED_REFERENCE is reported separately).
    let (symbol, source) = match callee {
        Reference::ResolvedNamed { symbol, source, .. } => (*symbol, *source),
        Reference::ResolvedError(r) => (r.symbol, r.source),
        _ => return,
    };
    if source.kind != SrcKind::Real {
        return;
    }
    let ResolvedSymbol::Callable(callable) = symbol else { return };
    // `checkReferenceIsToAllowedMember`
    if callable.kind() == CallableKind::Constructor {
        let class = callable.data().dispatch_class.or(callable.data().id.class).and_then(|id| ctx.r.class_like(ctx.session, id));
        if class.is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::AnnotationClass)) {
            reporter.report(source, "CALLABLE_REFERENCE_TO_ANNOTATION_CONSTRUCTOR", vec![]);
        }
    }
    let signature = crate::calls::symbol_utils::signature(callable);
    // `isExtensionMember`: an extension with a dispatch receiver (the constructors of type aliases
    // to inner classes take the outer class as a receiver here, never upstream).
    let is_extension_member = callable.kind() != CallableKind::Constructor && signature.receiver.is_some() && callable.data().dispatch_class.is_some();
    if is_extension_member && crate::visibility::callable_visibility(ctx.r, callable) != Visibility::Local {
        reporter.report(source, "EXTENSION_IN_CLASS_REFERENCE_NOT_ALLOWED", vec![crate::checkers::symbol_renderer::declaration_name(Sym::Callable(callable))]);
    }
    if !signature.context_parameters.is_empty() && supports(ctx.language(), ContextParameters) && !supports(ctx.language(), CallableReferencesToContextual) {
        reporter.report(source, "CALLABLE_REFERENCE_TO_CONTEXTUAL_DECLARATION", vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(callable))]);
    }
    // `checkCapturedTypeInMutableReference`
    let is_mutable_property_reference = e.ty().is_some_and(|t| {
        let expanded = crate::checkers::helpers::fully_expanded(ctx, t);
        matches!(expanded.lower_bound_if_flexible().kind(), TypeKind::Class { class, .. } if class.package() == ktrs_sema::name::FqName::parse("kotlin.reflect")
            && matches!(class.short_name().as_str(), "KMutableProperty0" | "KMutableProperty1" | "KMutableProperty2"))
    });
    if is_mutable_property_reference && callable.data().return_type.get().is_some_and(|t| ktrs_sema::typesystem::type_utils::has_capture(*t)) {
        reporter.report(source, "MUTABLE_PROPERTY_WITH_CAPTURED_TYPE", vec![]);
    }
}
