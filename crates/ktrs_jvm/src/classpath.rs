//! Ordered classpath with JVM first-wins lookup.
//!
//! Construction does no I/O. Each root is opened at most once (per-root `OnceLock`). The first
//! query that needs the package index opens every root in parallel and builds a
//! `package -> [root]` map, mirroring kotlinc's `JvmDependenciesIndex`; afterwards a lookup is a
//! hash probe, then a per-root hash probe plus binary search, with no locks.
//!
//! A root that cannot be opened (missing path, corrupt jar) contributes nothing, like a javac /
//! kotlinc classpath warning; the failure is kept and reported by [`Classpath::root_errors`].

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};


use crate::error::{Error, Result};
use crate::jimage::{is_jimage, JImage};
use crate::name_index::{NameIndex, NameIndexBuilder};
use crate::zip::{JarArchive, DEFAULT_RELEASE};

/// Position of a root in the classpath.
pub type RootId = u32;

#[derive(Clone, Copy, Debug)]
pub struct ClasspathOptions {
    /// Multi-release jar target (`META-INF/versions/N` with `N <= release` are used).
    pub release: u32,
}

impl Default for ClasspathOptions {
    fn default() -> Self {
        ClasspathOptions {
            release: DEFAULT_RELEASE,
        }
    }
}

/// An opened root.
#[derive(Debug)]
pub enum Root {
    Jar(JarArchive),
    Directory(DirectoryRoot),
    /// JDK runtime image (`lib/modules`); files are addressed module-relative
    /// (`java/lang/String.class`), as through kotlinc's per-module `jrt:` roots.
    JImage(JImage),
}

impl Root {
    pub fn open(path: &Path, options: ClasspathOptions) -> Result<Root> {
        let meta = std::fs::metadata(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if meta.is_dir() {
            DirectoryRoot::open(path).map(Root::Directory)
        } else if is_jimage(path)? {
            JImage::open(path).map(Root::JImage)
        } else {
            JarArchive::open(path, options.release).map(Root::Jar)
        }
    }

    fn index(&self) -> &NameIndex {
        match self {
            Root::Jar(j) => j.index(),
            Root::Directory(d) => &d.index,
            Root::JImage(j) => j.index(),
        }
    }

    fn read_payload(&self, payload: u32, path: &str) -> Result<Cow<'_, [u8]>> {
        match self {
            Root::Jar(j) => j.read_payload(payload, path),
            Root::Directory(d) => d.read(path).map(Cow::Owned),
            Root::JImage(j) => j.read_location(payload),
        }
    }

    /// Reads a file by `/`-separated path within this root.
    pub fn read(&self, path: &str) -> Result<Option<Cow<'_, [u8]>>> {
        match self.index().find(path) {
            None => Ok(None),
            Some(payload) => self.read_payload(payload, path).map(Some),
        }
    }

    pub fn has_package(&self, package: &str) -> bool {
        self.index().has_package(package)
    }

    /// File names directly in `package` (internal form, `java/util`), sorted.
    pub fn files_in_package<'a>(&'a self, package: &str) -> impl Iterator<Item = &'a str> + 'a {
        self.index().files_in_package(package).map(|(n, _)| n)
    }

    /// Every file path in the root.
    pub fn files(&self) -> impl Iterator<Item = &str> + '_ {
        self.index().files().map(|(n, _)| n)
    }

    pub fn packages(&self) -> impl Iterator<Item = &str> + '_ {
        self.index().packages()
    }
}

/// A plain directory of class files (e.g. `build/classes/kotlin/main`), indexed once on open.
#[derive(Debug)]
pub struct DirectoryRoot {
    path: PathBuf,
    index: NameIndex,
}

const MAX_DIR_DEPTH: usize = 256;

