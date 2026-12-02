package goroutine

import (
	"sync"
	"testing"
)

// Key is stable within a goroutine and differs between live goroutines. Every goroutine stays
// alive until all keys are compared (a finished goroutine's g may be reused).
func TestKeyPerGoroutine(t *testing.T) {
	const n = 64
	ids := make([]uint64, n)
	var recorded, done sync.WaitGroup
	release := make(chan struct{})
	recorded.Add(n)
	done.Add(n)
	for i := range n {
		go func() {
			defer done.Done()
			ids[i] = Key()
			recorded.Done()
			<-release
			if b := Key(); ids[i] != b {
				t.Errorf("key changed within a goroutine: %x, %x", ids[i], b)
			}
		}()
	}
	recorded.Wait()
	seen := map[uint64]bool{}
	for _, id := range ids {
		if seen[id] {
			t.Errorf("key %x shared by two live goroutines", id)
		}
		seen[id] = true
	}
	close(release)
	done.Wait()
}

// The key survives stack growth (the stack is copied, the goroutine stays the same).
func TestKeyAcrossStackGrowth(t *testing.T) {
	before := Key()
	var deep func(n int) uint64
	deep = func(n int) uint64 {
		var pad [256]byte
		pad[n%len(pad)] = byte(n)
		if n == 0 {
			return Key() + uint64(pad[0]&0)
		}
		return deep(n - 1)
	}
	if inner := deep(20000); inner != before {
		t.Fatalf("key changed after stack growth: %x, %x", before, inner)
	}
	if after := Key(); after != before {
		t.Fatalf("key changed after the stack shrank: %x, %x", before, after)
	}
}
