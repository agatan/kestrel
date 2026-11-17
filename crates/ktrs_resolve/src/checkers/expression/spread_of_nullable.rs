//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirSpreadOfNullableChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//! ktrs's argument mapping keeps the arguments of a vararg parameter as separate entries: the
//! `FirVarargArgumentsExpression` they form upstream has the source of the first of them, on which
//! every nullable spread of the group is reported.

use ktrs_sema::hir::{ArgumentKind, ExprKind, Source};
use ktrs_sema::types::TypeKind;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::resolved_callable;

/// `FirSpreadOfNullableChecker`.
pub fn spread_of_nullable_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { arguments, resolved, .. } = &e.expr.kind else { return };
    let Some(mapping) = resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) else { return };
    let Some(signature) = resolved_callable(e).and_then(|f| f.data().signature.get()) else { return };
    // The written argument of a mapped expression (its source and whether it is spread).
    let written = |expr| arguments.iter().find(|a| a.expr == expr);
    let mut vararg_sources: Vec<(u32, Source)> = Vec::new();
    for m in mapping.iter() {
        let Some(argument) = written(m.expr) else { continue };
        let is_vararg = signature.value_parameters.get(m.parameter as usize).is_some_and(|p| p.vararg_element.is_some());
        // `argument.source` of a vararg element is the vararg expression's: the first element's.
        let source = if is_vararg {
            match vararg_sources.iter().find(|(p, _)| *p == m.parameter) {
                Some((_, s)) => *s,
                None => {
                    vararg_sources.push((m.parameter, argument.source));
                    argument.source
                }
            }
        } else {
            argument.source
        };
        // `FirSpreadArgumentExpression && !isFakeSpread` (a named argument without `*` is a fake
        // spread).
        if !matches!(argument.kind, ArgumentKind::Spread | ArgumentKind::NamedSpread(_)) {
            continue;
        }
        let Some(ty) = e.at(m.expr).ty() else { continue };
        if !matches!(ty.kind(), TypeKind::Flexible { .. }) && ctx.with_types(|c| c.can_be_null(ty, false)) {
            reporter.report(source, "SPREAD_OF_NULLABLE", vec![]);
        }
    }
}
