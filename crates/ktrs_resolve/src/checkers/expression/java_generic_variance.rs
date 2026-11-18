//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJavaGenericVarianceViolationTypeChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! A Java parameter of type `List<Object>` is `(Mutable)List<Any!>!` here, so a
//! `MutableList<String>` is accepted for it through the read-only upper bound, although Java may
//! write any object into it. This checker rejects such arguments.

use smallvec::SmallVec;

use ktrs_sema::hir::ExprKind;
use ktrs_sema::symbols::CallableKind;
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind, TypeParamId};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::resolved_callable;
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::type_compat::final_approximation_or_self;

/// `FirJavaGenericVarianceViolationTypeChecker`.
pub fn java_generic_variance_violation_type_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { resolved: Some(resolved), .. } = &e.expr.kind else { return };
    let Some(callee) = resolved_callable(e) else { return };
    if !matches!(callee.kind(), CallableKind::Function | CallableKind::Constructor) || !crate::calls::symbol_utils::is_java_or_enhancement(callee) {
        return;
    }
    let Some(mapping) = &resolved.argument_mapping else { return };
    let Some(signature) = callee.data().signature.get() else { return };
    let type_parameters: &[TypeParamId] = crate::calls::symbol_utils::type_parameters(callee, |c| ctx.r.class_like(ctx.session, c));
    let type_argument_map: SmallVec<[(TypeParamId, TypeId); 4]> = type_parameters.iter().zip(resolved.type_arguments.iter()).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect();
    let substitutor = substitutor_by_map(type_argument_map, false);
    for m in mapping {
        let Some(parameter) = signature.value_parameters.get(m.parameter as usize) else { continue };
        let expected = ctx.with_types(|c| substitutor.substitute_or_self(c, parameter.ty));
        // If there are no arguments or no flexibility, everything is OK.
        let TypeKind::Flexible { lower, upper } = expected.kind() else { continue };
        if lower.type_arguments().is_empty() {
            continue;
        }
        // Anything is acceptable for raw types.
        if lower.attrs().flags & attr_flags::RAW != 0 {
            continue;
        }
        let argument = e.at(m.expr);
        let Some(argument_type) = argument.ty() else { continue };
        let accepted = ctx.with_types(|c| {
            // The use-site projections of the two bounds are the same: only the constructors
            // (`List` and `MutableList`) can differ.
            if c.type_constructor(*lower) == c.type_constructor(*upper) {
                return true;
            }
            // An argument whose class is not a subclass of the lower bound's is allowed, so that
            // read-only Kotlin collections can be passed for Java collection types.
            if !AbstractTypeChecker::is_subtype_of_class(c, c.type_constructor(argument_type), c.type_constructor(*lower)) {
                return true;
            }
            false
        });
        if accepted {
            continue;
        }
        // Out projections and captured types are removed on both sides: the captured type of the
        // argument's projection is not the one in the instantiated parameter type.
        let argument_without_out_projection = remove_out_projection(ctx, final_approximation_or_self(ctx, argument_type), true);
        let lower_without_capturing = final_approximation_or_self(ctx, *lower);
        if !ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, argument_without_out_projection, c.with_nullability(lower_without_capturing, true), false)) {
            let r = TypeRenderer::new(&[expected, argument_type]);
            reporter.report(argument.expr.source, "JAVA_TYPE_MISMATCH", vec![r.render(expected), r.render(argument_type)]);
        }
    }
}

/// `removeOutProjection`: out projections in covariant positions become their types (a star
/// projection `Any?`); projections of types in invariant positions stay.
fn remove_out_projection(ctx: &CheckerContext<'_>, t: TypeId, is_covariant: bool) -> TypeId {
    match t.kind() {
        TypeKind::Flexible { .. } => ctx.with_types(|c| c.map_types_or_self(t, false, |bound| Some(remove_out_projection(ctx, bound, is_covariant)))),
        TypeKind::DefinitelyNotNull { original } => {
            let removed = remove_out_projection(ctx, *original, is_covariant);
            ctx.with_types(|c: TypeContext<'_>| c.make_definitely_not_null_or_not_null(removed, true))
        }
        TypeKind::Intersection { types, .. } => {
            let mapped: Vec<TypeId> = types.iter().map(|x| remove_out_projection(ctx, *x, is_covariant)).collect();
            ctx.with_types(|c| c.intersect_types(&mapped))
        }
        TypeKind::Class { args, .. } => {
            let new_args: SmallVec<[Projection; 4]> = args
                .iter()
                .map(|a| match *a {
                    Projection::Out(x) if is_covariant => Projection::Invariant(x),
                    Projection::In(x) => Projection::In(remove_out_projection(ctx, x, !is_covariant)),
                    Projection::Star if is_covariant => Projection::Invariant(ctx.with_types(|c| c.nullable_any_type())),
                    other => other,
                })
                .collect();
            tu::with_arguments(t, &new_args)
        }
        _ => t,
    }
}
