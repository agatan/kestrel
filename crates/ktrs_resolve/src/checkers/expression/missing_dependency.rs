//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {expression/FirMissingDependencyClassChecker (with `FirMissingDependencyClassProxy`),
//! type/FirMissingDependencyClassInTypeAliasTypeChecker}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! A class a used declaration's signature or an expression type names, which the use-site
//! session cannot see (a dependency of a dependency that is not on the classpath): `MISSING_
//! DEPENDENCY_CLASS`, also for implicitly typed lambda parameters and lambda receivers
//! (FirMissingDependencyClassForParameterChecker, FirMissingDependencyClassForLambdaReceiverChecker).

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::types::{Args, TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::features::{supports, ForbidLambdaParameterWithMissingDependencyType, ForbidTypeAliasWithMissingDependencyType, ForbidUsingExpressionTypesWithInaccessibleContent};
use crate::checkers::renderers::TypeRenderer;

/// `FirMissingDependencyClassChecker`.
pub fn missing_dependency_class_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (callee, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, resolved, .. } | ExprKind::Call { callee, resolved, .. } | ExprKind::CallableReference { callee, resolved, .. } | ExprKind::ComponentCall { callee, resolved, .. } => {
            (callee, resolved.as_deref())
        }
        _ => return,
    };
    let is_error = matches!(callee, Reference::ResolvedError(_) | Reference::ConeError { .. } | Reference::Error { .. });
    let mut missing = Vec::new();
    let mut missing_from_expression = Vec::new();
    if !is_error {
        if let Some(ty) = e.ty() {
            // KT-66356: an error instead of a warning in a known corner case.
            let in_erroneous_call = !supports(ctx.language(), ForbidUsingExpressionTypesWithInaccessibleContent)
                && ctx.containing_exprs.iter().any(|c| matches!(&e.at(*c).expr.kind, ExprKind::Call { callee: Reference::ResolvedError(_), .. }));
            for_each_type(ty, &mut |t| {
                let partof_erroneous_outer_call = in_erroneous_call && matches!(t.kind(), TypeKind::Error { .. });
                consider_type(ctx, t, if partof_erroneous_outer_call { &mut missing } else { &mut missing_from_expression });
            });
        }
    }
    // As in K1, MISSING_DEPENDENCY_CLASS is still reported on error references with a single
    // candidate (`ConeDiagnosticWithSingleCandidate`: a `FirResolvedErrorReference`).
    if is_error && !matches!(callee, Reference::ResolvedError(_)) && missing_from_expression.is_empty() {
        return;
    }
    // `toResolvedCallableSymbol()`
    let symbol = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
        Reference::ResolvedError(r) => match r.symbol {
            ResolvedSymbol::Callable(c) => c,
            _ => return,
        },
        _ => return,
    };
    if let Some(t) = symbol.data().return_type.get() {
        consider_type(ctx, *t, &mut missing);
    }
    let signature = crate::calls::symbol_utils::signature(symbol);
    if let Some(receiver) = signature.receiver {
        consider_type(ctx, receiver, &mut missing);
        let array = is_array_type_or_nullable_array_type(receiver);
        for_each_type(receiver, &mut |t| consider_type(ctx, t, if array { &mut missing } else { &mut missing_from_expression }));
    }
    if matches!(e.expr.kind, ExprKind::Call { .. } | ExprKind::ComponentCall { .. }) {
        let mut visited = Vec::new();
        if let Some(mapping) = resolved.and_then(|r| r.argument_mapping.as_ref()) {
            for m in mapping.iter() {
                let Some(parameter) = signature.value_parameters.get(m.parameter as usize) else { continue };
                visited.push(m.parameter);
                consider_type(ctx, parameter.ty, &mut missing);
                let array = is_array_type_or_nullable_array_type(parameter.ty);
                for_each_type(parameter.ty, &mut |t| consider_type(ctx, t, if array { &mut missing } else { &mut missing_from_expression }));
            }
        }
        for (i, parameter) in signature.value_parameters.iter().enumerate() {
            if visited.contains(&(i as u32)) || !is_array_type_or_nullable_array_type(parameter.ty) {
                continue;
            }
            for_each_type(parameter.ty, &mut |t| consider_type(ctx, t, &mut missing));
        }
    }
    let empty = missing.is_empty();
    report_missing_types(ctx, e, missing, false, reporter);
    if empty {
        report_missing_types(ctx, e, missing_from_expression, true, reporter);
    }
}

