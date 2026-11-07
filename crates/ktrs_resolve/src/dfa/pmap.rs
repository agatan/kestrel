//! Persistent collections for data flow: the Rust counterpart of the kotlinx.collections.immutable
//! `PersistentHashMap`/`PersistentHashSet`/`PersistentOrderedSet`/`PersistentList` used by
//! `PersistentFlow` (compiler/fir/semantics.api .../resolve/dfa/Flow.kt).
//!
//! `PMap` is a hash array mapped trie with `Arc`-shared nodes. Mutation goes through
//! `Arc::make_mut`, so a map that is uniquely owned is updated in place (this is the
//! `PersistentMap.Builder` of upstream) and a shared one is copied path-wise. `merge_from`
//! skips subtrees shared by both maps, so joining flows forked from a common ancestor costs
//! O(changes) instead of O(size) (upstream `putAll` of two persistent hash maps does the same).
//!
//! `PVec` is a small copy-on-write vector used for the short insertion-ordered sets and lists
//! of the logic system (`PersistentOrderedSet` of types, `PersistentList` of implications).

use std::hash::{BuildHasher, Hash};
use std::sync::Arc;

use rustc_hash::FxBuildHasher;

const BITS: u32 = 5;
const MASK: u64 = (1 << BITS) - 1;

#[inline]
fn hash_of<K: Hash>(k: &K) -> u64 {
    FxBuildHasher.hash_one(k)
}

enum Entry<K, V> {
    Leaf(u64, K, V),
    Sub(Arc<Node<K, V>>),
    /// Keys with the same full hash.
    Collision(u64, Vec<(K, V)>),
}

impl<K: Clone, V: Clone> Clone for Entry<K, V> {
    fn clone(&self) -> Self {
        match self {
            Entry::Leaf(h, k, v) => Entry::Leaf(*h, k.clone(), v.clone()),
            Entry::Sub(n) => Entry::Sub(n.clone()),
            Entry::Collision(h, v) => Entry::Collision(*h, v.clone()),
        }
    }
}

struct Node<K, V> {
    bitmap: u32,
    entries: Vec<Entry<K, V>>,
}

impl<K: Clone, V: Clone> Clone for Node<K, V> {
    fn clone(&self) -> Self {
        Node { bitmap: self.bitmap, entries: self.entries.clone() }
    }
}

#[inline]
fn slot(hash: u64, shift: u32) -> u32 {
    ((hash >> shift) & MASK) as u32
}

#[inline]
fn index(bitmap: u32, bit: u32) -> usize {
    (bitmap & (bit - 1)).count_ones() as usize
}

impl<K: Clone + Eq, V: Clone> Node<K, V> {
    fn get(&self, hash: u64, key: &K, shift: u32) -> Option<&V> {
        let bit = 1u32 << slot(hash, shift);
        if self.bitmap & bit == 0 {
            return None;
        }
        match &self.entries[index(self.bitmap, bit)] {
            Entry::Leaf(h, k, v) => (*h == hash && k == key).then_some(v),
            Entry::Sub(n) => n.get(hash, key, shift + BITS),
            Entry::Collision(h, kvs) => {
                if *h != hash {
                    return None;
                }
                kvs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
            }
        }
    }

    fn pair(shift: u32, a: Entry<K, V>, ha: u64, b: Entry<K, V>, hb: u64) -> Node<K, V> {
        let sa = slot(ha, shift);
        let sb = slot(hb, shift);
        if sa == sb {
            let sub = Node::pair(shift + BITS, a, ha, b, hb);
            Node { bitmap: 1 << sa, entries: vec![Entry::Sub(Arc::new(sub))] }
        } else if sa < sb {
            Node { bitmap: (1 << sa) | (1 << sb), entries: vec![a, b] }
        } else {
            Node { bitmap: (1 << sa) | (1 << sb), entries: vec![b, a] }
        }
    }

