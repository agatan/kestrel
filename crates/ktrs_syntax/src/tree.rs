//! Lossless concrete syntax tree stored as a flat preorder array.
//!
//! Every token (including whitespace and comments) is a leaf node, so the tree covers the
//! full source text. Children of node `i` are `i+1, subtree_end(i+1), ...` up to
//! `subtree_end(i)`.

use std::borrow::Cow;
use std::fmt::Write;

use crate::kind::SyntaxKind::{self, *};

/// A node with its range ([`SyntaxTree::node`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub kind: SyntaxKind,
    pub start: u32,
    pub end: u32,
    /// Parent node index, `u32::MAX` for the root.
    pub parent: u32,
    /// Index one past the last descendant.
    pub subtree_end: u32,
}

// Nodes are stored as columns, 10 bytes per node (trees hold tens of millions of them): kind,
// start offset, and the parent and subtree end relative to the node's index in 16 bits. The end
// offset is not stored: tokens cover the text contiguously in preorder, so a node ends where
// the first node after its subtree starts (at the end of the text for the last subtree).
// Relative values that do not fit (children of the root and of huge nodes, subtrees of more
// than 65534 nodes) are [`FAR`]: the absolute value is in a small side table. A parent that is
// the root has its own marker, so ancestor walks reach the root without a lookup.

/// Relative parent of the root.
const NO_PARENT: u16 = 0;
/// Relative parent of a child of the root (stored only when the index does not fit).
const PARENT_ROOT: u16 = u16::MAX - 1;
/// A relative value that does not fit: the absolute one is in a side table.
const FAR: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    pub const ROOT: NodeId = NodeId(0);
}

pub struct SyntaxTree {
    text: String,
    c: Columns,
}

/// The node columns of a [`SyntaxTree`], filled in preorder by [`Columns::open`] and
/// [`Columns::close`].
#[derive(Default, Clone)]
pub(crate) struct Columns {
    kinds: Vec<SyntaxKind>,
    starts: Vec<u32>,
    /// `index - parent`, [`NO_PARENT`], [`PARENT_ROOT`] or [`FAR`] (`far_parents`).
    parents: Vec<u16>,
    /// `subtree_end - index` (at least 1) or [`FAR`] (`far_ends`).
    sizes: Vec<u16>,
    /// (node, parent) of the nodes whose relative parent does not fit, by node.
    far_parents: Vec<(u32, u32)>,
    /// (node, subtree end) of the nodes whose subtree size does not fit, by node.
    far_ends: Vec<(u32, u32)>,
    /// Error elements with messages, sorted by node id.
    errors: Vec<(u32, Cow<'static, str>)>,
}

impl Columns {
    pub(crate) fn clear(&mut self) {
        self.kinds.clear();
        self.starts.clear();
        self.parents.clear();
        self.sizes.clear();
        self.far_parents.clear();
        self.far_ends.clear();
        self.errors.clear();
    }

    pub(crate) fn reserve(&mut self, nodes: usize) {
        self.kinds.reserve(nodes);
        self.starts.reserve(nodes);
        self.parents.reserve(nodes);
        self.sizes.reserve(nodes);
    }

    #[inline]
    pub(crate) fn len(&self) -> u32 {
        self.kinds.len() as u32
    }

    /// Appends a node with a subtree of its own only (a leaf until [`Columns::close`]);
    /// `parent` is `u32::MAX` for the root. Returns its index.
    #[inline]
    pub(crate) fn open(&mut self, kind: SyntaxKind, start: u32, parent: u32) -> u32 {
        let i = self.kinds.len() as u32;
        self.kinds.push(kind);
        self.starts.push(start);
        self.parents.push(match parent {
            u32::MAX => NO_PARENT,
            p if i - p < PARENT_ROOT as u32 => (i - p) as u16,
            0 => PARENT_ROOT,
            p => {
                self.far_parents.push((i, p));
                FAR
            }
        });
        self.sizes.push(1);
        i
    }

    /// Ends the subtree of node `i` before the next node.
    #[inline]
    pub(crate) fn close(&mut self, i: u32) {
        let d = self.len() - i;
        self.sizes[i as usize] = if d < FAR as u32 {
            d as u16
        } else {
            self.far_ends.push((i, i + d));
            FAR
        };
    }

    pub(crate) fn error(&mut self, node: u32, message: Cow<'static, str>) {
        self.errors.push((node, message));
    }

    /// Restores the orders the lookups rely on (subtrees close in postorder).
    fn sort(&mut self) {
        self.far_ends.sort_unstable_by_key(|e| e.0);
        self.errors.sort_by_key(|e| e.0);
    }

