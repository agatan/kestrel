//! ktlint `ASTNodeExtension` semantics over the flat CST.
//!
//! Port of ktlint-rule-engine-core/src/main/kotlin/com/pinterest/ktlint/rule/engine/core/api/ASTNodeExtension.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Naming: helpers prefixed with `kt_` follow ktlint's definitions where they differ from the
//! plain IntelliJ navigation in `nav.rs`:
//! - `kt_prev_leaf`/`kt_next_leaf` (ktlint `prevLeaf`/`nextLeaf` properties) skip zero-length
//!   leaves (empty composite nodes), and `kt_next_leaf` of a composite node is its *first* leaf.
//! - `leaves_after`/`leaves_before` follow Kotlin's `ASTNode.leaves(forward)` (psiUtils, based on
//!   `TreeUtil.nextLeaf`): tokens strictly after/before the node's subtree, empty composites
//!   skipped.
//!
//! Lengths and columns are measured in UTF-16 code units like Kotlin `String.length`.

use crate::kind::SyntaxKind::{self, *};
use crate::tree::{NodeId, SyntaxTree};

/// `KtTokenSets.DECLARATION_TYPES`.
pub const DECLARATION_TYPES: &[SyntaxKind] =
    &[CLASS, OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, CLASS_INITIALIZER, SECONDARY_CONSTRUCTOR, ENUM_ENTRY];

/// UTF-16 length of `s` (Kotlin `String.length`).
#[inline]
pub fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

impl SyntaxTree {
    #[inline]
    pub fn text_len(&self, id: NodeId) -> u32 {
        let n = self.node(id);
        n.end - n.start
    }

    #[inline]
    pub fn start(&self, id: NodeId) -> u32 {
        self.node(id).start
    }

    #[inline]
    pub fn end(&self, id: NodeId) -> u32 {
        self.node(id).end
    }

    /// `textContains(c)`.
    #[inline]
    pub fn text_contains(&self, id: NodeId, c: char) -> bool {
        self.node_text(id).contains(c)
    }

    /// `isWhiteSpace20`.
    #[inline]
    pub fn is_white_space(&self, id: NodeId) -> bool {
        self.kind(id) == WHITE_SPACE
    }

    /// `isWhiteSpaceWithNewline20`.
    #[inline]
    pub fn is_white_space_with_newline(&self, id: NodeId) -> bool {
        self.kind(id) == WHITE_SPACE && self.text_contains(id, '\n')
    }

    /// `isWhiteSpaceWithoutNewline20`.
    #[inline]
    pub fn is_white_space_without_newline(&self, id: NodeId) -> bool {
        self.kind(id) == WHITE_SPACE && !self.text_contains(id, '\n')
    }

    /// `isPartOfComment20` (comments are single tokens in this tree, KDoc included).
    #[inline]
    pub fn is_part_of_comment(&self, id: NodeId) -> bool {
        self.kind(id).is_comment()
    }

    /// `isCode`: neither whitespace nor (part of) a comment.
    #[inline]
    pub fn is_code(&self, id: NodeId) -> bool {
        !self.kind(id).is_trivia()
    }

    /// `isDeclaration20`.
    #[inline]
    pub fn is_declaration(&self, id: NodeId) -> bool {
        DECLARATION_TYPES.contains(&self.kind(id))
    }

    /// `isPartOf(elementType)`: `id` or one of its ancestors has `kind`.
    pub fn is_part_of(&self, id: NodeId, kind: SyntaxKind) -> bool {
        self.kind(id) == kind || self.ancestor_of_kind(id, kind).is_some()
    }

    /// `isPartOf(tokenSet)` for an arbitrary set of kinds.
    pub fn is_part_of_any(&self, id: NodeId, kinds: &[SyntaxKind]) -> bool {
        kinds.contains(&self.kind(id)) || self.ancestors(id).any(|a| kinds.contains(&self.kind(a)))
    }

    /// `isPartOfString20`.
    pub fn is_part_of_string(&self, id: NodeId) -> bool {
        self.ancestor_of_kind(id, STRING_TEMPLATE).is_some()
    }

    /// `parent(predicate)`: closest strict ancestor matching `pred`.
    pub fn parent_matching(&self, id: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
        self.ancestors(id).find(|a| pred(*a))
    }

    /// `prevSibling(predicate)`.
    pub fn prev_sibling_matching(&self, id: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
        let parent = self.parent(id)?;
        let mut found = None;
        for c in self.children(parent) {
            if c == id {
                return found;
            }
            if pred(c) {
                found = Some(c);
            }
        }
        None
    }

    /// `nextSibling(predicate)`.
    pub fn next_sibling_matching(&self, id: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
        let mut cur = self.next_sibling(id);
        while let Some(c) = cur {
            if pred(c) {
                return Some(c);
            }
            cur = self.next_sibling(c);
        }
        None
    }

    /// `findChildByType(kind)` (alias of `first_child_of_kind`).
    #[inline]
    pub fn find_child(&self, id: NodeId, kind: SyntaxKind) -> Option<NodeId> {
        self.first_child_of_kind(id, kind)
    }

