package lint

import (
	"sort"
	"unicode/utf16"
	"unicode/utf8"
)

// LineIndex maps byte offsets to 1-based lines and 1-based UTF-16 columns (Java's).
type LineIndex struct{ starts []uint32 }

func NewLineIndex(text []byte) *LineIndex {
	x := &LineIndex{}
	x.build(text)
	return x
}

// build indexes text, reusing x's buffer.
func (x *LineIndex) build(text []byte) {
	starts := append(x.starts[:0], 0)
	for i, b := range text {
		if b == '\n' {
			starts = append(starts, uint32(i)+1)
		}
	}
	x.starts = starts
}

func (x *LineIndex) LineCol(text []byte, offset uint32) (line, col uint32) {
	l := sort.Search(len(x.starts), func(i int) bool { return x.starts[i] > offset }) - 1
	seg := text[x.starts[l]:offset]
	n := 0
	for i := 0; i < len(seg); {
		if seg[i] < utf8.RuneSelf {
			n++
			i++
			continue
		}
		r, size := utf8.DecodeRune(seg[i:])
		n += utf16.RuneLen(r)
		i += size
	}
	return uint32(l) + 1, uint32(n) + 1
}
