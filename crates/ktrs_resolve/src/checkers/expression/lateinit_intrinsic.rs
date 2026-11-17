//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirLateinitIntrinsicApplicabilityChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. The intrinsic is recognised by its callable id (`kotlin.isInitialized`, the
//! only property whose receiver is `@AccessibleLateinitPropertyLiteral`).

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::symbols::{status_flags, CallableKind, Origin};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};

/// `FirLateinitIntrinsicApplicabilityChecker`.
pub fn lateinit_intrinsic_applicability_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(property), source, .. }, resolved, .. } = &e.expr.kind else { return };
    if property.name().as_str() != "isInitialized" || property.kind() != CallableKind::Property {
        return;
    }
    let original = crate::member_scopes::original_or_self(*property);
    if original.data().id.class.is_some() || original.data().id.package != ktrs_sema::name::FqName::parse("kotlin") {
        return;
    }
    let extension_receiver = resolved.as_deref().and_then(|r| r.extension_receiver).map(|r| e.at(r));
    let Some(ExprKind::CallableReference { callee, .. }) = extension_receiver.map(|r| &r.expr.kind) else {
        reporter.report(*source, "LATEINIT_INTRINSIC_CALL_ON_NON_LITERAL", vec![]);
        return;
    };
    // `toResolvedVariableSymbol()`
    let variable = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } if c.kind() != CallableKind::Function && c.kind() != CallableKind::Constructor => *c,
        _ => return,
    };
    if !crate::calls::symbol_utils::status(variable).has(status_flags::LATEINIT) {
        reporter.report(*source, "LATEINIT_INTRINSIC_CALL_ON_NON_LATEINIT", vec![]);
        return;
    }
    // The property must be declared in one of the outer lexical scopes (its class or file).
    let accessible = match crate::member_scopes::original_or_self(variable).data().dispatch_class {
        Some(class) => ctx.containing_declarations.iter().any(|c| matches!(c.symbol, Some(Sym::Class(k)) if k.class_id() == class)),
        None => matches!(variable.data().origin, Origin::Source { file, .. } | Origin::Local { file, .. } if file == ctx.file.id),
    };
    if !accessible {
        reporter.report(*source, "LATEINIT_INTRINSIC_CALL_ON_NON_ACCESSIBLE_PROPERTY", vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(variable))]);
        return;
    }
    let closest = ctx.containing_declarations.last();
    let in_inline = closest.is_some_and(|c| {
        matches!(c.decl.kind, DeclKind::Function(_)) && matches!(c.symbol, Some(Sym::Callable(f)) if crate::calls::symbol_utils::status(f).has(status_flags::INLINE))
    });
    if in_inline {
        reporter.report(*source, "LATEINIT_INTRINSIC_CALL_IN_INLINE_FUNCTION", vec![]);
    }
}