impl DirectoryRoot {
    pub fn open(path: &Path) -> Result<DirectoryRoot> {
        let mut builder = NameIndexBuilder::new();
        walk(path, "", 0, &mut builder)?;
        Ok(DirectoryRoot {
            path: path.to_path_buf(),
            index: builder.build(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self, rel: &str) -> Result<Vec<u8>> {
        let p = self.path.join(rel);
        std::fs::read(&p).map_err(|source| Error::Io { path: p, source })
    }
}

fn walk(dir: &Path, rel: &str, depth: usize, builder: &mut NameIndexBuilder) -> Result<()> {
    let io = |path: &Path, source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    if depth > MAX_DIR_DEPTH {
        return Err(io(
            dir,
            std::io::Error::other("directory nesting too deep (symlink loop?)"),
        ));
    }
    for entry in std::fs::read_dir(dir).map_err(|e| io(dir, e))? {
        let entry = entry.map_err(|e| io(dir, e))?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| {
            io(
                &path,
                std::io::Error::other("non-UTF-8 file name on classpath"),
            )
        })?;
        let child_rel = if rel.is_empty() {
            name.to_string()
        } else {
            format!("{rel}/{name}")
        };
        // Follows symlinks, like the JVM's directory class loader.
        let meta = std::fs::metadata(&path).map_err(|e| io(&path, e))?;
        if meta.is_dir() {
            builder.add_dir(&child_rel);
            walk(&path, &child_rel, depth + 1, builder)?;
        } else {
            builder.add_file(&child_rel, 0, 0);
        }
    }
    Ok(())
}

/// Process-wide identity of an opened-once root, stable for the lifetime of the process and
/// shared by every classpath that contains the root. Suitable as a cache key for data derived from
/// the root's contents (e.g. deserialized classes keyed by `(RootKey, class)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RootKey(pub u32);

static NEXT_ROOT_KEY: AtomicU32 = AtomicU32::new(0);

/// A classpath root that is opened at most once and can be shared (`Arc`) between classpaths.
pub struct RootHandle {
    key: RootKey,
    path: PathBuf,
    options: ClasspathOptions,
    opened: OnceLock<Result<Root, Error>>,
}

impl std::fmt::Debug for RootHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RootHandle")
            .field("key", &self.key)
            .field("path", &self.path)
            .finish()
    }
}

impl RootHandle {
    /// A fresh, unshared handle (no I/O). Prefer [`RootCache::get`] when classpaths overlap.
    pub fn new(path: PathBuf, options: ClasspathOptions) -> RootHandle {
        RootHandle {
            key: RootKey(NEXT_ROOT_KEY.fetch_add(1, Ordering::Relaxed)),
            path,
            options,
            opened: OnceLock::new(),
        }
    }

    pub fn key(&self) -> RootKey {
        self.key
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Opens the root on first call (thread-safe, exactly once); later calls are lock-free.
    pub fn get(&self) -> Result<&Root, &Error> {
        self.opened
            .get_or_init(|| Root::open(&self.path, self.options))
            .as_ref()
    }
}

/// Process-wide cache of roots by path, so a jar shared by many compilations' classpaths has its
/// central directory and package index built once. Paths are used as given (no
/// canonicalization), so callers should pass consistently normalized paths.
///
/// The mutex is taken only when classpaths are assembled, never on lookups.
#[derive(Debug, Default)]
pub struct RootCache {
    options: ClasspathOptions,
    roots: Mutex<HashMap<PathBuf, Arc<RootHandle>>>,
}

impl RootCache {
    pub fn new(options: ClasspathOptions) -> RootCache {
        RootCache {
            options,
            roots: Mutex::new(HashMap::new()),
        }
    }

    /// The shared handle for `path`, created (without I/O) on first request.
    pub fn get(&self, path: impl Into<PathBuf>) -> Arc<RootHandle> {
        let path = path.into();
        let mut roots = self.roots.lock().expect("RootCache mutex poisoned");
        roots
            .entry(path.clone())
            .or_insert_with(|| Arc::new(RootHandle::new(path, self.options)))
            .clone()
    }

    /// A classpath over shared roots, in the given order.
    pub fn classpath<I, P>(&self, paths: I) -> Classpath
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        Classpath::from_shared(paths.into_iter().map(|p| self.get(p)).collect())
    }

    pub fn len(&self) -> usize {
        self.roots.lock().expect("RootCache mutex poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A file found on the classpath.
#[derive(Debug)]
pub struct Resource<'a> {
    /// Position in this classpath.
    pub root: RootId,
    /// Process-wide identity of the providing root.
    pub root_key: RootKey,
    /// `/`-separated path within the root.
    pub path: String,
    pub bytes: Cow<'a, [u8]>,
}

/// A `META-INF/*.kotlin_module` file of a classpath root, not read yet.
pub struct ModuleFile<'a> {
    /// Process-wide identity of the providing root.
    pub root_key: RootKey,
    /// `/`-separated path within the root.
    pub path: String,
    file: &'a Root,
    payload: u32,
}

impl<'a> ModuleFile<'a> {
    pub fn read(&self) -> Result<Cow<'a, [u8]>> {
        self.file.read_payload(self.payload, &self.path)
    }
}

