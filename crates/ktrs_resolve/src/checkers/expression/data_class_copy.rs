//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirDataClassCopyUsageWillBecomeInaccessibleChecker.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. Only data classes declared in sources are
//! checked (their primary constructor is known).

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::symbols::{status_flags, CallableKind, CallableSymbol, ClassSymbol, Origin, SyntheticKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::is_member_visible;

/// `FirDataClassCopyUsageWillBecomeInaccessibleChecker`.
pub fn data_class_copy_usage_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. }) = &e.expr.kind else { return };
    let (Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(copy), source, .. } | Reference::ResolvedError { symbol: ResolvedSymbol::Callable(copy), source, .. }) = callee else {
        return;
    };
    let copy = crate::member_scopes::original_or_self(*copy);
    if copy.name().as_str() != "copy" || copy.kind() != CallableKind::Function {
        return;
    }
    let Some(class) = copy.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    if !is_data_class_copy(ctx, copy, class) {
        return;
    }
    let Some(constructor) = primary_constructor(ctx, class) else { return };
    if !is_member_visible(ctx, copy) {
        return;
    }
    if !is_member_visible(ctx, constructor) {
        reporter.report_deprecation(*source, "DATA_CLASS_INVISIBLE_COPY_USAGE", vec![], ctx.language());
    }
}

/// `isDataClassCopy`: the generated `copy` of a data class.
fn is_data_class_copy(ctx: &CheckerContext<'_>, copy: CallableSymbol, class: ClassSymbol) -> bool {
    if !ctx.r.class_status(class).has(status_flags::DATA) {
        return false;
    }
    match copy.data().origin {
        Origin::Synthetic { kind: SyntheticKind::DataClassMember, .. } => true,
        Origin::Source { file, decl, .. } => ctx.r.hir_file(file).decl(decl).origin == ktrs_sema::hir::DeclOrigin::DataClassMember,
        _ => false,
    }
}

/// The primary constructor of a source class.
fn primary_constructor(ctx: &CheckerContext<'_>, class: ClassSymbol) -> Option<CallableSymbol> {
    let members = class.data().members.get()?;
    members.constructors.iter().copied().find(|c| match c.data().origin {
        Origin::Source { file, decl, .. } => matches!(&ctx.r.hir_file(file).decl(decl).kind, DeclKind::Constructor(k) if k.is_primary),
        _ => false,
    })
}
