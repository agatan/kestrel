package syntax

// ktlint ASTNodeExtension semantics over the flat tree: the port of
// crates/kestrel_syntax/src/nav_ktlint.rs, itself a port of ktlint-rule-engine-core's
// ASTNodeExtension.kt (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko;
// MIT License). Modified: translated to Rust, then to Go.
//
// Helpers prefixed with Kt follow ktlint where it differs from the IntelliJ navigation of
// nav.go: KtPrevLeaf/KtNextLeaf skip zero-length leaves (empty composite nodes), and KtNextLeaf
// of a composite node is its first leaf. Lengths and columns are UTF-16 code units like Kotlin's
// String.length.

import (
	"strings"
	"unicode/utf8"
)

// DeclarationTypes is KtTokenSets.DECLARATION_TYPES.
var DeclarationTypes = NewKindSet(CLASS, OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, CLASS_INITIALIZER, SECONDARY_CONSTRUCTOR, ENUM_ENTRY)

// KindSet is a set over all kinds (tokens and nodes).
type KindSet [(LAST + 63) / 64]uint64

func NewKindSet(kinds ...Kind) KindSet {
	var s KindSet
	for _, k := range kinds {
		s[k/64] |= 1 << (k % 64)
	}
	return s
}

func (s *KindSet) Contains(k Kind) bool { return k < LAST && s[k/64]&(1<<(k%64)) != 0 }

