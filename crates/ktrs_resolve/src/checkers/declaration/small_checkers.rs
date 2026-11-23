//! Ports of small declaration checkers of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/declaration/ from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0), each named at its
//! function: FirAnonymousFunctionParametersChecker, FirSuspendAnonymousFunctionChecker,
//! FirTypeParameterVarianceChecker, FirPropertyTypeParametersChecker,
//! FirLocalExtensionPropertyChecker, FirMethodOfAnyImplementedInInterfaceChecker,
//! FirDataObjectContentChecker, FirSealedInterfaceAllowedChecker,
//! FirExplicitBackingFieldForbiddenChecker, FirDelegationSuperCallInEnumConstructorChecker, and
//! expression/FirSingleNamedFunctionChecker, syntax/FirFunctionTypeParametersSyntaxChecker and
//! syntax/FirMissingConstructorKeywordSyntaxChecker, FirDelegateUsesExtensionPropertyTypeParameterChecker.
//! Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, DeclKind, ExprKind, Modality, Modifiers, Source, Src, SrcKind, Stmt, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId, Variance};
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter, Sym};

/// `symbol is FirLocalPropertySymbol`.
fn is_local_property(d: &ktrs_sema::hir::Decl) -> bool {
    matches!(&d.kind, DeclKind::Property(p) if d.modifiers.has(Modifiers::LOCAL) || p.is_catch_parameter || p.is_for_loop_parameter || p.is_destructuring_container && p.is_local)
}

/// `FirAnonymousFunctionParametersChecker` and `FirSuspendAnonymousFunctionChecker`.
pub fn anonymous_function_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::AnonymousFunction(f) = &d.decl.kind else { return };
    for &p in &f.value_parameters {
        let parameter = d.arena.decl(p);
        let DeclKind::ValueParameter(v) = &parameter.kind else { continue };
        if parameter.source.node.is_none() {
            continue;
        }
        if v.default_value.is_some() {
            reporter.report(parameter.source, "ANONYMOUS_FUNCTION_PARAMETER_WITH_DEFAULT_VALUE", vec![]);
        }
        if v.is_vararg {
            reporter.report(parameter.source, "USELESS_VARARG_ON_PARAMETER", vec![]);
        }
    }
    if !f.is_lambda && d.decl.modifiers.has(Modifiers::SUSPEND) {
        reporter.report(d.decl.source, "ANONYMOUS_SUSPEND_FUNCTION", vec![]);
    }
}

/// `FirTypeParameterVarianceChecker`.
pub fn type_parameter_variance_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::TypeParameter(tp) = &d.decl.kind else { return };
    let Some(container) = ctx.containing_declarations.last() else { return };
    if tp.variance != Variance::Invariant && matches!(container.decl.kind, DeclKind::Function(_) | DeclKind::TypeAlias { .. } | DeclKind::Property(_)) {
        reporter.report(d.decl.source, "VARIANCE_ON_TYPE_PARAMETER_NOT_ALLOWED", vec![]);
    }
}

/// `FirPropertyTypeParametersChecker` and `FirLocalExtensionPropertyChecker`.
pub fn property_type_parameters_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    if is_local_property(d.decl) {
        if let Some(receiver) = &p.receiver {
            reporter.report(receiver.source, "LOCAL_EXTENSION_PROPERTY", vec![]);
        }
        return;
    }
    if p.type_parameters.is_empty() {
        return;
    }
    let Some(symbol) = d.callable() else { return };
    let Some(signature) = symbol.data().signature.get() else { return };
    let parameters: Vec<(ktrs_sema::hir::DeclId, TypeParamId)> = p
        .type_parameters
        .iter()
        .filter_map(|&tp| match ctx.symbol_of(d.arena, tp) {
            Some(Sym::TypeParameter(t)) => Some((tp, t)),
            _ => None,
        })
        .collect();
    let mut used: Vec<TypeId> = Vec::new();
    fn collect(t: TypeId, parameters: &[(ktrs_sema::hir::DeclId, TypeParamId)], used: &mut Vec<TypeId>) {
        // `unwrapToSimpleTypeUsingLowerBound`.
        let t = match t.lower_bound_if_flexible().kind() {
            TypeKind::DefinitelyNotNull { original } => *original,
            _ => t.lower_bound_if_flexible(),
        };
        if used.contains(&t) {
            return;
        }
        used.push(t);
        for a in t.type_arguments() {
            if let Some(x) = a.type_or_none() {
                collect(x, parameters, used);
            }
        }
        if let TypeKind::TypeParameter { param, .. } = t.kind() {
            // By name, as upstream.
            for (_, own) in parameters.iter().filter(|(_, own)| own.name() == param.name()) {
                for b in own.data().bounds.get().map(|b| b.to_vec()).unwrap_or_default() {
                    collect(b, parameters, used);
                }
            }
        }
    }
    if let Some(receiver) = signature.receiver {
        collect(receiver, &parameters, &mut used);
    }
    for c in &signature.context_parameters {
        collect(c.ty, &parameters, &mut used);
    }
    let used_names: Vec<_> = used.iter().filter_map(|t| if let TypeKind::TypeParameter { param, .. } = t.kind() { Some(param.name()) } else { None }).collect();
    for (decl, parameter) in &parameters {
        if !used_names.contains(&parameter.name()) {
            reporter.report(d.arena.decl(*decl).source, "INCORRECT_TYPE_PARAMETER_OF_PROPERTY", vec![]);
        }
    }
}