    /// `findChildByTypeRecursively(kind)`: first descendant (preorder, excluding `id`) of `kind`.
    pub fn find_descendant(&self, id: NodeId, kind: SyntaxKind) -> Option<NodeId> {
        self.descendants(id).find(|d| self.kind(*d) == kind)
    }

    /// `hasModifier(kind)`: the node's MODIFIER_LIST child contains a `kind` token.
    pub fn has_modifier(&self, id: NodeId, kind: SyntaxKind) -> bool {
        self.find_child(id, MODIFIER_LIST).is_some_and(|ml| self.children(ml).any(|c| self.kind(c) == kind))
    }

    /// `afterCodeSibling(kind)`.
    pub fn after_code_sibling(&self, id: NodeId, kind: SyntaxKind) -> bool {
        self.prev_sibling_matching(id, |s| self.is_code(s) && self.kind(s) == kind).is_some()
    }

    /// `beforeCodeSibling(kind)`.
    pub fn before_code_sibling(&self, id: NodeId, kind: SyntaxKind) -> bool {
        self.next_sibling_matching(id, |s| self.is_code(s) && self.kind(s) == kind).is_some()
    }

    /// `betweenCodeSiblings(after, before)`.
    pub fn between_code_siblings(&self, id: NodeId, after: SyntaxKind, before: SyntaxKind) -> bool {
        self.after_code_sibling(id, after) && self.before_code_sibling(id, before)
    }

