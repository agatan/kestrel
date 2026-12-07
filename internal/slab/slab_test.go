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
		if s.ci >= len(s.chunks) || s.off == len(s.chunks[s.ci]) {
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

type node struct {
	next *node
	n    int
}

// Reset to a mark reuses the slots handed out after it, as zero objects; objects before the
// mark stay.
func TestMarkReset(t *testing.T) {
	if Poison {
		t.Skip("KESTREL_ARENA_POISON")
	}
	var s Slab[node]
	var plain Slab[[3]int]
	keep := s.New()
	keep.n = 7
	keepPlain := plain.New()
	keepPlain[0] = 7
	m, mp := s.Mark(), plain.Mark()
	first := map[*node]bool{}
	firstPlain := map[*[3]int]bool{}
	for i := range 300 {
		p := s.New()
		p.n, p.next = i+1, keep
		first[p] = true
		q := plain.New()
		q[1] = i + 1
		firstPlain[q] = true
	}
	s.Reset(m)
	plain.Reset(mp)
	for range 300 {
		p := s.New()
		if !first[p] || *p != (node{}) {
			t.Fatalf("after Reset: %p reused %v, %+v", p, first[p], *p)
		}
		q := plain.New()
		if !firstPlain[q] || *q != [3]int{} {
			t.Fatalf("after Reset: %p reused %v, %v", q, firstPlain[q], *q)
		}
	}
	if keep.n != 7 || keepPlain[0] != 7 {
		t.Fatal("Reset changed an object before the mark")
	}
}

// Chunks past the high-water mark are dropped on Reset.
func TestResetDropsChunksPastHighWater(t *testing.T) {
	var s Slab[[64]byte]
	m := s.Mark()
	for range 3 * RetainBytes / 64 {
		s.New()
	}
	s.Reset(m)
	bytes := 0
	for _, c := range s.chunks {
		bytes += len(c) * 64
	}
	if bytes > RetainBytes {
		t.Fatalf("%d bytes of chunks retained, high-water %d", bytes, RetainBytes)
	}
}

// With Poison, freed objects are cleared and their memory is never handed out again.
func TestPoison(t *testing.T) {
	defer func(p bool) { Poison = p }(Poison)
	Poison = true
	var s Slab[node]
	keep := s.New()
	keep.n = 1
	m := s.Mark()
	var freed []*node
	for i := range 50 {
		p := s.New()
		p.n, p.next = i+2, keep
		freed = append(freed, p)
	}
	s.Reset(m)
	for _, p := range freed {
		if *p != (node{}) {
			t.Fatalf("freed object not cleared: %+v", *p)
		}
	}
	seen := map[*node]bool{}
	for _, p := range freed {
		seen[p] = true
	}
	for range 200 {
		if p := s.New(); seen[p] || p == keep {
			t.Fatal("freed memory handed out again")
		}
	}
	if keep.n != 1 {
		t.Fatal("Reset changed an object before the mark")
	}
}
