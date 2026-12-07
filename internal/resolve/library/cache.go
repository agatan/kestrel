package library

// Concurrent caches for library symbols (the role of FirCache / FirCachesFactory; port of
// crates/kestrel_resolve/src/library/cache.rs).
//
//   - onceMap: exactly-once computation per key (createCache). The slot of a key is created
//     under the shard lock and computed outside it, so concurrent requests for the same key
//     wait for that slot while other keys proceed. Values live for the whole process, like
//     every symbol.
//   - memoMap: a memo of session-level lookup results derived from onceMaps; concurrent
//     computations of one key are deduplicated (flight.Group: a lookup waits for the one in
//     progress unless the wait would close a cycle, then it computes too and the first stored
//     value wins).

import (
	"hash/maphash"
	"sync"

	"github.com/agatan/kestrel/internal/flight"
	"github.com/agatan/kestrel/internal/perfcount"
)

var memoRace = perfcount.NewRace("library.memoMap")

const cacheShards = 32

var cacheSeed = maphash.MakeSeed()

func shardOf[K comparable](k K) int {
	return int(maphash.Comparable(cacheSeed, k) % cacheShards)
}

type onceSlot[V any] struct {
	once sync.Once
	v    V
}

type onceMap[K comparable, V any] struct {
	shards [cacheShards]struct {
		sync.Mutex
		m map[K]*onceSlot[V]
	}
}

// getOrInit is the value for k, computed with init exactly once process-wide. init must not
// request the same key (it would deadlock, as a recursive FirCache computation would loop).
func (m *onceMap[K, V]) getOrInit(k K, init func() V) V {
	sh := &m.shards[shardOf(k)]
	sh.Lock()
	if sh.m == nil {
		sh.m = map[K]*onceSlot[V]{}
	}
	slot, ok := sh.m[k]
	if !ok {
		slot = &onceSlot[V]{}
		sh.m[k] = slot
	}
	sh.Unlock()
	slot.once.Do(func() { slot.v = init() })
	return slot.v
}

type memoMap[K comparable, V any] struct {
	shards [cacheShards]memoShard[K, V]
	// flying deduplicates concurrent computations of a key.
	flying flight.Group[K]
}

type memoShard[K comparable, V any] struct {
	sync.RWMutex
	m map[K]V
}

func (m *memoMap[K, V]) getOrCompute(k K, compute func() V) V {
	sh := &m.shards[shardOf(k)]
	for {
		sh.RLock()
		v, ok := sh.m[k]
		sh.RUnlock()
		if ok {
			return v
		}
		// One computation per key at a time: a lookup meeting one in progress waits for it
		// (refused where the wait would close a cycle; then it computes too).
		if m.flying.Do(k, func() { v = m.compute(sh, k, compute) }) {
			return v
		}
	}
}

// compute computes the value of k and stores it, or returns the one stored meanwhile.
func (m *memoMap[K, V]) compute(sh *memoShard[K, V], k K, compute func() V) V {
	start := perfcount.Now()
	v := compute()
	sh.Lock()
	defer sh.Unlock()
	if old, ok := sh.m[k]; ok {
		if perfcount.On {
			memoRace.Build(start, true)
		}
		return old
	}
	if perfcount.On {
		memoRace.Build(start, false)
	}
	if sh.m == nil {
		sh.m = map[K]V{}
	}
	sh.m[k] = v
	return v
}
