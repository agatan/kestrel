//! Package-grouped index of file names inside one classpath root (a jar or a directory).
//!
//! All names live in a single `String` buffer, so building the index costs one allocation per
//! root plus one per package instead of one per entry. Files are sorted by `(package, file name)`
//! so a package is a contiguous range and lookups are a hash probe plus a binary search.

use std::collections::HashMap;
use std::ops::Range;

/// One file in the index. `payload` is an opaque value chosen by the root (zip entry index, ...).
#[derive(Clone, Copy, Debug)]
struct Slot {
    name_start: u32,
    name_len: u32,
    dir_len: u32,
    payload: u32,
}

#[derive(Debug, Default)]
pub(crate) struct NameIndex {
    names: String,
    slots: Vec<Slot>,
    /// Package (internal form, `java/util`) -> range in `slots`. Contains every ancestor of every
    /// non-empty package, so `has_package("java")` holds when only `java/util/List.class` exists.
    packages: HashMap<Box<str>, Range<u32>>,
}

/// Collects names before sorting. Later insertions of the same name win (zip duplicate semantics).
pub(crate) struct NameIndexBuilder {
    names: String,
    /// (slot, rank): among equal names, the highest rank wins; ties go to the later insertion.
    slots: Vec<(Slot, u32)>,
    explicit_dirs: Vec<Box<str>>,
}

impl NameIndexBuilder {
    pub(crate) fn new() -> Self {
        NameIndexBuilder {
            names: String::new(),
            slots: Vec::new(),
            explicit_dirs: Vec::new(),
        }
    }

    /// `name` is a `/`-separated relative path of a regular file.
    pub(crate) fn add_file(&mut self, name: &str, payload: u32, rank: u32) {
        let name_start = self.names.len() as u32;
        self.names.push_str(name);
        let dir_len = name.rfind('/').map_or(0, |i| i as u32);
        self.slots.push((
            Slot {
                name_start,
                name_len: name.len() as u32,
                dir_len,
                payload,
            },
            rank,
        ));
    }

    /// Registers a directory that exists even if it contains no files (zip directory entries).
    pub(crate) fn add_dir(&mut self, dir: &str) {
        let dir = dir.trim_end_matches('/');
        if !dir.is_empty() {
            self.explicit_dirs.push(dir.into());
        }
    }

    pub(crate) fn build(self) -> NameIndex {
        let NameIndexBuilder {
            names,
            slots,
            explicit_dirs,
        } = self;
        let key = |s: &Slot| -> (&str, &str) {
            let full = &names[s.name_start as usize..(s.name_start + s.name_len) as usize];
            split_dir(full, s.dir_len)
        };
        // Stable sort keeps insertion order among equal (name, rank), so "last wins" is "last in run".
        let mut indexed: Vec<(usize, (Slot, u32))> = slots.into_iter().enumerate().collect();
        indexed.sort_by(|(ia, (a, ra)), (ib, (b, rb))| {
            key(a).cmp(&key(b)).then(ra.cmp(rb)).then(ia.cmp(ib))
        });
        let mut deduped: Vec<Slot> = Vec::with_capacity(indexed.len());
        for (_, (slot, _)) in indexed {
            match deduped.last_mut() {
                Some(last) if key(last) == key(&slot) => *last = slot,
                _ => deduped.push(slot),
            }
        }

        let mut packages: HashMap<Box<str>, Range<u32>> = HashMap::new();
        let mut i = 0usize;
        while i < deduped.len() {
            let dir = key(&deduped[i]).0;
            let start = i;
            while i < deduped.len() && key(&deduped[i]).0 == dir {
                i += 1;
            }
            packages.insert(dir.into(), start as u32..i as u32);
        }
        // Register ancestors of every package and explicit directory.
        let mut pending: Vec<Box<str>> = packages.keys().cloned().collect();
        pending.extend(explicit_dirs);
        for dir in pending {
            let mut d: &str = &dir;
            loop {
                packages.entry(d.into()).or_insert(0..0);
                match d.rfind('/') {
                    Some(p) => d = &d[..p],
                    None => break,
                }
            }
        }
        packages.entry("".into()).or_insert(0..0);

        NameIndex {
            names,
            slots: deduped,
            packages,
        }
    }
}

