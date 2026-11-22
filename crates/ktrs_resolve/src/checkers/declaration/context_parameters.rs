//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirContextParametersDeclarationChecker.kt, type/FirContextualFunctionTypeChecker.kt,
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

/// `findContextParameterListSources`: the context lists of the modifier list of `node`.
fn context_lists(ctx: &CheckerContext<'_>, source: ktrs_sema::hir::Source) -> Vec<ktrs_syntax::NodeId> {
    use ktrs_syntax::{NodeId, SyntaxKind as K};
    if source.node.is_none() || !source.is_real() {
        return Vec::new();
    }
    let Some(list) = ctx.tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST) else { return Vec::new() };
    ctx.tree.children(list).filter(|c| ctx.tree.kind(*c) == K::CONTEXT_PARAMETER_LIST).collect()
}

fn node_source(node: ktrs_syntax::NodeId) -> ktrs_sema::hir::Source {
    ktrs_sema::hir::Source::real(ktrs_sema::hir::Src(node.0))
}

/// `FirContextParametersDeclarationChecker`.
pub fn context_parameters_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::checkers::features::{supports, ContextParameters, ContextReceivers};
    use ktrs_sema::hir::{Modifiers, ValueParameterKind};
    use ktrs_syntax::{NodeId, SyntaxKind as K};
    let lists = context_lists(ctx, d.decl.source);
    let Some(&first) = lists.first() else { return };
    let source = node_source(first);
    if lists.len() > 1 {
        reporter.report(source, "MULTIPLE_CONTEXT_LISTS", vec![]);
    }
    let receivers_enabled = supports(ctx.language(), ContextReceivers);
    let parameters_enabled = supports(ctx.language(), ContextParameters);
    let is_delegation_operator = d.decl.modifiers.has(Modifiers::OPERATOR) && matches!(d.decl.name.as_str(), "getValue" | "setValue" | "provideDelegate");
    let when_enabled = |message: &'static str| parameters_enabled.then_some(message);
    let in_class = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)));
    let message = match &d.decl.kind {
        // Never supported.
        DeclKind::TypeAlias { .. } => Some("Context parameters on type aliases are unsupported."),
        DeclKind::AnonymousInitializer { .. } => Some("Context parameters on initializers are unsupported."),
        DeclKind::EnumEntry { .. } => Some("Context parameters on enum entries are unsupported."),
        DeclKind::PropertyAccessor(_) => Some("Context parameters on property accessors are unsupported."),
        DeclKind::Constructor(c) if c.is_primary => Some("Context parameters on primary constructors are unsupported."),
        // `FirLocalPropertySymbol`: a local variable, not a member of a local class.
        DeclKind::Property(p) if p.is_local && !in_class => when_enabled("Context parameters on local properties are unsupported."),
        // Unsupported with context parameters.
        DeclKind::Constructor(_) => when_enabled("Context parameters on constructors are unsupported."),
        DeclKind::Class(_) | DeclKind::AnonymousObject(_) => when_enabled("Context parameters on classes are unsupported."),
        DeclKind::Function(_) | DeclKind::Property(_) if is_delegation_operator => when_enabled("Context parameters on delegation operators are unsupported."),
        DeclKind::Property(p) if p.delegate.is_some() => when_enabled("Context parameters on delegated properties are unsupported."),
        // The valid positions.
        DeclKind::Function(_) | DeclKind::Property(_) | DeclKind::AnonymousFunction(_) => None,
        _ => Some("Context parameters are unsupported in this position."),
    };
    if let Some(message) = message {
        reporter.report(source, "UNSUPPORTED", vec![message.into()]);
    }
    let parameters: &[ktrs_sema::hir::DeclId] = match &d.decl.kind {
        DeclKind::Class(k) => &k.context_parameters,
        kind => context_parameters(kind),
    };
    if parameters.is_empty() {
        return;
    }
    // The error expression the raw builder makes of a default value
    // (`ConeContextParameterWithDefaultValue`), not reported for primary constructors.
    if !matches!(&d.decl.kind, DeclKind::Constructor(c) if c.is_primary) {
        for &p in parameters {
            let parameter = d.arena.decl(p);
            if matches!(&parameter.kind, DeclKind::ValueParameter(v) if v.default_value.is_some()) {
                reporter.report(parameter.source, "CONTEXT_PARAMETER_WITH_DEFAULT", vec![]);
            }
        }
    }
    if !receivers_enabled && !parameters_enabled {
        reporter.report(source, "UNSUPPORTED_FEATURE", vec![super::type_alias::unsupported_feature_message(ContextParameters)]);
        return;
    }
    if !parameters_enabled {
        return;
    }
    let is_constructor = matches!(d.decl.kind, DeclKind::Constructor(_));
    for &p in parameters {
        let parameter = d.arena.decl(p);
        if matches!(&parameter.kind, DeclKind::ValueParameter(v) if v.kind == ValueParameterKind::LegacyContextReceiver) {
            reporter.report(parameter.source, "CONTEXT_PARAMETER_WITHOUT_NAME", vec![]);
        }
        if parameter.source.node.is_none() || !parameter.source.is_real() {
            continue;
        }
        let node = NodeId(parameter.source.node.0);
        if let Some(list) = ctx.tree.first_child_of_kind(node, K::MODIFIER_LIST) {
            for modifier in ctx.tree.children(list).filter(|c| {
                let k = ctx.tree.kind(*c);
                (k.is_soft_keyword() || k == K::IN_KEYWORD || k == K::FUN_KEYWORD) && !matches!(k, K::NOINLINE_KEYWORD | K::CROSSINLINE_KEYWORD)
            }) {
                reporter.report(node_source(modifier), "WRONG_MODIFIER_TARGET", vec![ctx.tree.node_text(modifier).to_string(), "context parameter".into()]);
            }
        }
        // `FirFunctionParameterChecker.checkValOrVar`.
        let keyword = ctx.tree.children(node).find_map(|n| match ctx.tree.kind(n) {
            K::VAL_KEYWORD => Some("val"),
            K::VAR_KEYWORD => Some("var"),
            _ => None,
        });
        if let Some(keyword) = keyword {
            let factory = if is_constructor { "VAL_OR_VAR_ON_SECONDARY_CONSTRUCTOR_PARAMETER" } else { "VAL_OR_VAR_ON_FUN_PARAMETER" };
            reporter.report(parameter.source, factory, vec![keyword.to_string()]);
        }
    }
}