    /// Returns the previous value.
    fn insert(&mut self, hash: u64, key: K, value: V, shift: u32) -> Option<V> {
        let bit = 1u32 << slot(hash, shift);
        let idx = index(self.bitmap, bit);
        if self.bitmap & bit == 0 {
            self.bitmap |= bit;
            self.entries.insert(idx, Entry::Leaf(hash, key, value));
            return None;
        }
        match &mut self.entries[idx] {
            Entry::Leaf(h, k, v) => {
                if *h == hash && *k == key {
                    return Some(std::mem::replace(v, value));
                }
                if *h == hash {
                    let (k0, v0) = (k.clone(), v.clone());
                    self.entries[idx] = Entry::Collision(hash, vec![(k0, v0), (key, value)]);
                    return None;
                }
                let old_hash = *h;
                let old = std::mem::replace(&mut self.entries[idx], Entry::Collision(0, Vec::new()));
                let node = Node::pair(shift + BITS, old, old_hash, Entry::Leaf(hash, key, value), hash);
                self.entries[idx] = Entry::Sub(Arc::new(node));
                None
            }
            Entry::Sub(n) => Arc::make_mut(n).insert(hash, key, value, shift + BITS),
            Entry::Collision(h, kvs) => {
                if *h == hash {
                    if let Some((_, v)) = kvs.iter_mut().find(|(k, _)| *k == key) {
                        return Some(std::mem::replace(v, value));
                    }
                    kvs.push((key, value));
                    return None;
                }
                let old_hash = *h;
                let old = std::mem::replace(&mut self.entries[idx], Entry::Collision(0, Vec::new()));
                let node = Node::pair(shift + BITS, old, old_hash, Entry::Leaf(hash, key, value), hash);
                self.entries[idx] = Entry::Sub(Arc::new(node));
                None
            }
        }
    }

    fn remove(&mut self, hash: u64, key: &K, shift: u32) -> Option<V> {
        let bit = 1u32 << slot(hash, shift);
        if self.bitmap & bit == 0 {
            return None;
        }
        let idx = index(self.bitmap, bit);
        let removed = match &mut self.entries[idx] {
            Entry::Leaf(h, k, _) => {
                if *h != hash || k != key {
                    return None;
                }
                self.bitmap &= !bit;
                match self.entries.remove(idx) {
                    Entry::Leaf(_, _, v) => return Some(v),
                    _ => unreachable!(),
                }
            }
            Entry::Sub(n) => {
                let r = Arc::make_mut(n).remove(hash, key, shift + BITS)?;
                // Collapse a sub node holding a single leaf.
                if n.entries.len() == 1 && !matches!(n.entries[0], Entry::Sub(_)) {
                    let only = n.entries[0].clone();
                    self.entries[idx] = only;
                }
                r
            }
            Entry::Collision(h, kvs) => {
                if *h != hash {
                    return None;
                }
                let pos = kvs.iter().position(|(k, _)| k == key)?;
                let (_, v) = kvs.remove(pos);
                if kvs.len() == 1 {
                    let (k, v1) = kvs.pop().unwrap();
                    self.entries[idx] = Entry::Leaf(hash, k, v1);
                }
                v
            }
        };
        Some(removed)
    }
}

/// Persistent hash map (`PersistentMap` / its `Builder`).
pub struct PMap<K, V> {
    root: Option<Arc<Node<K, V>>>,
    len: usize,
}

impl<K, V> Clone for PMap<K, V> {
    fn clone(&self) -> Self {
        PMap { root: self.root.clone(), len: self.len }
    }
}

impl<K, V> Default for PMap<K, V> {
    fn default() -> Self {
        PMap { root: None, len: 0 }
    }
}