/// The parameters of a declared function make it `hashCode()`, `toString()` or
/// `equals(Any?)` (`isMethodOfAny` on the declared signature).
fn is_method_of_any(ctx: &CheckerContext<'_>, function: CallableSymbol, name: &str) -> bool {
    let Some(signature) = function.data().signature.get() else { return false };
    if !signature.context_parameters.is_empty() || signature.receiver.is_some() {
        return false;
    }
    match name {
        "hashCode" | "toString" => signature.value_parameters.is_empty(),
        "equals" => match &signature.value_parameters[..] {
            [p] => {
                let t = crate::checkers::helpers::fully_expanded(ctx, p.ty);
                matches!(t.kind(), TypeKind::Class { class, nullable: true, .. } if *class == ktrs_sema::standard::standard_class_ids().any)
            }
            _ => false,
        },
        _ => false,
    }
}

/// `FirMethodOfAnyImplementedInInterfaceChecker`, `FirSealedInterfaceAllowedChecker` and
/// `FirDelegationSuperCallInEnumConstructorChecker`.
pub fn class_members_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind == ClassKind::Interface {
        for &m in &k.declarations {
            let member = d.arena.decl(m);
            let DeclKind::Function(f) = &member.kind else { continue };
            if f.body.is_none() {
                continue;
            }
            let Some(Sym::Callable(function)) = ctx.symbol_of(d.arena, m) else { continue };
            if is_method_of_any(ctx, function, member.name.as_str()) {
                reporter.report(member.source, "METHOD_OF_ANY_IMPLEMENTED_IN_INTERFACE", vec![]);
            }
        }
        if d.decl.modifiers.has(Modifiers::FUN) {
            if let Some(keyword) = modifier_keyword(ctx, d.decl.source, K::SEALED_KEYWORD) {
                reporter.report(keyword, "UNSUPPORTED_SEALED_FUN_INTERFACE", vec![]);
            }
        }
    }
    if k.class_kind == ClassKind::EnumClass {
        for &m in &k.declarations {
            let DeclKind::Constructor(c) = &d.arena.decl(m).kind else { continue };
            if c.is_primary {
                continue;
            }
            let Some(code) = c.delegated_call else { continue };
            // The call as resolved (the raw arena of a non-local body is released).
            let call = match d.arena {
                crate::checkers::context::Arena::File(_) => ctx.bodies.resolved(code.body).map(|(arena, root)| arena.expr(root).clone()),
                arena => Some(arena.expr(code.root).clone()),
            };
            let Some(call) = call else { continue };
            if matches!(call.kind, ExprKind::DelegatedConstructorCall { is_this: false, .. }) && call.source.kind == SrcKind::Real {
                reporter.report(call.source, "DELEGATION_SUPER_CALL_IN_ENUM_CONSTRUCTOR", vec![]);
            }
        }
    }
}