/// `FirMissingDependencyClassInTypeAliasTypeChecker`.
pub fn missing_dependency_class_in_type_alias_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(ty) = t.ty else { return };
    let expanded = crate::checkers::helpers::fully_expanded(ctx, ty);
    if ktrs_sema::typesystem::type_utils::has_error(expanded) {
        return;
    }
    // Only type aliases are relevant.
    let Some(abbreviated) = expanded.attrs().abbreviation else { return };
    // `fullyExpandedType.toSymbol()`: a type alias may expand to a type parameter
    // (TYPEALIAS_SHOULD_EXPAND_TO_CLASS), which is not missing.
    let TypeKind::Class { class, args, .. } = expanded.kind() else { return };
    if ctx.r.class_like(ctx.session, *class).is_some() {
        return;
    }
    // KT-79633: an error without deprecation cycle when there are type arguments.
    if supports(ctx.language(), ForbidTypeAliasWithMissingDependencyType) || !args.is_empty() {
        reporter.report(t.type_ref.source, "MISSING_DEPENDENCY_CLASS", vec![TypeRenderer::new(&[expanded]).render(expanded)]);
    } else {
        let r = TypeRenderer::new(&[expanded, abbreviated]);
        reporter.report(t.type_ref.source, "MISSING_DEPENDENCY_CLASS_IN_TYPEALIAS", vec![r.render(expanded), r.render(abbreviated)]);
    }
}

/// `reportMissingTypes` for the origins `Other` (`expression_origin == false`) and `Expression`.
fn report_missing_types(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, missing: Vec<TypeId>, expression_origin: bool, reporter: &mut Reporter<'_>) {
    for t in missing {
        let factory = if expression_origin && !supports(ctx.language(), ForbidUsingExpressionTypesWithInaccessibleContent) {
            "MISSING_DEPENDENCY_CLASS_IN_EXPRESSION_TYPE"
        } else {
            "MISSING_DEPENDENCY_CLASS"
        };
        reporter.report(e.expr.source, factory, vec![TypeRenderer::new(&[t]).render(t)]);
    }
}

/// `considerType`: the class-like types `t` is made of (not its type arguments) whose classes the
/// use-site session cannot find; nothing when one of them is an error type.
fn consider_type(ctx: &CheckerContext<'_>, t: TypeId, missing: &mut Vec<TypeId>) {
    let mut has_error = false;
    let mut classes = Vec::new();
    for_each_class_like_type(t, &mut |c| match c.kind() {
        TypeKind::Error { delegated, .. } => match delegated {
            Some(d) => consider_type(ctx, *d, missing),
            None => has_error = true,
        },
        TypeKind::Class { class, .. } => {
            if ctx.r.class_like(ctx.session, *class).is_none() {
                // `lookupTag.constructClassType()`
                let constructed = TypeId::class(*class, Args::new(), false);
                if !classes.contains(&constructed) {
                    classes.push(constructed);
                }
            }
        }
        _ => {}
    });
    if !has_error {
        for c in classes {
            if !missing.contains(&c) {
                missing.push(c);
            }
        }
    }
}

/// `forEachClassLikeType`: type parameters and captured types are ignored.
fn for_each_class_like_type(t: TypeId, action: &mut dyn FnMut(TypeId)) {
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            for_each_class_like_type(*lower, action);
            for_each_class_like_type(*upper, action);
        }
        TypeKind::DefinitelyNotNull { original } => for_each_class_like_type(*original, action),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| for_each_class_like_type(*x, action)),
        TypeKind::Class { .. } | TypeKind::Error { .. } => action(t),
        _ => {}
    }
}

/// `ConeKotlinType.forEachType`: the type and every type nested in it.
fn for_each_type(t: TypeId, action: &mut dyn FnMut(TypeId)) {
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            for_each_type(*lower, action);
            for_each_type(*upper, action);
        }
        TypeKind::DefinitelyNotNull { original } => for_each_type(*original, action),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| for_each_type(*x, action)),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).for_each(|x| for_each_type(x, action)),
        _ => {}
    }
    action(t);
}

/// `isArrayTypeOrNullableArrayType`: `Array` or a primitive array.
fn is_array_type_or_nullable_array_type(t: TypeId) -> bool {
    let ids = ktrs_sema::standard::standard_class_ids();
    matches!(t.kind(), TypeKind::Class { class, .. } if *class == ids.array || ids.primitive_array_type_by_element_type.values().any(|a| a == class))
}

/// `FirImplicitReturnTypeAnnotationMissingDependencyChecker` (with the lambda parameter part of
/// `FirMissingDependencyClassForParameterChecker`): a type annotation of an inferred type whose
/// class the use-site session cannot see. The implicit type ref has the source of the
/// expression it was inferred from (the single expression of a body, an initializer), or of the
/// lambda parameter.
pub fn implicit_return_type_annotation_missing_dependency_checker(ctx: &CheckerContext<'_>, d: &crate::checkers::context::DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::{DeclKind, TypeRefKind};
    let Some(callable) = d.callable() else { return };
    let (source, ty) = match &d.decl.kind {
        DeclKind::ValueParameter(vp) => {
            // An implicitly typed parameter of a lambda.
            let in_lambda = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::AnonymousFunction(_)));
            // `returnTypeRef.source?.kind is KtRealSourceElementKind`: a written type.
            if !in_lambda || d.arena.type_ref(vp.type_ref).source.is_real() {
                return;
            }
            (d.decl.source, callable.data().return_type.get().copied())
        }
        DeclKind::Function(f) if !f.is_local && f.has_expression_body && matches!(d.arena.type_ref(f.return_type).kind, TypeRefKind::Implicit) => {
            (f.body.and_then(|code| single_result_source(ctx, d.arena, code)).unwrap_or(d.decl.source), callable.data().return_type.get().copied())
        }
        DeclKind::Property(p) if !p.is_local && matches!(d.arena.type_ref(p.return_type).kind, TypeRefKind::Implicit) => {
            let Some(initializer) = p.initializer.and_then(|code| crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, code)) else { return };
            (initializer.expr.source, callable.data().return_type.get().copied())
        }
        _ => return,
    };
    let Some(ty) = ty else { return };
    for &annotation in &ty.attrs().annotations {
        if ctx.r.class_like(ctx.session, annotation).is_none() {
            let annotation_type = TypeId::class(annotation, Args::new(), false);
            reporter.report_deprecation(source, "MISSING_DEPENDENCY_IN_INFERRED_TYPE_ANNOTATION", vec![TypeRenderer::new(&[annotation_type]).render(annotation_type)], ctx.language());
        }
    }
}