impl<K: Clone + Eq + Hash, V: Clone> PMap<K, V> {
    pub fn new() -> Self {
        Self::default()
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Same underlying storage (the `===` checks upstream).
    pub fn ptr_eq(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        self.root.as_ref()?.get(hash_of(key), key, 0)
    }
    pub fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let hash = hash_of(&key);
        let root = self.root.get_or_insert_with(|| Arc::new(Node { bitmap: 0, entries: Vec::new() }));
        let old = Arc::make_mut(root).insert(hash, key, value, 0);
        if old.is_none() {
            self.len += 1;
        }
        old
    }
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let root = self.root.as_mut()?;
        if root.get(hash_of(key), key, 0).is_none() {
            return None;
        }
        let old = Arc::make_mut(root).remove(hash_of(key), key, 0);
        if old.is_some() {
            self.len -= 1;
            if self.len == 0 {
                self.root = None;
            }
        }
        old
    }
    /// `getOrPut`.
    pub fn get_or_insert_with(&mut self, key: K, f: impl FnOnce() -> V) -> V {
        if let Some(v) = self.get(&key) {
            return v.clone();
        }
        let v = f();
        self.insert(key, v.clone());
        v
    }
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter { stack: self.root.iter().map(|n| (&**n, 0usize)).collect(), collision: None }
    }
    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }

    /// Inserts all entries of `other`, combining values of keys present in both with `combine`
    /// (`combine(mine, theirs)`). Subtrees shared with `other` are skipped, which is only correct
    /// when `combine(v, v) == v` (true for `putAll` and set unions).
    pub fn merge_from(&mut self, other: &Self, combine: &mut dyn FnMut(&V, &V) -> V) {
        if other.ptr_eq(self) || other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        let mut added = 0usize;
        let root = self.root.as_mut().unwrap();
        merge_node(root, other.root.as_ref().unwrap(), 0, combine, &mut added);
        self.len += added;
    }
}

impl<K: Clone + Eq + Hash, V: Clone + PartialEq> PMap<K, V> {
    /// Calls `f` with every key whose entry differs between `self` and `other` (present in only
    /// one of them, or with unequal values). Subtrees shared by both maps are skipped, so the cost
    /// is proportional to the difference between maps derived from a common ancestor.
    pub fn for_each_diff(&self, other: &Self, f: &mut dyn FnMut(&K)) {
        match (&self.root, &other.root) {
            (None, None) => {}
            (Some(a), None) => for_each_leaf(a, &mut |_, k, _| f(k)),
            (None, Some(b)) => for_each_leaf(b, &mut |_, k, _| f(k)),
            (Some(a), Some(b)) => diff_node(a, b, f),
        }
    }
}

fn diff_node<K: Eq, V: PartialEq>(a: &Arc<Node<K, V>>, b: &Arc<Node<K, V>>, f: &mut dyn FnMut(&K)) {
    if Arc::ptr_eq(a, b) {
        return;
    }
    let bitmap = a.bitmap | b.bitmap;
    let mut bits = bitmap;
    while bits != 0 {
        let bit = bits & bits.wrapping_neg();
        bits &= !bit;
        let ea = (a.bitmap & bit != 0).then(|| &a.entries[index(a.bitmap, bit)]);
        let eb = (b.bitmap & bit != 0).then(|| &b.entries[index(b.bitmap, bit)]);
        match (ea, eb) {
            (Some(Entry::Sub(x)), Some(Entry::Sub(y))) => diff_node(x, y, f),
            (ea, eb) => {
                let mut la: Vec<(&K, &V)> = Vec::new();
                let mut lb: Vec<(&K, &V)> = Vec::new();
                if let Some(e) = ea {
                    entry_leaves(e, &mut la);
                }
                if let Some(e) = eb {
                    entry_leaves(e, &mut lb);
                }
                for (k, v) in &la {
                    if !lb.iter().any(|(k2, v2)| k2 == k && v2 == v) {
                        f(k);
                    }
                }
                for (k, _) in &lb {
                    if !la.iter().any(|(k2, _)| k2 == k) {
                        f(k);
                    }
                }
            }
        }
    }
}

fn entry_leaves<'a, K, V>(e: &'a Entry<K, V>, out: &mut Vec<(&'a K, &'a V)>) {
    match e {
        Entry::Leaf(_, k, v) => out.push((k, v)),
        Entry::Collision(_, kvs) => out.extend(kvs.iter().map(|(k, v)| (k, v))),
        Entry::Sub(n) => {
            for e in &n.entries {
                entry_leaves(e, out);
            }
        }
    }
}

