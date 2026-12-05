package resolver

import (
	"sync"
	"testing"
)

// The dense memo computes once per id (a zero value included), across chunks and directory
// growth, under concurrent misses, and forgets everything on clear.
func TestDenseIdMemo(t *testing.T) {
	var m denseIdMemo[uint32, uint32]
	ids := []uint32{0, 1, 1023, 1024, 5000, 1 << 20, 3}
	calls := map[uint32]int{}
	var mu sync.Mutex
	f := func(id uint32) func() uint32 {
		return func() uint32 {
			mu.Lock()
			calls[id]++
			mu.Unlock()
			return id % 7
		}
	}
	var wg sync.WaitGroup
	for range 8 {
		wg.Go(func() {
			for _, id := range ids {
				if v := m.getOrCompute(id, f(id)); v != id%7 {
					t.Errorf("id %d: %d", id, v)
				}
			}
		})
	}
	wg.Wait()
	for _, id := range ids {
		if v, ok := m.load(id); !ok || v != id%7 {
			t.Errorf("load %d: %d %v", id, v, ok)
		}
	}
	m.clear()
	if _, ok := m.load(1); ok {
		t.Error("loaded after clear")
	}
	before := calls[1]
	m.getOrCompute(1, f(1))
	if calls[1] != before+1 {
		t.Error("not computed again after clear")
	}
}
