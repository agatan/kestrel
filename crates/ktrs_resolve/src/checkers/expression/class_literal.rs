//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirClassLiteralChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//! Generic array class literals are allowed (`FirGenericArrayClassLiteralSupport.Enabled`, the
//! JVM). Not ported: `checkUpperBoundViolationsInTypeAlias`
//! (UPPER_BOUND_VIOLATED_IN_LHS_OF_CLASS_LITERAL_WARNING).

use ktrs_sema::hir::{ExprKind, Reference, ResolvedQualifier, ResolvedSymbol, Source, SrcKind};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_syntax::{NodeId, SyntaxKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, ForbidClassLiteralWithPotentiallyNullableReifiedLhs, ForbidUselessTypeArgumentsIn25};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::positioning::Strategy;
use crate::checkers::renderers::TypeRenderer;

/// `FirClassLiteralChecker`.
pub fn class_literal_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::GetClass { argument } = &e.expr.kind else { return };
    let source = e.expr.source;
    if source.kind != SrcKind::Real || source.node.is_none() {
        return;
    }
    let argument = e.at(*argument);
    let qualifier = match &argument.expr.kind {
        ExprKind::ResolvedQualifier(q) => Some(&**q),
        _ => None,
    };
    if let Some(q) = qualifier {
        let opt_in = ktrs_sema::class_id!("kotlin/OptIn");
        let requires_opt_in = ktrs_sema::class_id!("kotlin/RequiresOptIn");
        if q.class_id == Some(requires_opt_in) || q.class_id == Some(opt_in) {
            reporter.report(argument.expr.source, "OPT_IN_CAN_ONLY_BE_USED_AS_ANNOTATION", vec![]);
        }
    }
    // Raw HIR drops the `?` of `A?::class`: a QUEST next to the `::`.
    let node = NodeId(source.node.0);
    let marked_nullable = ctx.tree.first_child_of_kind(node, SyntaxKind::QUEST).is_some();
    let Some(ty) = argument.ty() else { return };
    let expanded = fully_expanded(ctx, ty);
    let type_parameter = type_parameter_symbol(&argument);
    let can_be_lhs_as_type = qualifier.is_some() || matches!(argument.expr.kind, ExprKind::ResolvedReifiedParameterReference { .. }) || type_parameter.is_some();
    let is_nullable = marked_nullable
        || qualifier.is_some_and(|q| q.is_nullable_lhs_for_callable_reference)
        || expanded.is_marked_nullable()
        || is_nullable_type_parameter(ctx, expanded, !can_be_lhs_as_type);
    if is_nullable {
        if can_be_lhs_as_type {
            reporter.report(source, "NULLABLE_TYPE_IN_CLASS_LITERAL_LHS", vec![]);
        } else {
            reporter.report(argument.expr.source, "EXPRESSION_OF_NULLABLE_TYPE_IN_CLASS_LITERAL_LHS", vec![TypeRenderer::new(&[ty]).render(ty)]);
        }
        return;
    }
    if !can_be_lhs_as_type
        && !supports(ctx.language(), ForbidClassLiteralWithPotentiallyNullableReifiedLhs)
        && matches!(expanded.kind(), TypeKind::TypeParameter { param, .. } if param.data().is_reified)
        && !expanded.is_marked_nullable()
        && ctx.with_types(|c| c.can_be_null(expanded, false))
    {
        reporter.report(argument.expr.source, "EXPRESSION_OF_NULLABLE_TYPE_IN_CLASS_LITERAL_LHS_WARNING", vec![TypeRenderer::new(&[ty]).render(ty)]);
    }
    if let Some(p) = type_parameter {
        if !p.data().is_reified {
            // `fun <T : Any> foo(): Any = T::class`
            reporter.report(source, "TYPE_PARAMETER_AS_REIFIED", vec![p.data().name.as_str().into()]);
        }
    }
    report_type_arguments(ctx, &argument, qualifier, expanded, source, reporter);
}

/// `safeAsTypeParameterSymbol`: `calleeReference.toResolvedTypeParameterSymbol()` (an error
/// reference included).
fn type_parameter_symbol(e: &ExprNode<'_>) -> Option<TypeParamId> {
    match &e.expr.kind {
        ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::TypeParameter(p), .. }, .. } => Some(*p),
        ExprKind::QualifiedAccess { callee: Reference::ResolvedError(r), .. } => match r.symbol {
            ResolvedSymbol::TypeParameter(p) => Some(p),
            _ => None,
        },
        _ => None,
    }
}

/// `isNullableTypeParameter(isExpression)`.
fn is_nullable_type_parameter(ctx: &CheckerContext<'_>, t: TypeId, is_expression: bool) -> bool {
    let TypeKind::TypeParameter { param, .. } = t.kind() else { return false };
    // `fun <T> f2(t: T): Any = t::class`
    ctx.with_types(|c| c.can_be_null(t, false)) && (!param.data().is_reified || is_expression && supports(ctx.language(), ForbidClassLiteralWithPotentiallyNullableReifiedLhs))
}

