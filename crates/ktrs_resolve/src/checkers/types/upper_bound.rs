//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {type/FirUpperBoundViolatedTypeChecker,expression/FirUpperBoundViolatedQualifiedAccessExpressionChecker,
//! FirUpperBoundViolatedHelpers}.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust (FE10LikeConeSubstitutor.kt is ported as
//! `Fe10LikeSubstitutor`). Not ported: platform upper bounds and the relaxed
//! re-check without `ReportUpperBoundViolatedInCallArgumentInteractions` (enabled since 2.4).

use smallvec::SmallVec;

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol, Source, TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::symbols::ClassLikeKind;
use ktrs_sema::typesystem::substitution::{substitutor_by_map, update_nullability_if_needed, AbstractConeSubstitutor, ConeSubstitutor};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::{Projection, TypeArgumentSource, TypeId, TypeKind, TypeParamId};

use crate::body::cone::ConeDiagnostic;
use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::features::{supports, DontIgnoreUpperBoundViolatedOnImplicitArguments};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::TypeRenderer;

/// `FirUpperBoundViolatedTypeChecker`.
pub fn upper_bound_violated_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    // Type arguments and function type parts are traversed from their outermost type ref: bound
    // violations within type aliases depend on the use site.
    if t.nested || t.expression_type_argument || !t.type_ref.source.is_real() {
        return;
    }
    let without_arguments = matches!(&t.type_ref.kind, TypeRefKind::User { qualifier, .. } if qualifier.last().is_some_and(|p| p.type_arguments.is_empty()));
    let in_type_operator = ctx.containing_exprs.last().is_some_and(|e| matches!(t.arena.expr(*e).kind, ExprKind::TypeOperator { type_ref, .. } if type_ref == t.id));
    if in_type_operator && without_arguments {
        return;
    }
    let mut decls = ctx.containing_declarations.iter().rev();
    let in_parameter_bounds_of_non_class = decls.next().is_some_and(|c| matches!(c.decl.kind, DeclKind::TypeParameter(_)))
        && !decls.next().is_some_and(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)));
    let ignore_type_parameters = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::TypeAlias { .. }));
    let Some(ty) = t.ty else { return };
    let ty = ty.lower_bound_if_flexible();
    if !matches!(ty.kind(), TypeKind::Class { .. }) {
        return;
    }
    let options = Options { ignore_type_parameters, in_operator_or_bounds: in_type_operator || in_parameter_bounds_of_non_class, ..Options::default() };
    check_type(ctx, t.arena, Some(t.id), ty, Some(t.type_ref.source), options, reporter);
}

