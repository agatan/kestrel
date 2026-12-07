package check

import (
	"github.com/agatan/kestrel/internal/syntax"
)

// The declaration-level ("ABI") key of a Kotlin file: what the compilations depending on it
// can observe of it. It drops the bodies that cannot change declared types, as
// crates/kestrel/src/abi.rs (drop_nodes), and hashes the remaining code tokens (whitespace and
// comments excluded). Unlike the Rust port, it is not split by declaration and name: a
// dependent session's cache key covers the whole declaration-level text of every source it
// can see, so a signature edit re-checks every dependent, a body edit only the edited session.

// dropNodes are the nodes of the bodies dropped from the declaration-level text (drop_nodes).
func dropNodes(t *syntax.Tree) map[syntax.NodeID]bool {
	mentionsContract := func(n syntax.NodeID) bool { return containsString(t.Str(n), "contract") }
	children := func(n syntax.NodeID) []syntax.NodeID {
		var out []syntax.NodeID
		for c, end := n+1, t.SubtreeEnd(n); c < end; c = t.SubtreeEnd(c) {
			out = append(out, c)
		}
		return out
	}
	// The body of a function/accessor-like node: its BLOCK or the expression after `=`.
	bodyOf := func(n syntax.NodeID) (syntax.NodeID, bool) {
		afterEq := false
		for _, c := range children(n) {
			switch k := t.Kind(c); {
			case k == syntax.BLOCK:
				return c, true
			case k == syntax.EQ:
				afterEq = true
			case afterEq && !k.IsToken():
				return c, true
			}
		}
		return 0, false
	}
	drop := map[syntax.NodeID]bool{}
	for n := syntax.NodeID(0); int(n) < t.Len(); n++ {
		switch t.Kind(n) {
		case syntax.FUN:
			if t.HasModifier(n, syntax.INLINE_KEYWORD) {
				continue
			}
			b, ok := bodyOf(n)
			if !ok {
				continue
			}
			cs := children(n)
			typed, afterParams := false, false
			for _, c := range cs {
				if c == b {
					break
				}
				if t.Kind(c) == syntax.VALUE_PARAMETER_LIST {
					afterParams = true
				} else if afterParams && t.Kind(c) == syntax.TYPE_REFERENCE {
					typed = true
				}
			}
			if (typed || t.Kind(b) == syntax.BLOCK) && !mentionsContract(b) {
				drop[b] = true
			}
		case syntax.PROPERTY:
			// `val x: T` (not the receiver of `val R.x`): a type reference after the colon.
			var kinds []syntax.Kind
			for _, c := range children(n) {
				switch t.Kind(c) {
				case syntax.WHITE_SPACE, syntax.EOL_COMMENT, syntax.BLOCK_COMMENT:
				default:
					kinds = append(kinds, t.Kind(c))
				}
			}
			typed := false
			for i := 0; i+1 < len(kinds); i++ {
				if kinds[i] == syntax.COLON && kinds[i+1] == syntax.TYPE_REFERENCE {
					typed = true
				}
			}
			if !typed || t.HasModifier(n, syntax.CONST_KEYWORD) || t.HasModifier(n, syntax.INLINE_KEYWORD) {
				continue
			}
			afterEq := false
			for _, c := range children(n) {
				switch k := t.Kind(c); {
				case k == syntax.EQ:
					afterEq = true
				case k == syntax.PROPERTY_ACCESSOR:
					if !t.HasModifier(c, syntax.INLINE_KEYWORD) {
						if b, ok := bodyOf(c); ok && !mentionsContract(b) {
							drop[b] = true
						}
					}
				case afterEq && !k.IsToken():
					drop[c] = true
					afterEq = false
				}
			}
		case syntax.CLASS_INITIALIZER, syntax.SECONDARY_CONSTRUCTOR:
			if b, ok := t.FindChild(n, syntax.BLOCK); ok {
				drop[b] = true
			}
		}
	}
	return drop
}

func containsString(s, sub string) bool {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}

// abiKey is the hash of the declaration-level code tokens of a parsed Kotlin file.
func abiKey(t *syntax.Tree) Key {
	drop := dropNodes(t)
	h := newHasher("abi")
	for n := syntax.NodeID(1); int(n) < t.Len(); {
		if drop[n] {
			h.str("{}")
			n = t.SubtreeEnd(n)
			continue
		}
		if k := t.Kind(n); k.IsToken() && !k.IsTrivia() {
			h.str(t.Str(n))
		}
		n++
	}
	return h.finish()
}
