// Package slab hands out objects of one type from chunks: one heap allocation per chunk instead
// of one per object, for the many small objects a worker makes that live about as long as each
// other (a file's flow nodes, checker nodes, candidates and constraint systems).
//
// Without Reset, slots are never reused: a pointer stays valid as long as it is referenced, and a
// chunk stays alive while any slot of it is. A slab owned by a worker across units of work
// (Mark at the start of a unit, Reset to the mark at its end) reuses its chunks instead: after
// Reset, the objects handed out since the mark are dead, and the owner must make sure no
// pointer to one is used again (what outlives the unit is copied out first).
package slab

import (
	"os"
	"reflect"
	"unsafe"
)

const (
	chunkBytes = 8 << 10 // a full-size chunk is about this large
	maxChunk   = 128     // objects per chunk at most
	minChunk   = 4       // objects per chunk at least (large objects)
	firstChunk = 4       // objects in a slab's first chunk
	// RetainBytes is the high-water mark of a slab's chunks kept across Reset: chunks past it
	// are dropped (a unit that made unusually many objects does not pin them for the worker's
	// lifetime).
	RetainBytes = 256 << 10
)

// Poison (KESTREL_ARENA_POISON=1, for tests) makes Reset clear the objects it frees and never hand
// their memory out again: an object used after its Reset reads as zero (and nothing else is
// written over it), so a use the owner missed shows up as a crash or a changed result instead
// of reading an unrelated live object.
var Poison = os.Getenv("KESTREL_ARENA_POISON") == "1"

// Slab is not safe for concurrent use: keep one per worker or per unit of work. The zero
// value is ready; a nil *Slab allocates every object on its own. Chunks start small and double
// up to the full size, so a slab used for a handful of objects (a short-lived worker's) wastes
// little.
type Slab[T any] struct {
	// chunks are the chunks handed out from (in order) and retained across Reset; chunks[ci] is
	// being filled, at off.
	chunks [][]T
	ci     int
	off    int
	next   int // length of the next new chunk (0: firstChunk)
	// dirty: a slot handed out may hold an old object of a pointer-free type (Reset clears only
	// slots with pointers; New clears the others).
	dirty bool
	// ptrs caches hasPointers[T] (0: not known yet, 1: yes, 2: no).
	ptrs int8
}

// Mark is a position of a slab (Mark, Reset).
type Mark struct{ ci, off int }

// New is a pointer to a new zero T.
func (s *Slab[T]) New() *T {
	if s == nil {
		return new(T)
	}
	if s.ci >= len(s.chunks) || s.off == len(s.chunks[s.ci]) {
		s.grow()
	}
	p := &s.chunks[s.ci][s.off]
	s.off++
	if s.dirty {
		var zero T
		*p = zero
	}
	return p
}

// grow moves to the next chunk, retained or new.
func (s *Slab[T]) grow() {
	if s.ci < len(s.chunks) && s.off == len(s.chunks[s.ci]) {
		s.ci++
		s.off = 0
	}
	if s.ci < len(s.chunks) {
		return
	}
	n := max(s.next, firstChunk)
	s.chunks = append(s.chunks, make([]T, n))
	s.next = min(2*n, chunkLen[T]())
	s.ci, s.off = len(s.chunks)-1, 0
}

// Mark is the current position: Reset to it frees the objects handed out after it.
func (s *Slab[T]) Mark() Mark { return Mark{s.ci, s.off} }

// Reset frees the objects handed out since m (a mark of this slab, not older than a mark
// already reset to): they must not be used again. Their slots are reused by later New calls;
// chunks past RetainBytes are dropped.
func (s *Slab[T]) Reset(m Mark) {
	if s.ci < m.ci || s.ci == m.ci && s.off < m.off {
		panic("slab: Reset to a mark ahead of the slab")
	}
	if s.ptrs == 0 {
		s.ptrs = 2
		if hasPointers[T]() {
			s.ptrs = 1
		}
	}
	pointers := s.ptrs == 1
	if pointers || Poison {
		// Clear what was handed out: no dead object keeps others alive, and New hands out zero
		// objects.
		for i := m.ci; i <= s.ci && i < len(s.chunks); i++ {
			from, to := 0, len(s.chunks[i])
			if i == m.ci {
				from = m.off
			}
			if i == s.ci {
				to = s.off
			}
			clear(s.chunks[i][from:to])
		}
	}
	if !pointers {
		s.dirty = true
	}
	if Poison {
		// The freed memory is never handed out again: drop the chunks after the mark's, and
		// the rest of the mark's chunk.
		if m.ci < len(s.chunks) {
			clear(s.chunks[m.ci+1:]) // the backing array must not keep the dropped chunks
			s.chunks = s.chunks[:m.ci+1]
			s.chunks[m.ci] = s.chunks[m.ci][:m.off:m.off]
		}
		s.ci, s.off = m.ci, m.off
		return
	}
	s.ci, s.off = m.ci, m.off
	// High-water mark: keep the chunks up to RetainBytes (at least those in use).
	size := max(int(unsafe.Sizeof(*new(T))), 1)
	keep, bytes := 0, 0
	for keep < len(s.chunks) && (keep <= s.ci || bytes+len(s.chunks[keep])*size <= RetainBytes) {
		bytes += len(s.chunks[keep]) * size
		keep++
	}
	clear(s.chunks[keep:])
	s.chunks = s.chunks[:keep]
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

// hasPointers reports whether a T holds pointers (the garbage collector scans it).
func hasPointers[T any]() bool { return typeHasPointers(reflect.TypeFor[T]()) }

func typeHasPointers(t reflect.Type) bool {
	switch t.Kind() {
	case reflect.Pointer, reflect.Map, reflect.Slice, reflect.String, reflect.Interface, reflect.Chan, reflect.Func,
		reflect.UnsafePointer:
		return true
	case reflect.Array:
		return t.Len() > 0 && typeHasPointers(t.Elem())
	case reflect.Struct:
		for i := range t.NumField() {
			if typeHasPointers(t.Field(i).Type) {
				return true
			}
		}
	}
	return false
}
