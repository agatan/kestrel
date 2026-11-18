//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirTypeInLhsOfCallableReferenceChecker.kt and of `resolveTypeOnDoubleColonLhs`
//! (compiler/fir/resolve/.../providers/impl/FirTypeResolverImpl.kt) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. The type of the LHS and its diagnostic depend on
//! the qualifier only, so they are computed here instead of being stored by resolution. Not
//! ported: the resolution of `ProperSupportOfInnerClassesInCallableReferenceLHS` (2.5, implicit
//! arguments of outer classes from the scopes): with the feature on, nothing is reported.

use ktrs_sema::hir::{ClassKind, ExprKind, Reference, ResolvedQualifier, ResolvedSymbol, Source, TypeProjectionRef};
use ktrs_sema::symbols::{CallableKind, ClassLikeKind, ClassSymbol, TypeParamOwner};
use ktrs_sema::types::{Args, Projection, TypeArgumentSource, TypeId, TypeParamId};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, ProhibitCallableReferencesToStaticsWithTypeArgumentsOrNullMarkInLhs, ProperSupportOfInnerClassesInCallableReferenceLHS};
use crate::checkers::helpers::{fully_expanded, unwrap_smartcast};
use crate::checkers::positioning::Strategy;
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::types::{projection_relation, upper_bound};

/// `ConeWrongNumberOfTypeArgumentsError`.
struct WrongNumberOfTypeArguments {
    desired_count: usize,
    symbol: ClassSymbol,
    source: Source,
    is_deprecation_error_for_callable_reference_lhs: bool,
}

/// A qualifier of the LHS with its node (the explicit parents are reached through it).
#[derive(Clone, Copy)]
struct Qualifier<'a> {
    node: ExprNode<'a>,
    q: &'a ResolvedQualifier,
}

impl<'a> Qualifier<'a> {
    fn of(node: ExprNode<'a>) -> Option<Qualifier<'a>> {
        match &node.expr.kind {
            ExprKind::ResolvedQualifier(q) => Some(Qualifier { node, q }),
            _ => None,
        }
    }

    fn parent(&self) -> Option<Qualifier<'a>> {
        Qualifier::of(self.node.at(self.q.explicit_parent?))
    }

    /// `typeArguments`: the own arguments, then those of the explicit parents.
    fn type_arguments(&self) -> Vec<&'a TypeProjectionRef> {
        let mut all: Vec<&TypeProjectionRef> = self.q.type_argument_refs.iter().collect();
        if let Some(parent) = self.parent() {
            all.extend(parent.type_arguments());
        }
        all
    }
}

/// `ownTypeParameterSymbols.size`.
fn own_type_parameter_count(ctx: &CheckerContext<'_>, symbol: ClassSymbol) -> usize {
    match symbol.data().like {
        ClassLikeKind::TypeAlias => symbol.data().type_parameters.len(),
        _ => ctx.r.own_type_parameter_count(symbol),
    }
}

/// `typeParameterSymbols`: the own type parameters, then the `FirOuterClassTypeParameterRef`s.
/// The symbols of local classes only have the own ones here; the others are read from the
/// declaration (`appendOuterTypeParameters`).
fn type_parameters(ctx: &CheckerContext<'_>, symbol: ClassSymbol) -> Vec<TypeParamId> {
    let mut parameters = symbol.data().type_parameters.to_vec();
    let Some((file, body, decl)) = crate::body::locals::local_class_decl(symbol) else { return parameters };
    if file != ctx.file_id() {
        return parameters;
    }
    let Some((arena, _)) = ctx.bodies.resolved(body) else { return parameters };
    let (ktrs_sema::hir::DeclKind::Class(class) | ktrs_sema::hir::DeclKind::AnonymousObject(class)) = &arena.decls[decl.idx()].kind else { return parameters };
    for outer in &class.outer_type_parameters {
        let outer_symbol = match *outer {
            ktrs_sema::hir::DeclRef::Local(d) => ctx.bodies.local_symbol(body, d),
            ktrs_sema::hir::DeclRef::File(d) => ctx.file_symbol(d),
        };
        match outer_symbol {
            Some(Sym::TypeParameter(p)) => parameters.push(p),
            other => panic!("outer type parameter {outer:?} of {:?} is {other:?}", symbol.class_id()),
        }
    }
    parameters
}

/// `containingDeclarationSymbol is FirClassLikeSymbol`.
fn is_class_type_parameter(p: TypeParamId) -> bool {
    matches!(p.data().owner.get(), Some(TypeParamOwner::Class(_) | TypeParamOwner::TypeAlias(_)))
}