/// `FirUpperBoundViolatedQualifiedAccessExpressionChecker`: the type arguments of a call or
/// property access (written, or inferred by the completion) against the bounds of the callee's
/// type parameters.
pub fn upper_bound_violated_qualified_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::QualifiedAccess { callee, type_arguments, resolved, .. } | ExprKind::Call { callee, type_arguments, resolved, .. }) = &e.expr.kind else { return };
    let (symbol, callee_source) = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), source, .. } => (*c, *source),
        Reference::ResolvedError(err) => {
            let wrong_receiver = e.arena.body_id().and_then(|b| ctx.bodies.cone(b, err.diagnostic)).is_some_and(|d| matches!(d, ConeDiagnostic::Call(c) if c.factory == "UNRESOLVED_REFERENCE_WRONG_RECEIVER"));
            match err.symbol.callable() {
                Some(c) if !wrong_receiver => (c, err.source),
                _ => return,
            }
        }
        _ => return,
    };
    // A constructor's type parameters are those of its class.
    let params: &[TypeParamId] = crate::calls::symbol_utils::type_parameters(symbol, |c| ctx.r.class_like(ctx.session, c));
    // Projections are reported elsewhere; the counts must match.
    let mut args: SmallVec<[Projection; 4]> = SmallVec::new();
    if type_arguments.is_empty() {
        // `computeTypeArguments` writes the inferred arguments with the callee's source of kind
        // `ImplicitTypeArgument`.
        let implicit = TypeArgumentSource { type_ref: None, source: callee_source, implicit: true };
        for p in resolved.as_ref().map_or(&[][..], |r| &r.type_arguments[..]) {
            let Some(t) = p.type_or_none() else { return };
            args.push(with_source(Projection::Invariant(t), implicit));
        }
    }
    for (index, a) in type_arguments.iter().enumerate() {
        match a {
            // `computeTypeArguments` (FirCallCompletionResultsWriterTransformer) replaces the type of
            // a written argument by the one of the final substitutor (an argument of a Java type
            // parameter may have been made flexible), unless the written type is an error.
            TypeProjectionRef::Invariant(r, source) => {
                let Some(written) = e.arena.type_ref(*r).ty else { return };
                let inferred = resolved.as_ref().and_then(|r| r.type_arguments.get(index)).and_then(|p| p.type_or_none());
                let t = match inferred {
                    Some(t) if !ctx.with_types(|c| c.fully_expanded_type(written)).is_error() => t,
                    _ => written,
                };
                args.push(with_source(Projection::Invariant(t), TypeArgumentSource { type_ref: Some(*r), source: *source, implicit: false }));
            }
            // `_`: the inferred argument the completion wrote, an implicit one (no source).
            TypeProjectionRef::Placeholder(_) => {
                let Some(t) = resolved.as_ref().and_then(|r| r.type_arguments.get(index)).and_then(|p| p.type_or_none()) else { return };
                args.push(Projection::Invariant(t));
            }
            _ => return,
        }
    }
    if args.len() != params.len() {
        return;
    }
    let substitutor = substitutor_by_map(params.iter().zip(&args).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect(), false);
    let fallback = Some(e.expr.source);
    if let Some(alias) = crate::calls::typealias_constructors::type_alias_of_constructor(symbol) {
        // `typeAliasConstructorInfo.typeAliasSymbol.defaultType()` with the arguments of the call.
        let default_type = TypeId::class(alias.class_id(), alias.data().type_parameters.iter().map(|p| Projection::Invariant(TypeId::type_parameter(*p, false))).collect::<ktrs_sema::types::Args>(), false);
        let not_expanded = ctx.with_types(|c| substitutor.substitute_or_self(c, default_type));
        check_type(ctx, e.arena, None, not_expanded, fallback, Options::default(), reporter);
    } else {
        let substitute = |c: TypeContext<'_>, t: TypeId| substitutor.substitute_or_self(c, t);
        check_arguments(ctx, e.arena, params, &args, &substitute, fallback, Options::default(), reporter);
    }
}

/// The flags of `checkUpperBoundViolated`.
#[derive(Clone, Copy, Default)]
pub struct Options {
    pub report_expansion_error: bool,
    pub ignore_type_parameters: bool,
    pub in_operator_or_bounds: bool,
    pub type_alias_expansion: bool,
}

/// `ConeTypeProjection.withSource`: an existing source is kept.
pub fn with_source(projection: Projection, source: TypeArgumentSource) -> Projection {
    let Some(t) = projection.type_or_none() else { return projection };
    if t.attrs().source.is_some() {
        return projection;
    }
    let mut attrs = t.attrs().clone();
    attrs.source = Some(source);
    tu::replace_projection_type(projection, t.with_attrs(attrs))
}

/// `extractArgumentsTypeRefAndSource(typeRef)`: the written arguments of a user type, those of
/// the last qualifier part first (the order of the type's arguments), or the parts of a function
/// type.
fn extract_arguments_type_ref_and_source(arena: Arena<'_>, id: TypeRefId) -> Option<Vec<TypeArgumentSource>> {
    let of = |r: TypeRefId| TypeArgumentSource { type_ref: Some(r), source: arena.type_ref(r).source, implicit: false };
    match &arena.type_ref(id).kind {
        TypeRefKind::User { qualifier, .. } => Some(
            qualifier
                .iter()
                .rev()
                .flat_map(|part| &part.type_arguments)
                .map(|a| match a {
                    TypeProjectionRef::Invariant(r, s) | TypeProjectionRef::In(r, s) | TypeProjectionRef::Out(r, s) => TypeArgumentSource { type_ref: Some(*r), source: *s, implicit: false },
                    TypeProjectionRef::Star(s) | TypeProjectionRef::Placeholder(s) => TypeArgumentSource { type_ref: None, source: *s, implicit: false },
                })
                .collect(),
        ),
        TypeRefKind::Function { receiver, context_parameters, parameters, return_type, .. } => {
            Some(context_parameters.iter().copied().chain(*receiver).chain(parameters.iter().map(|p| p.type_ref)).chain([*return_type]).map(of).collect())
        }
        _ => None,
    }
}

