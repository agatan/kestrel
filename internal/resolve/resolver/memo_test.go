package resolver

import (
	"sync"
	"testing"
)

// The id memo returns every inserted value through table growth, from concurrent goroutines,
// and forgets everything on clear.
func TestIdMemo(t *testing.T) {
	var m idMemo[uint32, uint32]
	var wg sync.WaitGroup
	for g := 0; g < 8; g++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := uint32(0); i < 20000; i++ {
				if v := m.getOrCompute(i*7, func() uint32 { return i ^ 0x5555 }); v != i^0x5555 {
					t.Errorf("key %d: %d", i*7, v)
					return
				}
			}
		}()
	}
	wg.Wait()
	for i := uint32(0); i < 20000; i++ {
		if v := m.getOrCompute(i*7, func() uint32 { t.Fatalf("recomputed %d", i*7); return 0 }); v != i^0x5555 {
			t.Fatalf("key %d: %d", i*7, v)
		}
	}
	if v := m.getOrCompute(0, func() uint32 { return 0 }); v != 0x5555 {
		t.Fatalf("key 0: %d", v)
	}
	m.clear()
	if v := m.getOrCompute(7, func() uint32 { return 1 }); v != 1 {
		t.Fatalf("after clear: %d", v)
	}
}