/// `matchQualifierPartsAndClassesForLhs`: the diagnostic of the leftmost qualifier part whose
/// own arguments do not match the own parameters of its class.
fn match_qualifier_parts_and_classes(ctx: &CheckerContext<'_>, qualifier: Qualifier<'_>, class: ClassSymbol) -> Option<WrongNumberOfTypeArguments> {
    let mut diagnostic = None;
    let (mut current_qualifier, mut current_class) = (qualifier, class);
    loop {
        let own = own_type_parameter_count(ctx, current_class);
        if current_qualifier.q.type_argument_refs.len() != own {
            diagnostic = Some(WrongNumberOfTypeArguments { desired_count: own, symbol: current_class, source: current_qualifier.node.expr.source, is_deprecation_error_for_callable_reference_lhs: true });
        }
        match current_qualifier.parent() {
            Some(parent) if current_class.data().like != ClassLikeKind::TypeAlias && ctx.r.is_inner(current_class) => match parent.q.symbol {
                Some(next) => (current_qualifier, current_class) = (parent, next),
                None => break,
            },
            _ => break,
        }
    }
    diagnostic
}

/// `toConeTypeProjectionInLhs` with the source of the written argument.
fn projection_in_lhs(node: &ExprNode<'_>, argument: &TypeProjectionRef) -> Option<Projection> {
    let ty = |r: &ktrs_sema::hir::TypeRefId| node.arena.type_ref(*r).ty;
    let projection = match argument {
        TypeProjectionRef::Invariant(r, _) => Projection::Invariant(ty(r)?),
        TypeProjectionRef::In(r, _) => Projection::In(ty(r)?),
        TypeProjectionRef::Out(r, _) => Projection::Out(ty(r)?),
        TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => return Some(Projection::Star),
    };
    Some(upper_bound::with_source(projection, argument_source(argument)))
}

fn argument_source(argument: &TypeProjectionRef) -> TypeArgumentSource {
    match argument {
        TypeProjectionRef::Invariant(r, s) | TypeProjectionRef::In(r, s) | TypeProjectionRef::Out(r, s) => TypeArgumentSource { type_ref: Some(*r), source: *s },
        TypeProjectionRef::Star(s) | TypeProjectionRef::Placeholder(s) => TypeArgumentSource { type_ref: None, source: *s },
    }
}

/// `FirTypeInLhsOfCallableReferenceChecker`.
pub fn type_in_lhs_of_callable_reference_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::CallableReference { callee, explicit_receiver: Some(receiver), has_question_mark_at_lhs, resolved, .. } = &e.expr.kind else { return };
    let Some(lhs) = Qualifier::of(unwrap_smartcast(e.at(*receiver))) else { return };
    let Some(symbol) = lhs.q.symbol else { return };
    let type_arguments = lhs.type_arguments();
    for argument in &type_arguments {
        if let TypeProjectionRef::Placeholder(source) = argument {
            reporter.report(*source, "PLACEHOLDER_PROJECTION_IN_QUALIFIER", vec![]);
        }
    }
    if supports(ctx.language(), ProperSupportOfInnerClassesInCallableReferenceLHS) {
        return;
    }
    // `resolveLhsAsType`: an object without `?` is an expression, the reference is bound.
    let expanded_class = match symbol.data().like {
        ClassLikeKind::TypeAlias => ctx.r.alias_expansion(symbol).and_then(|t| fully_expanded(ctx, t).class_id()).and_then(|id| ctx.r.class_like(ctx.session, id)),
        _ => Some(symbol),
    };
    if !*has_question_mark_at_lhs && expanded_class.is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Object)) {
        return;
    }
    // `resolveTypeOnDoubleColonLhs` without ProperSupportOfInnerClassesInCallableReferenceLHS.
    let type_parameters = type_parameters(ctx, symbol);
    let class_type_parameters: Vec<TypeParamId> = type_parameters.iter().copied().filter(|p| is_class_type_parameter(*p)).collect();
    let mut diagnostic = (type_arguments.len() != class_type_parameters.len()).then(|| WrongNumberOfTypeArguments {
        desired_count: class_type_parameters.len(),
        symbol,
        source: lhs.node.expr.source,
        is_deprecation_error_for_callable_reference_lhs: false,
    });
    let is_local = symbol.class_id().is_local();
    let Some(projections) = type_arguments.iter().map(|a| projection_in_lhs(&lhs.node, a)).collect::<Option<Vec<Projection>>>() else { return };
    let lhs_arguments: Args = type_parameters
        .iter()
        .enumerate()
        .map(|(index, p)| match projections.get(index) {
            Some(projection) => *projection,
            None if is_local && !is_class_type_parameter(*p) => Projection::Invariant(TypeId::type_parameter(*p, false)),
            None => Projection::Star,
        })
        .collect();
    // The types of local classes have no arguments for the parameters of outer declarations.
    let lhs_arguments: Args = lhs_arguments.into_iter().take(symbol.data().type_parameters.len()).collect();
    let lhs_type = TypeId::class(symbol.class_id(), lhs_arguments, *has_question_mark_at_lhs);
    if diagnostic.is_none() {
        diagnostic = match_qualifier_parts_and_classes(ctx, lhs, symbol);
    }

    // `checkNonFatalDiagnostics` (`addNonFatalDiagnostics` of the completion).
    let mut reported_warning = false;
    match &diagnostic {
        Some(d) => {
            let args = vec![d.desired_count.to_string(), crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Class(d.symbol))];
            // A count for all the parts of the qualifier together is reported on the whole of it.
            let positioning = if d.is_deprecation_error_for_callable_reference_lhs { Strategy::TypeArgumentListOrWithoutReceiver } else { Strategy::Default };
            if !d.is_deprecation_error_for_callable_reference_lhs {
                reporter.report_positioned(d.source, "WRONG_NUMBER_OF_TYPE_ARGUMENTS", args, positioning);
                return;
            }
            if is_local {
                reporter.report_positioned(d.source, "WRONG_NUMBER_OF_TYPE_ARGUMENTS_IN_LOCAL_CLASS_IN_LHS_WARNING", args, positioning);
            } else {
                let mut args = args;
                args.push(TypeRenderer::new(&[lhs_type]).render(lhs_type));
                reporter.report_positioned(d.source, "WRONG_NUMBER_OF_TYPE_ARGUMENTS_WARNING", args, positioning);
            }
            reported_warning = true;
        }
        None => report_invalid_static_receiver(ctx, e, callee, resolved.as_deref(), &lhs, *has_question_mark_at_lhs, !type_arguments.is_empty(), reporter),
    }

    let (bound_parameters, bound_arguments): (Vec<TypeParamId>, Vec<Projection>) = match symbol.data().like {
        ClassLikeKind::TypeAlias => {
            // `constructType(typeArguments).fullyExpandedType()`
            let qualifier_type = TypeId::class(symbol.class_id(), projections.iter().copied().collect::<Args>(), false);
            let expanded = fully_expanded(ctx, qualifier_type);
            let Some(class) = expanded_class.filter(|c| c.data().like != ClassLikeKind::TypeAlias) else { return };
            (class.data().type_parameters.to_vec(), expanded.type_arguments().to_vec())
        }
        _ => (class_type_parameters, projections.clone()),
    };
    let substitute = upper_bound::fe10_like_substitutor(&bound_parameters, &bound_arguments);
    // Expansions may put the written argument arbitrarily deep: the qualifier is the fallback.
    upper_bound::check_arguments(ctx, lhs.node.arena, &bound_parameters, &bound_arguments, &substitute, Some(lhs.node.expr.source), upper_bound::Options::default(), reporter);

    if !reported_warning {
        let sources: Vec<Source> = type_arguments.iter().map(|a| argument_source(a).source).collect();
        projection_relation::do_check(ctx, &sources, lhs_type, Some("CONFLICTING_PROJECTION_IN_CALLABLE_REFERENCE_WARNING"), reporter);
    }
}

