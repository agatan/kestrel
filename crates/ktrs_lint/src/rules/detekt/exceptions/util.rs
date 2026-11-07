//! PSI helpers shared by the exceptions rules: `KtCatchClause` accessors and detekt-psi-utils
//! `AllowedExceptionNamePattern.kt` (detekt-psi-utils/src/main/kotlin/dev/detekt/psi, Copyright
//! detekt contributors, Apache License 2.0; modified: translated to Rust).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;
use crate::rule::FileContext;
use crate::rules::detekt::common::JavaRegex;

/// Nodes of `kind` in the subtree of `root`, `root` included (the scope of PSI's
/// `findDescendantOfType` / `anyDescendantOfType` / `forEachDescendantOfType`, which visit the
/// receiver itself too), in preorder.
pub fn nodes_in<'a>(ctx: &FileContext<'a>, kind: SyntaxKind, root: NodeId) -> &'a [NodeId] {
    let all = ctx.nodes(kind);
    let end = ctx.tree.node(root).subtree_end;
    let lo = all.partition_point(|n| n.0 < root.0);
    let hi = all.partition_point(|n| n.0 < end);
    &all[lo..hi]
}

/// `KtCatchClause.catchParameter`: the single parameter of the catch clause.
pub fn catch_parameter(t: &SyntaxTree, catch: NodeId) -> Option<NodeId> {
    let list = t.first_child_of_kind(catch, VALUE_PARAMETER_LIST)?;
    let mut params = t.children_of_kind(list, VALUE_PARAMETER);
    let first = params.next()?;
    params.next().is_none().then_some(first)
}

/// `KtCatchClause.catchBody` (first expression child).
pub fn catch_body(t: &SyntaxTree, catch: NodeId) -> Option<NodeId> {
    t.first_expression_child(catch)
}

/// `KtThrowExpression.thrownExpression`.
pub fn thrown_expression(t: &SyntaxTree, throw: NodeId) -> Option<NodeId> {
    t.first_expression_child(throw)
}

/// `Entity.atName(declaration)`: the name identifier's range (or the whole declaration), with
/// the declaration as the finding's element.
pub fn report_at_name(ctx: &mut FileContext<'_>, decl: NodeId, message: impl Into<String>) {
    let ident = ctx.tree.node(ctx.tree.name_or_self(decl));
    let (start, end) = (ident.start, ident.end);
    ctx.report_range(decl, start, end, message);
}

/// detekt `KtCatchClause.isAllowedExceptionName(regex)`.
pub fn is_allowed_exception_name(t: &SyntaxTree, catch: NodeId, regex: &JavaRegex) -> bool {
    catch_parameter(t, catch).and_then(|p| t.name(p)).is_some_and(|n| regex.matches(n))
}
