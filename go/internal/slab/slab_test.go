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