// UTF16Len is Kotlin's String.length of s.
func UTF16Len(s string) int {
	n := 0
	for i := 0; i < len(s); {
		if s[i] < utf8.RuneSelf {
			n++
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		i += size
		if r >= 0x10000 {
			n += 2
		} else {
			n++
		}
	}
	return n
}

func (t *Tree) TextLen(id NodeID) uint32 { return t.End(id) - t.Start(id) }

// TextContains is textContains(c) for an ASCII byte.
func (t *Tree) TextContains(id NodeID, c byte) bool { return strings.IndexByte(t.Str(id), c) >= 0 }

func (t *Tree) IsWhiteSpace(id NodeID) bool { return t.kinds[id] == WHITE_SPACE }
func (t *Tree) IsWhiteSpaceWithNewline(id NodeID) bool {
	return t.kinds[id] == WHITE_SPACE && t.TextContains(id, '\n')
}
func (t *Tree) IsWhiteSpaceWithoutNewline(id NodeID) bool {
	return t.kinds[id] == WHITE_SPACE && !t.TextContains(id, '\n')
}

// IsPartOfComment: comments are single tokens in this tree, KDoc included.
func (t *Tree) IsPartOfComment(id NodeID) bool { return t.kinds[id].IsComment() }

// IsCode: neither whitespace nor (part of) a comment.
func (t *Tree) IsCode(id NodeID) bool { return !t.kinds[id].IsTrivia() }

func (t *Tree) IsDeclaration(id NodeID) bool { return DeclarationTypes.Contains(t.kinds[id]) }

// IsPartOf: id or one of its ancestors has kind.
func (t *Tree) IsPartOf(id NodeID, kind Kind) bool {
	if t.kinds[id] == kind {
		return true
	}
	_, ok := t.AncestorOfKind(id, kind)
	return ok
}

// IsPartOfAny is isPartOf(tokenSet).
func (t *Tree) IsPartOfAny(id NodeID, kinds *KindSet) bool {
	if kinds.Contains(t.kinds[id]) {
		return true
	}
	_, ok := t.AncestorMatching(id, func(a NodeID) bool { return kinds.Contains(t.kinds[a]) })
	return ok
}

func (t *Tree) IsPartOfString(id NodeID) bool {
	_, ok := t.AncestorOfKind(id, STRING_TEMPLATE)
	return ok
}

// PrevSiblingMatching is prevSibling(predicate): the closest preceding sibling matching pred.
func (t *Tree) PrevSiblingMatching(id NodeID, pred func(NodeID) bool) (NodeID, bool) {
	p, ok := t.ParentOK(id)
	if !ok {
		return 0, false
	}
	found, has := NodeID(0), false
	for c, e := p+1, t.SubtreeEnd(p); c < e; c = t.SubtreeEnd(c) {
		if c == id {
			return found, has
		}
		if pred(c) {
			found, has = c, true
		}
	}
	return 0, false
}

// NextSiblingMatching is nextSibling(predicate).
func (t *Tree) NextSiblingMatching(id NodeID, pred func(NodeID) bool) (NodeID, bool) {
	for c, ok := t.NextSibling(id); ok; c, ok = t.NextSibling(c) {
		if pred(c) {
			return c, true
		}
	}
	return 0, false
}

// FindChild is findChildByType(kind).
func (t *Tree) FindChild(id NodeID, kind Kind) (NodeID, bool) {
	for c, e := id+1, t.SubtreeEnd(id); c < e; c = t.SubtreeEnd(c) {
		if t.kinds[c] == kind {
			return c, true
		}
	}
	return 0, false
}

// FindDescendant is findChildByTypeRecursively(kind): the first descendant in preorder.
func (t *Tree) FindDescendant(id NodeID, kind Kind) (NodeID, bool) {
	for d, e := id+1, t.SubtreeEnd(id); d < e; d++ {
		if t.kinds[d] == kind {
			return d, true
		}
	}
	return 0, false
}

// HasModifier: the node's MODIFIER_LIST child contains a kind token.
func (t *Tree) HasModifier(id NodeID, kind Kind) bool {
	ml, ok := t.FindChild(id, MODIFIER_LIST)
	if !ok {
		return false
	}
	_, ok = t.FindChild(ml, kind)
	return ok
}

func (t *Tree) AfterCodeSibling(id NodeID, kind Kind) bool {
	_, ok := t.PrevSiblingMatching(id, func(s NodeID) bool { return t.IsCode(s) && t.kinds[s] == kind })
	return ok
}

func (t *Tree) BeforeCodeSibling(id NodeID, kind Kind) bool {
	_, ok := t.NextSiblingMatching(id, func(s NodeID) bool { return t.IsCode(s) && t.kinds[s] == kind })
	return ok
}

func (t *Tree) BetweenCodeSiblings(id NodeID, after, before Kind) bool {
	return t.AfterCodeSibling(id, after) && t.BeforeCodeSibling(id, before)
}

// KtPrevLeaf is ktlint prevLeaf: the closest preceding non-empty leaf.
func (t *Tree) KtPrevLeaf(id NodeID) (NodeID, bool) {
	for c, ok := t.PrevLeaf(id); ok; c, ok = t.PrevLeaf(c) {
		if t.TextLen(c) != 0 {
			return c, true
		}
	}
	return 0, false
}

// KtPrevLeafMatching is ktlint prevLeaf(predicate) (zero-length leaves are not skipped).
func (t *Tree) KtPrevLeafMatching(id NodeID, pred func(NodeID) bool) (NodeID, bool) {
	for c, ok := t.PrevLeaf(id); ok; c, ok = t.PrevLeaf(c) {
		if pred(c) {
			return c, true
		}
	}
	return 0, false
}

// ktNextLeafAny is ktlint nextLeafAny: for a composite node its first leaf, else the next leaf.
func (t *Tree) ktNextLeafAny(id NodeID) (NodeID, bool) {
	if t.IsLeaf(id) {
		return t.NextLeaf(id)
	}
	return t.FirstLeaf(id), true
}

// KtNextLeaf is ktlint nextLeaf: the next non-empty leaf; for a composite node its first
// non-empty leaf.
func (t *Tree) KtNextLeaf(id NodeID) (NodeID, bool) {
	for c, ok := t.ktNextLeafAny(id); ok; c, ok = t.NextLeaf(c) {
		if t.TextLen(c) != 0 {
			return c, true
		}
	}
	return 0, false
}

// KtNextLeafMatching is ktlint nextLeaf(predicate) (zero-length leaves are not skipped).
func (t *Tree) KtNextLeafMatching(id NodeID, pred func(NodeID) bool) (NodeID, bool) {
	for c, ok := t.ktNextLeafAny(id); ok; c, ok = t.NextLeaf(c) {
		if pred(c) {
			return c, true
		}
	}
	return 0, false
}

// KtPrevCodeLeaf is ktlint prevCodeLeaf.
func (t *Tree) KtPrevCodeLeaf(id NodeID) (NodeID, bool) {
	c, ok := t.KtPrevLeaf(id)
	return t.skipTrivia(c, ok, t.KtPrevLeaf)
}

// KtNextCodeLeaf is ktlint nextCodeLeaf.
func (t *Tree) KtNextCodeLeaf(id NodeID) (NodeID, bool) {
	c, ok := t.KtNextLeaf(id)
	return t.skipTrivia(c, ok, t.KtNextLeaf)
}

// LeavesAfter is Kotlin ASTNode.leaves(forward = true): yield receives the tokens after id's
// subtree in document order until it returns false.
func (t *Tree) LeavesAfter(id NodeID, yield func(NodeID) bool) {
	for n := uint32(t.SubtreeEnd(id)); int(n) < len(t.kinds); n++ {
		if t.kinds[n].IsToken() && !yield(NodeID(n)) {
			return
		}
	}
}

// LeavesBefore is ASTNode.leaves(forward = false): the tokens before id, nearest first.
func (t *Tree) LeavesBefore(id NodeID, yield func(NodeID) bool) {
	for n := id; n > 0; {
		n--
		if t.kinds[n].IsToken() && !yield(n) {
			return
		}
	}
}

// LeavesForwardsIncludingSelf is leavesForwardsIncludingSelf.
func (t *Tree) LeavesForwardsIncludingSelf(id NodeID, yield func(NodeID) bool) {
	if t.IsLeaf(id) && !yield(id) {
		return
	}
	t.LeavesAfter(id, yield)
}

// LeavesInClosedRange is leavesInClosedRange(from, to): from the first leaf of from up to and
// including the last leaf of to.
func (t *Tree) LeavesInClosedRange(from, to NodeID, yield func(NodeID) bool) {
	stop, hasStop := t.KtNextLeaf(t.LastLeaf(to))
	t.LeavesForwardsIncludingSelf(t.FirstLeaf(from), func(l NodeID) bool {
		if hasStop && l == stop {
			return false
		}
		return yield(l)
	})
}

// LeavesInOpenRange is leavesInOpenRange(from, to): the leaves after from's subtree, up to
// (excluding) to or the last leaf of to.
func (t *Tree) LeavesInOpenRange(from, to NodeID, yield func(NodeID) bool) {
	toLast := t.LastLeaf(to)
	t.LeavesAfter(from, func(l NodeID) bool {
		if l == to || l == toLast {
			return false
		}
		return yield(l)
	})
}

func (t *Tree) HasNewlineInClosedRange(from, to NodeID) bool {
	found := false
	t.LeavesInClosedRange(from, to, func(l NodeID) bool {
		found = t.TextContains(l, '\n')
		return !found
	})
	return found
}

func (t *Tree) NoNewlineInClosedRange(from, to NodeID) bool {
	return !t.HasNewlineInClosedRange(from, to)
}

func (t *Tree) NoNewlineInOpenRange(from, to NodeID) bool {
	found := false
	t.LeavesInOpenRange(from, to, func(l NodeID) bool {
		found = t.TextContains(l, '\n')
		return !found
	})
	return !found
}

// KtColumn is ktlint column: the 1-based column of the node's start, counting only newlines
// inside whitespace leaves (UTF-16 units).
func (t *Tree) KtColumn(id NodeID) int {
	offset := 0
	for l, ok := t.KtPrevLeaf(id); ok; l, ok = t.KtPrevLeaf(l) {
		s := t.Str(l)
		if t.kinds[l] == WHITE_SPACE {
			if i := strings.LastIndexByte(s, '\n'); i >= 0 {
				offset += UTF16Len(s[i+1:])
				break
			}
		}
		offset += UTF16Len(s)
	}
	return offset + 1
}

// KtIndentWithoutNewline is indentWithoutNewlinePrefix: the text after the last newline of the
// closest preceding whitespace leaf containing a newline (empty if none).
func (t *Tree) KtIndentWithoutNewline(id NodeID) string {
	indent := ""
	t.LeavesBefore(id, func(l NodeID) bool {
		if t.kinds[l] == WHITE_SPACE {
			s := t.Str(l)
			if i := strings.LastIndexByte(s, '\n'); i >= 0 {
				indent = s[i+1:]
				return false
			}
		}
		return true
	})
	return indent
}

// KtIndent is indent20: "\n" followed by KtIndentWithoutNewline (allocates the string).
func (t *Tree) KtIndent(id NodeID) string { return "\n" + t.KtIndentWithoutNewline(id) }

// FirstLeafOnLineOrSelf is firstLeafOnLineOrSelf.
func (t *Tree) FirstLeafOnLineOrSelf(id NodeID) NodeID {
	l, ok := t.KtPrevLeafMatching(id, func(l NodeID) bool {
		if t.TextContains(l, '\n') && !t.IsPartOfComment(l) {
			return true
		}
		_, hasPrev := t.KtPrevLeaf(l)
		return !hasPrev
	})
	if !ok {
		return id
	}
	return l
}

// LastLeafOnLineOrNull is lastLeafOnLineOrNull.
func (t *Tree) LastLeafOnLineOrNull(id NodeID) (NodeID, bool) {
	l, ok := t.KtNextLeafMatching(id, func(l NodeID) bool { return t.TextContains(l, '\n') })
	if !ok {
		return 0, false
	}
	return t.KtPrevLeaf(l)
}

// LeavesOnLine is leavesOnLine20: all leaves on the line of id, starting with the whitespace
// containing the newline that starts the line (or the first leaf of the file). It appends to
// dst.
func (t *Tree) LeavesOnLine(id NodeID, dst []NodeID) []NodeID {
	last, hasLast := t.LastLeafOnLineOrNull(id)
	first := t.FirstLeafOnLineOrSelf(id)
	t.LeavesForwardsIncludingSelf(first, func(l NodeID) bool {
		if hasLast {
			if p, ok := t.KtPrevLeaf(l); ok && p == last {
				return false
			}
		}
		dst = append(dst, l)
		return true
	})
	return dst
}

// LineLength is Sequence<ASTNode>.lineLength: the UTF-16 length of the concatenated leaves,
// without leading newlines and cut at the first following newline.
func (t *Tree) LineLength(leaves []NodeID) int {
	n := 0
	leading := true
	for _, l := range leaves {
		s := t.Str(l)
		for i := 0; i < len(s); {
			c := s[i]
			if leading && c == '\n' {
				i++
				continue
			}
			leading = false
			if c == '\n' {
				return n
			}
			if c < utf8.RuneSelf {
				n++
				i++
				continue
			}
			r, size := utf8.DecodeRuneInString(s[i:])
			i += size
			if r >= 0x10000 {
				n += 2
			} else {
				n++
			}
		}
	}
	return n
}

// DropTrailingEolComment is Sequence<ASTNode>.dropTrailingEolComment().
func (t *Tree) DropTrailingEolComment(leaves []NodeID) []NodeID {
	for i, l := range leaves {
		if t.kinds[l] == EOL_COMMENT {
			return leaves[:i]
		}
		if t.IsWhiteSpaceWithoutNewline(l) {
			if n, ok := t.KtNextLeaf(l); ok && t.kinds[n] == EOL_COMMENT {
				return leaves[:i]
			}
		}
	}
	return leaves
}
