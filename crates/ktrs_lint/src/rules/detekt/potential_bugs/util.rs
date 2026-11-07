//! Helpers shared by the potential-bugs rules (KtPsi / psiUtil emulation).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;
use crate::rule::FileContext;

/// Nodes of `kind` in the subtree of `root`, `root` included (the scope of PSI's
/// `findDescendantOfType` / `anyDescendantOfType` / `collectDescendantsOfType`, which visit the
/// receiver itself too), in preorder.
pub fn nodes_in<'a>(ctx: &FileContext<'a>, kind: SyntaxKind, root: NodeId) -> &'a [NodeId] {
    let all = ctx.nodes(kind);
    let end = ctx.tree.node(root).subtree_end;
    let lo = all.partition_point(|n| n.0 < root.0);
    let hi = all.partition_point(|n| n.0 < end);
    &all[lo..hi]
}

/// `Entity.atName(declaration)`: the name identifier's range (or the whole declaration), with
/// the declaration as the finding's element.
pub fn report_at_name(ctx: &mut FileContext<'_>, decl: NodeId, message: impl Into<String>) {
    let ident = ctx.tree.node(ctx.tree.name_or_self(decl));
    let (start, end) = (ident.start, ident.end);
    ctx.report_range(decl, start, end, message);
}

/// `KtClassOrObject` kinds (`KtEnumEntry` is a `KtClass`).
pub const CLASS_OR_OBJECT: &[SyntaxKind] = &[CLASS, OBJECT_DECLARATION, ENUM_ENTRY];

/// psiUtil `KtClassOrObject.getSuperNames()`: referenced names of the user-typed super types.
pub fn super_names(t: &SyntaxTree, class: NodeId) -> impl Iterator<Item = &str> + '_ {
    t.super_type_list_entries(class).into_iter().filter_map(|e| {
        let type_element = t.super_type_entry_type_reference(e).and_then(|tr| t.type_element(tr))?;
        (t.kind(type_element) == USER_TYPE).then(|| t.user_type_referenced_name(type_element)).flatten()
    })
}

/// psiUtil `KtClassOrObject.findFunctionByName(name)`: the first function in the class body
/// with that name.
pub fn find_function_by_name(t: &SyntaxTree, class: NodeId, name: &str) -> Option<NodeId> {
    t.body_declarations(class).into_iter().find(|d| t.kind(*d) == FUN && t.name(*d) == Some(name))
}

/// psiUtil `KtSimpleNameExpression.getReceiverExpression()` for the callee name of `call`:
/// the receiver of the qualified expression `call` is the selector of.
pub fn call_receiver_expression(t: &SyntaxTree, call: NodeId) -> Option<NodeId> {
    let q = t.parent(call).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION))?;
    t.receiver_expression(q).filter(|r| *r != call)
}
