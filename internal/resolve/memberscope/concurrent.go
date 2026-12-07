package memberscope

// Insert-only concurrent maps used by scope caches (port of scopes/member/concurrent.rs).
// Values are built outside the lock (building a scope recursively builds the scopes of
// supertypes, which go through the same caches), then published with insert-if-absent: when
// two goroutines race, both build and the first insert wins; the loser's value is dropped
// before anybody saw it, so every reader observes one canonical value per key (identity of
// scopes and fake overrides matters for FIR semantics).

import (
	"hash/maphash"
	"sync"

	"github.com/agatan/kestrel/internal/perfcount"
)

var (
	shardedRace = perfcount.NewRace("memberscope.shardedMap")
	smallRace   = perfcount.NewRace("memberscope.smallMap")
)

const mapShards = 16

var mapSeed = maphash.MakeSeed()

type shardedMap[K comparable, V any] struct {
	shards [mapShards]struct {
		sync.RWMutex
		m map[K]V
	}
}

func (s *shardedMap[K, V]) shard(k K) int { return int(maphash.Comparable(mapSeed, k) % mapShards) }

func (s *shardedMap[K, V]) get(k K) (V, bool) {
	sh := &s.shards[s.shard(k)]
	sh.RLock()
	v, ok := sh.m[k]
	sh.RUnlock()
	return v, ok
}

// getOrInsertWith is the value for k, building it (without holding any lock) if absent; build
// may recursively use this map.
func (s *shardedMap[K, V]) getOrInsertWith(k K, build func() V) V {
	if v, ok := s.get(k); ok {
		return v
	}
	if perfcount.On {
		start := perfcount.Now()
		v, inserted := s.insert(k, build())
		shardedRace.Build(start, !inserted)
		return v
	}
	v, _ := s.insert(k, build())
	return v
}

// insertIfAbsent returns the canonical value.
func (s *shardedMap[K, V]) insertIfAbsent(k K, v V) V {
	v, _ = s.insert(k, v)
	return v
}

// insert is insertIfAbsent that also reports whether v was inserted.
func (s *shardedMap[K, V]) insert(k K, v V) (V, bool) {
	sh := &s.shards[s.shard(k)]
	sh.Lock()
	defer sh.Unlock()
	if old, ok := sh.m[k]; ok {
		return old, false
	}
	if sh.m == nil {
		sh.m = map[K]V{}
	}
	sh.m[k] = v
	return v, true
}

// smallMap is the per-name cache of one scope: there are millions of them with a few entries
// each, so one lock per scope.
type smallMap[K comparable, V any] struct {
	mu sync.RWMutex
	m  map[K]V
}

func (s *smallMap[K, V]) get(k K) (V, bool) {
	s.mu.RLock()
	v, ok := s.m[k]
	s.mu.RUnlock()
	return v, ok
}

func (s *smallMap[K, V]) getOrInsertWith(k K, build func() V) V {
	if v, ok := s.get(k); ok {
		return v
	}
	start := perfcount.Now()
	v := build()
	s.mu.Lock()
	defer s.mu.Unlock()
	if old, ok := s.m[k]; ok {
		if perfcount.On {
			smallRace.Build(start, true)
		}
		return old
	}
	if perfcount.On {
		smallRace.Build(start, false)
	}
	if s.m == nil {
		s.m = map[K]V{}
	}
	s.m[k] = v
	return v
}
