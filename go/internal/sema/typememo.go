package sema

import "sync/atomic"

// TypeBoolMemo memoizes a boolean property of interned types (computed once per type; types are
// immutable): two bits per type in lazily allocated chunks, read and written without locks.
// Racing computations of one type store the same value.
type TypeBoolMemo struct {
	words store[atomic.Uint32]
}

// Get is the memoized property of t, computing it with f on first use.
func (m *TypeBoolMemo) Get(t TypeId, f func(TypeId) bool) bool {
	w := m.words.slot(uint32(t) / 16)
	shift := (uint32(t) % 16) * 2
	if bits := w.Load() >> shift; bits&1 != 0 {
		return bits&2 != 0
	}
	v := f(t)
	set := uint32(1)
	if v {
		set |= 2
	}
	w.Or(set << shift)
	return v
}
