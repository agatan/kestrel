//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/RedundantCallOfConversionMethodChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, Reference};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::types::TypeKind;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::type_compat::has_integer_literal_type_ambiguity;

/// `targetClassMap`.
fn target_class(name: &str) -> Option<ClassId> {
    let ids = standard_class_ids();
    Some(match name {
        "toString" => ids.string,
        "toDouble" => ids.double,
        "toFloat" => ids.float,
        "toLong" => ids.long,
        "toInt" => ids.int,
        "toChar" => ids.char,
        "toShort" => ids.short,
        "toByte" => ids.byte,
        "toULong" => ids.ulong,
        "toUInt" => ids.uint,
        "toUShort" => ids.ushort,
        "toUByte" => ids.ubyte,
        _ => return None,
    })
}

/// `RedundantCallOfConversionMethodChecker`.
pub fn redundant_call_of_conversion_method_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee, resolved: Some(res), .. } = &e.expr.kind else { return };
    if res.extension_receiver.is_some() {
        return;
    }
    let name = match callee {
        Reference::ResolvedNamed { name, .. } => *name,
        Reference::ResolvedError(e) => e.name,
        _ => return,
    };
    let Some(target) = target_class(name.as_str()) else { return };
    let Some(receiver) = res.dispatch_receiver.map(|r| e.at(r)) else { return };
    if has_integer_literal_type_ambiguity(receiver) {
        return;
    }
    let Some(t) = receiver.ty() else { return };
    let this_type_id = if matches!(receiver.expr.kind, ExprKind::Literal { .. }) {
        t.class_id()
    } else if matches!(t.kind(), TypeKind::Flexible { .. }) || t.is_marked_nullable() {
        None
    } else {
        let unsafe_number = ktrs_sema::class_id!("kotlinx/cinterop/UnsafeNumber");
        let abbreviated = t.attrs().abbreviation.unwrap_or(t);
        let annotated = abbreviated.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).and_then(|s| s.data().annotations.get()).is_some_and(|a| a.iter().any(|x| x.class_id == unsafe_number));
        if annotated {
            None
        } else {
            fully_expanded(ctx, t).class_id()
        }
    };
    if this_type_id == Some(target) {
        reporter.report(e.expr.source, "REDUNDANT_CALL_OF_CONVERSION_METHOD", vec![]);
    }
}