/// `reportTypeArguments`: type arguments are only allowed in `Array` (not in type aliases to it).
fn report_type_arguments(ctx: &CheckerContext<'_>, argument: &ExprNode<'_>, qualifier: Option<&ResolvedQualifier>, expanded: TypeId, get_class: Source, reporter: &mut Reporter<'_>) {
    let forbidden = supports(ctx.language(), ForbidUselessTypeArgumentsIn25);
    if matches!(argument.expr.kind, ExprKind::ResolvedReifiedParameterReference { .. }) {
        let node = NodeId(get_class.node.0);
        let Some(list) = ctx.tree.descendants(node).find(|n| ctx.tree.kind(*n) == SyntaxKind::TYPE_ARGUMENT_LIST) else { return };
        let factory = if forbidden { "TYPE_ARGUMENTS_NOT_ALLOWED" } else { "TYPE_ARGUMENTS_NOT_ALLOWED_WARNING" };
        reporter.report(Source::real(ktrs_sema::hir::Src(list.0)), factory, vec!["for type parameters".into()]);
        return;
    }
    let Some(q) = qualifier else { return };
    let Some(symbol) = q.symbol else { return };
    // `typeArguments`: those written on the qualifier and on its explicit parents.
    if all_type_argument_count(argument, q) == 0 {
        return;
    }
    let is_type_alias = symbol.data().like == ClassLikeKind::TypeAlias;
    let allowed_generic_array = is_allowed_generic_array(expanded);
    let is_type_alias_to_allowed_array = is_type_alias && allowed_generic_array;
    // `isTypeAliasToNonGeneric`
    let to_non_generic = is_type_alias && ctx.r.alias_expansion(symbol).is_some_and(|t| fully_expanded(ctx, t).type_arguments().is_empty());
    let deprecation = to_non_generic || is_type_alias_to_allowed_array;
    if !report_wrong_number_of_type_arguments(ctx, argument, Some(q), deprecation && !forbidden, reporter) && (!allowed_generic_array || is_type_alias_to_allowed_array) {
        let factory = if deprecation && !forbidden { "CLASS_LITERAL_LHS_NOT_A_CLASS_WARNING" } else { "CLASS_LITERAL_LHS_NOT_A_CLASS" };
        reporter.report(get_class, factory, vec![]);
    }
}

/// `reportWrongNumberOfTypeArguments` (over the inner classes' qualifiers).
fn report_wrong_number_of_type_arguments(ctx: &CheckerContext<'_>, node: &ExprNode<'_>, qualifier: Option<&ResolvedQualifier>, warning: bool, reporter: &mut Reporter<'_>) -> bool {
    let Some(q) = qualifier else { return false };
    let Some(symbol) = q.symbol else { return false };
    let parent = q.explicit_parent.map(|p| node.at(p));
    let parent_qualifier = parent.as_ref().and_then(|p| match &p.expr.kind {
        ExprKind::ResolvedQualifier(pq) => Some(&**pq),
        _ => None,
    });
    let own_arguments = q.type_argument_refs.len();
    let own_parameters = own_type_parameter_count(ctx, symbol);
    if own_parameters != own_arguments {
        let factory = if warning { "WRONG_NUMBER_OF_TYPE_ARGUMENTS_IN_GET_CLASS_WARNING" } else { "WRONG_NUMBER_OF_TYPE_ARGUMENTS" };
        reporter.report_positioned(
            node.expr.source,
            factory,
            vec![own_parameters.to_string(), crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Class(symbol))],
            Strategy::TypeArgumentListOrWithoutReceiver,
        );
        return true;
    }
    if !ctx.r.is_inner(symbol) {
        return false;
    }
    match parent {
        Some(p) => report_wrong_number_of_type_arguments(ctx, &p, parent_qualifier, warning, reporter),
        None => false,
    }
}

/// `FirResolvedQualifier.typeArguments.size`: the written type arguments of the qualifier and its
/// explicit parents (each qualifier keeps only its own written arguments here).
fn all_type_argument_count(node: &ExprNode<'_>, q: &ResolvedQualifier) -> usize {
    let parent = q.explicit_parent.map(|p| node.at(p));
    let from_parent = match parent.as_ref().map(|p| &p.expr.kind) {
        Some(ExprKind::ResolvedQualifier(pq)) => all_type_argument_count(parent.as_ref().expect("parent"), pq),
        _ => 0,
    };
    q.type_argument_refs.len() + from_parent
}

/// `ownTypeParameterSymbols.size`.
fn own_type_parameter_count(ctx: &CheckerContext<'_>, symbol: ClassSymbol) -> usize {
    match symbol.data().like {
        ClassLikeKind::TypeAlias => symbol.data().type_parameters.len(),
        _ => ctx.r.own_type_parameter_count(symbol),
    }
}

/// `isAllowedGenericArrayTypeInClassLiteral`.
fn is_allowed_generic_array(t: TypeId) -> bool {
    let TypeKind::Class { class, args, .. } = t.kind() else { return false };
    *class == ktrs_sema::class_id!("kotlin/Array")
        && args.iter().all(|a| match *a {
            Projection::Star => false,
            Projection::Invariant(t) | Projection::Conflicting(t) | Projection::In(t) | Projection::Out(t) => is_allowed_type_argument(t),
        })
}

/// `isAllowedTypeArgumentInClassLiteral`. `ConeErrorType` is a `ConeClassLikeType` without type
/// arguments, so an erroneous argument (`Array<Array>::class`, reported as
/// WRONG_NUMBER_OF_TYPE_ARGUMENTS) is allowed and causes no second error.
fn is_allowed_type_argument(t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Class { args, .. } if args.is_empty() => true,
        TypeKind::Error { .. } => true,
        TypeKind::TypeParameter { param, .. } => param.data().is_reified,
        _ => is_allowed_generic_array(t),
    }
}
