//! Concurrent caches for library symbols (the role of `FirCache` / `FirCachesFactory`).
//!
//! - [`OnceMap`]: exactly-once computation per key (`createCache`): a slot is a leaked
//!   `OnceLock`, initialized outside the shard lock, so concurrent requests for the same key
//!   block on the slot while other keys proceed. Values live for the whole process, like every
//!   symbol (ktrs is a batch tool, see `docs/ARCHITECTURE.md`).
//! - [`MemoMap`]: a memo of cheap-to-recompute `Copy`/`Clone` values (session-level lookup
//!   results derived from `OnceMap`s); a racing duplicate computation yields the same value.
//! - [`SideTable`]: write-once data keyed by symbol.
//!
//! Reads take a shard read lock and one hash probe.

use std::hash::{BuildHasher, Hash};
use std::sync::OnceLock;

use parking_lot::RwLock;
use rustc_hash::{FxBuildHasher, FxHashMap};

const SHARDS: usize = 32;

fn shard_of<K: Hash>(key: &K) -> usize {
    (FxBuildHasher.hash_one(key) >> 40) as usize % SHARDS
}

fn new_shards<T: Default>() -> Box<[RwLock<T>]> {
    (0..SHARDS).map(|_| RwLock::new(T::default())).collect()
}

pub(crate) struct OnceMap<K, V: 'static> {
    shards: Box<[RwLock<FxHashMap<K, &'static OnceLock<V>>>]>,
}

impl<K: Hash + Eq + Clone, V: Send + Sync + 'static> OnceMap<K, V> {
    pub(crate) fn new() -> Self {
        OnceMap {
            shards: new_shards(),
        }
    }

    fn slot(&self, key: &K) -> &'static OnceLock<V> {
        let shard = &self.shards[shard_of(key)];
        if let Some(slot) = shard.read().get(key) {
            return slot;
        }
        shard
            .write()
            .entry(key.clone())
            .or_insert_with(|| Box::leak(Box::new(OnceLock::new())))
    }

    /// The value for `key`, computing it with `init` exactly once process-wide. `init` must not
    /// request the same key (that would deadlock, as a recursive `FirCache` computation would
    /// loop).
    pub(crate) fn get_or_init(&self, key: &K, init: impl FnOnce() -> V) -> &'static V {
        self.slot(key).get_or_init(init)
    }
}

pub(crate) struct MemoMap<K, V> {
    shards: Box<[RwLock<FxHashMap<K, V>>]>,
}

impl<K: Hash + Eq, V: Clone> MemoMap<K, V> {
    pub(crate) fn new() -> Self {
        MemoMap {
            shards: new_shards(),
        }
    }

    pub(crate) fn get_or_compute(&self, key: K, compute: impl FnOnce() -> V) -> V {
        let shard = &self.shards[shard_of(&key)];
        if let Some(v) = shard.read().get(&key) {
            return v.clone();
        }
        let v = compute();
        shard.write().entry(key).or_insert(v).clone()
    }
}

pub(crate) struct SideTable<K, V: 'static> {
    shards: Box<[RwLock<FxHashMap<K, &'static V>>]>,
}

impl<K: Hash + Eq, V: Send + Sync + 'static> SideTable<K, V> {
    pub(crate) fn new() -> Self {
        SideTable {
            shards: new_shards(),
        }
    }

    /// Records `value` for `key`. Keys are fresh symbols, so a second insert is a bug.
    pub(crate) fn insert(&self, key: K, value: V) {
        let previous = self.shards[shard_of(&key)]
            .write()
            .insert(key, Box::leak(Box::new(value)));
        assert!(previous.is_none(), "side table entry recorded twice");
    }

    pub(crate) fn get(&self, key: &K) -> Option<&'static V> {
        self.shards[shard_of(key)].read().get(key).copied()
    }
}
