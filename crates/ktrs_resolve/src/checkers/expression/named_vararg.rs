//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirNamedVarargChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; function and delegated constructor calls only (annotation calls and collection
//! literals are not checked). FIR wraps a named argument of a vararg parameter in a fake
//! `FirSpreadArgumentExpression`; here the raw argument kind (`Named` / `NamedSpread`) is matched
//! with the resolved argument mapping. FIR groups all arguments of the vararg parameter of a
//! completed call into a `FirVarargArgumentsExpression`; ktrs's mapping keeps them as separate
//! entries, so every argument mapped to a vararg parameter counts as a vararg element.

use ktrs_sema::hir::{ArgumentKind, ExprId, ExprKind, MappedArgument, Reference};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::types::TypeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::{fully_expanded, resolved_callable};
use crate::checkers::renderers::render_type;

/// `FirNamedVarargChecker`.
pub fn named_vararg_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (arguments, callee, resolved) = match &e.expr.kind {
        ExprKind::Call { arguments, callee, resolved, .. } | ExprKind::DelegatedConstructorCall { arguments, callee, resolved, .. } => (arguments, callee, resolved),
        _ => return,
    };
    let Some(mapping) = resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) else { return };
    let Some(function) = resolved_callable(e) else { return };
    let Some(signature) = function.data().signature.get() else { return };
    let is_error_reference = matches!(callee, Reference::ResolvedError(_));
    for argument in arguments.iter() {
        let is_fake_spread = match argument.kind {
            ArgumentKind::Named(_) => true,
            ArgumentKind::NamedSpread(_) => false,
            _ => continue,
        };
        let Some(parameter) = mapped_parameter(e, mapping, argument.expr) else { continue };
        let Some(parameter) = signature.value_parameters.get(parameter as usize) else { continue };
        if parameter.vararg_element.is_none() {
            continue;
        }
        if !is_fake_spread {
            if !is_error_reference {
                reporter.report(argument.source, "REDUNDANT_SPREAD_OPERATOR_IN_NAMED_FORM_IN_FUNCTION", vec![]);
            }
            continue;
        }
        let expression = e.at(argument.expr);
        let Some(ty) = expression.ty() else { continue };
        let ty = fully_expanded(ctx, ty).lower_bound_if_flexible();
        if ty.is_error() || matches!(expression.expr.kind, ExprKind::CollectionLiteral { .. }) || is_array_type(ty) {
            continue;
        }
        reporter.report_deprecation(expression.expr.source, "ASSIGNING_SINGLE_ELEMENT_TO_VARARG_IN_NAMED_FORM_FUNCTION", vec![render_type(parameter.ty)], ctx.language());
    }
}

/// The parameter an argument expression is mapped to (directly or as an element of a
/// `VarargArguments` entry).
fn mapped_parameter(e: &ExprNode<'_>, mapping: &[MappedArgument], argument: ExprId) -> Option<u32> {
    mapping.iter().find_map(|m| match &e.at(m.expr).expr.kind {
        _ if m.expr == argument => Some(m.parameter),
        ExprKind::VarargArguments { arguments, .. } if arguments.contains(&argument) => Some(m.parameter),
        _ => None,
    })
}

/// `ConeKotlinType.isArrayType`: `Array`, primitive and unsigned arrays.
fn is_array_type(t: TypeId) -> bool {
    let ids = standard_class_ids();
    t.class_id().is_some_and(|c| c == ids.array || ids.primitive_array_type_by_element_type.values().any(|a| *a == c) || ids.unsigned_array_type_by_element_type.values().any(|a| *a == c))
}