/// An ordered classpath with JVM first-wins lookup. Roots may be shared with other classpaths
/// (see [`RootCache`]); the package index is per classpath because it encodes this order.
pub struct Classpath {
    roots: Vec<Arc<RootHandle>>,
    /// Package (internal form) -> roots containing it, in classpath order.
    packages: OnceLock<HashMap<Box<str>, Vec<RootId>>>,
    /// The `requires` of the compilation's named Java module (`module-info.java`): JDK image
    /// roots then contribute only the packages of the modules in its module graph
    /// (`ClasspathRootsResolver.addModularRoots`). `None`: the unnamed module, every module.
    named_module_requires: Option<Vec<String>>,
}

impl std::fmt::Debug for Classpath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Classpath")
            .field(
                "roots",
                &self.roots.iter().map(|r| &r.path).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Classpath {
    /// Creates a classpath with private (unshared) roots; no I/O happens until the first query.
    pub fn new<I, P>(roots: I, options: ClasspathOptions) -> Classpath
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        Classpath::from_shared(
            roots
                .into_iter()
                .map(|p| Arc::new(RootHandle::new(p.into(), options)))
                .collect(),
        )
    }

    /// Creates a classpath over shared roots, in the given order.
    pub fn from_shared(roots: Vec<Arc<RootHandle>>) -> Classpath {
        assert!(roots.len() <= RootId::MAX as usize, "classpath too long");
        Classpath {
            roots,
            packages: OnceLock::new(),
            named_module_requires: None,
        }
    }

    /// Another classpath over the same roots and the same module view (its own package index).
    pub fn same_view(&self) -> Classpath {
        Classpath { roots: self.roots.clone(), packages: OnceLock::new(), named_module_requires: self.named_module_requires.clone() }
    }

    /// This classpath as seen from a named Java module requiring `requires`.
    pub fn for_named_module(mut self, requires: Vec<String>) -> Classpath {
        self.named_module_requires = Some(requires);
        self.packages = OnceLock::new();
        self
    }

    pub fn len(&self) -> usize {
        self.roots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    pub fn root_path(&self, root: RootId) -> &Path {
        &self.roots[root as usize].path
    }

    pub fn root_handle(&self, root: RootId) -> &Arc<RootHandle> {
        &self.roots[root as usize]
    }

    pub fn root_key(&self, root: RootId) -> RootKey {
        self.roots[root as usize].key
    }

    /// Opens (once, possibly shared) and returns a root; `Err` if it failed to open.
    pub fn root(&self, root: RootId) -> Result<&Root, &Error> {
        self.roots[root as usize].get()
    }

    /// Roots that failed to open (forcing the package index first). Their contents are invisible.
    pub fn root_errors(&self) -> Vec<(RootId, &Error)> {
        self.package_index();
        (0..self.roots.len() as RootId)
            .filter_map(|id| self.root(id).err().map(|e| (id, e)))
            .collect()
    }

    fn package_index(&self) -> &HashMap<Box<str>, Vec<RootId>> {
        self.packages.get_or_init(|| {
            // Open roots in parallel on dedicated scoped threads, NOT rayon: this runs inside a
            // OnceLock initializer, and a rayon worker blocked in `join` here could steal a task
            // that waits on this same OnceLock, deadlocking the pool.
            let n = self.roots.len();
            let workers = std::thread::available_parallelism().map_or(4, |p| p.get()).min(n.max(1));
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| loop {
                        let id = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if id >= n {
                            break;
                        }
                        let _ = self.root(id as RootId); // outcome is cached and surfaced by root_errors()
                    });
                }
            });
            let mut map: HashMap<Box<str>, Vec<RootId>> = HashMap::new();
            for id in 0..self.roots.len() as RootId {
                if let Ok(root) = self.root(id) {
                    // From a named module, a JDK image contributes the packages of the modules
                    // in its module graph and their parent packages.
                    let visible: Option<HashSet<&str>> = match (root, &self.named_module_requires) {
                        (Root::JImage(image), Some(requires)) => {
                            let modules = image.module_graph_of_source_module(requires).unwrap_or_else(|e| {
                                panic!("{}: module descriptors of the JDK image: {e}", self.root_path(id).display())
                            });
                            let mut visible = HashSet::new();
                            for pkg in root.packages().filter(|p| image.package_module(p).is_some_and(|m| modules.contains(m))) {
                                let mut p = pkg;
                                while visible.insert(p) {
                                    match p.rfind('/') {
                                        Some(i) => p = &p[..i],
                                        None => break,
                                    }
                                }
                            }
                            Some(visible)
                        }
                        _ => None,
                    };
                    for pkg in root.packages() {
                        if visible.as_ref().is_some_and(|v| !v.contains(pkg)) {
                            continue;
                        }
                        match map.get_mut(pkg) {
                            Some(v) => v.push(id),
                            None => {
                                map.insert(pkg.into(), vec![id]);
                            }
                        }
                    }
                }
            }
            map
        })
    }

    fn roots_with_package(&self, package: &str) -> &[RootId] {
        self.package_index()
            .get(package)
            .map_or(&[], |v| v.as_slice())
    }

    /// The first root containing `path`, with the file's payload.
    fn find_in_roots(&self, path: &str) -> Option<(RootId, &Root, u32)> {
        let package = path.rfind('/').map_or("", |p| &path[..p]);
        self.roots_with_package(package).iter().find_map(|&id| {
            let root = self.root(id).ok()?;
            root.index().find(path).map(|payload| (id, root, payload))
        })
    }

    /// Finds a file by `/`-separated path and reads it; the first root that has it wins.
    pub fn find_resource<'a>(&'a self, path: &str) -> Result<Option<Resource<'a>>> {
        match self.find_in_roots(path) {
            None => Ok(None),
            Some((root_id, root, payload)) => Ok(Some(Resource {
                root: root_id,
                root_key: self.root_key(root_id),
                path: path.to_string(),
                bytes: root.read_payload(payload, path)?,
            })),
        }
    }

    /// Which root provides `path`, without reading it.
    pub fn locate(&self, path: &str) -> Option<RootId> {
        self.find_in_roots(path).map(|(id, _, _)| id)
    }

    /// Finds a class by JVM internal name (`java/util/Map$Entry`) and reads its bytes.
    pub fn find_class(&self, internal_name: &str) -> Result<Option<Resource<'_>>> {
        self.find_resource(&format!("{internal_name}.class"))
    }

    pub fn has_package(&self, package: &str) -> bool {
        self.package_index().contains_key(package)
    }

    /// For a package provided by a JDK image root (first-wins), that root and the owning module
    /// (`java/lang` -> `java.base`). `None` for packages from jars/directories (unnamed module).
    pub fn package_module(&self, package: &str) -> Option<(RootId, &JImage, &str)> {
        let &id = self.roots_with_package(package).first()?;
        match self.root(id) {
            Ok(Root::JImage(image)) => image.package_module(package).map(|m| (id, image, m)),
            _ => None,
        }
    }

    /// Simple names of the classes in `package` (no `.class` suffix; nested classes keep their
    /// `$`), deduplicated with first-wins across roots.
    pub fn classes_in_package(&self, package: &str) -> Vec<&str> {
        self.files_in_package(package)
            .into_iter()
            .filter_map(|(name, _)| name.strip_suffix(".class"))
            .collect()
    }

    /// File names directly in `package` with the root that provides each, first-wins.
    pub fn files_in_package(&self, package: &str) -> Vec<(&str, RootId)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for &id in self.roots_with_package(package) {
            let Ok(root) = self.root(id) else { continue };
            for name in root.files_in_package(package) {
                if seen.insert(name) {
                    out.push((name, id));
                }
            }
        }
        out
    }

    /// Every `META-INF/*.kotlin_module` of every root, in classpath order (not first-wins: each
    /// module contributes its own package parts, as in kotlinc's `JvmPackagePartProvider`).
    /// Listed without reading them: their contents are cached per root by the callers.
    pub fn kotlin_modules(&self) -> Vec<ModuleFile<'_>> {
        let mut out = Vec::new();
        for &id in self.roots_with_package("META-INF") {
            let Ok(root) = self.root(id) else { continue };
            for (name, payload) in root.index().files_in_package("META-INF") {
                if name.ends_with(".kotlin_module") {
                    out.push(ModuleFile { root_key: self.root_key(id), path: format!("META-INF/{name}"), file: root, payload });
                }
            }
        }
        out
    }

    /// The `.kotlin_builtins` file of a package (`kotlin/collections` ->
    /// `kotlin/collections/collections.kotlin_builtins`), first-wins.
    pub fn find_kotlin_builtins(&self, package: &str) -> Result<Option<Resource<'_>>> {
        let short = package.rsplit('/').next().unwrap_or(package);
        self.find_resource(&format!("{package}/{short}.kotlin_builtins"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::tests::{build_zip, write_temp};

    #[test]
    fn first_wins_and_package_listing() {
        let a = write_temp(
            "cp_a.jar",
            &build_zip(
                &[
                    ("p/A.class", Some(b"a-from-1"), false),
                    ("p/B.class", Some(b"b-from-1"), true),
                    ("META-INF/one.kotlin_module", Some(b"m1"), false),
                ],
                b"",
            ),
        );
        let b = write_temp(
            "cp_b.jar",
            &build_zip(
                &[
                    ("p/A.class", Some(b"a-from-2"), false),
                    ("p/C.class", Some(b"c-from-2"), false),
                    ("q/r/D.class", Some(b"d"), false),
                    (
                        "kotlin/collections/collections.kotlin_builtins",
                        Some(b"bi"),
                        false,
                    ),
                    ("META-INF/two.kotlin_module", Some(b"m2"), false),
                ],
                b"",
            ),
        );
        let dir = std::env::temp_dir().join(format!("ktrs_jvm_test_{}_dir", std::process::id()));
        std::fs::create_dir_all(dir.join("q/r")).unwrap();
        std::fs::write(dir.join("q/r/E.class"), b"e").unwrap();
        std::fs::write(dir.join("q/r/D.class"), b"d-from-dir").unwrap();
        let missing = PathBuf::from("/nonexistent/ktrs/x.jar");

        let cp = Classpath::new([missing, dir, a, b], ClasspathOptions::default());
        assert_eq!(&*cp.find_class("p/A").unwrap().unwrap().bytes, b"a-from-1");
        assert_eq!(&*cp.find_class("p/C").unwrap().unwrap().bytes, b"c-from-2");
        assert_eq!(
            &*cp.find_class("q/r/D").unwrap().unwrap().bytes,
            b"d-from-dir"
        );
        assert!(cp.find_class("p/Z").unwrap().is_none());
        assert!(cp.find_class("Nope").unwrap().is_none());
        assert!(cp.has_package("q"));
        assert!(cp.has_package("q/r"));
        assert!(!cp.has_package("z"));
        assert_eq!(cp.classes_in_package("p"), ["A", "B", "C"]);
        assert_eq!(cp.classes_in_package("q/r"), ["D", "E"]);
        let modules: Vec<_> = cp.kotlin_modules().into_iter().map(|m| m.path).collect();
        assert_eq!(
            modules,
            ["META-INF/one.kotlin_module", "META-INF/two.kotlin_module"]
        );
        let bi = cp
            .find_kotlin_builtins("kotlin/collections")
            .unwrap()
            .unwrap();
        assert_eq!(&*bi.bytes, b"bi");
        assert_eq!(bi.root, 3);
        let errors = cp.root_errors();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, 0);
    }

    #[test]
    fn shared_roots_open_once_and_keep_per_classpath_order() {
        let a = write_temp(
            "shared_a.jar",
            &build_zip(&[("p/A.class", Some(b"from-a"), false)], b""),
        );
        let b = write_temp(
            "shared_b.jar",
            &build_zip(&[("p/A.class", Some(b"from-b"), false)], b""),
        );
        let cache = RootCache::new(ClasspathOptions::default());
        let ab = cache.classpath([a.clone(), b.clone()]);
        let ba = cache.classpath([b.clone(), a.clone()]);
        assert_eq!(cache.len(), 2);
        let ra = ab.find_class("p/A").unwrap().unwrap();
        let rb = ba.find_class("p/A").unwrap().unwrap();
        assert_eq!(&*ra.bytes, b"from-a");
        assert_eq!(&*rb.bytes, b"from-b");
        assert_eq!(ra.root_key, cache.get(&a).key());
        assert_eq!(rb.root_key, cache.get(&b).key());
        assert_ne!(ra.root_key, rb.root_key);
        // Same handle, so the opened root (central directory index) is the same object.
        let ab_root: *const Root = ab.root(0).unwrap();
        let ba_root: *const Root = ba.root(1).unwrap();
        assert!(std::ptr::eq(ab_root, ba_root));
    }

    #[test]
    fn classpath_is_sync() {
        fn assert_sync<T: Sync + Send>() {}
        assert_sync::<Classpath>();
        assert_sync::<RootCache>();
        assert_sync::<RootHandle>();
    }
}