fn merge_node<K: Clone + Eq + Hash, V: Clone>(
    mine: &mut Arc<Node<K, V>>,
    theirs: &Arc<Node<K, V>>,
    shift: u32,
    combine: &mut dyn FnMut(&V, &V) -> V,
    added: &mut usize,
) {
    if Arc::ptr_eq(mine, theirs) {
        return;
    }
    for e in &theirs.entries {
        match e {
            Entry::Sub(t) => {
                // Find a corresponding sub node in `mine` (same slot).
                let any_hash = first_hash(t);
                let bit = 1u32 << slot(any_hash, shift);
                if mine.bitmap & bit != 0 {
                    let idx = index(mine.bitmap, bit);
                    if let Entry::Sub(m) = &mine.entries[idx] {
                        if Arc::ptr_eq(m, t) {
                            continue;
                        }
                        let node = Arc::make_mut(mine);
                        if let Entry::Sub(m) = &mut node.entries[idx] {
                            merge_node(m, t, shift + BITS, combine, added);
                        }
                        continue;
                    }
                }
                for_each_leaf(t, &mut |h, k, v| merge_one(mine, h, k, v, shift, combine, added));
            }
            Entry::Leaf(h, k, v) => merge_one(mine, *h, k, v, shift, combine, added),
            Entry::Collision(h, kvs) => {
                for (k, v) in kvs {
                    merge_one(mine, *h, k, v, shift, combine, added);
                }
            }
        }
    }
}

fn merge_one<K: Clone + Eq + Hash, V: Clone>(
    mine: &mut Arc<Node<K, V>>,
    hash: u64,
    k: &K,
    v: &V,
    shift: u32,
    combine: &mut dyn FnMut(&V, &V) -> V,
    added: &mut usize,
) {
    let new = match mine.get(hash, k, shift) {
        Some(existing) => combine(existing, v),
        None => {
            *added += 1;
            v.clone()
        }
    };
    Arc::make_mut(mine).insert(hash, k.clone(), new, shift);
}

fn first_hash<K, V>(n: &Node<K, V>) -> u64 {
    match &n.entries[0] {
        Entry::Leaf(h, _, _) | Entry::Collision(h, _) => *h,
        Entry::Sub(s) => first_hash(s),
    }
}

fn for_each_leaf<K, V>(n: &Node<K, V>, f: &mut dyn FnMut(u64, &K, &V)) {
    for e in &n.entries {
        match e {
            Entry::Leaf(h, k, v) => f(*h, k, v),
            Entry::Sub(s) => for_each_leaf(s, f),
            Entry::Collision(h, kvs) => kvs.iter().for_each(|(k, v)| f(*h, k, v)),
        }
    }
}

pub struct Iter<'a, K, V> {
    stack: Vec<(&'a Node<K, V>, usize)>,
    collision: Option<std::slice::Iter<'a, (K, V)>>,
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(c) = &mut self.collision {
                if let Some((k, v)) = c.next() {
                    return Some((k, v));
                }
                self.collision = None;
            }
            let (node, i) = self.stack.last_mut()?;
            if *i >= node.entries.len() {
                self.stack.pop();
                continue;
            }
            let e = &node.entries[*i];
            *i += 1;
            match e {
                Entry::Leaf(_, k, v) => return Some((k, v)),
                Entry::Sub(s) => self.stack.push((&**s, 0)),
                Entry::Collision(_, kvs) => self.collision = Some(kvs.iter()),
            }
        }
    }
}

impl<K: Clone + Eq + Hash + std::fmt::Debug, V: Clone + std::fmt::Debug> std::fmt::Debug for PMap<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// Persistent hash set.
pub type PSet<K> = PMap<K, ()>;

impl<K: Clone + Eq + Hash> PMap<K, ()> {
    pub fn add(&mut self, k: K) -> bool {
        self.insert(k, ()).is_none()
    }
    pub fn contains(&self, k: &K) -> bool {
        self.contains_key(k)
    }
}

/// Small copy-on-write vector: insertion-ordered sets (`PersistentOrderedSet`) and lists
/// (`PersistentList`) of the logic system.
pub struct PVec<T>(Arc<Vec<T>>);

impl<T> Clone for PVec<T> {
    fn clone(&self) -> Self {
        PVec(self.0.clone())
    }
}

impl<T> Default for PVec<T> {
    fn default() -> Self {
        PVec(Arc::new(Vec::new()))
    }
}

