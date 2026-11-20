//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirCoroutineContextAsContextParameterDeclarationChecker.kt (with its type ref checker) and
//! FirContextualPropertyWithBackingFieldChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.

use ktrs_sema::hir::{DeclKind, Modifiers, TypeRefKind};
use ktrs_sema::standard::standard_class_ids;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, TypeRefNode};
use crate::checkers::features::{supports, ContextParameters, ContextReceivers};

fn context_parameters(kind: &DeclKind) -> &[ktrs_sema::hir::DeclId] {
    match kind {
        DeclKind::Function(f) => &f.context_parameters,
        DeclKind::Property(p) => &p.context_parameters,
        DeclKind::Constructor(c) => &c.context_parameters,
        DeclKind::AnonymousFunction(f) => &f.context_parameters,
        _ => &[],
    }
}

/// `FirCoroutineContextAsContextParameterDeclarationChecker`: a context parameter of type
/// `kotlin.coroutines.CoroutineContext` is reserved.
pub fn coroutine_context_as_context_parameter_declaration_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let parameters = context_parameters(&d.decl.kind);
    // The resolved types are those of the symbol's signature (same order as the declarations).
    // A lambda takes its context parameters from the expected type: they have no declaration of
    // their own and are reported on the lambda.
    let types: Vec<ktrs_sema::types::TypeId> = match &d.decl.kind {
        // The leading arguments of the anonymous function's resolved function type.
        DeclKind::AnonymousFunction(f) => {
            let Some(function_type) = f.resolved.as_ref().map(|r| r.function_type) else { return };
            let count = function_type.attrs().context_function_type_params as usize;
            function_type.type_arguments().iter().take(count).filter_map(|a| a.type_or_none()).collect()
        }
        _ => {
            let Some(signature) = d.callable().and_then(|c| c.data().signature.get()) else { return };
            signature.context_parameters.iter().map(|p| p.ty).collect()
        }
    };
    for (index, ty) in types.iter().enumerate() {
        if ty.class_id() == Some(standard_class_ids().coroutine_context) {
            let source = parameters.get(index).map(|p| d.arena.decl(*p).source).filter(|s| s.is_real()).unwrap_or(d.decl.source);
            reporter.report(source, "COROUTINE_CONTEXT_AS_CONTEXT_PARAMETER_IS_RESERVED", vec![]);
        }
    }
}

/// `FirCoroutineContextAsContextParameterTypeRefChecker`: the same in a function type.
pub fn coroutine_context_as_context_parameter_type_ref_checker(_ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let TypeRefKind::Function { context_parameters, .. } = &t.type_ref.kind else { return };
    // The context parameter types are the leading arguments of the resolved function type.
    let Some(ty) = t.ty else { return };
    if ty.type_arguments().iter().take(context_parameters.len()).any(|a| a.type_or_none().and_then(|x| x.class_id()) == Some(standard_class_ids().coroutine_context)) {
        reporter.report(t.type_ref.source, "COROUTINE_CONTEXT_AS_CONTEXT_PARAMETER_IS_RESERVED", vec![]);
    }
}

/// `FirContextualPropertyWithBackingFieldChecker`: a property with context parameters has no
/// place to store a value.
pub fn contextual_property_with_backing_field_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    if !supports(ctx.language(), ContextReceivers) && !supports(ctx.language(), ContextParameters) {
        return;
    }
    if p.context_parameters.is_empty() {
        return;
    }
    // `symbol is FirRegularPropertySymbol`: not a local variable.
    let is_regular = !(d.decl.modifiers.has(Modifiers::LOCAL) || p.is_local || p.is_catch_parameter || p.is_for_loop_parameter);
    let Some(symbol) = d.callable() else { return };
    let Some(status) = symbol.data().status.get() else { return };
    if is_regular && !d.decl.modifiers.has(Modifiers::LATEINIT) && crate::checkers::helpers::has_backing_field(ctx, d.arena, p, symbol, status) {
        reporter.report(d.decl.source, "CONTEXT_PARAMETERS_WITH_BACKING_FIELD", vec![]);
    }
}
