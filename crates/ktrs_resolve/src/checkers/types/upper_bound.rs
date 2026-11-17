//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {type/FirUpperBoundViolatedTypeChecker,expression/FirUpperBoundViolatedQualifiedAccessExpressionChecker,
//! FirUpperBoundViolatedHelpers}.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust. Type alias expansions
//! (`UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION`) and platform upper bounds are not checked
//! (FE10LikeConeSubstitutor.kt is ported as `Fe10LikeSubstitutor`). Calls of
//! type alias constructors and the relaxed `ReportUpperBoundViolatedInCallArgumentInteractions`
//! re-check are not ported.

use smallvec::SmallVec;

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol, Source, TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::typesystem::substitution::{substitutor_by_map, update_nullability_if_needed, AbstractConeSubstitutor, ConeSubstitutor};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};

use crate::body::cone::ConeDiagnostic;
use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::renderers::TypeRenderer;

/// `FirUpperBoundViolatedTypeChecker`.
pub fn upper_bound_violated_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    // Nested type refs are checked by the recursion of their outermost ref.
    if t.nested || !t.type_ref.source.is_real() {
        return;
    }
    let without_arguments = match &t.type_ref.kind {
        TypeRefKind::User { qualifier, .. } => qualifier.last().is_some_and(|p| p.type_arguments.is_empty()),
        TypeRefKind::Function { .. } => false,
        _ => return,
    };
    let in_type_operator = ctx.containing_exprs.last().is_some_and(|e| matches!(t.arena.expr(*e).kind, ExprKind::TypeOperator { type_ref, .. } if type_ref == t.id));
    if in_type_operator && without_arguments {
        return;
    }
    let mut decls = ctx.containing_declarations.iter().rev();
    let in_parameter_bounds_of_non_class = decls.next().is_some_and(|c| matches!(c.decl.kind, DeclKind::TypeParameter(_)))
        && !decls.next().is_some_and(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)));
    let ignore_type_parameters = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::TypeAlias { .. }));
    let Some(ty) = t.ty else { return };
    check_type_ref(ctx, t.arena, t.id, ty, ignore_type_parameters, in_type_operator || in_parameter_bounds_of_non_class, reporter);
}

/// A user type is checked with its arguments; the parts of a function type each on their own.
fn check_type_ref(ctx: &CheckerContext<'_>, arena: Arena<'_>, id: TypeRefId, ty: TypeId, ignore_type_parameters: bool, in_operator_or_bounds: bool, reporter: &mut Reporter<'_>) {
    match &arena.type_ref(id).kind {
        TypeRefKind::Function { .. } => {
            for (part, part_ty) in crate::checkers::header_types::nested_types(arena, id, Some(ty)) {
                if let Some(part_ty) = part_ty {
                    check_type_ref(ctx, arena, part, part_ty, ignore_type_parameters, in_operator_or_bounds, reporter);
                }
            }
        }
        _ => check(ctx, arena, id, ty, ignore_type_parameters, in_operator_or_bounds, reporter),
    }
}

