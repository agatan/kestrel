//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! FirWhenSubjectChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FirWhenSubjectChecker`: `when (var x = ...)`, a delegated or destructuring subject, a subject
/// variable without initializer.
pub fn when_subject_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::When { subject_variable: Some(v), .. } = &e.expr.kind else { return };
    let variable = e.arena.decl(*v);
    let DeclKind::Property(p) = &variable.kind else { return };
    let source = variable.source;
    if source.node.is_none() {
        return;
    }
    let tree = ctx.tree;
    let node = NodeId(source.node.0);
    // Only a declared subject (`when (val x = ...)`); upstream's `getChild` searches the whole
    // subtree, which would also find a `var` inside the initializer: the declaration's own
    // children are searched here.
    if tree.kind(node) != K::PROPERTY {
        return;
    }
    let has_child = |kind: K| tree.children(node).any(|n| tree.kind(n) == kind);
    let initializer_source = p.initializer.map(|c| e.at(c.root).expr.source).filter(|s| !s.node.is_none());
    let what = if initializer_source.is_some_and(|s| tree.kind(NodeId(s.node.0)) == K::DESTRUCTURING_DECLARATION) {
        "destructuring declaration"
    } else if has_child(K::VAR_KEYWORD) {
        "var"
    } else if has_child(K::PROPERTY_DELEGATE) {
        "delegated property"
    } else if p.initializer.is_none() {
        "variable without initializer"
    } else {
        return;
    };
    reporter.report(source, "ILLEGAL_DECLARATION_IN_WHEN_SUBJECT", vec![what.into()]);
}
