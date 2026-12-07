// Package sema is the semantic model of kestrel: names, types and symbols, the counterpart of
// FIR (port of crates/kestrel_sema).
package sema

// Global, concurrent, append-only interning (port of crates/kestrel_sema/src/intern.rs).
//
// kestrel is a batch tool: everything interned lives for the whole process, so interned data is
// handed out by pointer and compared by id, as the Kotlin compiler shares immutable `Name` and
// `ConeKotlinType` objects. Ids start at 1: 0 is free for "none" (Rust's `IdNz`). Ids depend
// on the order of interning across goroutines, so nothing may depend on their values.

import (
	"hash/maphash"
	"sync"
	"sync/atomic"
)

const (
	shards     = 64
	chunkBits  = 12
	chunkSize  = 1 << chunkBits
	maxChunks  = 1 << 16 // 2^28 ids per table
	shardMask  = shards - 1
	firstIndex = 1
)

// store holds values by id in lazily allocated chunks; a value is written before its id is
// published (under a shard lock or through an atomic counter's owner).
type store[V any] struct {
	chunks [maxChunks]atomic.Pointer[[chunkSize]V]
	// grow serializes the allocation of a missing chunk: without it, every goroutine reaching
	// a new chunk at once allocated one (up to several hundred KiB each) and all but the
	// winner of the publication threw theirs away. It is a leaf lock (held for one allocation).
	grow sync.Mutex
}

func (s *store[V]) slot(id uint32) *V {
	p := &s.chunks[id>>chunkBits]
	c := p.Load()
	if c == nil {
		s.grow.Lock()
		if c = p.Load(); c == nil {
			c = new([chunkSize]V)
			p.Store(c)
		}
		s.grow.Unlock()
	}
	return &c[id&(chunkSize-1)]
}

func (s *store[V]) get(id uint32) *V {
	c := s.chunks[id>>chunkBits].Load()
	if c == nil {
		panic("sema: unknown interned id")
	}
	return &c[id&(chunkSize-1)]
}

// shard is an open-addressing table of (hash, id) slots over the interner's keys. Lookups take
// no lock: a slot's id is stored atomically after its hash and after the key and value of the
// id, and the table grows by copy-on-write; inserts lock the shard.
type shard struct {
	mu    sync.Mutex
	slots atomic.Pointer[[]internSlot]
	used  int
}

type internSlot struct {
	hash uint32
	id   uint32 // atomic; 0: empty
}

// Interner hash-conses values by a comparable key: equal keys get the same id.
type Interner[K comparable, V any] struct {
	seed   maphash.Seed
	shards [shards]shard
	keys   store[K]
	vals   store[V]
	next   atomic.Uint32
}

func NewInterner[K comparable, V any]() *Interner[K, V] {
	in := &Interner[K, V]{seed: maphash.MakeSeed()}
	in.next.Store(firstIndex)
	for i := range in.shards {
		slots := make([]internSlot, 16)
		in.shards[i].slots.Store(&slots)
	}
	return in
}

// find looks key (hashed h) up in slots: its id, or 0 and the free slot to use.
func (in *Interner[K, V]) find(slots []internSlot, h uint32, key K) (uint32, int) {
	mask := len(slots) - 1
	for i := int(h) & mask; ; i = (i + 1) & mask {
		sl := &slots[i]
		id := atomic.LoadUint32(&sl.id)
		if id == 0 {
			return 0, i
		}
		if sl.hash == h && *in.keys.get(id) == key {
			return id, i
		}
	}
}

