//! Global, thread-safe, append-only interning.
//!
//! ktrs is a batch tool: everything interned lives for the whole process, which lets
//! interned data be handed out as `&'static` without lifetimes threading through the
//! resolver (mirroring how the Kotlin compiler shares immutable `Name`/`ConeKotlinType`
//! objects freely).

use std::hash::{BuildHasher, Hash};

use hashbrown::HashTable;
use parking_lot::RwLock;
use rustc_hash::FxBuildHasher;

const SHARDS: usize = 64;

/// Hash-consing table mapping values to dense `u32` ids.
pub struct Interner<T: 'static + Eq + Hash + Send + Sync> {
    shards: Box<[RwLock<HashTable<(&'static T, u32)>>]>,
    values: boxcar::Vec<&'static T>,
}

impl<T: 'static + Eq + Hash + Send + Sync> Default for Interner<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static + Eq + Hash + Send + Sync> Interner<T> {
    pub fn new() -> Self {
        Interner { shards: (0..SHARDS).map(|_| RwLock::new(HashTable::new())).collect(), values: boxcar::Vec::new() }
    }

    #[inline]
    fn shard(&self, hash: u64) -> &RwLock<HashTable<(&'static T, u32)>> {
        // Middle bits: hashbrown uses the low bits for buckets and the top 7 bits for tags.
        &self.shards[(hash >> 40) as usize % SHARDS]
    }

    /// Intern a borrowed value; `to_owned` is only called on a miss.
    pub fn intern_with<Q>(&self, key: &Q, to_owned: impl FnOnce(&Q) -> T) -> u32
    where
        T: std::borrow::Borrow<Q>,
        Q: ?Sized + Eq + Hash,
    {
        let hash = FxBuildHasher.hash_one(key);
        let shard = self.shard(hash);
        if let Some(&(_, id)) = shard.read().find(hash, |e| e.0.borrow() == key) {
            return id;
        }
        let mut w = shard.write();
        if let Some(&(_, id)) = w.find(hash, |e| e.0.borrow() == key) {
            return id;
        }
        let leaked: &'static T = Box::leak(Box::new(to_owned(key)));
        let id = self.values.push(leaked) as u32;
        w.insert_unique(hash, (leaked, id), |e| FxBuildHasher.hash_one(e.0.borrow()));
        id
    }

    #[inline]
    pub fn intern(&self, value: T) -> u32 {
        let hash = FxBuildHasher.hash_one(&value);
        let shard = self.shard(hash);
        if let Some(&(_, id)) = shard.read().find(hash, |e| *e.0 == value) {
            return id;
        }
        let mut w = shard.write();
        if let Some(&(_, id)) = w.find(hash, |e| *e.0 == value) {
            return id;
        }
        let leaked: &'static T = Box::leak(Box::new(value));
        let id = self.values.push(leaked) as u32;
        w.insert_unique(hash, (leaked, id), |e| FxBuildHasher.hash_one(e.0));
        id
    }

    #[inline]
    pub fn get(&self, id: u32) -> &'static T {
        self.values[id as usize]
    }

    pub fn len(&self) -> usize {
        self.values.count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Append-only arena with stable `u32` ids (no deduplication).
pub struct Arena<T: 'static + Send + Sync> {
    values: boxcar::Vec<T>,
}

impl<T: 'static + Send + Sync> Default for Arena<T> {
    fn default() -> Self {
        Arena { values: boxcar::Vec::new() }
    }
}

impl<T: 'static + Send + Sync> Arena<T> {
    pub fn new() -> Self {
        Self::default()
    }
    #[inline]
    pub fn alloc(&self, value: T) -> u32 {
        self.values.push(value) as u32
    }
    #[inline]
    pub fn get(&self, id: u32) -> &T {
        &self.values[id as usize]
    }
    pub fn len(&self) -> usize {
        self.values.count()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
