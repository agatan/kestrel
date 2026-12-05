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

// A probe that compared an earlier slot with the key arena directory of that moment reloads
// the directory for a later slot whose key chunk was added after it (review of Phase 12: the
// stale directory made keyOf index out of range).
func TestFindReloadsKeyDirectoryForNewerChunks(t *testing.T) {
	chunk0, chunk1 := []byte("aaaa"), []byte("bbbb")
	slots := make([]bytesSlot, 8)
	const h = 3
	slots[3] = bytesSlot{hash: h, id: 1, chunk: 0, off: 0, n: 4}
	slots[4] = bytesSlot{hash: h, id: 2, chunk: 1, off: 0, n: 4}
	loads := 0
	load := func() [][]byte {
		loads++
		if loads == 1 {
			return [][]byte{chunk0} // read before chunk 1 was published
		}
		return [][]byte{chunk0, chunk1}
	}
	if id, _ := findIn(slots, h, []byte("bbbb"), load); id != 2 {
		t.Fatalf("id = %d, want 2", id)
	}
	if loads != 2 {
		t.Fatalf("directory loaded %d times, want 2", loads)
	}
}

// Lookups racing with inserts that add key chunks, every key on one hash (each probe passes
// every slot) and each key a sixteenth of a chunk: every insert can publish a chunk that a
// running probe has not seen.
func TestBytesInternerCollidingKeysAcrossChunks(t *testing.T) {
	in := NewBytesInterner[int]()
	sh := &in.shards[0]
	const h, n, writers = 7, 160, 4
	key := func(i int) []byte {
		k := make([]byte, keyChunk/16)
		copy(k, fmt.Sprintf("key-%d", i))
		return k
	}
	ids := make([]uint32, n)
	var wg sync.WaitGroup
	for w := 0; w < writers; w++ {
		wg.Add(1)
		go func(w int) {
			defer wg.Done()
			for i := w; i < n; i += writers {
				ids[i] = in.internHashed(sh, h, key(i), func() int { return i })
			}
		}(w)
	}
	for r := 0; r < 4; r++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for round := 0; round < 20; round++ {
				for i := 0; i < n; i++ {
					if id, _ := sh.find(*sh.slots.Load(), h, key(i)); id != 0 && *in.Get(id) != i {
						t.Errorf("key %d found as %d", i, *in.Get(id))
						return
					}
				}
			}
		}()
	}
	wg.Wait()
	for i := 0; i < n; i++ {
		if *in.Get(ids[i]) != i {
			t.Fatalf("key %d has the value %d", i, *in.Get(ids[i]))
		}
	}
}

// Goroutines reaching a missing chunk at once share one allocation: each slot of the chunk is
// written once and every goroutine sees the others' writes (no chunk is replaced or dropped).
func TestStoreSlotConcurrentChunkCreation(t *testing.T) {
	var s store[uint32]
	const goroutines = 16
	var wg sync.WaitGroup
	start := make(chan struct{})
	for g := range goroutines {
		wg.Add(1)
		go func(g int) {
			defer wg.Done()
			<-start
			for id := uint32(g); id < 3*chunkSize; id += goroutines {
				*s.slot(id) = id + 1
			}
		}(g)
	}
	close(start)
	wg.Wait()
	for id := uint32(0); id < 3*chunkSize; id++ {
		if got := *s.get(id); got != id+1 {
			t.Fatalf("slot %d = %d, want %d (a chunk was replaced)", id, got, id+1)
		}
	}
}

// CodedInterner keeps no keys: values are compared by the caller's eq (Wave 3 B1). Concurrent
// interning of overlapping keys gives one id per key, also when every key has the same hash
// slot neighbourhood (a tiny table grows from 64 slots under contention) and when eq is the
// only thing telling two keys of equal hash apart.
func TestCodedInternerConcurrent(t *testing.T) {
	in := NewCodedInterner[string]()
	const keys = 20000
	ids := make([][]uint32, 8)
	var wg sync.WaitGroup
	for g := range ids {
		wg.Go(func() {
			ids[g] = make([]uint32, keys)
			for i := 0; i < keys; i++ {
				k := (i*7 + g*13) % keys
				key := fmt.Sprintf("key-%d-%s", k, string(make([]byte, k%300)))
				ids[g][k] = in.Intern([]byte(key), func(v *string) bool { return *v == key }, func() string { return key })
			}
		})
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
		if other, dup := seen[id]; dup {
			t.Fatalf("keys %d and %d share id %d", k, other, id)
		}
		seen[id] = k
		if want := fmt.Sprintf("key-%d-%s", k, string(make([]byte, k%300))); *in.Get(id) != want {
			t.Fatalf("id %d holds %q, want key %d", id, *in.Get(id), k)
		}
	}
	// Equal hashes: the same key bytes with an eq that also looks at a value the key does not
	// encode keep distinct values apart.
	a := in.Intern([]byte("same"), func(v *string) bool { return *v == "A" }, func() string { return "A" })
	b := in.Intern([]byte("same"), func(v *string) bool { return *v == "B" }, func() string { return "B" })
	if a == b || *in.Get(a) != "A" || *in.Get(b) != "B" {
		t.Fatalf("equal hashes: ids %d %d, values %q %q", a, b, *in.Get(a), *in.Get(b))
	}
	if again := in.Intern([]byte("same"), func(v *string) bool { return *v == "B" }, func() string { return "B" }); again != b {
		t.Fatalf("equal hashes: B interned again as %d, want %d", again, b)
	}
}

// With the type tables' real equality (re-encoding the stored value with its key function),
// distinct keys forced into one hash slot get distinct ids, and the same key interned again
// (from a fresh value) gets its first id, also after the table grew past them.
func TestCodedInternerReencodingEquality(t *testing.T) {
	in := NewCodedInterner[Attrs]()
	intern := func(a Attrs, h uint32) uint32 {
		var buf [64]byte
		key := a.key(buf[:0])
		return in.internHashed(&in.shards[0], h, func(stored *Attrs) bool {
			var b [256]byte
			return string(stored.key(b[:0])) == string(key)
		}, func() Attrs { return a })
	}
	attrs := func(i int) Attrs {
		return Attrs{Flags: uint16(i), Annotations: []ClassId{ParseClassId(fmt.Sprintf("a/A%d", i))}}
	}
	const n = 200 // past the first growth of the 64-slot table
	ids := make([]uint32, n)
	for i := range ids {
		ids[i] = intern(attrs(i), 7) // the same hash for every key
	}
	for i := range ids {
		if again := intern(attrs(i), 7); again != ids[i] {
			t.Fatalf("key %d interned again as %d, want %d", i, again, ids[i])
		}
		for j := range i {
			if ids[j] == ids[i] {
				t.Fatalf("keys %d and %d share id %d", i, j, ids[i])
			}
		}
		if got := in.Get(ids[i]); got.Flags != uint16(i) {
			t.Fatalf("id %d holds flags %d, want %d", ids[i], got.Flags, i)
		}
	}
}