// Intern returns the id of key, creating its value with mk on a miss.
func (in *Interner[K, V]) Intern(key K, mk func() V) uint32 {
	h64 := maphash.Comparable(in.seed, key)
	sh, h := &in.shards[h64&shardMask], uint32(h64>>32)
	if id, _ := in.find(*sh.slots.Load(), h, key); id != 0 {
		return id
	}
	sh.mu.Lock()
	defer sh.mu.Unlock()
	slots := *sh.slots.Load()
	id, slot := in.find(slots, h, key)
	if id != 0 {
		return id
	}
	id = in.next.Add(1) - 1
	if id >= maxChunks*chunkSize {
		panic("sema: interner id overflow")
	}
	*in.keys.slot(id) = key
	*in.vals.slot(id) = mk()
	sl := &slots[slot]
	sl.hash = h
	atomic.StoreUint32(&sl.id, id)
	if sh.used++; sh.used*4 >= len(slots)*3 {
		grown := make([]internSlot, 2*len(slots))
		mask := len(grown) - 1
		for _, x := range slots {
			if x.id == 0 {
				continue
			}
			i := int(x.hash) & mask
			for grown[i].id != 0 {
				i = (i + 1) & mask
			}
			grown[i] = x
		}
		sh.slots.Store(&grown)
	}
	return id
}

// Lookup is the id of key, if interned.
func (in *Interner[K, V]) Lookup(key K) (uint32, bool) {
	h64 := maphash.Comparable(in.seed, key)
	id, _ := in.find(*in.shards[h64&shardMask].slots.Load(), uint32(h64>>32), key)
	return id, id != 0
}

func (in *Interner[K, V]) Get(id uint32) *V { return in.vals.get(id) }

// BytesInterner hash-conses values by a byte encoding. Each shard is an open-addressing
// table of 20-byte slots (hash, id, key chunk, offset and length) over an append-only key arena:
// one hash per lookup, and an insert allocates nothing but its value's own data. Lookups of
// interned keys take no lock: a slot's id is stored atomically after its other fields, the
// table grows by copy-on-write, and key chunks are never resized; a miss is confirmed under
// the shard lock.
type BytesInterner[V any] struct {
	seed   maphash.Seed
	shards [shards]bytesShard
	vals   store[V]
	next   atomic.Uint32
}

type bytesSlot struct {
	hash, id, chunk, off, n uint32 // id 0: empty (read and written atomically)
}

// keyChunk is the size of the key arena's chunks: a key is written once and never moved.
const keyChunk = 64 << 10

type bytesShard struct {
	mu    sync.Mutex
	slots atomic.Pointer[[]bytesSlot] // power-of-two length
	used  int
	// keys are the chunks (allocated at their full length, never resized), published with
	// atomic stores of the list; fill is the used length of the last one (writers only).
	keys atomic.Pointer[[][]byte]
	fill int
}

func keyOf(keys [][]byte, sl *bytesSlot) []byte { return keys[sl.chunk][sl.off : sl.off+sl.n] }

// addKey copies key into the arena: (chunk, offset). Called with the shard lock held.
func (sh *bytesShard) addKey(key []byte) (uint32, uint32) {
	var keys [][]byte
	if p := sh.keys.Load(); p != nil {
		keys = *p
	}
	last := len(keys) - 1
	if last < 0 || sh.fill+len(key) > len(keys[last]) {
		if len(keys) >= 1<<32-1 {
			panic("sema: interner key arena overflow")
		}
		grown := append(keys, make([]byte, max(keyChunk, len(key))))
		sh.keys.Store(&grown)
		keys = grown
		last++
		sh.fill = 0
	}
	off := sh.fill
	copy(keys[last][off:], key)
	sh.fill += len(key)
	return uint32(last), uint32(off)
}

func NewBytesInterner[V any]() *BytesInterner[V] {
	in := &BytesInterner[V]{seed: maphash.MakeSeed()}
	in.next.Store(firstIndex)
	for i := range in.shards {
		slots := make([]bytesSlot, 64)
		in.shards[i].slots.Store(&slots)
	}
	return in
}

// find looks key up in slots: its id, or 0 and the free slot to use.
func (sh *bytesShard) find(slots []bytesSlot, h uint32, key []byte) (uint32, int) {
	return findIn(slots, h, key, sh.loadKeys)
}

func (sh *bytesShard) loadKeys() [][]byte { return *sh.keys.Load() }