/// `FirContextParametersDeclarationChecker` on the file: a context list before `package`.
pub fn context_parameters_package_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let lists = context_lists(ctx, ctx.file.package_source);
    let Some(&first) = lists.first() else { return };
    if lists.len() > 1 {
        reporter.report(node_source(first), "MULTIPLE_CONTEXT_LISTS", vec![]);
    }
    reporter.report(node_source(first), "UNSUPPORTED", vec!["Context parameters are unsupported in this position.".into()]);
}

/// `FirContextualFunctionTypeChecker`.
pub fn contextual_function_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_syntax::{NodeId, SyntaxKind as K};
    let ktrs_sema::hir::TypeRefKind::Function { context_parameters, .. } = &t.type_ref.kind else { return };
    let source = t.type_ref.source;
    if context_parameters.is_empty() || source.node.is_none() || !source.is_real() {
        return;
    }
    // `findContextReceiverListSource`: through TYPE_REFERENCE and NULLABLE_TYPE to the function type.
    let mut node = NodeId(source.node.0);
    while matches!(ctx.tree.kind(node), K::TYPE_REFERENCE | K::NULLABLE_TYPE) {
        let Some(inner) = ctx.tree.children(node).find(|c| matches!(ctx.tree.kind(*c), K::FUNCTION_TYPE | K::NULLABLE_TYPE | K::USER_TYPE | K::DYNAMIC_TYPE | K::INTERSECTION_TYPE)) else { return };
        node = inner;
    }
    if ctx.tree.kind(node) != K::FUNCTION_TYPE {
        return;
    }
    let Some(list) = ctx.tree.first_child_of_kind(node, K::CONTEXT_PARAMETER_LIST) else { return };
    for parameter in ctx.tree.children(list).filter(|c| ctx.tree.kind(*c) == K::VALUE_PARAMETER) {
        reporter.report(node_source(parameter), "NAMED_CONTEXT_PARAMETER_IN_FUNCTION_TYPE", vec![]);
    }
    if !crate::checkers::features::supports(ctx.language(), crate::checkers::features::ContextParameters) {
        reporter.report(node_source(list), "UNSUPPORTED_FEATURE", vec![super::type_alias::unsupported_feature_message(crate::checkers::features::ContextParameters)]);
    }
}
