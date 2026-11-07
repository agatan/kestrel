//! Typed view over the CST mirroring the Kotlin PSI classes (`org.jetbrains.kotlin.psi.Kt*`).
//!
//! Port of the navigation accessors of compiler/psi/psi-api/src/org/jetbrains/kotlin/psi/*.kt(.java)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; mutation APIs, stubs and
//! references are not ported.
//!
//! Every PSI class becomes a `Copy` newtype over a [`NodeId`] (`KtNamedFunction(NodeId)`), created
//! with `cast(tree, node)`. Accessors keep the PSI names in snake_case and take the tree
//! explicitly: `function.body_expression(tree)` is `KtNamedFunction.getBodyExpression()`.
//! Where PSI would throw on malformed trees (`getOperationReference()`, `getDelegationCall()`,
//! ...) the accessors return `Option`.
//!
//! PSI interfaces that cover several node types (`KtExpression`, `KtDeclaration`,
//! `KtClassOrObject`, `KtQualifiedExpression`, ...) are newtypes accepting all the node types
//! whose PSI class implements the interface.

mod declarations;
mod expressions;
mod misc;
mod types;

pub use declarations::*;
pub use expressions::*;
pub use misc::*;
pub use types::*;

use crate::kind::SyntaxKind::{self, *};
use crate::tree::{NodeId, SyntaxTree};

/// A typed CST node (the PSI class of a node).
pub trait AstNode: Copy + 'static {
    fn can_cast(kind: SyntaxKind) -> bool;
    fn node(self) -> NodeId;

    #[inline]
    fn cast(tree: &SyntaxTree, node: NodeId) -> Option<Self>
    where
        Self: Sized,
    {
        if Self::can_cast(tree.kind(node)) {
            Some(Self::from_node_unchecked(node))
        } else {
            None
        }
    }
    fn from_node_unchecked(node: NodeId) -> Self;

    #[inline]
    fn kind(self, tree: &SyntaxTree) -> SyntaxKind {
        tree.kind(self.node())
    }
    #[inline]
    fn text(self, tree: &SyntaxTree) -> &str {
        tree.node_text(self.node())
    }
    /// `PsiElement.getParent()`.
    #[inline]
    fn parent(self, tree: &SyntaxTree) -> Option<NodeId> {
        tree.parent(self.node())
    }
}

macro_rules! ast_node {
    ($(#[$m:meta])* $name:ident: $($kind:ident)|+) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
        pub struct $name(pub NodeId);
        impl $crate::ast::AstNode for $name {
            #[inline]
            fn can_cast(kind: $crate::kind::SyntaxKind) -> bool {
                matches!(kind, $($crate::kind::SyntaxKind::$kind)|+)
            }
            #[inline]
            fn node(self) -> $crate::tree::NodeId {
                self.0
            }
            #[inline]
            fn from_node_unchecked(node: $crate::tree::NodeId) -> Self {
                $name(node)
            }
        }
    };
}
pub(crate) use ast_node;

// ------------------------------------------------------------------------------- kind sets

/// Node types whose PSI class implements `KtDeclaration`.
pub const fn is_declaration_kind(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        CLASS
            | FUN
            | PROPERTY
            | DESTRUCTURING_DECLARATION
            | DESTRUCTURING_DECLARATION_ENTRY
            | OBJECT_DECLARATION
            | TYPEALIAS
            | ENUM_ENTRY
            | CLASS_INITIALIZER
            | SCRIPT_INITIALIZER
            | SECONDARY_CONSTRUCTOR
            | PRIMARY_CONSTRUCTOR
            | TYPE_PARAMETER
            | VALUE_PARAMETER
            | PROPERTY_ACCESSOR
            | BACKING_FIELD
            | SCRIPT
            | FUNCTION_LITERAL
    )
}

/// Node types whose PSI class implements `KtExpression` (declarations included, as in PSI).
pub const fn is_expression_kind(kind: SyntaxKind) -> bool {
    is_declaration_kind(kind)
        || matches!(
            kind,
            CONSTRUCTOR_CALLEE
                | CONSTRUCTOR_DELEGATION_REFERENCE
                | NULL
                | BOOLEAN_CONSTANT
                | FLOAT_CONSTANT
                | CHARACTER_CONSTANT
                | INTEGER_CONSTANT
                | STRING_TEMPLATE
                | PARENTHESIZED
                | RETURN
                | THROW
                | CONTINUE
                | BREAK
                | IF
                | TRY
                | FOR
                | WHILE
                | DO_WHILE
                | BLOCK
                | LAMBDA_EXPRESSION
                | ANNOTATED_EXPRESSION
                | REFERENCE_EXPRESSION
                | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION
                | OPERATION_REFERENCE
                | LABEL
                | THIS_EXPRESSION
                | SUPER_EXPRESSION
                | BINARY_EXPRESSION
                | BINARY_WITH_TYPE
                | IS_EXPRESSION
                | PREFIX_EXPRESSION
                | POSTFIX_EXPRESSION
                | LABELED_EXPRESSION
                | CALL_EXPRESSION
                | ARRAY_ACCESS_EXPRESSION
                | DOT_QUALIFIED_EXPRESSION
                | CALLABLE_REFERENCE_EXPRESSION
                | CLASS_LITERAL_EXPRESSION
                | SAFE_ACCESS_EXPRESSION
                | ERROR_SAFE_ACCESS_EXPRESSION
                | OBJECT_LITERAL
                | WHEN
                | COLLECTION_LITERAL_EXPRESSION
        )
}