// findIn is find over the key arena directories returned by loadKeys. A slot's key chunk is
// published before its id, so a directory loaded after the id was read holds the chunk; one
// loaded for an earlier slot of the probe may not (another goroutine added a chunk and filled
// a later slot meanwhile): it is reloaded then.
func findIn(slots []bytesSlot, h uint32, key []byte, loadKeys func() [][]byte) (uint32, int) {
	mask := len(slots) - 1
	var keys [][]byte
	for i := int(h) & mask; ; i = (i + 1) & mask {
		sl := &slots[i]
		id := atomic.LoadUint32(&sl.id)
		if id == 0 {
			return 0, i
		}
		if sl.hash == h && int(sl.n) == len(key) {
			if int(sl.chunk) >= len(keys) {
				keys = loadKeys()
			}
			if string(keyOf(keys, sl)) == string(key) {
				return id, i
			}
		}
	}
}

// grow replaces the table by one twice as large. Called with the shard lock held.
func (sh *bytesShard) grow() {
	old := *sh.slots.Load()
	slots := make([]bytesSlot, 2*len(old))
	mask := len(slots) - 1
	for _, sl := range old {
		if sl.id == 0 {
			continue
		}
		i := int(sl.hash) & mask
		for slots[i].id != 0 {
			i = (i + 1) & mask
		}
		slots[i] = sl
	}
	sh.slots.Store(&slots)
}

// Intern returns the id of the value encoded by key, creating it with mk on a miss. key is
// not retained.
func (in *BytesInterner[V]) Intern(key []byte, mk func() V) uint32 {
	h64 := maphash.Bytes(in.seed, key)
	return in.internHashed(&in.shards[h64&shardMask], uint32(h64>>32), key, mk)
}

// internHashed is Intern of key with hash h into shard sh.
func (in *BytesInterner[V]) internHashed(sh *bytesShard, h uint32, key []byte, mk func() V) uint32 {
	if id, _ := sh.find(*sh.slots.Load(), h, key); id != 0 {
		return id
	}
	sh.mu.Lock()
	defer sh.mu.Unlock()
	slots := *sh.slots.Load()
	id, slot := sh.find(slots, h, key)
	if id != 0 {
		return id
	}
	id = in.next.Add(1) - 1
	if id >= maxChunks*chunkSize {
		panic("sema: interner id overflow")
	}
	*in.vals.slot(id) = mk()
	chunk, off := sh.addKey(key)
	sl := &slots[slot]
	sl.hash, sl.chunk, sl.off, sl.n = h, chunk, off, uint32(len(key))
	atomic.StoreUint32(&sl.id, id)
	if sh.used++; sh.used*4 >= len(slots)*3 {
		sh.grow()
	}
	return id
}

func (in *BytesInterner[V]) Get(id uint32) *V { return in.vals.get(id) }

// CodedInterner hash-conses values by a byte encoding without keeping the encodings: a slot
// is the key's hash and the value's id (8 bytes), and a key is compared with a stored value by
// the caller's eq, which encodes the value again the way keys are made (so the key equivalence
// is exactly the encoding's; a closure of the caller keeps its buffer on its own stack). Lookups of interned keys take no lock: a value is
// stored before its slot's id is published atomically, the table grows by copy-on-write, and a
// miss is confirmed under the shard lock.
type CodedInterner[V any] struct {
	seed   maphash.Seed
	shards [shards]codedShard
	vals   store[V]
	next   atomic.Uint32
}

type codedSlot struct {
	hash, id uint32 // id 0: empty (read and written atomically)
}

type codedShard struct {
	mu    sync.Mutex
	slots atomic.Pointer[[]codedSlot] // power-of-two length
	used  int
}

func NewCodedInterner[V any]() *CodedInterner[V] {
	in := &CodedInterner[V]{seed: maphash.MakeSeed()}
	in.next.Store(firstIndex)
	for i := range in.shards {
		slots := make([]codedSlot, 64)
		in.shards[i].slots.Store(&slots)
	}
	return in
}

// find looks a key of hash h up in slots (eq: the stored value is the key's): its id, or 0
// and the free slot to use.
func (in *CodedInterner[V]) find(slots []codedSlot, h uint32, eq func(*V) bool) (uint32, int) {
	mask := len(slots) - 1
	for i := int(h) & mask; ; i = (i + 1) & mask {
		sl := &slots[i]
		id := atomic.LoadUint32(&sl.id)
		if id == 0 {
			return 0, i
		}
		if sl.hash == h && eq(in.vals.get(id)) {
			return id, i
		}
	}
}