/// `checkUpperBoundViolated(typeRef, notExpandedType, ...)`: expands `not_expanded` keeping the
/// sources of the written arguments of `type_ref` and checks the arguments of the expansion.
fn check_type(ctx: &CheckerContext<'_>, arena: Arena<'_>, type_ref: Option<TypeRefId>, not_expanded: TypeId, fallback: Option<Source>, options: Options, reporter: &mut Reporter<'_>) {
    let abbreviated = not_expanded.attrs().abbreviation.unwrap_or(not_expanded);
    let ty = match type_ref {
        Some(id) => {
            let TypeKind::Class { .. } = abbreviated.kind() else { return };
            let Some(sources) = extract_arguments_type_ref_and_source(arena, id) else { return };
            // Inner types have the arguments of their outer types at the end, without source.
            let args: SmallVec<[Projection; 4]> = abbreviated.type_arguments().iter().enumerate().map(|(i, p)| sources.get(i).map_or(*p, |s| with_source(*p, *s))).collect();
            let expanded = fully_expanded(ctx, tu::with_arguments(abbreviated, &args));
            let whole = TypeArgumentSource { type_ref: None, source: arena.type_ref(id).source, implicit: false };
            let args: SmallVec<[Projection; 4]> = expanded.type_arguments().iter().map(|p| with_source(*p, whole)).collect();
            tu::with_arguments(expanded, &args)
        }
        None => fully_expanded(ctx, not_expanded),
    };
    let TypeKind::Class { class, args, .. } = ty.kind() else { return };
    if args.is_empty() {
        return;
    }
    let Some(symbol) = ctx.r.class_like(ctx.session, *class).filter(|c| c.data().like != ClassLikeKind::TypeAlias) else { return };
    let params: &[TypeParamId] = &symbol.data().type_parameters;
    if params.is_empty() {
        return;
    }
    let substitutor = Fe10LikeSubstitutor { substitution: params.iter().copied().zip(args.iter().copied()).collect() };
    let substitute = |c: TypeContext<'_>, t: TypeId| substitutor.substitute_or_self(c, t);
    let type_alias_expansion = abbreviated.class_id().is_some_and(|id| ctx.r.type_alias(ctx.session, id).is_some());
    check_arguments(ctx, arena, params, args, &substitute, fallback, Options { report_expansion_error: true, type_alias_expansion, ..options }, reporter);
}

/// `FE10LikeConeSubstitutor(typeParameters, typeArguments)` for [`check_arguments`].
pub fn fe10_like_substitutor(params: &[TypeParamId], args: &[Projection]) -> impl Fn(TypeContext<'_>, TypeId) -> TypeId {
    let substitutor = Fe10LikeSubstitutor { substitution: params.iter().copied().zip(args.iter().copied()).collect() };
    move |c, t| substitutor.substitute_or_self(c, t)
}

/// `checkUpperBoundViolated(typeParameters, typeArguments, substitutor, ...)`.
#[allow(clippy::too_many_arguments)]
pub fn check_arguments(
    ctx: &CheckerContext<'_>,
    arena: Arena<'_>,
    params: &[TypeParamId],
    args: &[Projection],
    substitute: &dyn Fn(TypeContext<'_>, TypeId) -> TypeId,
    fallback: Option<Source>,
    options: Options,
    reporter: &mut Reporter<'_>,
) {
    for (param, arg) in params.iter().zip(args) {
        let Some(arg_type) = arg.type_or_none() else { continue };
        let source_attribute = arg_type.attrs().source;
        let arg_ref = source_attribute.and_then(|s| s.type_ref);
        let arg_source = source_attribute.map(|s| s.source);
        // An inferred argument has a type ref upstream, without a written type.
        let implicit = source_attribute.is_some_and(|s| s.implicit);
        // `isExplicitTypeArgumentSource`.
        let must_relax = (arg_source.is_none() || implicit) && !supports(ctx.language(), DontIgnoreUpperBoundViolatedOnImplicitArguments);
        if !options.ignore_type_parameters || (arg_type.type_arguments().is_empty() && !matches!(arg_type.kind(), TypeKind::TypeParameter { .. })) {
            let bounds = ctx.with_types(|c| c.get_upper_bounds(*param));
            let intersection = ctx.with_types(|c| c.intersect_types(bounds));
            let upper = ctx.with_types(|c| substitute(c, intersection));
            // The bounds of a member called on a receiver whose type still had type variables
            // (a PCLA call) keep them: `updateSubstitutedMemberIfReceiverContainsTypeVariable` of
            // the completion writer, which substitutes the member with the final receiver type,
            // is not ported. Upstream never compares against such a bound.
            let stale = tu::contains(upper, &mut |t| matches!(t.kind(), TypeKind::TypeVariable { .. }));
            if !stale && !ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, arg_type, upper, true)) {
                let Some(source) = arg_source.or(fallback) else { continue };
                let (upper, actual) = ctx.with_types(|c| (without_sources(c, upper), without_sources(c, arg_type)));
                let parameter = TypeId::type_parameter(*param, false);
                let r = TypeRenderer::new(&[upper, actual, parameter]);
                let mut rendered = vec![r.render(upper), r.render(actual), r.render(parameter)];
                if options.report_expansion_error && ((arg_ref.is_none() && !implicit) || options.type_alias_expansion) {
                    let factory = if must_relax { "UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION_DEPRECATION_WARNING" } else { "UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION" };
                    reporter.report(source, factory, rendered);
                } else {
                    let captured = matches!(upper.lower_bound_if_flexible().kind(), TypeKind::Captured { .. });
                    rendered.push(if captured { "Consider removing the explicit type arguments" } else { "" }.into());
                    if options.in_operator_or_bounds {
                        reporter.report_deprecation(source, "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS", rendered, ctx.language());
                    } else if must_relax {
                        reporter.report(source, "UPPER_BOUND_VIOLATED_DEPRECATION_WARNING", rendered);
                    } else {
                        reporter.report(source, "UPPER_BOUND_VIOLATED", rendered);
                    }
                }
            }
        }
        // The type ref of an inferred argument has no written arguments to extract
        // (`fullyExpandedTypeWithSource` is null).
        if matches!(arg_type.kind(), TypeKind::Class { .. }) && !implicit {
            check_type(ctx, arena, arg_ref, arg_type, fallback, Options { ignore_type_parameters: options.ignore_type_parameters, ..Options::default() }, reporter);
        }
    }
}