    /// ktlint `prevLeaf`: closest preceding non-empty leaf.
    pub fn kt_prev_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.prev_leaf(id);
        while let Some(c) = cur {
            if self.text_len(c) != 0 {
                return Some(c);
            }
            cur = self.prev_leaf(c);
        }
        None
    }

    /// ktlint `prevLeaf(predicate)` (zero-length leaves are *not* skipped).
    pub fn kt_prev_leaf_matching(&self, id: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
        let mut cur = self.prev_leaf(id);
        while let Some(c) = cur {
            if pred(c) {
                return Some(c);
            }
            cur = self.prev_leaf(c);
        }
        None
    }

    /// ktlint `nextLeafAny`: for a composite node its first leaf, else the next leaf.
    fn kt_next_leaf_any(&self, id: NodeId) -> Option<NodeId> {
        if self.is_leaf(id) {
            self.next_leaf(id)
        } else {
            Some(self.first_leaf(id))
        }
    }

    /// ktlint `nextLeaf`: next non-empty leaf; for a composite node this is its first non-empty
    /// leaf.
    pub fn kt_next_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.kt_next_leaf_any(id);
        while let Some(c) = cur {
            if self.text_len(c) != 0 {
                return Some(c);
            }
            cur = self.next_leaf(c);
        }
        None
    }

    /// ktlint `nextLeaf(predicate)` (zero-length leaves are *not* skipped).
    pub fn kt_next_leaf_matching(&self, id: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
        let mut cur = self.kt_next_leaf_any(id);
        while let Some(c) = cur {
            if pred(c) {
                return Some(c);
            }
            cur = self.next_leaf(c);
        }
        None
    }

    /// ktlint `prevCodeLeaf`.
    pub fn kt_prev_code_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.kt_prev_leaf(id);
        while let Some(c) = cur {
            if self.is_code(c) {
                return Some(c);
            }
            cur = self.kt_prev_leaf(c);
        }
        None
    }

    /// ktlint `nextCodeLeaf`.
    pub fn kt_next_code_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.kt_next_leaf(id);
        while let Some(c) = cur {
            if self.is_code(c) {
                return Some(c);
            }
            cur = self.kt_next_leaf(c);
        }
        None
    }

    /// `firstChildLeafOrSelf20`.
    #[inline]
    pub fn first_child_leaf_or_self(&self, id: NodeId) -> NodeId {
        self.first_leaf(id)
    }

    /// `lastChildLeafOrSelf20`.
    #[inline]
    pub fn last_child_leaf_or_self(&self, id: NodeId) -> NodeId {
        self.last_leaf(id)
    }

    /// Kotlin `ASTNode.leaves(forward = true)`: tokens after `id`'s subtree in document order.
    pub fn leaves_after(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let start = self.node(id).subtree_end;
        (start..self.len() as u32).map(NodeId).filter(move |n| self.kind(*n).is_token())
    }

    /// Kotlin `ASTNode.leaves(forward = false)`: tokens before `id` in reverse document order.
    pub fn leaves_before(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        (0..id.0).rev().map(NodeId).filter(move |n| self.kind(*n).is_token())
    }

    /// `leavesForwardsIncludingSelf`.
    pub fn leaves_forwards_including_self(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let first = self.is_leaf(id).then_some(id);
        first.into_iter().chain(self.leaves_after(id))
    }

    /// `leavesBackwardsIncludingSelf`.
    pub fn leaves_backwards_including_self(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let first = self.is_leaf(id).then_some(id);
        first.into_iter().chain(self.leaves_before(id))
    }

    /// `leavesInClosedRange(from, to)`: from the first leaf of `from` up to and including the last
    /// leaf of `to`.
    pub fn leaves_in_closed_range(&self, from: NodeId, to: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let stop = self.kt_next_leaf(self.last_leaf(to));
        self.leaves_forwards_including_self(self.first_leaf(from)).take_while(move |l| Some(*l) != stop)
    }

    /// `leavesInOpenRange(from, to)`: the leaves after `from`'s subtree, up to (excluding) `to` or the
    /// last leaf of `to`.
    pub fn leaves_in_open_range(&self, from: NodeId, to: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let to_last = self.last_leaf(to);
        self.leaves_after(from).take_while(move |l| *l != to && *l != to_last)
    }

    /// `hasNewLineInClosedRange(from, to)`.
    pub fn has_newline_in_closed_range(&self, from: NodeId, to: NodeId) -> bool {
        self.leaves_in_closed_range(from, to).any(|l| self.text_contains(l, '\n'))
    }

    /// `noNewLineInClosedRange(from, to)`.
    pub fn no_newline_in_closed_range(&self, from: NodeId, to: NodeId) -> bool {
        !self.has_newline_in_closed_range(from, to)
    }

    /// `noNewLineInOpenRange(from, to)`.
    pub fn no_newline_in_open_range(&self, from: NodeId, to: NodeId) -> bool {
        !self.leaves_in_open_range(from, to).any(|l| self.text_contains(l, '\n'))
    }

    /// ktlint `column`: 1-based column of the node's start, counting only newlines inside
    /// whitespace leaves (UTF-16 units).
    pub fn kt_column(&self, id: NodeId) -> usize {
        let mut leaf = self.kt_prev_leaf(id);
        let mut offset = 0;
        while let Some(l) = leaf {
            let t = self.node_text(l);
            if self.kind(l) == WHITE_SPACE {
                if let Some(i) = t.rfind('\n') {
                    offset += utf16_len(&t[i + 1..]);
                    break;
                }
            }
            offset += utf16_len(t);
            leaf = self.kt_prev_leaf(l);
        }
        offset + 1
    }

    /// `indentWithoutNewlinePrefix`: text after the last newline of the closest preceding
    /// whitespace leaf containing a newline (empty if none).
    pub fn kt_indent_without_newline(&self, id: NodeId) -> &str {
        for l in self.leaves_before(id) {
            if self.kind(l) == WHITE_SPACE {
                let t = self.node_text(l);
                if let Some(i) = t.rfind('\n') {
                    return &t[i + 1..];
                }
            }
        }
        ""
    }

    /// `indent20`: `"\n"` followed by [`Self::kt_indent_without_newline`].
    pub fn kt_indent(&self, id: NodeId) -> String {
        let mut s = String::from("\n");
        s.push_str(self.kt_indent_without_newline(id));
        s
    }

    /// `firstLeafOnLineOrSelf`.
    pub fn first_leaf_on_line_or_self(&self, id: NodeId) -> NodeId {
        self.kt_prev_leaf_matching(id, |l| {
            (self.text_contains(l, '\n') && !self.is_part_of_comment(l)) || self.kt_prev_leaf(l).is_none()
        })
        .unwrap_or(id)
    }

    /// `lastLeafOnLineOrNull`.
    pub fn last_leaf_on_line_or_null(&self, id: NodeId) -> Option<NodeId> {
        self.kt_next_leaf_matching(id, |l| self.text_contains(l, '\n')).and_then(|l| self.kt_prev_leaf(l))
    }

    /// `leavesOnLine20`: all leaves on the line of `id`, starting with the whitespace containing
    /// the newline that starts the line (or the first leaf of the file).
    pub fn leaves_on_line(&self, id: NodeId) -> Vec<NodeId> {
        let last = self.last_leaf_on_line_or_null(id);
        let first = self.first_leaf_on_line_or_self(id);
        let mut v = Vec::new();
        for l in self.leaves_forwards_including_self(first) {
            if last.is_some() && self.kt_prev_leaf(l) == last {
                break;
            }
            v.push(l);
        }
        v
    }

    /// `Sequence<ASTNode>.lineLength`: length (UTF-16) of the concatenated leaves, without
    /// leading newlines and cut at the first following newline.
    pub fn line_length(&self, leaves: &[NodeId]) -> usize {
        let mut len = 0;
        let mut leading = true;
        for &l in leaves {
            for c in self.node_text(l).chars() {
                if leading && c == '\n' {
                    continue;
                }
                leading = false;
                if c == '\n' {
                    return len;
                }
                len += c.len_utf16();
            }
        }
        len
    }

    /// `Sequence<ASTNode>.dropTrailingEolComment()`.
    pub fn drop_trailing_eol_comment<'s>(&self, leaves: &'s [NodeId]) -> &'s [NodeId] {
        let n = leaves
            .iter()
            .position(|&l| {
                (self.is_white_space_without_newline(l) && self.kt_next_leaf(l).is_some_and(|n| self.kind(n) == EOL_COMMENT))
                    || self.kind(l) == EOL_COMMENT
            })
            .unwrap_or(leaves.len());
        &leaves[..n]
    }
}
