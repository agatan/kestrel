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

const SHARDS: usize = 256;

/// Slots of an interner's per-thread front cache (direct-mapped by hash).
const FRONT_SLOTS: usize = 2048;

/// A front cache slot: a published entry (hash, value, id); `value` is null when empty.
#[derive(Clone, Copy)]
struct FrontSlot {
    hash: u64,
    value: *const (),
    id: u32,
}

const EMPTY_FRONT_SLOT: FrontSlot = FrontSlot { hash: 0, value: std::ptr::null(), id: 0 };

thread_local! {
    /// Per-thread front caches of the interners (by [`Interner::index`]): hits read no shared
    /// lock, so hot values (common types and names) do not bounce lock cache lines between
    /// worker threads.
    static FRONTS: std::cell::RefCell<Vec<Box<[FrontSlot]>>> = const { std::cell::RefCell::new(Vec::new()) };
}

static INTERNER_INDEX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Hash-consing table mapping values to dense `u32` ids.
pub struct Interner<T: 'static + Eq + Hash + Send + Sync> {
    /// Ids by hash (the values are reached through `values`: 4 bytes per entry).
    shards: Box<[RwLock<HashTable<u32>>]>,
    values: boxcar::Vec<&'static T>,
    /// Process-unique index of this interner's front caches.
    index: usize,
}

impl<T: 'static + Eq + Hash + Send + Sync> Default for Interner<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static + Eq + Hash + Send + Sync> Interner<T> {
    pub fn new() -> Self {
        Interner {
            shards: (0..SHARDS).map(|_| RwLock::new(HashTable::new())).collect(),
            values: boxcar::Vec::new(),
            index: INTERNER_INDEX.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    #[inline]
    fn front_slot(hash: u64) -> usize {
        (hash.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 53) as usize % FRONT_SLOTS
    }

    /// The id of a value equal to `key` in this thread's front cache.
    #[inline]
    fn front_get<Q>(&self, hash: u64, key: &Q) -> Option<u32>
    where
        T: std::borrow::Borrow<Q>,
        Q: ?Sized + Eq,
    {
        FRONTS.with_borrow(|fronts| {
            let slot = *fronts.get(self.index)?.get(Self::front_slot(hash))?;
            if slot.value.is_null() || slot.hash != hash {
                return None;
            }
            // SAFETY: non-null slot values are `&'static T` entries of this interner.
            let value: &'static T = unsafe { &*(slot.value as *const T) };
            (value.borrow() == key).then_some(slot.id)
        })
    }

    #[inline]
    fn front_put(&self, hash: u64, value: &'static T, id: u32) {
        FRONTS.with_borrow_mut(|fronts| {
            if fronts.len() <= self.index {
                fronts.resize_with(self.index + 1, || Vec::new().into_boxed_slice());
            }
            let slots = &mut fronts[self.index];
            if slots.is_empty() {
                *slots = vec![EMPTY_FRONT_SLOT; FRONT_SLOTS].into_boxed_slice();
            }
            slots[Self::front_slot(hash)] = FrontSlot { hash, value: value as *const T as *const (), id };
        })
    }

    #[inline]
    fn shard(&self, hash: u64) -> &RwLock<HashTable<u32>> {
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
        if let Some(id) = self.front_get(hash, key) {
            return id;
        }
        if let Some(id) = self.shared_get(hash, key) {
            return id;
        }
        self.insert(hash, to_owned(key))
    }

    #[inline]
    pub fn intern(&self, value: T) -> u32 {
        let hash = FxBuildHasher.hash_one(&value);
        if let Some(id) = self.front_get(hash, &value) {
            return id;
        }
        if let Some(id) = self.shared_get(hash, &value) {
            return id;
        }
        self.insert(hash, value)
    }

    /// The id of a value equal to `key` in the shared table (then cached in the front).
    #[inline]
    fn shared_get<Q>(&self, hash: u64, key: &Q) -> Option<u32>
    where
        T: std::borrow::Borrow<Q>,
        Q: ?Sized + Eq,
    {
        let id = *self.shard(hash).read().find(hash, |&e| self.get(e).borrow() == key)?;
        self.front_put(hash, self.get(id), id);
        Some(id)
    }

    /// Interns a value missing from the shared table. The value is allocated and appended to
    /// `values` before the write lock is taken, so the lock only covers the table insert; when
    /// another thread inserted an equal value meanwhile, its id wins and this slot stays unused.
    fn insert(&self, hash: u64, value: T) -> u32 {
        let leaked: &'static T = Box::leak(Box::new(value));
        let mut id = self.values.push(leaked) as u32;
        let mut w = self.shard(hash).write();
        match w.find(hash, |&e| self.get(e) == leaked) {
            Some(&e) => id = e,
            None => {
                w.insert_unique(hash, id, |&e| FxBuildHasher.hash_one(self.get(e)));
            }
        }
        drop(w);
        self.front_put(hash, self.get(id), id);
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
