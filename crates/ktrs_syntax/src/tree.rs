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

/// A stored node (16 bytes): the end offset is not stored. Tokens cover the text contiguously
/// in preorder, so a node ends where the first node after its subtree starts (at the end of
/// the text for the last subtree).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawNode {
    pub kind: SyntaxKind,
    pub start: u32,
    /// Parent node index, `u32::MAX` for the root.
    pub parent: u32,
    /// Index one past the last descendant.
    pub subtree_end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    pub const ROOT: NodeId = NodeId(0);
}

pub struct SyntaxTree {
    text: String,
    nodes: Vec<RawNode>,
    /// Error elements with messages, sorted by node id.
    errors: Vec<(u32, Cow<'static, str>)>,
}

impl SyntaxTree {
    pub(crate) fn new(text: String, nodes: Vec<Node>, mut errors: Vec<(u32, Cow<'static, str>)>) -> Self {
        errors.sort_by_key(|e| e.0);
        debug_assert!(nodes.iter().all(|n| n.end == nodes.get(n.subtree_end as usize).map_or(text.len() as u32, |m| m.start)), "node ends are derivable");
        let nodes: Vec<RawNode> = nodes.iter().map(|n| RawNode { kind: n.kind, start: n.start, parent: n.parent, subtree_end: n.subtree_end }).collect();
        SyntaxTree { text, nodes, errors }
    }

    #[inline]
    pub fn text(&self) -> &str {
        &self.text
    }
    #[inline]
    pub fn nodes(&self) -> &[RawNode] {
        &self.nodes
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    #[inline]
    pub fn node(&self, id: NodeId) -> Node {
        let n = self.nodes[id.0 as usize];
        Node { kind: n.kind, start: n.start, end: self.end_of(n), parent: n.parent, subtree_end: n.subtree_end }
    }
    #[inline]
    fn end_of(&self, n: RawNode) -> u32 {
        self.nodes.get(n.subtree_end as usize).map_or(self.text.len() as u32, |m| m.start)
    }
    #[inline]
    pub fn kind(&self, id: NodeId) -> SyntaxKind {
        self.nodes[id.0 as usize].kind
    }
    #[inline]
    pub fn node_text(&self, id: NodeId) -> &str {
        let n = self.nodes[id.0 as usize];
        &self.text[n.start as usize..self.end_of(n) as usize]
    }
    #[inline]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let p = self.nodes[id.0 as usize].parent;
        (p != u32::MAX).then_some(NodeId(p))
    }
    #[inline]
    pub fn children(&self, id: NodeId) -> Children<'_> {
        let n = &self.nodes[id.0 as usize];
        Children { nodes: &self.nodes, next: id.0 + 1, end: n.subtree_end }
    }
    /// Preorder traversal of all descendants (excluding `id`).
    #[inline]
    pub fn descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let n = &self.nodes[id.0 as usize];
        (id.0 + 1..n.subtree_end).map(NodeId)
    }
    pub fn error_message(&self, id: NodeId) -> Option<&str> {
        self.errors.binary_search_by_key(&id.0, |e| e.0).ok().map(|i| &*self.errors[i].1)
    }
    /// All syntax errors (node, message).
    pub fn errors(&self) -> impl Iterator<Item = (NodeId, &str)> {
        self.errors.iter().map(|(n, m)| (NodeId(*n), &**m))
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

pub struct Children<'a> {
    nodes: &'a [RawNode],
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
        self.next = self.nodes[id as usize].subtree_end;
        Some(NodeId(id))
    }
}
