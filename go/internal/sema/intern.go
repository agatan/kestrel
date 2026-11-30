// Package sema is the semantic model of ktrs: names, types and symbols, the counterpart of
// FIR (port of crates/ktrs_sema).
package sema

// Global, concurrent, append-only interning (port of crates/ktrs_sema/src/intern.rs).
//
// ktrs is a batch tool: everything interned lives for the whole process, so interned data is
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
}

func (s *store[V]) slot(id uint32) *V {
	c := s.chunks[id>>chunkBits].Load()
	if c == nil {
		c = new([chunkSize]V)
		if !s.chunks[id>>chunkBits].CompareAndSwap(nil, c) {
			c = s.chunks[id>>chunkBits].Load()
		}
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

type shard[K comparable] struct {
	mu sync.RWMutex
	m  map[K]uint32
}

// Interner hash-conses values by a comparable key: equal keys get the same id.
type Interner[K comparable, V any] struct {
	seed   maphash.Seed
	shards [shards]shard[K]
	vals   store[V]
	next   atomic.Uint32
}

func NewInterner[K comparable, V any]() *Interner[K, V] {
	in := &Interner[K, V]{seed: maphash.MakeSeed()}
	in.next.Store(firstIndex)
	for i := range in.shards {
		in.shards[i].m = map[K]uint32{}
	}
	return in
}

// Intern returns the id of key, creating its value with mk on a miss.
func (in *Interner[K, V]) Intern(key K, mk func() V) uint32 {
	sh := &in.shards[maphash.Comparable(in.seed, key)&shardMask]
	sh.mu.RLock()
	id, ok := sh.m[key]
	sh.mu.RUnlock()
	if ok {
		return id
	}
	sh.mu.Lock()
	defer sh.mu.Unlock()
	if id, ok := sh.m[key]; ok {
		return id
	}
	id = in.next.Add(1) - 1
	if id >= maxChunks*chunkSize {
		panic("sema: interner id overflow")
	}
	*in.vals.slot(id) = mk()
	sh.m[key] = id
	return id
}

// Lookup is the id of key, if interned.
func (in *Interner[K, V]) Lookup(key K) (uint32, bool) {
	sh := &in.shards[maphash.Comparable(in.seed, key)&shardMask]
	sh.mu.RLock()
	id, ok := sh.m[key]
	sh.mu.RUnlock()
	return id, ok
}

func (in *Interner[K, V]) Get(id uint32) *V { return in.vals.get(id) }

// BytesInterner hash-conses values by a byte encoding. Each shard is an open-addressing
// table of 16-byte slots (hash, id, key offset and length) over an append-only key arena:
// one hash per lookup, and an insert allocates nothing but its value's own data.
type BytesInterner[V any] struct {
	seed   maphash.Seed
	shards [shards]bytesShard
	vals   store[V]
	next   atomic.Uint32
}

type bytesSlot struct {
	hash, id, chunk, off, n uint32 // id 0: empty
}

// keyChunk is the size of the key arena's chunks: a key is written once and never moved.
const keyChunk = 64 << 10

type bytesShard struct {
	mu    sync.RWMutex
	slots []bytesSlot // power-of-two length
	used  int
	keys  [][]byte // chunks; the last one is being filled
}

func (sh *bytesShard) key(sl *bytesSlot) []byte { return sh.keys[sl.chunk][sl.off : sl.off+sl.n] }

// addKey copies key into the arena: (chunk, offset).
func (sh *bytesShard) addKey(key []byte) (uint32, uint32) {
	last := len(sh.keys) - 1
	if last < 0 || len(sh.keys[last])+len(key) > cap(sh.keys[last]) {
		if len(sh.keys) >= 1<<32-1 {
			panic("sema: interner key arena overflow")
		}
		sh.keys = append(sh.keys, make([]byte, 0, max(keyChunk, len(key))))
		last++
	}
	off := len(sh.keys[last])
	sh.keys[last] = append(sh.keys[last], key...)
	return uint32(last), uint32(off)
}

func NewBytesInterner[V any]() *BytesInterner[V] {
	in := &BytesInterner[V]{seed: maphash.MakeSeed()}
	in.next.Store(firstIndex)
	for i := range in.shards {
		in.shards[i].slots = make([]bytesSlot, 64)
	}
	return in
}

func (sh *bytesShard) find(h uint32, key []byte) (uint32, int) {
	mask := len(sh.slots) - 1
	for i := int(h) & mask; ; i = (i + 1) & mask {
		sl := &sh.slots[i]
		if sl.id == 0 {
			return 0, i
		}
		if sl.hash == h && int(sl.n) == len(key) && string(sh.key(sl)) == string(key) {
			return sl.id, i
		}
	}
}

func (sh *bytesShard) grow() {
	old := sh.slots
	sh.slots = make([]bytesSlot, 2*len(old))
	mask := len(sh.slots) - 1
	for _, sl := range old {
		if sl.id == 0 {
			continue
		}
		i := int(sl.hash) & mask
		for sh.slots[i].id != 0 {
			i = (i + 1) & mask
		}
		sh.slots[i] = sl
	}
}

// Intern returns the id of the value encoded by key, creating it with mk on a miss. key is
// not retained.
func (in *BytesInterner[V]) Intern(key []byte, mk func() V) uint32 {
	h64 := maphash.Bytes(in.seed, key)
	sh := &in.shards[h64&shardMask]
	h := uint32(h64 >> 32)
	sh.mu.RLock()
	id, _ := sh.find(h, key)
	sh.mu.RUnlock()
	if id != 0 {
		return id
	}
	sh.mu.Lock()
	defer sh.mu.Unlock()
	id, slot := sh.find(h, key)
	if id != 0 {
		return id
	}
	id = in.next.Add(1) - 1
	if id >= maxChunks*chunkSize {
		panic("sema: interner id overflow")
	}
	*in.vals.slot(id) = mk()
	chunk, off := sh.addKey(key)
	sh.slots[slot] = bytesSlot{h, id, chunk, off, uint32(len(key))}
	if sh.used++; sh.used*4 >= len(sh.slots)*3 {
		sh.grow()
	}
	return id
}

func (in *BytesInterner[V]) Get(id uint32) *V { return in.vals.get(id) }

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