    /// Copies of the columns with exact capacities; the error messages are moved, not cloned.
    fn take_exact(&mut self) -> Columns {
        Columns {
            kinds: self.kinds.as_slice().into(),
            starts: self.starts.as_slice().into(),
            parents: self.parents.as_slice().into(),
            sizes: self.sizes.as_slice().into(),
            far_parents: self.far_parents.as_slice().into(),
            far_ends: self.far_ends.as_slice().into(),
            errors: self.errors.drain(..).collect(),
        }
    }
}

impl SyntaxTree {
    /// A tree over `text` with exact-capacity copies of `columns`.
    pub(crate) fn from_columns(text: String, columns: &mut Columns) -> Self {
        columns.sort();
        SyntaxTree { text, c: columns.take_exact() }
    }

    /// Makes `self` the tree of `text` with `columns` (`self`'s previous columns are returned
    /// in `columns`, so both keep their capacity).
    pub(crate) fn replace(&mut self, text: Cow<'_, str>, columns: &mut Columns) {
        columns.sort();
        match text {
            Cow::Borrowed(t) => {
                self.text.clear();
                self.text.push_str(t);
            }
            Cow::Owned(t) => self.text = t,
        }
        std::mem::swap(&mut self.c, columns);
    }

    /// Whether the buffers of this tree are too large to keep for reuse.
    pub(crate) fn is_huge(&self) -> bool {
        self.c.kinds.capacity() > 1 << 21 || self.text.capacity() > 1 << 23
    }

    #[inline]
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Start offset of node `id`.
    #[inline]
    pub fn start(&self, id: NodeId) -> u32 {
        self.c.starts[id.0 as usize]
    }
    /// Index one past the last descendant of node `id`.
    #[inline]
    pub fn subtree_end(&self, id: NodeId) -> u32 {
        let d = self.c.sizes[id.0 as usize];
        if d != FAR {
            id.0 + d as u32
        } else {
            far(&self.c.far_ends, id.0)
        }
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.c.kinds.len()
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.c.kinds.is_empty()
    }
    #[inline]
    pub fn node(&self, id: NodeId) -> Node {
        let subtree_end = self.subtree_end(id);
        Node {
            kind: self.kind(id),
            start: self.start(id),
            end: self.end_of(subtree_end),
            parent: self.parent(id).map_or(u32::MAX, |p| p.0),
            subtree_end,
        }
    }
    /// End offset of node `id`.
    #[inline]
    pub fn end(&self, id: NodeId) -> u32 {
        self.end_of(self.subtree_end(id))
    }
    /// End offset of a node whose subtree ends at `subtree_end`.
    #[inline]
    fn end_of(&self, subtree_end: u32) -> u32 {
        if (subtree_end as usize) < self.c.kinds.len() {
            self.start(NodeId(subtree_end))
        } else {
            self.text.len() as u32
        }
    }
    #[inline]
    pub fn kind(&self, id: NodeId) -> SyntaxKind {
        self.c.kinds[id.0 as usize]
    }
    #[inline]
    pub fn node_text(&self, id: NodeId) -> &str {
        &self.text[self.start(id) as usize..self.end_of(self.subtree_end(id)) as usize]
    }
    #[inline]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let d = self.c.parents[id.0 as usize];
        if d.wrapping_sub(1) < PARENT_ROOT - 1 {
            Some(NodeId(id.0 - d as u32))
        } else {
            match d {
                NO_PARENT => None,
                PARENT_ROOT => Some(NodeId::ROOT),
                _ => Some(NodeId(far(&self.c.far_parents, id.0))),
            }
        }
    }
    #[inline]
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children { tree: self, next: id.0 + 1, end: self.subtree_end(id) }
    }
    /// Preorder traversal of all descendants (excluding `id`).
    #[inline]
    pub fn descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        (id.0 + 1..self.subtree_end(id)).map(NodeId)
    }
    /// The last node whose start is `<= offset`, if any (node starts are non-decreasing in
    /// preorder).
    pub fn last_node_starting_at_or_before(&self, offset: u32) -> Option<NodeId> {
        let (mut lo, mut hi) = (0usize, self.c.kinds.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.start(NodeId(mid as u32)) <= offset {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.checked_sub(1).map(|i| NodeId(i as u32))
    }
    pub fn error_message(&self, id: NodeId) -> Option<&str> {
        self.c.errors.binary_search_by_key(&id.0, |e| e.0).ok().map(|i| &*self.c.errors[i].1)
    }
    /// All syntax errors (node, message).
    pub fn errors(&self) -> impl Iterator<Item = (NodeId, &str)> {
        self.c.errors.iter().map(|(n, m)| (NodeId(*n), &**m))
    }
    /// Child nodes that are not trivia.
    pub fn child_nodes(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(|c| !self.kind(*c).is_trivia())
    }
    pub fn first_child_of_kind(&self, id: NodeId, kind: SyntaxKind) -> Option<NodeId> {
        self.children(id).find(|c| self.kind(*c) == kind)
    }

    /// Dump in the format of Kotlin's `DebugUtil.psiToString` (used by the PSI test data).
    pub fn debug_dump(&self, file_name: &str) -> String {
        let mut out = String::with_capacity(self.text.len() * 8);
        let _ = writeln!(out, "KtFile: {}", file_name);
        for c in self.children(NodeId::ROOT) {
            self.dump_node(c, 1, &mut out);
        }
        out
    }

    fn dump_node(&self, id: NodeId, depth: usize, out: &mut String) {
        let n = self.node(id);
        for _ in 0..depth {
            out.push_str("  ");
        }
        let text = &self.text[n.start as usize..n.end as usize];
        if n.kind.is_token() {
            match n.kind {
                WHITE_SPACE => {
                    let _ = writeln!(out, "PsiWhiteSpace('{}')", escape(text));
                }
                EOL_COMMENT | BLOCK_COMMENT | SHEBANG_COMMENT => {
                    let _ = writeln!(out, "PsiComment({})('{}')", n.kind.debug_name(), escape(text));
                }
                DOC_COMMENT => {
                    let _ = writeln!(out, "KDoc('{}')", escape(text));
                }
                _ => {
                    let _ = writeln!(out, "PsiElement({})('{}')", n.kind.debug_name(), escape(text));
                }
            }
            return;
        }
        if n.kind == ERROR_ELEMENT {
            let _ = writeln!(out, "PsiErrorElement:{}", self.error_message(id).unwrap_or(""));
        } else {
            let _ = writeln!(out, "{}", n.kind.debug_name());
        }
        if n.subtree_end == id.0 + 1 {
            for _ in 0..depth + 1 {
                out.push_str("  ");
            }
            out.push_str("<empty list>\n");
            return;
        }
        for c in self.children(id) {
            self.dump_node(c, depth + 1, out);
        }
    }
}

fn escape(s: &str) -> Cow<'_, str> {
    if !s.contains(['\n', '\t', '\r', '\x0c']) {
        return Cow::Borrowed(s);
    }
    let mut r = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        match c {
            '\n' => r.push_str("\\n"),
            '\t' => r.push_str("\\t"),
            '\r' => r.push_str("\\r"),
            '\x0c' => r.push_str("\\f"),
            
            _ => r.push(c),
        }
    }
    Cow::Owned(r)
}

