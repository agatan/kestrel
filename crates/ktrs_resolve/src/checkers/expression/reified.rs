//! Reified type arguments: FirReifiedChecker and the type parameter check of
//! FirClassLiteralChecker.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirReifiedChecker,FirClassLiteralChecker}.kt and
//! `unsupportedKindOfNothingAsReifiedOrInArray` of FirArrayOfNothingExpressionChecker.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust. Not ported: the visibility
//! warnings of FirReifiedChecker (INFERRED_INVISIBLE_*_WARNING) and the other checks of
//! FirClassLiteralChecker (nullable left-hand sides, type arguments of class literals).

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol, Source, SrcKind, TypeProjectionRef};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, TypeParamOwner};
use ktrs_sema::types::{Projection, TypeParamId};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::{fully_expanded, resolved_callable};

/// `FirReifiedChecker` (a qualified access expression checker).
pub fn reified_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (callee, written, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, type_arguments, resolved, .. } | ExprKind::Call { callee, type_arguments, resolved, .. } | ExprKind::CallableReference { callee, type_arguments, resolved, .. } => {
            (callee, &type_arguments[..], resolved.as_deref())
        }
        _ => return,
    };
    let Some(symbol) = resolved_callable(e) else { return };
    let Some(access) = resolved else { return };
    // `FirArrayOfCallTransformer` turns array factory calls in annotation arguments into array
    // literals, which this checker does not see.
    if is_array_of_call(symbol) && in_annotation_call(ctx, e) {
        return;
    }
    let type_parameters: &[TypeParamId] = match symbol.kind() {
        // Constructors take the type parameters of their class.
        CallableKind::Constructor => match symbol.data().dispatch_class.and_then(|c| ctx.r.class_like(ctx.session, c)) {
            Some(class) if symbol.data().type_parameters.is_empty() => &class.data().type_parameters,
            _ => &symbol.data().type_parameters,
        },
        _ => &symbol.data().type_parameters,
    };
    let callee_source = match callee {
        Reference::ResolvedNamed { source, .. } => *source,
        Reference::ResolvedError(r) => r.source,
        _ => return,
    };
    let count = access.type_arguments.len().min(type_parameters.len());
    for index in 0..count {
        let written_source = written.get(index).map(|w| match w {
            TypeProjectionRef::Star(s) | TypeProjectionRef::Placeholder(s) | TypeProjectionRef::Invariant(_, s) | TypeProjectionRef::In(_, s) | TypeProjectionRef::Out(_, s) => *s,
        });
        let source = written_source.filter(|s| !s.node.is_none()).unwrap_or(callee_source);
        if source.node.is_none() {
            continue;
        }
        let Some(argument) = access.type_arguments[index].type_or_none() else { continue };
        let argument = fully_expanded(ctx, argument);
        let parameter = type_parameters[index];
        let is_explicit = written_source.is_some_and(|s| s.kind == SrcKind::Real && !s.node.is_none());
        let is_placeholder = matches!(written.get(index), Some(TypeProjectionRef::Placeholder(_)));
        if is_reified_type_parameter_or_from_kotlin_array(parameter) {
            check_argument(ctx, argument, parameter, source, is_explicit, false, is_placeholder, false, reporter);
        }
    }
}

/// `isReifiedTypeParameterOrFromKotlinArray`.
fn is_reified_type_parameter_or_from_kotlin_array(p: TypeParamId) -> bool {
    let data = p.data();
    data.is_reified || matches!(data.owner.get(), Some(TypeParamOwner::Class(c)) if c.class_id() == standard_class_ids().array)
}

