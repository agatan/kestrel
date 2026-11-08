//! Insert-only concurrent maps used by scope caches.
//!
//! Scope caches are written once per key and read millions of times, from all threads. Values
//! are built *outside* the lock (building a scope recursively builds the scopes of supertypes,
//! which go through the same caches), then published with insert-if-absent: when two threads
//! race, both build and the first insert wins; the loser's value is dropped before anybody saw
//! it, so every reader observes one canonical value per key (identity of scopes and fake
//! overrides matters for FIR semantics). Shards keep read contention low.

use std::hash::{BuildHasher, Hash};

use parking_lot::RwLock;
use rustc_hash::{FxBuildHasher, FxHashMap};

const SHARDS: usize = 16;

/// Shards of the per-name caches inside individual scopes ([`ScopeMap`]): there are millions
/// of them (a few entries each), so fewer, fuller tables keep their memory down.
const SCOPE_SHARDS: usize = 4;

pub struct ShardedMap<K, V, const N: usize = SHARDS> {
    shards: [RwLock<FxHashMap<K, V>>; N],
}

/// A per-name cache of one scope.
pub type ScopeMap<K, V> = ShardedMap<K, V, SCOPE_SHARDS>;

impl<K: Eq + Hash, V: Copy, const N: usize> Default for ShardedMap<K, V, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Hash, V: Copy, const N: usize> ShardedMap<K, V, N> {
    pub fn new() -> Self {
        ShardedMap { shards: std::array::from_fn(|_| RwLock::new(FxHashMap::default())) }
    }

    #[inline]
    fn shard(&self, key: &K) -> &RwLock<FxHashMap<K, V>> {
        let h = FxBuildHasher.hash_one(key) as usize;
        // The low bits feed the hash table itself; use high-ish bits for the shard.
        &self.shards[(h >> 7) % N]
    }

    #[inline]
    pub fn get(&self, key: &K) -> Option<V> {
        self.shard(key).read().get(key).copied()
    }

    /// The value for `key`, building it (without holding any lock) if absent. `build` may
    /// recursively use this map.
    pub fn get_or_insert_with(&self, key: K, build: impl FnOnce() -> V) -> V {
        if let Some(v) = self.get(&key) {
            return v;
        }
        let built = build();
        *self.shard(&key).write().entry(key).or_insert(built)
    }

    /// Insert-if-absent; returns the canonical value.
    pub fn insert_if_absent(&self, key: K, value: V) -> V {
        *self.shard(&key).write().entry(key).or_insert(value)
    }
}

/// Leaks a value: scopes, their per-name results and callable copies live for the whole
/// process, like the symbol arenas (see docs/ARCHITECTURE.md, "Global data model").
#[inline]
pub fn leak<T>(t: T) -> &'static T {
    Box::leak(Box::new(t))
}

#[inline]
pub fn leak_slice<T>(v: Vec<T>) -> &'static [T] {
    if v.is_empty() {
        return &[];
    }
    Box::leak(v.into_boxed_slice())
}