/// `FirUpperBoundViolatedQualifiedAccessExpressionChecker`: explicit type arguments of a call or
/// property access against the bounds of the callee's type parameters. Arguments of the type
/// arguments are checked by the type ref checker.
pub fn upper_bound_violated_qualified_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::QualifiedAccess { callee, type_arguments, .. } | ExprKind::Call { callee, type_arguments, .. }) = &e.expr.kind else { return };
    if type_arguments.is_empty() {
        return;
    }
    let symbol = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
        Reference::ResolvedError(err) => {
            let wrong_receiver = e.arena.body_id().and_then(|b| ctx.bodies.cone(b, err.diagnostic)).is_some_and(|d| matches!(d, ConeDiagnostic::Call(c) if c.factory == "UNRESOLVED_REFERENCE_WRONG_RECEIVER"));
            match err.symbol.callable() {
                Some(c) if !wrong_receiver => c,
                _ => return,
            }
        }
        _ => return,
    };
    if crate::calls::typealias_constructors::type_alias_of_constructor(symbol).is_some() {
        return;
    }
    // A constructor's type parameters are those of its class.
    let params: &[TypeParamId] = crate::calls::symbol_utils::type_parameters(symbol, |c| ctx.r.class_like(ctx.session, c));
    // Projections are reported elsewhere; the counts must match.
    let mut args: SmallVec<[(TypeId, Source); 4]> = SmallVec::new();
    for a in type_arguments {
        let TypeProjectionRef::Invariant(r, _) = a else { return };
        let Some(t) = e.arena.type_ref(*r).ty else { return };
        args.push((t, e.arena.type_ref(*r).source));
    }
    if args.len() != params.len() {
        return;
    }
    let substitutor = substitutor_by_map(params.iter().zip(&args).map(|(p, (t, _))| (*p, *t)).collect(), false);
    for (param, (arg_type, source)) in params.iter().zip(&args) {
        let bounds = ctx.with_types(|c| c.get_upper_bounds(*param));
        let intersection = ctx.with_types(|c| c.intersect_types(bounds));
        let upper = ctx.with_types(|c| substitutor.substitute_or_self(c, intersection));
        if !ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, *arg_type, upper, true)) {
            let r = TypeRenderer::new(&[upper, *arg_type, TypeId::type_parameter(*param, false)]);
            let extra = if matches!(upper.lower_bound_if_flexible().kind(), TypeKind::Captured { .. }) { "Consider removing the explicit type arguments" } else { "" };
            reporter.report(*source, "UPPER_BOUND_VIOLATED", vec![r.render(upper), r.render(*arg_type), r.render(TypeId::type_parameter(*param, false)), extra.into()]);
        }
    }
}

fn check(ctx: &CheckerContext<'_>, arena: Arena<'_>, id: TypeRefId, ty: TypeId, ignore_type_parameters: bool, in_operator_or_bounds: bool, reporter: &mut Reporter<'_>) {
    let ty = ty.lower_bound_if_flexible();
    // Type aliases are expanded with use-site dependent bounds: not checked here.
    if ty.attrs().abbreviation.is_some() {
        return;
    }
    let TypeKind::Class { class, args, .. } = ty.kind() else { return };
    if args.is_empty() {
        return;
    }
    let Some(symbol) = ctx.r.class_like(ctx.session, *class) else { return };
    let params: &[TypeParamId] = &symbol.data().type_parameters;
    let TypeRefKind::User { qualifier, .. } = &arena.type_ref(id).kind else { return };
    // Argument refs of the last qualifier part pair with the first type arguments.
    let arg_refs: Vec<Option<TypeRefId>> = qualifier
        .last()
        .map(|p| {
            p.type_arguments
                .iter()
                .map(|a| match a {
                    TypeProjectionRef::Invariant(r, _) | TypeProjectionRef::In(r, _) | TypeProjectionRef::Out(r, _) => Some(*r),
                    TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let substitutor = Fe10LikeSubstitutor { substitution: params.iter().copied().zip(args.iter().copied()).collect() };
    for (i, (param, arg)) in params.iter().zip(args.iter()).enumerate() {
        let Some(arg_type) = arg.type_or_none() else { continue };
        let Some(arg_ref) = arg_refs.get(i).copied().flatten() else { continue };
        if !ignore_type_parameters || (arg_type.type_arguments().is_empty() && !matches!(arg_type.kind(), TypeKind::TypeParameter { .. })) {
            let bounds = ctx.with_types(|c| c.get_upper_bounds(*param));
            let intersection = ctx.with_types(|c| c.intersect_types(bounds));
            let upper = ctx.with_types(|c| substitutor.substitute_or_self(c, intersection));
            if !ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, arg_type, upper, true)) {
                let r = TypeRenderer::new(&[upper, arg_type, TypeId::type_parameter(*param, false)]);
                let args = vec![r.render(upper), r.render(arg_type), r.render(TypeId::type_parameter(*param, false)), String::new()];
                let source = arena.type_ref(arg_ref).source;
                if in_operator_or_bounds {
                    reporter.report_deprecation(source, "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS", args, ctx.language());
                } else {
                    reporter.report(source, "UPPER_BOUND_VIOLATED", args);
                }
            }
        }
        if matches!(arg_type.kind(), TypeKind::Class { .. }) {
            check_type_ref(ctx, arena, arg_ref, arg_type, ignore_type_parameters, false, reporter);
        }
    }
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
        let Some(from_type) = self.projection_of(t) else { return Some(tu::replace_projection_type(projection, substituted)) };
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
