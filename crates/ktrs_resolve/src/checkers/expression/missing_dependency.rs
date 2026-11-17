//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {expression/FirMissingDependencyClassChecker (with `FirMissingDependencyClassProxy`),
//! type/FirMissingDependencyClassInTypeAliasTypeChecker}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! A class a used declaration's signature or an expression type names, which the use-site
//! session cannot see (a dependency of a dependency that is not on the classpath): `MISSING_
//! DEPENDENCY_CLASS`. Not ported: the lambda parameter and receiver origins of the proxy
//! (`FirMissingDependencyClassForLambdaParametersChecker` reports them).

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::types::{Args, TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::features::{supports, ForbidTypeAliasWithMissingDependencyType, ForbidUsingExpressionTypesWithInaccessibleContent};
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
