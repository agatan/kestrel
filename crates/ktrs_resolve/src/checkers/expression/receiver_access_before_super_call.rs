//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirReceiverAccessBeforeSuperCallChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, InaccessibleReceiverKind, Reference, Source};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `calleeReference.source` of the call or access an inaccessible receiver belongs to.
fn callee_source(callee: &Reference) -> Option<Source> {
    match callee {
        Reference::Named { source, .. } | Reference::ResolvedNamed { source, .. } | Reference::WithCandidate { source, .. } | Reference::ConeError { source, .. } => Some(*source),
        Reference::ResolvedError(e) => Some(e.source),
        _ => None,
    }
}

/// `FirReceiverAccessBeforeSuperCallChecker` (ImprovedResolutionInSecondaryConstructors
/// disabled): the receiver of the owning class used in a secondary constructor's parameter
/// defaults or delegation call.
pub fn receiver_access_before_super_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::InaccessibleReceiver { kind: InaccessibleReceiverKind::SecondaryConstructor, .. } = e.expr.kind else { return };
    // `context.callsOrAssignments.last() as FirQualifiedAccessExpression`: the access whose
    // receiver this is (the collector visits receivers inside their access).
    let Some(&(_, call)) = ctx.calls_or_assignments.last().filter(|(arena, _)| *arena == e.arena.body_id()) else { return };
    let callee = match &e.at(call).expr.kind {
        kind @ (ExprKind::QualifiedAccess { callee, resolved, .. } | ExprKind::Call { callee, resolved, .. }) => {
            let a = resolved.as_deref();
            let is_receiver = a.is_some_and(|a| a.dispatch_receiver == Some(e.id) || a.extension_receiver == Some(e.id) || a.context_arguments.contains(&e.id));
            // The receiver of an implicit invoke can migrate into its arguments.
            let is_invoke_argument = matches!(kind, ExprKind::Call { is_implicit_invoke: true, arguments, .. } if arguments.iter().any(|x| x.expr == e.id))
                || a.and_then(|a| a.argument_mapping.as_ref()).is_some_and(|m| m.iter().any(|x| x.expr == e.id));
            assert!(is_receiver || is_invoke_argument, "inaccessible receiver {:?} is not a receiver of its access {:?}", e.id, call);
            callee
        }
        other => panic!("inaccessible receiver inside {other:?}"),
    };
    let Some(source) = callee_source(callee) else { return };
    reporter.report(source, "INSTANCE_ACCESS_BEFORE_SUPER_CALL", vec!["<this>".to_string()]);
}
