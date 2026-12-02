package slab

import "testing"

func TestNewIsZeroAndDistinct(t *testing.T) {
	var s Slab[[2]int]
	seen := map[*[2]int]bool{}
	for i := 0; i < 3*maxChunk; i++ {
		p := s.New()
		if *p != [2]int{} {
			t.Fatalf("object %d not zero: %v", i, *p)
		}
		if seen[p] {
			t.Fatalf("object %d handed out twice", i)
		}
		seen[p] = true
		p[0] = i // a later New must not see this
	}
	var nilSlab *Slab[int]
	if p := nilSlab.New(); p == nil || *p != 0 {
		t.Fatal("nil slab must allocate a zero object")
	}
}

// Chunks double from firstChunk up to the full size.
func TestChunksGrowGeometrically(t *testing.T) {
	var s Slab[[64]byte] // 128 per 8 KiB chunk
	var sizes []int
	for i := 0; i < 400; i++ {
		if len(s.chunk) == 0 {
			sizes = append(sizes, max(s.next, firstChunk))
		}
		s.New()
	}
	want := []int{4, 8, 16, 32, 64, 128, 128}
	for i, w := range want {
		if i >= len(sizes) || sizes[i] != w {
			t.Fatalf("chunk sizes %v, want prefix %v", sizes, want)
		}
	}
}