/// `KtTokenSets.TYPE_ELEMENT_TYPES`.
pub const fn is_type_element_kind(kind: SyntaxKind) -> bool {
    matches!(kind, USER_TYPE | NULLABLE_TYPE | FUNCTION_TYPE | DYNAMIC_TYPE | INTERSECTION_TYPE | UNION_TYPE)
}

// ------------------------------------------------------------------------------- tree helpers

/// `findChildByType(kind)`.
#[inline]
pub(crate) fn child(t: &SyntaxTree, n: NodeId, kind: SyntaxKind) -> Option<NodeId> {
    t.children(n).find(|c| t.kind(*c) == kind)
}

/// `findChildrenByType(kind)`.
#[inline]
pub(crate) fn children(t: &SyntaxTree, n: NodeId, kind: SyntaxKind) -> impl Iterator<Item = NodeId> + '_ {
    t.children(n).filter(move |c| t.kind(*c) == kind)
}

#[inline]
pub(crate) fn has_child(t: &SyntaxTree, n: NodeId, kind: SyntaxKind) -> bool {
    child(t, n, kind).is_some()
}

/// `findChildByClass(T)`.
#[inline]
pub(crate) fn child_cast<T: AstNode>(t: &SyntaxTree, n: NodeId) -> Option<T> {
    t.children(n).find(|c| T::can_cast(t.kind(*c))).map(T::from_node_unchecked)
}

/// `findChildrenByClass(T)`.
#[inline]
pub(crate) fn children_cast<T: AstNode>(t: &SyntaxTree, n: NodeId) -> impl Iterator<Item = T> + '_ {
    t.children(n).filter(move |c| T::can_cast(t.kind(*c))).map(T::from_node_unchecked)
}

/// Siblings after `n` (exclusive), in order.
pub(crate) fn next_siblings(t: &SyntaxTree, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let parent = t.parent(n);
    let start = t.node(n).subtree_end;
    let end = parent.map(|p| t.node(p).subtree_end).unwrap_or(start);
    let nodes = t.nodes();
    let mut next = start;
    std::iter::from_fn(move || {
        if next >= end {
            return None;
        }
        let id = next;
        next = nodes[id as usize].subtree_end;
        Some(NodeId(id))
    })
}

/// `PsiTreeUtil.getPrevSiblingOfType(n, T)`: the nearest preceding sibling castable to `T`.
pub(crate) fn last_before_cast<T: AstNode>(t: &SyntaxTree, n: NodeId) -> Option<T> {
    let parent = t.parent(n)?;
    let mut found = None;
    for c in t.children(parent) {
        if c == n {
            break;
        }
        if T::can_cast(t.kind(c)) {
            found = Some(c);
        }
    }
    found.map(T::from_node_unchecked)
}

/// `PsiTreeUtil.getNextSiblingOfType(findChildByType(kind), T)`.
pub(crate) fn next_sibling_cast_after<T: AstNode>(t: &SyntaxTree, n: NodeId, kind: SyntaxKind) -> Option<T> {
    let anchor = child(t, n, kind)?;
    next_siblings(t, anchor).find(|c| T::can_cast(t.kind(*c))).map(T::from_node_unchecked)
}

/// `KtPsiUtil.unquoteIdentifier`.
pub fn unquote_identifier(quoted: &str) -> &str {
    if !quoted.contains('`') {
        return quoted;
    }
    if quoted.len() >= 2 && quoted.starts_with('`') && quoted.ends_with('`') {
        &quoted[1..quoted.len() - 1]
    } else {
        quoted
    }
}

/// `KtPsiUtil.unquoteIdentifierOrFieldReference`.
pub fn unquote_identifier_or_field_reference(quoted: &str) -> &str {
    if !quoted.contains('`') {
        return quoted;
    }
    if let Some(rest) = quoted.strip_prefix('$') {
        return unquote_identifier(rest);
    }
    unquote_identifier(quoted)
}

/// Generic PSI element (`KtElement`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct KtElement(pub NodeId);

impl AstNode for KtElement {
    #[inline]
    fn can_cast(kind: SyntaxKind) -> bool {
        !kind.is_token()
    }
    #[inline]
    fn node(self) -> NodeId {
        self.0
    }
    #[inline]
    fn from_node_unchecked(node: NodeId) -> Self {
        KtElement(node)
    }
}

#[cfg(test)]
mod tests;
