//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirObjectConstructorChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust; the visitor is a recursive walk over the resolved delegated constructor call.

use ktrs_sema::hir::{ClassKind, DeclKind, ExprKind, Reference, Source, ThisOwner};
use ktrs_sema::symbols::ClassSymbol;

use crate::checkers::collector::for_each_child;
use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter};
use crate::checkers::expression::type_mismatch::code_root;
use crate::checkers::helpers::fully_expanded;

/// `FirObjectConstructorChecker`: an object nested in its own superclass refers to itself in
/// the arguments of its super constructor call (KT-25289).
pub fn object_constructor_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind != ClassKind::Object {
        return;
    }
    let Some(object) = d.class() else { return };
    // `getSuperClassSymbolOrAny() == getContainingClassSymbol()`.
    let Some(outer) = object.class_id().outer() else { return };
    let super_class = object.data().supertypes.get().and_then(|s| {
        s.iter().filter_map(|t| fully_expanded(ctx, *t).class_id()).find(|id| ctx.r.class_like(ctx.session, *id).is_some_and(|c| ctx.r.class_kind(c) != Some(ClassKind::Interface)))
    });
    if super_class != Some(outer) {
        return;
    }
    let primary = k.declarations.iter().find_map(|&id| match &d.arena.decl(id).kind {
        DeclKind::Constructor(c) if c.is_primary => Some(c),
        _ => None,
    });
    let Some(call) = primary.and_then(|c| c.delegated_call).and_then(|code| code_root(ctx, d.arena, code)) else { return };
    visit(object, &call, call.expr.source, reporter);
}

/// `objectRefVisitor`; `parent`: the source of the access an implicit receiver belongs to.
fn visit(object: ClassSymbol, e: &ExprNode<'_>, parent: Source, reporter: &mut Reporter<'_>) {
    let source = if e.expr.source.node.is_none() { parent } else { e.expr.source };
    match &e.expr.kind {
        // The type of the object (`Bar.Companion::class`) and references to its functions
        // (`Bar.Companion::foo`) are allowed; object expressions are not checked (KT-66754).
        ExprKind::AnonymousObject(_) | ExprKind::GetClass { .. } | ExprKind::CallableReference { .. } => return,
        ExprKind::QualifiedAccess { callee: Reference::BoundThis(this), .. } => {
            if matches!(this.bound, Some(ThisOwner::Class(c)) if c == object) {
                reporter.report(source, "SELF_CALL_IN_NESTED_OBJECT_CONSTRUCTOR_ERROR", vec![]);
            }
        }
        ExprKind::ResolvedQualifier(q) => {
            if q.symbol == Some(object) || q.accessed_object == Some(object) {
                reporter.report(source, "SELF_CALL_IN_NESTED_OBJECT_CONSTRUCTOR_ERROR", vec![]);
            }
        }
        _ => {}
    }
    for_each_child(&e.expr.kind, &mut |c| visit(object, &e.at(c), source, reporter));
    // The body of a lambda argument.
    if let ExprKind::AnonymousFunction(f) = &e.expr.kind {
        if let DeclKind::AnonymousFunction(function) = &e.arena.decl(*f).kind {
            if let Some(body) = function.body {
                visit(object, &e.at(body.root), source, reporter);
            }
        }
    }
}
