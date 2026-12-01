package towerdata

import "sync/atomic"

// pslice is a persistent slice: versions share a backing array, and appending to the newest
// version (the one ending at the array's high-water mark) writes past it in place instead of
// copying. An older version copies. A version's elements never change, so contexts derived
// from a shared one (a class's context used by bodies on several goroutines) stay valid; the
// slots past a version are claimed by a compare-and-swap of the mark.
type pslice[T any] struct {
	items []T
	// used is the high-water mark of the backing array of items (nil: items is not owned,
	// appending copies).
	used *atomic.Int32
}

func pslices[T any](items []T) pslice[T] { return pslice[T]{items: items} }

// view is the items, capped at their length: appending to it copies.
func (p pslice[T]) view() []T { return p.items[:len(p.items):len(p.items)] }

// with is a version with ys appended.
func (p pslice[T]) with(ys ...T) pslice[T] {
	n := len(p.items)
	if p.used != nil && cap(p.items)-n >= len(ys) && p.used.CompareAndSwap(int32(n), int32(n+len(ys))) {
		return pslice[T]{append(p.items, ys...), p.used}
	}
	out := p.copied(len(ys))
	copy(out.items[n:], ys)
	return out
}

// replaced is a version with the element at i replaced by v.
func (p pslice[T]) replaced(i int, v T) pslice[T] {
	out := p.copied(0)
	out.items[i] = v
	return out
}

// copied is an owned copy with k more (zero) elements and room to append.
func (p pslice[T]) copied(k int) pslice[T] {
	m := len(p.items) + k
	out := make([]T, m, m+m/2+2)
	copy(out, p.items)
	used := new(atomic.Int32)
	used.Store(int32(m))
	return pslice[T]{out, used}
}