fn split_dir(full: &str, dir_len: u32) -> (&str, &str) {
    let dir_len = dir_len as usize;
    if dir_len == 0 && !full.starts_with('/') {
        ("", full)
    } else {
        (&full[..dir_len], &full[dir_len + 1..])
    }
}

impl NameIndex {
    fn full_name(&self, s: &Slot) -> &str {
        &self.names[s.name_start as usize..(s.name_start + s.name_len) as usize]
    }

    fn file_name(&self, s: &Slot) -> &str {
        split_dir(self.full_name(s), s.dir_len).1
    }

    /// Looks up a `/`-separated path. Returns the payload.
    pub(crate) fn find(&self, path: &str) -> Option<u32> {
        let (dir, file) = match path.rfind('/') {
            Some(p) => (&path[..p], &path[p + 1..]),
            None => ("", path),
        };
        let range = self.packages.get(dir)?;
        let slots = &self.slots[range.start as usize..range.end as usize];
        slots
            .binary_search_by(|s| self.file_name(s).cmp(file))
            .ok()
            .map(|i| slots[i].payload)
    }

    pub(crate) fn has_package(&self, package: &str) -> bool {
        self.packages.contains_key(package)
    }

    /// Files directly inside `package`, sorted by name, as `(file name, payload)`.
    pub(crate) fn files_in_package(&self, package: &str) -> impl Iterator<Item = (&str, u32)> + '_ {
        let range = self.packages.get(package).cloned().unwrap_or(0..0);
        self.slots[range.start as usize..range.end as usize]
            .iter()
            .map(move |s| (self.file_name(s), s.payload))
    }

    pub(crate) fn packages(&self) -> impl Iterator<Item = &str> + '_ {
        self.packages.keys().map(|k| &**k)
    }

    /// All files as `(full path, payload)`, sorted by `(package, file name)`.
    pub(crate) fn files(&self) -> impl Iterator<Item = (&str, u32)> + '_ {
        self.slots
            .iter()
            .map(move |s| (self.full_name(s), s.payload))
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_package_and_registers_ancestors() {
        let mut b = NameIndexBuilder::new();
        b.add_file("a/b/C.class", 1, 0);
        b.add_file("a/b/c/D.class", 2, 0);
        b.add_file("a/b/E.class", 3, 0);
        b.add_file("Top.class", 4, 0);
        b.add_dir("empty/dir/");
        let idx = b.build();
        assert_eq!(idx.find("a/b/C.class"), Some(1));
        assert_eq!(idx.find("a/b/c/D.class"), Some(2));
        assert_eq!(idx.find("a/b/E.class"), Some(3));
        assert_eq!(idx.find("Top.class"), Some(4));
        assert_eq!(idx.find("a/b/X.class"), None);
        assert!(idx.has_package("a"));
        assert!(idx.has_package("a/b/c"));
        assert!(idx.has_package("empty"));
        assert!(idx.has_package("empty/dir"));
        assert!(idx.has_package(""));
        assert!(!idx.has_package("a/b/C.class"));
        let names: Vec<_> = idx.files_in_package("a/b").map(|(n, _)| n).collect();
        assert_eq!(names, ["C.class", "E.class"]);
    }

    #[test]
    fn duplicates_resolve_by_rank_then_last_insertion() {
        let mut b = NameIndexBuilder::new();
        b.add_file("x/A.class", 1, 0);
        b.add_file("x/A.class", 2, 0);
        b.add_file("x/B.class", 3, 11);
        b.add_file("x/B.class", 4, 9);
        b.add_file("x/B.class", 5, 0);
        let idx = b.build();
        assert_eq!(idx.find("x/A.class"), Some(2));
        assert_eq!(idx.find("x/B.class"), Some(3));
        assert_eq!(idx.len(), 2);
    }
}
