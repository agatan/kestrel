package goroutine

import (
	"sync"
	"testing"
)

// Key is stable within a goroutine and differs between live goroutines.
func TestKeyPerGoroutine(t *testing.T) {
	const n = 64
	ids := make([]uint64, n)
	var start, done sync.WaitGroup
	start.Add(1)
	done.Add(n)
	for i := range n {
		go func() {
			defer done.Done()
			a := Key()
			start.Wait()
			if b := Key(); a != b {
				t.Errorf("key changed within a goroutine: %x, %x", a, b)
			}
			ids[i] = a
		}()
	}
	start.Done()
	done.Wait()
	seen := map[uint64]bool{}
	for _, id := range ids {
		if seen[id] {
			t.Fatalf("key %x shared by two live goroutines", id)
		}
		seen[id] = true
	}
}
