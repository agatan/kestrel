package syntax

// Lossless concrete syntax tree stored as a flat preorder array (port of
// crates/ktrs_syntax/src/tree.rs). Every token, including whitespace and comments, is a leaf,
// so the tree covers the whole text. Children of node i are i+1, SubtreeEnd(i+1), ... up to
// SubtreeEnd(i).
//
// Nodes are columns of pointer-free slices (kind, start, parent, subtree end): the GC never
// scans them. A node's end offset is not stored: tokens cover the text contiguously in preorder,
// so a node ends where the first node after its subtree starts.

import "slices"

// NodeID indexes a node of a Tree; the root is 0.
type NodeID uint32

const RootNode NodeID = 0

// NoParent is the parent of the root.
const NoParent = NodeID(nilIdx)

type treeError struct {
	node uint32
	msg  string
}

// Tree is reusable: Parser.ParseInto resets it and keeps the capacity of its slices.
type Tree struct {
	text       []byte
	kinds      []Kind
	starts     []uint32
	parents    []uint32
	subtreeEnd []uint32
	// Error elements with messages, sorted by node.
	errors []treeError
}

// reset sizes the columns to maxNodes (an upper bound); finish truncates them to the nodes built.
func (t *Tree) reset(text []byte, maxNodes int) {
	t.text = text
	t.kinds = resize(t.kinds, maxNodes)
	t.starts = resize(t.starts, maxNodes)
	t.parents = resize(t.parents, maxNodes)
	t.subtreeEnd = resize(t.subtreeEnd, maxNodes)
	t.errors = t.errors[:0]
}

func (t *Tree) finish(n int) {
	t.kinds, t.starts, t.parents, t.subtreeEnd = t.kinds[:n], t.starts[:n], t.parents[:n], t.subtreeEnd[:n]
	slices.SortStableFunc(t.errors, func(a, b treeError) int { return int(a.node) - int(b.node) })
}

func (t *Tree) Text() []byte { return t.text }
func (t *Tree) Len() int     { return len(t.kinds) }

func (t *Tree) Kind(id NodeID) Kind         { return t.kinds[id] }
func (t *Tree) Start(id NodeID) uint32      { return t.starts[id] }
func (t *Tree) SubtreeEnd(id NodeID) NodeID { return NodeID(t.subtreeEnd[id]) }
func (t *Tree) Parent(id NodeID) NodeID     { return NodeID(t.parents[id]) }
func (t *Tree) IsLeaf(id NodeID) bool       { return t.subtreeEnd[id] == uint32(id)+1 }
func (t *Tree) End(id NodeID) uint32        { return t.endOf(t.subtreeEnd[id]) }
func (t *Tree) NodeText(id NodeID) []byte   { return t.text[t.Start(id):t.End(id)] }
func (t *Tree) endOf(subtreeEnd uint32) uint32 {
	if int(subtreeEnd) < len(t.kinds) {
		return t.starts[subtreeEnd]
	}
	return uint32(len(t.text))
}

// ErrorMessage is the message of an error element.
func (t *Tree) ErrorMessage(id NodeID) (string, bool) {
	i, ok := slices.BinarySearchFunc(t.errors, uint32(id), func(e treeError, n uint32) int { return int(e.node) - int(n) })
	if !ok {
		return "", false
	}
	return t.errors[i].msg, true
}

// AppendDebugDump appends the dump in the format of Kotlin's `DebugUtil.psiToString` (the PSI
// test data), identical to the Rust `SyntaxTree::debug_dump`.
func (t *Tree) AppendDebugDump(out []byte, fileName string) []byte {
	out = append(out, "KtFile: "...)
	out = append(out, fileName...)
	out = append(out, '\n')
	end := t.subtreeEnd[0]
	for c := uint32(1); c < end; c = t.subtreeEnd[c] {
		out = t.dumpNode(out, c, 1)
	}
	return out
}

func indent(out []byte, depth int) []byte {
	for range depth {
		out = append(out, "  "...)
	}
	return out
}

func (t *Tree) dumpNode(out []byte, id uint32, depth int) []byte {
	out = indent(out, depth)
	kind := t.kinds[id]
	if kind.IsToken() {
		text := t.text[t.starts[id]:t.endOf(t.subtreeEnd[id])]
		switch kind {
		case WHITE_SPACE:
			out = append(out, "PsiWhiteSpace('"...)
		case EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT:
			out = append(out, "PsiComment("...)
			out = append(out, kind.DebugName()...)
			out = append(out, ")('"...)
		case DOC_COMMENT:
			out = append(out, "KDoc('"...)
		default:
			out = append(out, "PsiElement("...)
			out = append(out, kind.DebugName()...)
			out = append(out, ")('"...)
		}
		out = appendEscaped(out, text)
		return append(out, "')\n"...)
	}
	if kind == ERROR_ELEMENT {
		msg, _ := t.ErrorMessage(NodeID(id))
		out = append(out, "PsiErrorElement:"...)
		out = append(out, msg...)
	} else {
		out = append(out, kind.DebugName()...)
	}
	out = append(out, '\n')
	end := t.subtreeEnd[id]
	if end == id+1 {
		out = indent(out, depth+1)
		return append(out, "<empty list>\n"...)
	}
	for c := id + 1; c < end; c = t.subtreeEnd[c] {
		out = t.dumpNode(out, c, depth+1)
	}
	return out
}

func appendEscaped(out, s []byte) []byte {
	for _, c := range s {
		switch c {
		case '\n':
			out = append(out, `\n`...)
		case '\t':
			out = append(out, `\t`...)
		case '\r':
			out = append(out, `\r`...)
		case '\f':
			out = append(out, `\f`...)
		default:
			out = append(out, c)
		}
	}
	return out
}

// DebugDump is AppendDebugDump into a string.
func (t *Tree) DebugDump(fileName string) string {
	return string(t.AppendDebugDump(make([]byte, 0, len(t.text)*8), fileName))
}

// ErrorCount is the number of error elements.
func (t *Tree) ErrorCount() int {
	n := 0
	for _, k := range t.kinds {
		if k == ERROR_ELEMENT {
			n++
		}
	}
	return n
}