/// The source of the result of the single `return` of an expression body.
fn single_result_source(ctx: &CheckerContext<'_>, arena: crate::checkers::context::Arena<'_>, code: ktrs_sema::hir::Code) -> Option<ktrs_sema::hir::Source> {
    let root = crate::checkers::expression::type_mismatch::code_root(ctx, arena, code)?;
    let ExprKind::Block { statements } = &root.expr.kind else { return Some(root.expr.source) };
    let [ktrs_sema::hir::Stmt::Expr(statement)] = &statements[..] else { return None };
    match &root.at(*statement).expr.kind {
        ExprKind::Return { result, .. } => Some(root.at(*result).expr.source),
        _ => Some(root.at(*statement).expr.source),
    }
}

/// `reportMissingTypes` for the origins `LambdaParameter(name)` and `LambdaReceiver`: an error
/// since ForbidLambdaParameterWithMissingDependencyType (2.1), else a warning for a type
/// without arguments.
fn report_lambda_missing_types(ctx: &CheckerContext<'_>, source: ktrs_sema::hir::Source, missing: Vec<TypeId>, parameter_name: Option<&str>, reporter: &mut Reporter<'_>) {
    let forbidden = supports(ctx.language(), ForbidLambdaParameterWithMissingDependencyType);
    for t in missing {
        let rendered = TypeRenderer::new(&[t]).render(t);
        if !forbidden && t.type_arguments().is_empty() {
            match parameter_name {
                Some(name) => reporter.report(source, "MISSING_DEPENDENCY_CLASS_IN_LAMBDA_PARAMETER", vec![rendered, name.to_owned()]),
                None => reporter.report(source, "MISSING_DEPENDENCY_CLASS_IN_LAMBDA_RECEIVER", vec![rendered]),
            }
        } else {
            reporter.report(source, "MISSING_DEPENDENCY_CLASS", vec![rendered]);
        }
    }
}

/// `FirMissingDependencyClassForParameterChecker.checkLambdaParameter`: an implicitly typed
/// parameter of a lambda whose type names a class the use-site session cannot see.
pub fn missing_dependency_class_for_lambda_parameter_checker(ctx: &CheckerContext<'_>, d: &crate::checkers::context::DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let ktrs_sema::hir::DeclKind::ValueParameter(vp) = &d.decl.kind else { return };
    if !ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, ktrs_sema::hir::DeclKind::AnonymousFunction(_))) {
        return;
    }
    // `returnTypeRef.source?.kind is KtRealSourceElementKind`: a written type.
    if d.arena.type_ref(vp.type_ref).source.is_real() {
        return;
    }
    let Some(t) = d.callable().and_then(|c| c.data().return_type.get().copied()) else { return };
    let mut missing = Vec::new();
    consider_type(ctx, t, &mut missing);
    let name = d.decl.name.as_str();
    let name = if name.starts_with('<') { "_" } else { name };
    report_lambda_missing_types(ctx, d.decl.source, missing, Some(name), reporter);
}

/// `FirMissingDependencyClassForLambdaReceiverChecker`.
pub fn missing_dependency_class_for_lambda_receiver_checker(ctx: &CheckerContext<'_>, d: &crate::checkers::context::DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let ktrs_sema::hir::DeclKind::AnonymousFunction(f) = &d.decl.kind else { return };
    if !f.is_lambda {
        return;
    }
    // `receiverType`: of the symbol, or the receiver of the lambda's extension function type.
    let from_function_type = f.resolved.as_ref().map(|r| r.function_type).filter(|t| t.attrs().flags & ktrs_sema::types::attr_flags::EXTENSION_FUNCTION_TYPE != 0).and_then(|t| t.type_arguments().first().and_then(|a| a.type_or_none()));
    let Some(receiver) = d.callable().and_then(|c| c.data().signature.get()).and_then(|s| s.receiver).or(from_function_type) else { return };
    let mut missing = Vec::new();
    consider_type(ctx, receiver, &mut missing);
    report_lambda_missing_types(ctx, d.decl.source, missing, None, reporter);
}