/// The type without the source attributes this checker adds (for rendering).
fn without_sources(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    struct Remove;
    impl AbstractConeSubstitutor for Remove {
        fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
            t.attrs().source?;
            let mut attrs = t.attrs().clone();
            attrs.source = None;
            Some(self.substitute_or_self(ctx, t.with_attrs(attrs)))
        }
    }
    Remove.substitute_or_self(ctx, t)
}

/// `FE10LikeConeSubstitutor`: a type parameter becomes the type of its argument's projection, a
/// star projection `Any?`; as a type argument, the projection kinds of the bound's argument and
/// of the substituted projection combine (`substituteArgument`), so `T : Entity<ID>` with
/// `ID := *` is `Entity<*>`. Upstream carries the projection to the argument in a type attribute
/// (`OriginalProjectionTypeAttribute`); here the class arguments are substituted directly.
struct Fe10LikeSubstitutor {
    substitution: SmallVec<[(TypeParamId, Projection); 4]>,
}

impl Fe10LikeSubstitutor {
    fn projection_of(&self, t: TypeId) -> Option<Projection> {
        let TypeKind::TypeParameter { param, .. } = t.kind() else { return None };
        self.substitution.iter().find(|(p, _)| p == param).map(|(_, a)| *a)
    }

    /// `substituteArgument(projection, index)`.
    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection) -> Option<Projection> {
        let t = projection.type_or_none()?;
        let substituted = self.substitute_or_null(ctx, t)?;
        // `type.attributes.originalProjection`: the attributes of a flexible type are those of its
        // lower bound, so a Java bound `B<Y!>` with `Y := *` is `B<*>` as well.
        let Some(from_type) = self.projection_of(t.lower_bound_if_flexible()) else { return Some(tu::replace_projection_type(projection, substituted)) };
        let kind = std::mem::discriminant::<Projection>;
        Some(match from_type {
            Projection::Star => Projection::Star,
            Projection::Invariant(_) => tu::replace_projection_type(projection, substituted),
            p if kind(&p) == kind(&projection) => tu::replace_projection_type(projection, substituted),
            p if matches!(projection, Projection::Invariant(_)) => tu::replace_projection_type(p, substituted),
            _ => Projection::Star,
        })
    }
}

impl AbstractConeSubstitutor for Fe10LikeSubstitutor {
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        if let Some(projection) = self.projection_of(t) {
            let new = projection.type_or_none().unwrap_or_else(|| ctx.nullable_any_type());
            return Some(tu::with_combined_attributes_from(update_nullability_if_needed(ctx, new, t), t));
        }
        let args = t.type_arguments();
        if !matches!(t.kind(), TypeKind::Class { .. }) || args.is_empty() {
            return None;
        }
        let new_args: SmallVec<[Projection; 4]> = args.iter().map(|a| self.substitute_argument(ctx, *a).unwrap_or(*a)).collect();
        (new_args.as_slice() != args).then(|| tu::with_arguments(t, &new_args))
    }
}