// grow replaces the table by one twice as large. Called with the shard lock held.
func (sh *codedShard) grow() {
	old := *sh.slots.Load()
	slots := make([]codedSlot, 2*len(old))
	mask := len(slots) - 1
	for _, sl := range old {
		if sl.id == 0 {
			continue
		}
		i := int(sl.hash) & mask
		for slots[i].id != 0 {
			i = (i + 1) & mask
		}
		slots[i] = sl
	}
	sh.slots.Store(&slots)
}

// Intern returns the id of the value encoded by key, creating it with mk on a miss. eq tells
// whether a stored value encodes to key (the value mk makes must). key is not retained.
func (in *CodedInterner[V]) Intern(key []byte, eq func(*V) bool, mk func() V) uint32 {
	h64 := maphash.Bytes(in.seed, key)
	return in.internHashed(&in.shards[h64&shardMask], uint32(h64>>32), eq, mk)
}

// internHashed is Intern with hash h into shard sh.
func (in *CodedInterner[V]) internHashed(sh *codedShard, h uint32, eq func(*V) bool, mk func() V) uint32 {
	if id, _ := in.find(*sh.slots.Load(), h, eq); id != 0 {
		return id
	}
	sh.mu.Lock()
	defer sh.mu.Unlock()
	slots := *sh.slots.Load()
	id, slot := in.find(slots, h, eq)
	if id != 0 {
		return id
	}
	id = in.next.Add(1) - 1
	if id >= maxChunks*chunkSize {
		panic("sema: interner id overflow")
	}
	*in.vals.slot(id) = mk()
	sl := &slots[slot]
	sl.hash = h
	atomic.StoreUint32(&sl.id, id)
	if sh.used++; sh.used*4 >= len(slots)*3 {
		sh.grow()
	}
	return id
}

func (in *CodedInterner[V]) Get(id uint32) *V { return in.vals.get(id) }

// Arena is an append-only table with stable ids and no deduplication.
type Arena[V any] struct {
	vals store[V]
	next atomic.Uint32
}

func NewArena[V any]() *Arena[V] {
	a := &Arena[V]{}
	a.next.Store(firstIndex)
	return a
}

// Alloc initializes a fresh value in place (values may hold atomics) and returns its id. The
// id may be handed to other goroutines only through a synchronizing operation (as any Go
// value).
func (a *Arena[V]) Alloc(init func(*V)) uint32 {
	id := a.next.Add(1) - 1
	if id >= maxChunks*chunkSize {
		panic("sema: arena id overflow")
	}
	init(a.vals.slot(id))
	return id
}

// Once is a value set at most once (Rust's OnceLock): later phases fill symbol data.
type Once[T any] struct{ p atomic.Pointer[T] }

// Get is the value; false when unset.
func (o *Once[T]) Get() (T, bool) {
	if p := o.p.Load(); p != nil {
		return *p, true
	}
	var zero T
	return zero, false
}

// Set stores v; false when a value was already set (which is kept).
func (o *Once[T]) Set(v T) bool { return o.p.CompareAndSwap(nil, &v) }

// SetPointer is Set with caller-owned storage, so one allocation can back the values of
// several Onces (symbols filled at creation); *p must not change afterwards.
func (o *Once[T]) SetPointer(p *T) bool { return o.p.CompareAndSwap(nil, p) }

// GetOrInit is the value, computed by f when unset (f may run more than once concurrently;
// the first stored value wins).
func (o *Once[T]) GetOrInit(f func() T) T {
	if p := o.p.Load(); p != nil {
		return *p
	}
	v := f()
	if o.p.CompareAndSwap(nil, &v) {
		return v
	}
	return *o.p.Load()
}

func (a *Arena[V]) Get(id uint32) *V { return a.vals.get(id) }

// Len is the number of values allocated.
func (a *Arena[V]) Len() int { return int(a.next.Load() - firstIndex) }
