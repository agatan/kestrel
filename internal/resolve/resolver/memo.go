package resolver

import (
	"fmt"
	"math"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/perfcount"
)

var idMemoRace = perfcount.NewRace("resolver.idMemo")

// memo is a concurrent memo of a cheap, deterministic lookup (racing computations yield equal
// values). Reads take no lock: the lookups run from every worker of a parallel phase, and a
// shared RWMutex serialized them.
type memo[K comparable, V any] struct {
	m sync.Map
}

func (m *memo[K, V]) clear() { m.m.Clear() }

func (m *memo[K, V]) getOrCompute(k K, f func() V) V {
	if v, ok := m.m.Load(k); ok {
		return v.(V)
	}
	v, _ := m.m.LoadOrStore(k, f())
	return v.(V)
}

// idMemo is a memo of a cheap, deterministic lookup from 32-bit ids to 32-bit values, the class
// and package lookups of a session (hundreds of thousands per body phase). Reads are lock-free
// probes of an open-addressing table of packed slots (key+1)<<32 | value; an empty slot is 0.
// Misses insert under a mutex and replace the table with a larger copy when it is half full;
// readers of a replaced table still see a consistent (older) table.
type idMemo[K ~uint32, V ~uint32] struct {
	table atomic.Pointer[[]atomic.Uint64]
	mu    sync.Mutex
	n     int
}

func idSlot(k uint32, mask uint64) uint64 { return (uint64(k) * 0x9E3779B97F4A7C15 >> 32) & mask }

func (m *idMemo[K, V]) load(t *[]atomic.Uint64, k K) (V, bool) {
	if t == nil {
		return 0, false
	}
	mask := uint64(len(*t) - 1)
	want := uint64(k) + 1
	for i := idSlot(uint32(k), mask); ; i = (i + 1) & mask {
		s := (*t)[i].Load()
		if s == 0 {
			return 0, false
		}
		if s>>32 == want {
			return V(uint32(s)), true
		}
	}
}

func (m *idMemo[K, V]) clear() {
	m.mu.Lock()
	m.table.Store(nil)
	m.n = 0
	m.mu.Unlock()
}

func (m *idMemo[K, V]) getOrCompute(k K, f func() V) V {
	if uint32(k) == math.MaxUint32 {
		panic(fmt.Sprintf("resolver: id %d out of the memo's range", k))
	}
	if v, ok := m.load(m.table.Load(), k); ok {
		return v
	}
	start := perfcount.Now()
	v := f()
	m.mu.Lock()
	defer m.mu.Unlock()
	t := m.table.Load()
	if old, ok := m.load(t, k); ok {
		if perfcount.On {
			idMemoRace.Build(start, true)
		}
		return old
	}
	if perfcount.On {
		idMemoRace.Build(start, false)
	}
	if t == nil || 2*(m.n+1) > len(*t) {
		size := 64
		if t != nil {
			size = 2 * len(*t)
		}
		grown := make([]atomic.Uint64, size)
		if t != nil {
			for i := range *t {
				if s := (*t)[i].Load(); s != 0 {
					insertIdSlot(grown, s)
				}
			}
		}
		t = &grown
		m.table.Store(t)
	}
	insertIdSlot(*t, (uint64(k)+1)<<32|uint64(v))
	m.n++
	return v
}

func insertIdSlot(t []atomic.Uint64, s uint64) {
	mask := uint64(len(t) - 1)
	for i := idSlot(uint32(s>>32-1), mask); ; i = (i + 1) & mask {
		if t[i].Load() == 0 {
			t[i].Store(s)
			return
		}
	}
}