/// The source of a modifier keyword of the declaration at `source`.
fn modifier_keyword(ctx: &CheckerContext<'_>, source: Source, keyword: K) -> Option<Source> {
    if source.node.is_none() {
        return None;
    }
    let list = ctx.tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST)?;
    let node = ctx.tree.children(list).find(|&m| ctx.tree.kind(m) == keyword)?;
    Some(Source::real(Src(node.0)))
}

/// `FirDataObjectContentChecker`.
pub fn data_object_content_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Function(_) = &d.decl.kind else { return };
    if !d.decl.modifiers.has(Modifiers::OVERRIDE) || d.decl.source.kind != SrcKind::Real {
        return;
    }
    let Some(container) = ctx.containing_declarations.last() else { return };
    let DeclKind::Class(k) = &container.decl.kind else { return };
    if k.class_kind != ClassKind::Object || !container.decl.modifiers.has(Modifiers::DATA) {
        return;
    }
    let Some(function) = d.callable() else { return };
    let name = d.decl.name.as_str();
    if name != "toString" && is_method_of_any(ctx, function, name) {
        reporter.report(d.decl.source, "DATA_OBJECT_CUSTOM_EQUALS_OR_HASH_CODE", vec![]);
    }
}

/// `FirExplicitBackingFieldForbiddenChecker`.
pub fn explicit_backing_field_forbidden_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::BackingField { is_default: false, .. } = &d.decl.kind else { return };
    let n = ctx.containing_declarations.len();
    let Some(property) = ctx.containing_declarations.last() else { return };
    let DeclKind::Property(p) = &property.decl.kind else { return };
    let Some(Sym::Callable(symbol)) = property.symbol else { return };
    let Some(status) = symbol.data().status.get() else { return };
    // `findClosestClassOrObject()`.
    let class = ctx.containing_declarations[..n - 1].iter().rev().find(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)));
    let class_kind = class.and_then(|c| match &c.decl.kind {
        DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
        _ => None,
    });
    let class_is_final = class.is_some_and(|c| match c.symbol {
        Some(Sym::Class(k)) => class_kind != Some(ClassKind::EnumClass) && ctx.r.class_status(k).modality == Modality::Final,
        _ => false,
    });
    if class_kind == Some(ClassKind::Interface) {
        reporter.report(d.decl.source, "EXPLICIT_BACKING_FIELD_IN_INTERFACE", vec![]);
    } else if status.modality == Modality::Abstract {
        reporter.report(d.decl.source, "EXPLICIT_BACKING_FIELD_IN_ABSTRACT_PROPERTY", vec![]);
    } else if !(status.modality == Modality::Final || class_is_final) {
        reporter.report(d.decl.source, "NON_FINAL_PROPERTY_WITH_EXPLICIT_BACKING_FIELD", vec![]);
    }
    if p.receiver.is_some() {
        reporter.report(d.decl.source, "EXPLICIT_BACKING_FIELD_IN_EXTENSION", vec![]);
    }
    if status.has(sf::EXPECT) {
        reporter.report(property.decl.source, "EXPECT_PROPERTY_WITH_EXPLICIT_BACKING_FIELD", vec![]);
    }
    if matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis) {
        reporter.report(property.decl.source, "EXPLICIT_FIELD_VISIBILITY_MUST_BE_LESS_PERMISSIVE", vec![]);
    }
}

/// `FirSingleNamedFunctionChecker`.
pub fn single_named_function_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Block { statements } = &e.expr.kind else { return };
    if e.expr.source.kind != SrcKind::Desugared(ktrs_sema::hir::Desugaring::SingleExpressionBlock) {
        return;
    }
    let [Stmt::Decl(decl)] = statements.as_slice() else { return };
    let function = e.arena.decl(*decl);
    if matches!(function.kind, DeclKind::Function(_)) {
        reporter.report_deprecation(function.source, "SINGLE_ANONYMOUS_FUNCTION_WITH_NAME", vec![], ctx.language());
    }
}

/// `FirFunctionTypeParametersSyntaxChecker`: `fun foo<T>()`.
pub fn function_type_parameters_syntax_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let source = d.decl.source;
    if !matches!(d.decl.kind, DeclKind::Function(_)) || source.kind != SrcKind::Real || source.node.is_none() {
        return;
    }
    let node = NodeId(source.node.0);
    let type_parameters = ctx.tree.first_child_of_kind(node, K::TYPE_PARAMETER_LIST);
    let name = ctx.tree.children(node).find(|c| ctx.tree.kind(*c) == K::IDENTIFIER);
    if let (Some(type_parameters), Some(name)) = (type_parameters, name) {
        if ctx.tree.start(type_parameters) > ctx.tree.start(name) {
            reporter.report(source, "DEPRECATED_TYPE_PARAMETER_SYNTAX", vec![]);
        }
    }
}