/// `ConeInvalidStaticReceiverInCallableReference` (`shouldReportInvalidStaticReceiver`,
/// `shouldErrorBeReportedOnInvalidReceiverForStatic`): `A?::member` where the member does not
/// take an `A`. Without CompanionBlocksAndExtensions only the nullable mark is invalid.
#[allow(clippy::too_many_arguments)]
fn report_invalid_static_receiver(
    ctx: &CheckerContext<'_>,
    e: &ExprNode<'_>,
    callee: &Reference,
    resolved: Option<&ktrs_sema::hir::ResolvedAccess>,
    lhs: &Qualifier<'_>,
    has_nullable_mark: bool,
    has_explicit_type_arguments: bool,
    reporter: &mut Reporter<'_>,
) {
    if !has_nullable_mark {
        return;
    }
    // `ifLhsResolvedToType`: an unresolved reference is a reference to a class member.
    let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(callable), .. } = callee else { return };
    let class_of = |id| ctx.r.class_like(ctx.session, id);
    let is_constructor = callable.kind() == CallableKind::Constructor;
    let is_static = crate::calls::symbol_utils::is_static(*callable)
        || is_constructor && !crate::calls::symbol_utils::is_inner_constructor(*callable, class_of)
        || matches!(callable.data().origin, ktrs_sema::symbols::Origin::Synthetic { kind: ktrs_sema::symbols::SyntheticKind::SamConstructor, .. });
    // `explicitReceiver is FirExpressionStub`: the member is taken from the type.
    let receivers = resolved.map(|r| [r.dispatch_receiver, r.extension_receiver]).unwrap_or_default();
    if receivers.iter().flatten().any(|r| matches!(e.at(*r).expr.kind, ExprKind::Stub)) {
        return;
    }
    let for_object = !is_static;
    let due_to_nullable_mark = !has_explicit_type_arguments;
    let is_error = supports(ctx.language(), ProhibitCallableReferencesToStaticsWithTypeArgumentsOrNullMarkInLhs) || for_object && !due_to_nullable_mark;
    let factory = if is_error { "INVALID_QUALIFIER_IN_LHS_OF_CALLABLE_REFERENCE_TO_STATIC_ERROR" } else { "INVALID_QUALIFIER_IN_LHS_OF_CALLABLE_REFERENCE_TO_STATIC_WARNING" };
    let description = if for_object { "bound callable reference" } else { "callable reference to static" };
    reporter.report(lhs.node.expr.source, factory, vec![description.into()]);
}
