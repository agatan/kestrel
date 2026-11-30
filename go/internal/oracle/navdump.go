package oracle

import (
	"bytes"
	"strconv"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// dumpNav is the Go side of `ktrs-oracle nav` (crates/ktrs_oracle/src/nav_dump.rs).
func dumpNav(t *syntax.Tree, o *out) {
	itoa := func(n int) string { return strconv.Itoa(n) }
	take3 := func(each func(func(syntax.NodeID) bool)) []syntax.NodeID {
		var xs []syntax.NodeID
		each(func(l syntax.NodeID) bool {
			xs = append(xs, l)
			return len(xs) < 3
		})
		return xs
	}
	var line []syntax.NodeID
	for i := 0; i < t.Len(); i++ {
		n := syntax.NodeID(i)
		on := func(name string) func(syntax.NodeID, bool) { return opt[syntax.NodeID](o, i, name) }
		v := func(name string) func(any) { return val[any](o, i, name) }
		on("next_sibling")(t.NextSibling(n))
		on("prev_sibling")(t.PrevSibling(n))
		on("first_child")(t.FirstChild(n))
		on("last_child")(t.LastChild(n))
		on("prev_leaf")(t.PrevLeaf(n))
		on("next_leaf")(t.NextLeaf(n))
		on("prev_code_leaf")(t.PrevCodeLeaf(n))
		on("next_code_leaf")(t.NextCodeLeaf(n))
		on("prev_code_sibling")(t.PrevCodeSibling(n))
		on("next_code_sibling")(t.NextCodeSibling(n))
		v("first_leaf")(t.FirstLeaf(n))
		v("last_leaf")(t.LastLeaf(n))
		on("ancestor_of_kind")(t.AncestorOfKind(n, syntax.CLASS_BODY))
		on("leaf_at_offset")(t.LeafAtOffset(t.Start(n)))
		v("text_len")(itoa(int(t.TextLen(n))))
		v("is_white_space_with_newline")(t.IsWhiteSpaceWithNewline(n))
		v("is_code")(t.IsCode(n))
		v("is_declaration")(t.IsDeclaration(n))
		v("is_part_of")(t.IsPartOf(n, syntax.CLASS))
		v("is_part_of_string")(t.IsPartOfString(n))
		on("find_descendant")(t.FindDescendant(n, syntax.IDENTIFIER))
		v("has_modifier")(t.HasModifier(n, syntax.PRIVATE_KEYWORD))
		v("between_code_siblings")(t.BetweenCodeSiblings(n, syntax.COMMA, syntax.COMMA))
		on("kt_prev_leaf")(t.KtPrevLeaf(n))
		on("kt_next_leaf")(t.KtNextLeaf(n))
		on("kt_prev_code_leaf")(t.KtPrevCodeLeaf(n))
		on("kt_next_code_leaf")(t.KtNextCodeLeaf(n))
		slice[syntax.NodeID](o, i, "leaves_after")(take3(func(y func(syntax.NodeID) bool) { t.LeavesAfter(n, y) }))
		slice[syntax.NodeID](o, i, "leaves_before")(take3(func(y func(syntax.NodeID) bool) { t.LeavesBefore(n, y) }))
		v("kt_column")(itoa(t.KtColumn(n)))
		v("kt_indent_without_newline")(t.KtIndentWithoutNewline(n))
		v("first_leaf_on_line_or_self")(t.FirstLeafOnLineOrSelf(n))
		on("last_leaf_on_line_or_null")(t.LastLeafOnLineOrNull(n))
		line = t.LeavesOnLine(n, line[:0])
		v("line_length")(itoa(t.LineLength(line)))
		v("drop_trailing_eol_comment")(itoa(len(t.DropTrailingEolComment(line))))
		if s, ok := t.NextCodeSibling(n); ok {
			slice[syntax.NodeID](o, i, "leaves_in_closed_range")(take3(func(y func(syntax.NodeID) bool) { t.LeavesInClosedRange(n, s, y) }))
			v("has_newline_in_closed_range")(t.HasNewlineInClosedRange(n, s))
			v("no_newline_in_open_range")(t.NoNewlineInOpenRange(n, s))
		}
	}
}

// NavDumper is the Go side of `ktrs-oracle nav`.
func NavDumper() Dumper {
	var p syntax.Parser
	var t syntax.Tree
	p.RustOracleCompat = true
	return func(path string, src, buf []byte) ([]byte, int, error) {
		if err := p.ParseInto(&t, src, syntax.EntryFor(path)); err != nil {
			return buf, 0, err
		}
		o := out{b: buf[:0]}
		dumpNav(&t, &o)
		return o.b, bytes.Count(o.b, []byte{'\n'}), nil
	}
}

// CompareNav compares the navigation dumps.
func CompareNav(oracle string, files []string) ([]Mismatch, error) {
	return Compare(oracle, "nav", files, NavDumper())
}