/// `FirMissingConstructorKeywordSyntaxChecker`: `class A private ()`.
pub fn missing_constructor_keyword_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let source = d.decl.source;
    if !matches!(d.decl.kind, DeclKind::Constructor(_)) || source.kind != SrcKind::Real || source.node.is_none() {
        return;
    }
    let node = NodeId(source.node.0);
    let has_modifiers = ctx.tree.children(node).any(|c| ctx.tree.kind(c) == K::MODIFIER_LIST);
    let has_keyword = ctx.tree.children(node).any(|c| ctx.tree.kind(c) == K::CONSTRUCTOR_KEYWORD);
    if has_modifiers && !has_keyword {
        reporter.report(source, "MISSING_CONSTRUCTOR_KEYWORD", vec![]);
    }
}

/// `FirDelegateUsesExtensionPropertyTypeParameterChecker`.
pub fn delegate_uses_extension_property_type_parameter_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let (Some(_), Some(delegate)) = (&p.receiver, p.delegate) else { return };
    let parameters: Vec<TypeParamId> = p
        .type_parameters
        .iter()
        .filter_map(|&tp| match ctx.symbol_of(d.arena, tp) {
            Some(Sym::TypeParameter(t)) => Some(t),
            _ => None,
        })
        .collect();
    if parameters.is_empty() {
        return;
    }
    let Some(root) = crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, delegate) else { return };
    let Some(mut delegate_type) = root.ty() else { return };
    // The type of an object literal delegate is its supertype (kotlinc approximates the
    // anonymous type of the delegate of a non-local property).
    let mut object = root;
    while let ExprKind::WrappedDelegate { expression, .. } = &object.expr.kind {
        object = object.at(*expression);
    }
    if let ExprKind::AnonymousObject(decl) = &object.expr.kind {
        if let Some(Sym::Class(anonymous)) = ctx.symbol_of(object.arena, *decl) {
            if let Some(supertype) = anonymous.data().supertypes.get().and_then(|s| s.first().copied()) {
                delegate_type = supertype;
            }
        }
    }
    let Some(phase) = ctx.bodies.phase() else { return };
    // The class of the delegate: one of its properties has a type with a type parameter.
    let unwrap = |t: TypeId| match t.lower_bound_if_flexible().kind() {
        TypeKind::DefinitelyNotNull { original } => *original,
        _ => t.lower_bound_if_flexible(),
    };
    let Some(class) = crate::checkers::helpers::fully_expanded(ctx, unwrap(delegate_type)).class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    fn contains_type_parameter(t: TypeId) -> bool {
        match t.kind() {
            TypeKind::TypeParameter { .. } => true,
            TypeKind::Flexible { lower, upper } => contains_type_parameter(*lower) || contains_type_parameter(*upper),
            TypeKind::DefinitelyNotNull { original } => contains_type_parameter(*original),
            _ => t.type_arguments().iter().any(|a| a.type_or_none().is_some_and(contains_type_parameter)),
        }
    }
    let mut property_found: Option<bool> = None;
    let mut property_with_type_parameter_type = || {
        *property_found.get_or_insert_with(|| {
            let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
            let mut found = false;
            for name in scope.callable_names().iter().copied() {
                scope.process_properties_by_name(name, &mut |s| {
                    if s.data().return_type.get().is_some_and(|t| contains_type_parameter(*t)) {
                        found = true;
                    }
                });
            }
            found
        })
    };
    // `findUsedTypeParameterSymbol`.
    fn find(t: TypeId, parameters: &[TypeParamId], property_found: &mut dyn FnMut() -> bool) -> Option<TypeParamId> {
        for argument in t.type_arguments() {
            let Some(the_type) = argument.type_or_none() else { continue };
            let as_parameter = match the_type.lower_bound_if_flexible().kind() {
                TypeKind::TypeParameter { param, .. } => Some(*param),
                TypeKind::DefinitelyNotNull { original } => match original.kind() {
                    TypeKind::TypeParameter { param, .. } => Some(*param),
                    _ => None,
                },
                _ => None,
            };
            if let Some(parameter) = as_parameter.filter(|x| parameters.contains(x)) {
                if property_found() {
                    return Some(parameter);
                }
            }
            if let Some(used) = find(the_type, parameters, property_found) {
                return Some(used);
            }
        }
        None
    }
    if let Some(used) = find(delegate_type, &parameters, &mut property_with_type_parameter_type) {
        reporter.report(d.decl.source, "DELEGATE_USES_EXTENSION_PROPERTY_TYPE_PARAMETER_ERROR", vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::TypeParameter(used))]);
    }
}

