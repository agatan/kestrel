package sema

import (
	"sync"
	"testing"
)

// Each type gets its own memo bits, computed once, also when goroutines race on one word.
func TestTypeBoolMemo(t *testing.T) {
	var m TypeBoolMemo
	var calls [64]int32
	var mu sync.Mutex
	var wg sync.WaitGroup
	for g := 0; g < 8; g++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for id := TypeId(1); id < 64; id++ {
				got := m.Get(id, func(x TypeId) bool {
					mu.Lock()
					calls[x]++
					mu.Unlock()
					return x%3 == 0
				})
				if got != (id%3 == 0) {
					t.Errorf("type %d: %v", id, got)
				}
			}
		}()
	}
	wg.Wait()
	for id := 1; id < 64; id++ {
		if calls[id] == 0 || calls[id] > 8 {
			t.Errorf("type %d computed %d times", id, calls[id])
		}
	}
	if !m.Get(3, func(TypeId) bool { t.Fatal("recomputed"); return false }) {
		t.Fatal("lost value")
	}
}
