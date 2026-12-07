package resolver

import (
	"fmt"
	"math"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/perfcount"
)

// denseIdMemo is idMemo indexed by the id itself: a directory of chunks of 1,024 slots, both
// allocated on first use, a slot packed 1<<32 | value (0: not computed). A hit is two loads, no
// hash and no probing, for the class lookups of a session (millions per run). Misses insert
// under a mutex; the directory grows by copying its chunk pointers, so a reader of an older
// directory still finds the chunks it had. Like idMemo, the first computed value wins (racing
// computations of a deterministic lookup yield equal values).
type denseIdMemo[K ~uint32, V ~uint32] struct {
	dir atomic.Pointer[[]atomic.Pointer[[denseChunk]atomic.Uint64]]
	mu  sync.Mutex
}

const denseChunk = 1 << 10

func (m *denseIdMemo[K, V]) load(k K) (V, bool) {
	d := m.dir.Load()
	if d == nil || int(uint32(k)/denseChunk) >= len(*d) {
		return 0, false
	}
	c := (*d)[uint32(k)/denseChunk].Load()
	if c == nil {
		return 0, false
	}
	s := c[uint32(k)%denseChunk].Load()
	return V(uint32(s)), s != 0
}

func (m *denseIdMemo[K, V]) clear() {
	m.mu.Lock()
	m.dir.Store(nil)
	m.mu.Unlock()
}

func (m *denseIdMemo[K, V]) getOrCompute(k K, f func() V) V {
	if uint32(k) == math.MaxUint32 {
		panic(fmt.Sprintf("resolver: id %d out of the memo's range", k))
	}
	if v, ok := m.load(k); ok {
		return v
	}
	start := perfcount.Now()
	v := f()
	m.mu.Lock()
	defer m.mu.Unlock()
	if old, ok := m.load(k); ok {
		if perfcount.On {
			idMemoRace.Build(start, true)
		}
		return old
	}
	if perfcount.On {
		idMemoRace.Build(start, false)
	}
	ci := int(uint32(k) / denseChunk)
	d := m.dir.Load()
	if d == nil || ci >= len(*d) {
		n := max(ci+1, 64)
		if d != nil {
			n = max(n, 2*len(*d))
		}
		grown := make([]atomic.Pointer[[denseChunk]atomic.Uint64], n)
		if d != nil {
			for i := range *d {
				grown[i].Store((*d)[i].Load())
			}
		}
		d = &grown
		m.dir.Store(d)
	}
	c := (*d)[ci].Load()
	if c == nil {
		c = new([denseChunk]atomic.Uint64)
		(*d)[ci].Store(c)
	}
	c[uint32(k)%denseChunk].Store(1<<32 | uint64(v))
	return v
}