/// The ignorability annotations of `FirReturnValueAnnotationsChecker`.
fn is_ignorability_annotation(class: ktrs_sema::name::ClassId) -> bool {
    matches!(class.as_string().as_str(), "kotlin/MustUseReturnValues" | "kotlin/IgnorableReturnValue" | "kotlin/MustUseReturnValue")
}

fn report_ignorability_annotations(ctx: &CheckerContext<'_>, arena: crate::checkers::context::Arena<'_>, annotations: &[ktrs_sema::hir::ExprId], reporter: &mut Reporter<'_>) {
    // `returnValueCheckerMode != DISABLED`.
    if ctx.language().return_value_checker {
        return;
    }
    for &a in annotations {
        let class = crate::checkers::declaration::annotation_target::annotation_class(ctx, arena, a).and_then(|t| crate::checkers::helpers::fully_expanded(ctx, t).class_id());
        if class.is_some_and(is_ignorability_annotation) {
            reporter.report(arena.expr(a).source, "IGNORABILITY_ANNOTATIONS_WITH_CHECKER_DISABLED", vec![]);
        }
    }
}

/// `FirReturnValueAnnotationsChecker`: `@MustUseReturnValues` / `@IgnorableReturnValue` without
/// `-Xreturn-value-checker`.
pub fn return_value_annotations_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !d.decl.annotations.is_empty() {
        report_ignorability_annotations(ctx, d.arena, &d.decl.annotations, reporter);
    }
}

/// `FirReturnValueAnnotationsChecker` on the file (`@file:MustUseReturnValues`).
pub fn return_value_file_annotations_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    report_ignorability_annotations(ctx, crate::checkers::context::Arena::File(ctx.file), &ctx.file.file_annotations, reporter);
}

/// `FirBadInheritedJavaSignaturesChecker`: a class inherits a Java member whose signature
/// mentions `kotlin.jvm.functions.FunctionN`.
pub fn bad_inherited_java_signatures_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(d.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)) {
        return;
    }
    let Some(class) = d.class() else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    // Only classes with a Java class among their supertypes can inherit such a member.
    let Some(supertypes) = class.data().supertypes.get() else { return };
    if !supertypes.iter().any(|t| crate::checkers::helpers::class_symbol(ctx, *t).is_some_and(|c| c.data().origin.is_java())) {
        return;
    }
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    let function_n = |t: ktrs_sema::types::TypeId| ktrs_sema::typesystem::type_utils::contains(t, &mut |x| x.class_id().is_some_and(|c| c.as_string() == "kotlin/jvm/functions/FunctionN"));
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    for name in names {
        scope.process_callables_by_name_once(name, &mut |symbol: ktrs_sema::symbols::CallableSymbol| {
            let original = crate::member_scopes::unwrap_fake_overrides(symbol);
            if !original.data().origin.is_java() {
                return;
            }
            let data = symbol.data();
            let signature = data.signature.get();
            let bad = data.return_type.get().is_some_and(|t| function_n(*t))
                || signature.is_some_and(|s| s.receiver.is_some_and(function_n) || s.value_parameters.iter().any(|p| function_n(p.ty)) || s.context_parameters.iter().any(|p| function_n(p.ty)));
            if bad {
                let rendered = crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, crate::checkers::context::Sym::Callable(symbol));
                reporter.report(d.decl.source, "UNSUPPORTED_INHERITANCE_FROM_JAVA_MEMBER_REFERENCING_KOTLIN_FUNCTION", vec![rendered]);
            }
        });
    }
}
