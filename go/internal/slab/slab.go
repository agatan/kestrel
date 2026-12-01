// Package slab hands out objects of one type from chunks: one heap allocation per chunk instead
// of one per object, for the many small objects a worker makes that live about as long as each
// other (a file's flow nodes, checker nodes, candidates and constraint systems). Slots are never
// reused, so a pointer stays valid as long as it is referenced; a chunk stays alive while any
// slot of it is.
package slab

import "unsafe"

const (
	chunkBytes = 8 << 10 // a full-size chunk is about this large
	maxChunk   = 128     // objects per chunk at most
	minChunk   = 4       // objects per chunk at least (large objects)
	firstChunk = 4       // objects in a slab's first chunk
)

// Slab is not safe for concurrent use: keep one per worker or per unit of work. The zero
// value is ready; a nil *Slab allocates every object on its own. Chunks start small and double
// up to the full size, so a slab used for a handful of objects (a short-lived worker's) wastes
// little.
type Slab[T any] struct {
	chunk []T
	next  int // length of the next chunk (0: firstChunk)
}

// New is a pointer to a new zero T.
func (s *Slab[T]) New() *T {
	if s == nil {
		return new(T)
	}
	if len(s.chunk) == 0 {
		n := max(s.next, firstChunk)
		s.chunk = make([]T, n)
		s.next = min(2*n, chunkLen[T]())
	}
	p := &s.chunk[0]
	s.chunk = s.chunk[1:]
	return p
}

// chunkLen is the number of Ts per full-size chunk: about chunkBytes, within [minChunk,
// maxChunk].
func chunkLen[T any]() int {
	var zero T
	size := int(unsafe.Sizeof(zero))
	if size == 0 {
		return maxChunk
	}
	return min(maxChunk, max(minChunk, chunkBytes/size))
}
