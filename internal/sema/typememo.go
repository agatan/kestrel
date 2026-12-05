package sema

import "sync/atomic"

// TypeBoolMemo memoizes a boolean property of interned types (types are immutable): two bits per
// type (computed, value) in chunks of 4,096 words allocated on first use, behind a fixed
// directory of 65,536 chunk pointers (512 KB per memo), read and written without locks.
type TypeBoolMemo struct {
	words store[atomic.Uint32]
}

// Get is the memoized property of t, computing it with f on first use. Goroutines that race on
// a type may each run f (it must be a pure function of t); they store the same bits.
func (m *TypeBoolMemo) Get(t TypeId, f func(TypeId) bool) bool {
	if t.IsDirect() {
		// No table slot (a directly encoded type): computed, the memo stays in bounds.
		return f(t)
	}
	i := t.Index()
	w := m.words.slot(i / 16)
	shift := (i % 16) * 2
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
