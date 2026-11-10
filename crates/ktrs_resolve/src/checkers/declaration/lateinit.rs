//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirInapplicableLateinitChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. `LateinitVals` (experimental, no release enables it) is not modeled: a
//! `lateinit val` is never supported.

use ktrs_sema::hir::{DeclKind, Modality, Modifiers};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::status_flags as sf;
use ktrs_sema::typesystem::type_utils;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::{class_symbol, fully_expanded};

/// `FirInapplicableLateinitChecker`.
pub fn inapplicable_lateinit_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    if !d.decl.modifiers.has(Modifiers::LATEINIT) {
        return;
    }
    let Some(symbol) = d.callable() else { return };
    let Some(ty) = symbol.data().return_type.get().copied() else { return };
    if ty.is_error() {
        return;
    }
    let mut report = |target: &str| reporter.report(d.decl.source, "INAPPLICABLE_LATEINIT_MODIFIER", vec![target.to_string()]);
    let is_local = p.is_local;
    if !p.is_var {
        report("is allowed only on mutable properties");
    }
    if p.initializer.is_some() {
        report(if is_local { "is not allowed on local variables with initializer" } else { "is not allowed on properties with initializer" });
    }
    if p.delegate.is_some() {
        report("is not allowed on delegated properties");
    }
    if ctx.with_types(|t| t.can_be_null(ty, false)) {
        report("is not allowed on properties of a type with nullable upper bound");
    }
    if type_utils::is_primitive(ty) {
        report(if is_local { "is not allowed on local variables of primitive types" } else { "is not allowed on properties of primitive types" });
    }
    let custom = |a: Option<ktrs_sema::hir::DeclId>| a.is_some_and(|a| matches!(&d.arena.decl(a).kind, DeclKind::PropertyAccessor(acc) if !acc.is_default));
    if p.backing_field.is_some_and(|b| matches!(d.arena.decl(b).kind, DeclKind::BackingField { is_default: false, .. })) {
        report("must be moved to the field declaration");
    }
    if (custom(p.getter) || custom(p.setter)) && p.delegate.is_none() {
        report("is not allowed on properties with a custom getter or setter");
    }
    if p.receiver.is_some() {
        report("is not allowed on extension properties");
    }
    if !p.context_parameters.is_empty() {
        report("is not allowed on properties with context parameters");
    }
    if symbol.data().status.get().is_some_and(|s| s.modality == Modality::Abstract) {
        report("is not allowed on abstract properties");
    }
    if class_symbol(ctx, ty).is_some_and(|c| c.data().status.get().is_some_and(|s| s.has(sf::VALUE_CLASS))) {
        let variables = if is_local { "local variables" } else { "properties" };
        let unsigned = fully_expanded(ctx, ty).lower_bound_if_flexible().class_id().is_some_and(|c| standard_class_ids().is_unsigned_type(c));
        if unsigned {
            report(&format!("is not allowed on {variables} of unsigned types"));
        } else {
            report(&format!("is not allowed on {variables} of inline class types"));
        }
    }
}
