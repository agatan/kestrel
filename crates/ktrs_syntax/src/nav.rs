//! IntelliJ `ASTNode`-style navigation over the flat CST (treeParent, treeNext, treePrev,
//! firstChildNode, prevLeaf, nextLeaf, ...), used by ports of ktlint/detekt rules.

use crate::kind::SyntaxKind;
use crate::tree::{NodeId, SyntaxTree};

impl SyntaxTree {
    /// `treeNext`.
    #[inline]
    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.parent(id)?;
        let next = self.node(id).subtree_end;
        (next < self.node(parent).subtree_end).then_some(NodeId(next))
    }

    /// `treePrev` (linear in the number of preceding siblings).
    pub fn prev_sibling(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.parent(id)?;
        let mut prev = None;
        for c in self.children(parent) {
            if c == id {
                return prev;
            }
            prev = Some(c);
        }
        None
    }

    /// `firstChildNode`.
    #[inline]
    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        let n = self.node(id);
        (n.subtree_end > id.0 + 1).then_some(NodeId(id.0 + 1))
    }

    /// `lastChildNode`.
    pub fn last_child(&self, id: NodeId) -> Option<NodeId> {
        self.children(id).last()
    }

    /// Whether the node has no children (tokens and empty composite nodes).
    #[inline]
    pub fn is_leaf(&self, id: NodeId) -> bool {
        self.node(id).subtree_end == id.0 + 1
    }

    /// `prevLeaf()`: the closest preceding leaf in document order (including whitespace and
    /// comments; empty composite nodes count as leaves like in IntelliJ).
    #[inline]
    pub fn prev_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut i = id.0;
        while i > 0 {
            i -= 1;
            // A node before `id` in preorder that is not an ancestor of `id` and is a leaf.
            if self.node(NodeId(i)).subtree_end == i + 1 {
                return Some(NodeId(i));
            }
        }
        None
    }

    /// `nextLeaf()`: the closest following leaf in document order.
    #[inline]
    pub fn next_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut i = self.node(id).subtree_end;
        while (i as usize) < self.len() {
            if self.node(NodeId(i)).subtree_end == i + 1 {
                return Some(NodeId(i));
            }
            i += 1;
        }
        None
    }

    /// `prevCodeLeaf()`: previous leaf that is not whitespace or comment.
    pub fn prev_code_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.prev_leaf(id);
        while let Some(c) = cur {
            if !self.kind(c).is_trivia() {
                return Some(c);
            }
            cur = self.prev_leaf(c);
        }
        None
    }

    /// `nextCodeLeaf()`.
    pub fn next_code_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.next_leaf(id);
        while let Some(c) = cur {
            if !self.kind(c).is_trivia() {
                return Some(c);
            }
            cur = self.next_leaf(c);
        }
        None
    }

    /// `prevCodeSibling()`.
    pub fn prev_code_sibling(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.prev_sibling(id);
        while let Some(c) = cur {
            if !self.kind(c).is_trivia() {
                return Some(c);
            }
            cur = self.prev_sibling(c);
        }
        None
    }

    /// `nextCodeSibling()`.
    pub fn next_code_sibling(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.next_sibling(id);
        while let Some(c) = cur {
            if !self.kind(c).is_trivia() {
                return Some(c);
            }
            cur = self.next_sibling(c);
        }
        None
    }

    /// First leaf inside `id` (or `id` itself if it is a leaf).
    #[inline]
    pub fn first_leaf(&self, id: NodeId) -> NodeId {
        let mut i = id.0;
        while self.node(NodeId(i)).subtree_end != i + 1 {
            i += 1;
        }
        NodeId(i)
    }

    /// Last leaf inside `id`.
    pub fn last_leaf(&self, id: NodeId) -> NodeId {
        let mut cur = id;
        while let Some(c) = self.last_child(cur) {
            cur = c;
        }
        cur
    }

    /// Ancestors from the parent up to the root.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parent(id), move |p| self.parent(*p))
    }

    /// Closest ancestor (excluding `id`) of the given kind.
    pub fn ancestor_of_kind(&self, id: NodeId, kind: SyntaxKind) -> Option<NodeId> {
        self.ancestors(id).find(|a| self.kind(*a) == kind)
    }

    /// Whether `a` is `b` or an ancestor of `b`.
    #[inline]
    pub fn contains(&self, a: NodeId, b: NodeId) -> bool {
        a.0 <= b.0 && b.0 < self.node(a).subtree_end
    }

    /// The deepest leaf starting at or containing byte `offset`.
    pub fn leaf_at_offset(&self, offset: u32) -> Option<NodeId> {
        let mut cur = NodeId::ROOT;
        loop {
            let mut next = None;
            for c in self.children(cur) {
                let n = self.node(c);
                if n.start <= offset && offset < n.end {
                    next = Some(c);
                    break;
                }
            }
            match next {
                Some(c) => cur = c,
                None => return (cur != NodeId::ROOT).then_some(cur),
            }
        }
    }
}
