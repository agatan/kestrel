package sema

import (
	"sync"
	"sync/atomic"
)

// DenseTable maps dense ids (symbol and type ids) to values with lock-free reads: a directory
// of fixed-size chunks of atomic pointers, replaced copy-on-write when it grows. Writers lock
// only to add chunks. A reader that happens after a Set sees its value (the directory and the
// chunk are published before the value).
type DenseTable[K ~uint32, V any] struct {
	mu  sync.Mutex
	dir atomic.Pointer[[]*denseChunk[V]]
}

const (
	denseChunkBits = 10
	denseChunkSize = 1 << denseChunkBits
	denseChunkMask = denseChunkSize - 1
)

type denseChunk[V any] [denseChunkSize]atomic.Pointer[V]

// Get is the value of k (nil: none).
func (t *DenseTable[K, V]) Get(k K) *V {
	d := t.dir.Load()
	if d == nil {
		return nil
	}
	c := uint32(k) >> denseChunkBits
	if int(c) >= len(*d) {
		return nil
	}
	ch := (*d)[c]
	if ch == nil {
		return nil
	}
	return ch[uint32(k)&denseChunkMask].Load()
}

// Set stores v for k.
func (t *DenseTable[K, V]) Set(k K, v *V) {
	t.chunk(uint32(k) >> denseChunkBits)[uint32(k)&denseChunkMask].Store(v)
}

// CompareAndSwap stores v for k when k has old (nil: none); it reports whether it did.
func (t *DenseTable[K, V]) CompareAndSwap(k K, old, v *V) bool {
	return t.chunk(uint32(k) >> denseChunkBits)[uint32(k)&denseChunkMask].CompareAndSwap(old, v)
}

func (t *DenseTable[K, V]) chunk(c uint32) *denseChunk[V] {
	if d := t.dir.Load(); d != nil && int(c) < len(*d) && (*d)[c] != nil {
		return (*d)[c]
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	var cur []*denseChunk[V]
	if d := t.dir.Load(); d != nil {
		cur = *d
	}
	if int(c) < len(cur) && cur[c] != nil {
		return cur[c]
	}
	n := len(cur)
	if int(c) >= n {
		n = max(int(c)+1, 2*len(cur))
	}
	next := make([]*denseChunk[V], n)
	copy(next, cur)
	ch := new(denseChunk[V])
	next[c] = ch
	t.dir.Store(&next)
	return ch
}
