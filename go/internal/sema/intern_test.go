package sema

import (
	"fmt"
	"sync"
	"testing"
)

// Concurrent interning of overlapping keys gives one id per key (lock-free lookups, copy-on-write
// growth and key chunks over the shard lock).
func TestBytesInternerConcurrent(t *testing.T) {
	in := NewBytesInterner[string]()
	const keys = 20000
	ids := make([][]uint32, 8)
	var wg sync.WaitGroup
	for g := range ids {
		wg.Add(1)
		go func(g int) {
			defer wg.Done()
			ids[g] = make([]uint32, keys)
			for i := 0; i < keys; i++ {
				k := (i*7 + g*13) % keys
				key := fmt.Sprintf("key-%d-%s", k, string(make([]byte, k%300)))
				ids[g][k] = in.Intern([]byte(key), func() string { return key })
			}
		}(g)
	}
	wg.Wait()
	seen := map[uint32]int{}
	for k := 0; k < keys; k++ {
		id := ids[0][k]
		for g := range ids {
			if ids[g][k] != id {
				t.Fatalf("key %d: ids %d and %d", k, id, ids[g][k])
			}
		}
		if prev, ok := seen[id]; ok {
			t.Fatalf("keys %d and %d share id %d", prev, k, id)
		}
		seen[id] = k
		if want := fmt.Sprintf("key-%d-%s", k, string(make([]byte, k%300))); *in.Get(id) != want {
			t.Fatalf("value of key %d", k)
		}
	}
	// A key larger than a chunk.
	big := make([]byte, 3*keyChunk)
	a := in.Intern(big, func() string { return "big" })
	if b := in.Intern(append([]byte(nil), big...), func() string { return "other" }); a != b || *in.Get(a) != "big" {
		t.Fatal("large key")
	}
}
