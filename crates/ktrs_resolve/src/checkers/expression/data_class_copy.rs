//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {expression/FirDataClassCopyUsageWillBecomeInaccessibleChecker,
//! declaration/FirDataClassNonPublicConstructorChecker}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. Only data classes declared in sources are
//! checked (their primary constructor is known).

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::symbols::{status_flags, CallableKind, CallableSymbol, ClassSymbol, Origin, SyntheticKind};

use ktrs_sema::hir::{ClassKind, Visibility};

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, DataClassCopyRespectsConstructorVisibility};
use crate::checkers::helpers::is_member_visible;

/// `FirDataClassCopyUsageWillBecomeInaccessibleChecker`.
pub fn data_class_copy_usage_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. }) = &e.expr.kind else { return };
    let (copy, source) = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(copy), source, .. } => (*copy, source),
        Reference::ResolvedError(e) => match e.symbol {
            ResolvedSymbol::Callable(copy) => (copy, &e.source),
            _ => return,
        },
        _ => return,
    };
    let copy = crate::member_scopes::original_or_self(copy);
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

/// `FirDataClassNonPublicConstructorChecker`: a non-public primary constructor of a data class is
/// exposed by `copy` until `DataClassCopyRespectsConstructorVisibility`.
pub fn data_class_non_public_constructor_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if supports(ctx.language(), DataClassCopyRespectsConstructorVisibility) {
        return;
    }
    let Some(Sym::Class(class)) = d.symbol else { return };
    if ctx.r.class_kind(class) != Some(ClassKind::Class) || !ctx.r.class_status(class).has(status_flags::DATA) {
        return;
    }
    let Some(constructor) = primary_constructor(ctx, class) else { return };
    if constructor.data().status.get().expect("constructor status").visibility == Visibility::Public {
        return;
    }
    let annotated = class.data().annotations.get().is_some_and(|a| {
        a.iter().any(|x| x.class_id == ktrs_sema::class_id!("kotlin/ConsistentCopyVisibility") || x.class_id == ktrs_sema::class_id!("kotlin/ExposedCopyVisibility"))
    });
    if annotated {
        return;
    }
    let Origin::Source { file, decl, .. } = constructor.data().origin else { return };
    reporter.report_deprecation(ctx.r.hir_file(file).decl(decl).source, "DATA_CLASS_COPY_VISIBILITY_WILL_BE_CHANGED", vec![], ctx.language());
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

/// `FirCallableSymbol.isDataClassCopy(containingClass)` (PrivateToThisUtils.kt): the generated
/// `copy` of the data class `class`.
pub(crate) fn is_data_class_copy_of(ctx: &CheckerContext<'_>, symbol: CallableSymbol, class: ClassSymbol) -> bool {
    let copy = crate::member_scopes::unwrap_substitution_overrides(symbol);
    copy.name().as_str() == "copy"
        && copy.kind() == CallableKind::Function
        && ctx.r.class_kind(class) == Some(ClassKind::Class)
        && copy.data().dispatch_class == Some(class.class_id())
        && is_data_class_copy(ctx, copy, class)
}

/// The primary constructor of a source class.
fn primary_constructor(ctx: &CheckerContext<'_>, class: ClassSymbol) -> Option<CallableSymbol> {
    let members = class.data().members.get()?;
    members.constructors.iter().copied().find(|c| match c.data().origin {
        Origin::Source { file, decl, .. } => matches!(&ctx.r.hir_file(file).decl(decl).kind, DeclKind::Constructor(k) if k.is_primary),
        _ => false,
    })
}
