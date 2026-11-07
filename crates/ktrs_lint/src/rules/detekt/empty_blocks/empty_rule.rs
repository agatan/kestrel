//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyRule.kt and
//! internal/ContainsComments.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Shared logic of the `Empty*` rules: the default description/message and the "empty block"
//! check (`addFindingIfBlockExprIsEmpty`).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::rule::{FileContext, RuleMeta};

pub const DEFAULT_DESCRIPTION: &str = "Empty block of code detected. As they serve no purpose they should be removed.";
pub const DEFAULT_MESSAGE: &str = "This empty block of code can be removed.";

/// Metadata of an `EmptyRule`; every rule of the set is active by default.
pub fn meta(id: &'static str, description: &'static str) -> RuleMeta {
    RuleMeta { id, rule_set: "empty-blocks", description, active_by_default: true, requires_types: false, autocorrect: false }
}

/// `PsiElement.hasCommentInside()`: a direct comment child (`getChildrenOfType<PsiComment>()`).
pub fn has_comment_inside(t: &SyntaxTree, id: NodeId) -> bool {
    t.children(id).any(|c| t.kind(c).is_comment())
}

/// `KtClassOrObject.hasCommentInside()`.
pub fn class_has_comment_inside(t: &SyntaxTree, class: NodeId) -> bool {
    t.first_child_of_kind(class, CLASS_BODY).is_some_and(|b| has_comment_inside(t, b))
}

/// `checkBlockExpr`: `expr` is a block without PSI children (composite nodes) and without
/// comments. detekt's `skipIfCommented` variant (`addFindingIfBlockExprIsEmptyAndNotCommented`)
/// reaches the same verdict, so there is a single check.
pub fn is_empty_block(t: &SyntaxTree, expr: NodeId) -> bool {
    t.kind(expr) == BLOCK && !t.children(expr).any(|c| !t.kind(c).is_token()) && !has_comment_inside(t, expr)
}

/// `addFindingIfBlockExprIsEmpty()` on an optional expression.
pub fn report_if_empty_block(ctx: &mut FileContext<'_>, expr: Option<NodeId>, message: &str) {
    if let Some(e) = expr.filter(|e| is_empty_block(ctx.tree, *e)) {
        ctx.report(e, message);
    }
}

/// `checkThenBodyForLoneSemicolon`: the `if` expression's next sibling is a `;` token (an
/// `if (c);` / `else;` without a body leaves the `;` right after the IF node).
pub fn is_followed_by_lone_semicolon(t: &SyntaxTree, if_: NodeId) -> bool {
    t.next_sibling(if_).is_some_and(|n| t.kind(n) == SEMICOLON)
}