impl<T: PartialEq> PartialEq for PVec<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}
impl<T: Eq> Eq for PVec<T> {}

impl<T: std::fmt::Debug> std::fmt::Debug for PVec<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<T> std::ops::Deref for PVec<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T: Clone> PVec<T> {
    pub fn from_vec(v: Vec<T>) -> Self {
        PVec(Arc::new(v))
    }
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn make_mut(&mut self) -> &mut Vec<T> {
        Arc::make_mut(&mut self.0)
    }
    /// List `adding`.
    pub fn pushed(&self, t: T) -> Self {
        let mut v = (*self.0).clone();
        v.push(t);
        PVec(Arc::new(v))
    }
}

impl<T: Clone + PartialEq> PVec<T> {
    /// Ordered-set `addingAll`: returns `self` (same storage) when nothing was added.
    pub fn set_adding_all<'a>(&self, items: impl IntoIterator<Item = &'a T>) -> Self
    where
        T: 'a,
    {
        let mut out: Option<Vec<T>> = None;
        for t in items {
            let present = match &out {
                Some(v) => v.contains(t),
                None => self.0.contains(t),
            };
            if !present {
                out.get_or_insert_with(|| (*self.0).clone()).push(t.clone());
            }
        }
        match out {
            Some(v) => PVec(Arc::new(v)),
            None => self.clone(),
        }
    }
    /// Ordered-set `adding`.
    pub fn set_adding(&self, t: T) -> Self {
        self.set_adding_all(std::iter::once(&t))
    }
    pub fn set_contains_all(&self, other: &[T]) -> bool {
        other.iter().all(|t| self.0.contains(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_get_remove() {
        let mut m: PMap<u32, u32> = PMap::new();
        for i in 0..5000 {
            assert_eq!(m.insert(i, i * 2), None);
        }
        assert_eq!(m.len(), 5000);
        let snapshot = m.clone();
        for i in 0..5000 {
            assert_eq!(m.get(&i), Some(&(i * 2)));
        }
        for i in (0..5000).step_by(2) {
            assert_eq!(m.remove(&i), Some(i * 2));
        }
        assert_eq!(m.len(), 2500);
        assert_eq!(m.get(&2), None);
        assert_eq!(m.get(&3), Some(&6));
        assert_eq!(snapshot.get(&2), Some(&4));
        assert_eq!(snapshot.len(), 5000);
        assert_eq!(m.iter().count(), 2500);
        assert_eq!(snapshot.iter().count(), 5000);
    }

    #[test]
    fn merge() {
        let mut base: PMap<u32, u32> = PMap::new();
        for i in 0..1000 {
            base.insert(i, 0);
        }
        let mut a = base.clone();
        let mut b = base.clone();
        a.insert(5000, 1);
        b.insert(6000, 2);
        b.insert(7, 9);
        a.merge_from(&b, &mut |x, y| x.max(y).to_owned());
        assert_eq!(a.len(), 1002);
        assert_eq!(a.get(&7), Some(&9));
        assert_eq!(a.get(&6000), Some(&2));
        assert_eq!(a.get(&5000), Some(&1));
        assert_eq!(a.iter().count(), 1002);
    }

    #[test]
    fn diff() {
        let mut base: PMap<u32, u32> = PMap::new();
        for i in 0..2000 {
            base.insert(i, i);
        }
        let mut a = base.clone();
        a.insert(7, 0);
        a.remove(&9);
        a.insert(5000, 1);
        let mut keys = Vec::new();
        base.for_each_diff(&a, &mut |k| keys.push(*k));
        keys.sort();
        assert_eq!(keys, vec![7, 9, 5000]);
        let mut none = Vec::new();
        base.for_each_diff(&base.clone(), &mut |k| none.push(*k));
        assert!(none.is_empty());
    }

    #[test]
    fn ordered_set() {
        let s: PVec<u32> = PVec::default();
        let s2 = s.set_adding_all(&[1, 2, 1]);
        assert_eq!(&*s2, &[1, 2]);
        let s3 = s2.set_adding(2);
        assert!(s3.ptr_eq(&s2));
    }
}
