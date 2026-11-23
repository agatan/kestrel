//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirPropertyFieldTypeChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust.
//!
//! Business concept: an explicit backing field (`val items: List<T> field = mutableListOf()`)
//! exposes the property under a wider type than the field it stores.

use ktrs_sema::hir::{DeclKind, Modifiers, SrcKind};
use ktrs_sema::typesystem::checker::TypeCheckerState;
use ktrs_sema::typesystem::{AbstractTypeChecker, NoHooks};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::expression::type_mismatch::code_root;

/// `FirPropertyFieldTypeChecker`.
pub fn property_field_type_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let Some(field_id) = p.backing_field else { return };
    let field = d.arena.decl(field_id);
    // `hasExplicitBackingField`.
    let DeclKind::BackingField { is_default: false, type_ref, .. } = &field.kind else { return };
    if let Some(initializer) = p.initializer {
        if let Some(root) = code_root(ctx, d.arena, initializer) {
            reporter.report(root.expr.source, "PROPERTY_INITIALIZER_WITH_EXPLICIT_FIELD_DECLARATION", vec![]);
        }
    }
    if p.is_var {
        reporter.report(d.decl.source, "VAR_PROPERTY_WITH_EXPLICIT_BACKING_FIELD", vec![]);
    }
    // The resolved type ref of a body arena (local classes), else the field symbol's type.
    let field_type = d.arena.type_ref(*type_ref).ty.or_else(|| match ctx.symbol_of(d.arena, field_id) {
        Some(Sym::Callable(f)) => f.data().return_type.get().copied(),
        _ => None,
    });
    if field.modifiers.has(Modifiers::LATEINIT) && field_type.is_some_and(|t| ctx.with_types(|c| c.can_be_null(t, false))) {
        reporter.report(field.source, "LATEINIT_NULLABLE_BACKING_FIELD", vec![]);
    }
    if p.delegate.is_some() {
        reporter.report(field.source, "BACKING_FIELD_FOR_DELEGATED_PROPERTY", vec![]);
    } else if let Some(getter) = p.getter {
        let getter = d.arena.decl(getter);
        if getter.source.kind == SrcKind::Real && !getter.source.node.is_none() {
            reporter.report(getter.source, "PROPERTY_WITH_EXPLICIT_FIELD_AND_ACCESSORS", vec![]);
        }
    }
    let (Some(field_type), Some(property_type)) = (field_type, d.callable().and_then(|c| c.data().return_type.get().copied())) else { return };
    // An error type is reported where it arises. (The explicit field type of a member of a
    // local class is not resolved here: its symbol's type is an error.)
    if field_type.is_error() {
        return;
    }
    // A property whose type could not be determined (no type, no expression-bodied getter): the
    // field type is not a subtype of the error type.
    if property_type.is_error() {
        reporter.report(d.decl.source, "INCONSISTENT_BACKING_FIELD_TYPE", vec![]);
        return;
    }
    if field_type == property_type {
        reporter.report(field.source, "REDUNDANT_EXPLICIT_BACKING_FIELD", vec![]);
    } else if !ctx.with_types(|c| AbstractTypeChecker::is_subtype_of(&mut TypeCheckerState::new(c, false, false, false, NoHooks), field_type, property_type)) {
        reporter.report(d.decl.source, "INCONSISTENT_BACKING_FIELD_TYPE", vec![]);
    }
}
