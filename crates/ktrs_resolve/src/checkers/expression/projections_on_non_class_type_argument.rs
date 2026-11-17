//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirProjectionsOnNonClassTypeArgumentChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.

use ktrs_sema::hir::{ExprKind, TypeProjectionRef};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::positioning::Strategy;

/// `FirProjectionsOnNonClassTypeArgumentChecker`: `foo<out Int>()`, `Box<*>()`. A qualifier
/// (`Box<*>::class`) is no qualified access any more and keeps its projections.
pub fn projections_on_non_class_type_argument_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::QualifiedAccess { type_arguments, .. } | ExprKind::Call { type_arguments, .. } | ExprKind::CallableReference { type_arguments, .. }) = &e.expr.kind else { return };
    for argument in type_arguments {
        match argument {
            TypeProjectionRef::Star(source) => reporter.report(*source, "PROJECTION_ON_NON_CLASS_TYPE_ARGUMENT", vec![]),
            // On the variance modifier.
            TypeProjectionRef::In(_, source) | TypeProjectionRef::Out(_, source) => reporter.report_positioned(*source, "PROJECTION_ON_NON_CLASS_TYPE_ARGUMENT", vec![], Strategy::VarianceModifier),
            TypeProjectionRef::Invariant(..) | TypeProjectionRef::Placeholder(_) => {}
        }
    }
}
