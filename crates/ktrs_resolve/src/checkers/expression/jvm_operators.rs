//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJvmInconsistentOperatorFromJavaCallChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Business concept: `x in map` on a `ConcurrentHashMap` calls its legacy `contains(Object)`,
//! which checks the values, not the keys.

use ktrs_sema::hir::{CallOrigin, ExprKind, Reference, Source};
use ktrs_sema::symbols::{CallableKind, CallableSymbol};
use ktrs_sema::standard::standard_class_ids;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::resolved_callable;
use crate::member_scopes;

/// `FirJvmInconsistentOperatorFromJavaCallChecker`.
pub fn inconsistent_operator_from_java_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { origin: CallOrigin::Operator, callee, .. } = &e.expr.kind else { return };
    let Some(symbol) = resolved_callable(e) else { return };
    if symbol.kind() != CallableKind::Function || symbol.name().as_str() != "contains" {
        return;
    }
    let Some(signature) = symbol.data().signature.get() else { return };
    let [parameter] = &signature.value_parameters[..] else { return };
    // Hand-rolled `contains` with a type other than `Any`/`Any?` is fine.
    if parameter.ty.lower_bound_if_flexible().class_id() != Some(standard_class_ids().any) {
        return;
    }
    let source = match callee {
        Reference::ResolvedNamed { source, .. } => *source,
        Reference::ResolvedError(r) => r.source,
        _ => return,
    };
    let mut visited = Vec::new();
    check(ctx, symbol, source, &mut visited, reporter);
}

fn check(ctx: &CheckerContext<'_>, symbol: CallableSymbol, source: Source, visited: &mut Vec<CallableSymbol>, reporter: &mut Reporter<'_>) -> bool {
    if visited.contains(&symbol) {
        return false;
    }
    visited.push(symbol);
    let original = member_scopes::original_or_self(symbol);
    let id = original.data().id;
    if id.name.as_str() == "contains" && id.class.is_some_and(|c| c.as_string() == "java/util/concurrent/ConcurrentHashMap") {
        reporter.report(source, "CONCURRENT_HASH_MAP_CONTAINS_OPERATOR_ERROR", vec![]);
        return true;
    }
    // Explicitly overridden `contains`.
    let Some(class) = member_scopes::containing_class_lookup_tag(symbol).and_then(|c| ctx.r.class_like(ctx.session, c)) else { return false };
    let Some(phase) = ctx.bodies.phase() else { return false };
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    for o in member_scopes::get_direct_overridden_safe(scope, symbol) {
        if o.kind() == CallableKind::Function && check(ctx, o, source, visited, reporter) {
            return true;
        }
    }
    false
}
