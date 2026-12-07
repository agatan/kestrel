package syntax

// IntelliJ ASTNode-style navigation over the flat tree (treeParent, treeNext, treePrev,
// firstChildNode, prevLeaf, nextLeaf, ...): the port of crates/kestrel_syntax/src/nav.rs, used by
// ports of ktlint/detekt rules. Results are (NodeID, bool) where Rust has Option<NodeId>.

// NextSibling is treeNext.
func (t *Tree) NextSibling(id NodeID) (NodeID, bool) {
	p, ok := t.ParentOK(id)
	if !ok {
		return 0, false
	}
	next := t.SubtreeEnd(id)
	return next, next < t.SubtreeEnd(p)
}

// PrevSibling is treePrev (linear in the number of preceding siblings).
func (t *Tree) PrevSibling(id NodeID) (NodeID, bool) {
	p, ok := t.ParentOK(id)
	if !ok {
		return 0, false
	}
	prev, has := NodeID(0), false
	for c, e := p+1, t.SubtreeEnd(p); c < e; c = t.SubtreeEnd(c) {
		if c == id {
			return prev, has
		}
		prev, has = c, true
	}
	return 0, false
}

// FirstChild is firstChildNode.
func (t *Tree) FirstChild(id NodeID) (NodeID, bool) { return id + 1, t.SubtreeEnd(id) > id+1 }

// LastChild is lastChildNode.
func (t *Tree) LastChild(id NodeID) (NodeID, bool) {
	last, has := NodeID(0), false
	for c, e := id+1, t.SubtreeEnd(id); c < e; c = t.SubtreeEnd(c) {
		last, has = c, true
	}
	return last, has
}

// PrevLeaf is prevLeaf(): the closest preceding leaf in document order (whitespace and comments
// included; empty composite nodes count as leaves like in IntelliJ).
func (t *Tree) PrevLeaf(id NodeID) (NodeID, bool) {
	for i := id; i > 0; {
		i--
		// The first node before id in preorder that is a leaf (the others are ancestors).
		if t.subtreeEnd[i] == uint32(i)+1 {
			return i, true
		}
	}
	return 0, false
}

// NextLeaf is nextLeaf(): the closest following leaf in document order.
func (t *Tree) NextLeaf(id NodeID) (NodeID, bool) {
	for i := uint32(t.SubtreeEnd(id)); int(i) < len(t.kinds); i++ {
		if t.subtreeEnd[i] == i+1 {
			return NodeID(i), true
		}
	}
	return 0, false
}

func (t *Tree) skipTrivia(cur NodeID, ok bool, step func(NodeID) (NodeID, bool)) (NodeID, bool) {
	for ok {
		if !t.kinds[cur].IsTrivia() {
			return cur, true
		}
		cur, ok = step(cur)
	}
	return 0, false
}

// PrevCodeLeaf is prevCodeLeaf(): the previous leaf that is not whitespace or a comment.
func (t *Tree) PrevCodeLeaf(id NodeID) (NodeID, bool) {
	c, ok := t.PrevLeaf(id)
	return t.skipTrivia(c, ok, t.PrevLeaf)
}

// NextCodeLeaf is nextCodeLeaf().
func (t *Tree) NextCodeLeaf(id NodeID) (NodeID, bool) {
	c, ok := t.NextLeaf(id)
	return t.skipTrivia(c, ok, t.NextLeaf)
}

// PrevCodeSibling is prevCodeSibling().
func (t *Tree) PrevCodeSibling(id NodeID) (NodeID, bool) {
	c, ok := t.PrevSibling(id)
	return t.skipTrivia(c, ok, t.PrevSibling)
}

// NextCodeSibling is nextCodeSibling().
func (t *Tree) NextCodeSibling(id NodeID) (NodeID, bool) {
	c, ok := t.NextSibling(id)
	return t.skipTrivia(c, ok, t.NextSibling)
}

// FirstLeaf is the first leaf inside id (id itself when it is a leaf).
func (t *Tree) FirstLeaf(id NodeID) NodeID {
	i := id
	for t.subtreeEnd[i] != uint32(i)+1 {
		i++
	}
	return i
}

// LastLeaf is the last leaf inside id.
func (t *Tree) LastLeaf(id NodeID) NodeID {
	cur := id
	for {
		c, ok := t.LastChild(cur)
		if !ok {
			return cur
		}
		cur = c
	}
}

// AncestorOfKind is the closest ancestor (excluding id) of the given kind.
func (t *Tree) AncestorOfKind(id NodeID, kind Kind) (NodeID, bool) {
	for a, ok := t.ParentOK(id); ok; a, ok = t.ParentOK(a) {
		if t.kinds[a] == kind {
			return a, true
		}
	}
	return 0, false
}

// AncestorMatching is the closest strict ancestor for which pred holds (ktlint parent(predicate)).
func (t *Tree) AncestorMatching(id NodeID, pred func(NodeID) bool) (NodeID, bool) {
	for a, ok := t.ParentOK(id); ok; a, ok = t.ParentOK(a) {
		if pred(a) {
			return a, true
		}
	}
	return 0, false
}

// Contains: a is b or an ancestor of b.
func (t *Tree) Contains(a, b NodeID) bool { return a <= b && b < t.SubtreeEnd(a) }

// LeafAtOffset is the deepest node starting at or containing byte offset (not the root).
func (t *Tree) LeafAtOffset(offset uint32) (NodeID, bool) {
	cur := RootNode
	if len(t.kinds) == 0 {
		return 0, false
	}
	for {
		next, found := NodeID(0), false
		for c, e := cur+1, t.SubtreeEnd(cur); c < e; c = t.SubtreeEnd(c) {
			if t.Start(c) <= offset && offset < t.End(c) {
				next, found = c, true
				break
			}
		}
		if !found {
			return cur, cur != RootNode
		}
		cur = next
	}
}
