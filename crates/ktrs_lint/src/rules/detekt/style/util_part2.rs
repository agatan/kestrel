//! Small PSI helpers shared by the style rule ports (part 2).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

/// Whether a node of `kind` is a `KtElement` (composite, non-error node).
pub fn is_kt_element(kind: SyntaxKind) -> bool {
    !kind.is_token() && kind != ERROR_ELEMENT
}

/// PSI `getChildren()`: composite children only.
pub fn psi_children(t: &SyntaxTree, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    t.children(id).filter(move |c| !t.kind(*c).is_token())
}

/// Loop expressions (`KtLoopExpression`).
pub fn is_loop(kind: SyntaxKind) -> bool {
    matches!(kind, FOR | WHILE | DO_WHILE)
}

/// `KtProperty.isLocal` for a PROPERTY node: not top level (file/script block) and not a class
/// member.
pub fn is_local_property(t: &SyntaxTree, property: NodeId) -> bool {
    match t.parent(property) {
        Some(p) => match t.kind(p) {
            KT_FILE | CLASS_BODY => false,
            // Top-level declarations of scripts live in the script's block.
            BLOCK => !t.parent(p).is_some_and(|s| t.kind(s) == SCRIPT),
            _ => true,
        },
        None => false,
    }
}
