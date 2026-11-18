//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJvmPolymorphicSignatureCallChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ArgumentKind, ExprKind};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::resolved_callable;

/// `FirJvmPolymorphicSignatureCallChecker`: the arguments of a signature polymorphic call
/// (`MethodHandle.invoke`) are compiled as they are written, so an array cannot be spread.
pub fn polymorphic_signature_call_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { arguments, resolved, .. } = &e.expr.kind else { return };
    let Some(callee) = resolved_callable(e) else { return };
    if !is_polymorphic_call(callee) {
        return;
    }
    // `FirVarargArgumentsExpression`: the arguments mapped to the vararg parameter.
    let Some(mapping) = resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) else { return };
    for m in mapping.iter() {
        let Some(argument) = arguments.iter().find(|a| a.expr == m.expr) else { continue };
        if matches!(argument.kind, ArgumentKind::Spread | ArgumentKind::NamedSpread(_)) {
            reporter.report(argument.source, "SPREAD_ON_SIGNATURE_POLYMORPHIC_CALL_ERROR", vec![]);
        }
    }
}

/// `isPolymorphicCall` (JLS §15.12.3): a `native` method of `MethodHandle` or `VarHandle` with a
/// single parameter `Object...`.
fn is_polymorphic_call(symbol: CallableSymbol) -> bool {
    if symbol.kind() != CallableKind::Function || !symbol.data().status.get().is_some_and(|s| s.has(sf::EXTERNAL)) {
        return false;
    }
    let containers = [ktrs_sema::class_id!("java/lang/invoke/MethodHandle"), ktrs_sema::class_id!("java/lang/invoke/VarHandle")];
    if !symbol.data().dispatch_class.is_some_and(|c| containers.contains(&c)) {
        return false;
    }
    let Some(signature) = symbol.data().signature.get() else { return false };
    let [parameter] = &signature.value_parameters[..] else { return false };
    parameter.vararg_element.is_some_and(|element| {
        let element = element.lower_bound_if_flexible();
        ktrs_sema::typesystem::type_utils::is_any(element) || ktrs_sema::typesystem::type_utils::is_nullable_any(element)
    })
}