/// `checkArgumentAndReport`.
#[allow(clippy::too_many_arguments)]
fn check_argument(ctx: &CheckerContext<'_>, argument: TypeId, parameter: TypeParamId, source: Source, is_explicit: bool, is_array: bool, is_placeholder: bool, in_dnn_or_flexible: bool, reporter: &mut Reporter<'_>) {
    let ids = standard_class_ids();
    let expanded = fully_expanded(ctx, argument);
    // `ReportReificationProblemsInDnnAndFlexible` (2.6) is not enabled by 2.4.
    let deprecation_in_dnn_or_flexible = in_dnn_or_flexible && !crate::checkers::features::supports(ctx.language(), crate::checkers::features::Feature { name: "ReportReificationProblemsInDnnAndFlexible", since: Some(ktrs_sema::typesystem::LanguageVersion::KOTLIN_2_6) });
    if expanded.class_id() == Some(ids.array) {
        // Type aliases can transform type arguments arbitrarily: the arguments of the expanded
        // type are checked.
        for a in expanded.type_arguments() {
            if let Projection::Invariant(t) = *a {
                check_argument(ctx, t, parameter, source, is_explicit, true, is_placeholder, false, reporter);
            }
        }
        return;
    }
    match argument.kind() {
        TypeKind::TypeParameter { param, .. } => {
            if !param.data().is_reified {
                let factory = if deprecation_in_dnn_or_flexible {
                    "TYPE_PARAMETER_AS_REIFIED_DEPRECATION_WARNING"
                } else if is_array {
                    "TYPE_PARAMETER_AS_REIFIED_ARRAY_ERROR"
                } else {
                    "TYPE_PARAMETER_AS_REIFIED"
                };
                reporter.report(source, factory, vec![param.data().name.as_str().into()]);
            }
        }
        TypeKind::DefinitelyNotNull { original } => {
            check_argument(ctx, *original, parameter, source, is_explicit, is_array, is_placeholder, true, reporter);
            if is_explicit {
                reporter.report(source, "DEFINITELY_NON_NULLABLE_AS_REIFIED", vec![]);
            }
        }
        TypeKind::Captured { .. } => reporter.report(source, "REIFIED_TYPE_FORBIDDEN_SUBSTITUTION", vec![crate::checkers::renderers::render_type(argument)]),
        _ if is_unsupported_nothing(ctx, argument) => reporter.report(source, "REIFIED_TYPE_FORBIDDEN_SUBSTITUTION", vec![crate::checkers::renderers::render_type(argument)]),
        TypeKind::Intersection { types, .. } => {
            let rendered: Vec<String> = types.iter().map(|t| format!("'{}'", crate::checkers::renderers::render_type(*t))).collect();
            let args = vec![parameter.data().name.as_str().to_string(), rendered.join(", ")];
            if deprecation_in_dnn_or_flexible {
                reporter.report(source, "TYPE_INTERSECTION_AS_REIFIED_DEPRECATION_WARNING", args);
            } else {
                reporter.report_deprecation(source, "TYPE_INTERSECTION_AS_REIFIED", args, ctx.language());
            }
        }
        TypeKind::Flexible { lower, .. } => check_argument(ctx, *lower, parameter, source, is_explicit, is_array, is_placeholder, true, reporter),
        _ => {}
    }
}

/// `unsupportedKindOfNothingAsReifiedOrInArray != null` (`NullableNothingInReifiedPosition`
/// is enabled since 2.1).
fn is_unsupported_nothing(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let nullable_allowed = crate::checkers::features::supports(ctx.language(), crate::checkers::features::Feature { name: "NullableNothingInReifiedPosition", since: Some(ktrs_sema::typesystem::LanguageVersion::KOTLIN_2_1) });
    t.class_id() == Some(standard_class_ids().nothing) && (!t.is_marked_nullable() || !nullable_allowed)
}

/// The TYPE_PARAMETER_AS_REIFIED check of `FirClassLiteralChecker` (`T::class` of a type
/// parameter that is not reified).
pub fn class_literal_type_parameter_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::GetClass { argument } = &e.expr.kind else { return };
    if e.expr.source.kind != SrcKind::Real || e.expr.source.node.is_none() {
        return;
    }
    let a = e.at(*argument);
    // A nullable left-hand side (`T?::class`) is reported, and returned on, before (not ported
    // here).
    let quest = ctx.tree.first_child_of_kind(ktrs_syntax::NodeId(e.expr.source.node.0), ktrs_syntax::SyntaxKind::QUEST).is_some();
    // `calleeReference.toResolvedTypeParameterSymbol()` (an error reference included).
    let parameter = match &a.expr.kind {
        ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::TypeParameter(p), .. }, .. } => Some(p),
        ExprKind::QualifiedAccess { callee: Reference::ResolvedError(r), .. } => match &r.symbol {
            ResolvedSymbol::TypeParameter(p) => Some(p),
            _ => None,
        },
        _ => None,
    };
    if let Some(p) = parameter {
        let nullable_lhs = quest || a.ty().is_some_and(|t| t.is_marked_nullable());
        if !p.data().is_reified && !nullable_lhs {
            reporter.report(e.expr.source, "TYPE_PARAMETER_AS_REIFIED", vec![p.data().name.as_str().into()]);
        }
    }
}

/// A call of `kotlin.arrayOf`, `kotlin.emptyArray` or a primitive `kotlin.*ArrayOf`
/// (`isArrayOfCall`).
fn is_array_of_call(c: ktrs_sema::symbols::CallableSymbol) -> bool {
    let id = c.data().id;
    let name = c.name();
    let name = name.as_str();
    c.kind() == CallableKind::Function
        && c.data().dispatch_class.is_none()
        && id.package == ktrs_sema::name::FqName::parse("kotlin")
        && (name == "arrayOf" || name == "emptyArray" || name.ends_with("ArrayOf"))
}

/// Whether `e` is inside the arguments of an annotation call.
fn in_annotation_call(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> bool {
    ctx.calls_or_assignments.iter().any(|&(body, id)| {
        let arena = if body == e.arena.body_id() {
            Some(e.arena)
        } else {
            match body {
                None => Some(crate::checkers::context::Arena::File(ctx.file)),
                Some(b) => ctx.bodies.resolved(b).map(|(a, _)| crate::checkers::context::Arena::Body(b, a)),
            }
        };
        arena.is_some_and(|a| matches!(a.expr(id).kind, ExprKind::AnnotationCall { .. }))
    })
}
