//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {type/FirUpperBoundViolatedTypeChecker,FirUpperBoundViolatedHelpers}.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust. Type alias expansions
//! (`UPPER_BOUND_VIOLATED_IN_TYPEALIAS_EXPANSION`) and platform upper bounds are not checked;
//! star-projected arguments stay unsubstituted in the bounds (FE10-like substitution).

use smallvec::SmallVec;

use ktrs_sema::hir::{DeclKind, ExprKind, TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::AbstractTypeChecker;
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use crate::checkers::context::{Arena, CheckerContext, Reporter, TypeRefNode};
use crate::checkers::renderers::TypeRenderer;

/// `FirUpperBoundViolatedTypeChecker`.
pub fn upper_bound_violated_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    // Nested type refs are checked by the recursion of their outermost ref.
    if t.nested || !t.type_ref.source.is_real() {
        return;
    }
    let TypeRefKind::User { qualifier, .. } = &t.type_ref.kind else { return };
    let without_arguments = qualifier.last().is_some_and(|p| p.type_arguments.is_empty());
    let in_type_operator = ctx.containing_exprs.last().is_some_and(|e| matches!(t.arena.expr(*e).kind, ExprKind::TypeOperator { type_ref, .. } if type_ref == t.id));
    if in_type_operator && without_arguments {
        return;
    }
    let mut decls = ctx.containing_declarations.iter().rev();
    let in_parameter_bounds_of_non_class = decls.next().is_some_and(|c| matches!(c.decl.kind, DeclKind::TypeParameter(_)))
        && !decls.next().is_some_and(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)));
    let ignore_type_parameters = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::TypeAlias { .. }));
    let Some(ty) = t.ty else { return };
    check(ctx, t.arena, t.id, ty, ignore_type_parameters, in_type_operator || in_parameter_bounds_of_non_class, reporter);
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
    let map: SmallVec<[(TypeParamId, TypeId); 4]> = params.iter().zip(args.iter()).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect();
    let substitutor = substitutor_by_map(map, false);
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
            check(ctx, arena, arg_ref, arg_type, ignore_type_parameters, false, reporter);
        }
    }
}