/// The absolute value of node `id` in a side table of a [`SyntaxTree`].
#[inline(never)]
fn far(table: &[(u32, u32)], id: u32) -> u32 {
    table[table.binary_search_by_key(&id, |e| e.0).expect("far node value recorded")].1
}

pub struct Children<'a> {
    tree: &'a SyntaxTree,
    next: u32,
    end: u32,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    #[inline]
    fn next(&mut self) -> Option<NodeId> {
        if self.next >= self.end {
            return None;
        }
        let id = self.next;
        self.next = self.tree.subtree_end(NodeId(id));
        Some(NodeId(id))
    }
}

#[cfg(test)]
mod tests {
    use super::{NodeId, FAR};

    /// Parents and subtree ends that do not fit the 16-bit relative fields (a block with more
    /// than 65535 nodes, deep inside the file) round-trip through the side tables.
    #[test]
    fn far_parents_and_subtree_ends() {
        let mut text = String::from("class A {\n  fun f() {\n");
        for i in 0..40_000 {
            text.push_str(&format!("    g({i})\n"));
        }
        text.push_str("  }\n}\nfun h() = 1\n");
        let t = crate::parse_file(&text);
        assert!(!t.c.far_parents.is_empty() && !t.c.far_ends.is_empty());
        assert!(t.c.parents.contains(&FAR) && t.c.sizes.contains(&FAR));
        let mut leaves = String::new();
        for i in 1..t.len() as u32 {
            let id = NodeId(i);
            let p = t.parent(id).expect("non-root nodes have a parent");
            assert!(p.0 < i && i < t.subtree_end(p), "{i} is inside its parent {p:?}");
            assert!(t.children(p).any(|c| c == id));
            if t.is_leaf(id) {
                leaves.push_str(t.node_text(id));
            }
        }
        assert_eq!(leaves, text);
        assert_eq!(t.parent(NodeId::ROOT), None);
        assert_eq!(t.subtree_end(NodeId::ROOT), t.len() as u32);
    }
}
