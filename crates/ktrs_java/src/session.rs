//! Finding Java classes by [`ClassId`] across Java sources, the classpath and Kotlin sources, with
//! lazy, cached model construction. Port of the roles of upstream's `JavaClassFinderImpl` /
//! `BinaryJavaClassReader.kt` (binary) and java-direct's `JavaClassFinderOverAstImpl` /
//! `JavaPackageIndexer` / `JavaModelSessionAccess` (sources) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Lookup order (first wins), as in java-direct's `tryResolve`: Java sources of the module, then
//! the [`ExternalClassProvider`] (Kotlin sources), then the classpath.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, OnceLock};

use ktrs_jvm::{ClassFile, Classpath, RootId, RootKey};
use ktrs_sema::name::{ClassId, FqName, Name};
use parking_lot::{Mutex, RwLock};
use rustc_hash::FxHashMap;

use crate::binary::{self, BinaryClassHeader};
use crate::env::{ClassShape, Env};
use crate::error::{Error, Result};
use crate::model::*;
use crate::source::{self, ParsedFile, SourceClassRef};
use crate::syntax::lexer::{lex, Keyword, TokenKind};

/// Classes visible to Java code that are neither Java sources nor class files: Kotlin sources of
/// the module (seen by Java through light classes). Implemented by the frontend.
pub trait ExternalClassProvider: Sync + Send {
    fn class_exists(&self, id: ClassId) -> bool;
    fn class_shape(&self, id: ClassId) -> Option<ClassShape>;
    /// Direct supertypes as Java sees them.
    fn supertypes(&self, id: ClassId) -> Option<Vec<JavaClassifierType>>;
    /// `@Target(AnnotationTarget.TYPE)`.
    fn is_type_use_annotation(&self, _id: ClassId) -> bool {
        false
    }
    /// A `const val` (member or companion) of class `id`, or of a file facade class.
    fn constant_value(&self, _id: ClassId, _name: Name) -> Option<JavaConstant> {
        None
    }
    fn module_packages(&self, _module: &str) -> Vec<FqName> {
        Vec::new()
    }
}

/// A Java source file of the module; `text` is read from `path` on first use when `None`.
#[derive(Clone, Debug)]
pub struct JavaSourceFile {
    pub path: PathBuf,
    pub text: Option<Arc<str>>,
}

struct SourceSlot {
    file: JavaSourceFile,
    parsed: OnceLock<std::result::Result<Arc<ParsedFile>, String>>,
}

#[derive(Default)]
struct SourceIndex {
    /// Package -> top-level class name -> files declaring it (in input order).
    classes: FxHashMap<FqName, FxHashMap<Name, Vec<u32>>>,
    /// Packages with sources, and all their ancestors.
    packages: rustc_hash::FxHashSet<FqName>,
}

/// What a binary class entry derives from class files alone (the class's own, and for a nested
/// class its outer class's in the same root): shared by every session through [`HEADERS`].
struct SharedEntry {
    header: BinaryClassHeader,
    path: String,
    has_outer: bool,
}

/// A binary class of this session's classpath: the shared header and the classpath root (a
/// per-classpath index) it was found in.
#[derive(Clone)]
struct BinaryEntry {
    shared: Arc<SharedEntry>,
    root: RootId,
}

/// A class located in a root: the key of everything derived from class files.
type RootClass = (RootKey, ClassId);

/// How a class id resolved in the classpath a binary model was built with (`None`: absent).
type Resolution = (ClassId, Option<RootKey>);

/// A binary class model and the resolutions of every class its build asked about: valid in any
/// binary-only session that resolves those classes to the same roots (see
/// `JavaModelSession::binary_model`).
struct SharedModel {
    resolutions: Box<[Resolution]>,
    class: Arc<JavaClass>,
}

const SHARDS: usize = 64;

/// A process-wide map from located classes, sharded by key hash.
struct RootClassMap<V> {
    shards: Box<[RwLock<FxHashMap<RootClass, V>>]>,
}

impl<V: Clone> RootClassMap<V> {
    fn new() -> Self {
        RootClassMap { shards: (0..SHARDS).map(|_| RwLock::new(FxHashMap::default())).collect() }
    }

    fn shard(&self, key: &RootClass) -> &RwLock<FxHashMap<RootClass, V>> {
        use std::hash::BuildHasher;
        &self.shards[(rustc_hash::FxBuildHasher.hash_one(key) >> 40) as usize % SHARDS]
    }

    fn get(&self, key: &RootClass) -> Option<V> {
        self.shard(key).read().get(key).cloned()
    }
}

/// Class file headers by located class. Sessions of different classpaths read the same roots
/// (jars are shared through `RootCache`), so a header is read once per process, not per session.
static HEADERS: LazyLock<RootClassMap<Option<Arc<SharedEntry>>>> = LazyLock::new(RootClassMap::new);

/// Binary class models by located class, one per distinct resolution of the classes they refer
/// to (usually one: most classpaths agree on where a class's references live).
static MODELS: LazyLock<RootClassMap<Arc<[Arc<SharedModel>]>>> = LazyLock::new(RootClassMap::new);

pub struct JavaModelSession {
    classpath: Classpath,
    external: Option<Box<dyn ExternalClassProvider>>,
    sources: Vec<SourceSlot>,
    /// See [`JavaModelSession::finding_source_classes_by_file_name`].
    source_classes_by_file_name: bool,
    index: OnceLock<std::result::Result<SourceIndex, String>>,
    binary_entries: RwLock<FxHashMap<ClassId, Option<BinaryEntry>>>,
    classes: RwLock<FxHashMap<ClassId, Arc<JavaClass>>>,
    source_supertypes: RwLock<FxHashMap<ClassId, Arc<[JavaClassifierType]>>>,
    direct_supertype_ids: RwLock<FxHashMap<ClassId, Arc<[ClassId]>>>,
    type_use: RwLock<FxHashMap<ClassId, bool>>,
}

thread_local! {
    /// Classes whose supertypes / constants are being computed on this thread (cycle breakers,
    /// java-direct's `cycleGuardedSupertypeWalk`).
    static SUPERTYPES_IN_PROGRESS: RefCell<Vec<(usize, ClassId)>> = const { RefCell::new(Vec::new()) };
    static CONSTANTS_IN_PROGRESS: RefCell<Vec<(usize, ClassId, Name)>> = const { RefCell::new(Vec::new()) };
}

impl JavaModelSession {
    pub fn new(
        classpath: Classpath,
        sources: Vec<JavaSourceFile>,
        external: Option<Box<dyn ExternalClassProvider>>,
    ) -> Self {
        JavaModelSession {
            classpath,
            external,
            sources: sources
                .into_iter()
                .map(|file| SourceSlot {
                    file,
                    parsed: OnceLock::new(),
                })
                .collect(),
            source_classes_by_file_name: false,
            index: OnceLock::new(),
            binary_entries: RwLock::default(),
            classes: RwLock::default(),
            source_supertypes: RwLock::default(),
            direct_supertype_ids: RwLock::default(),
            type_use: RwLock::default(),
        }
    }

    /// Finds a top-level source class through the file named after it only, as kotlinc finds the
    /// classes of a Java source root (KotlinCliJavaFileManager looks for `<Name>.java` in the
    /// package directory): a class declared in a file of another name then does not exist, for
    /// Kotlin code and for the Java signatures it reads (KT-4455). Without it every declared
    /// class is found, as by javac.
    pub fn finding_source_classes_by_file_name(mut self) -> Self {
        self.source_classes_by_file_name = true;
        self
    }

    pub fn classpath(&self) -> &Classpath {
        &self.classpath
    }

    fn key(&self) -> usize {
        self as *const _ as usize
    }

    // ------------------------------------------------------------------ public queries

    /// `JavaClassFinder.findClass`: the model of a Java class (source or binary), built on first
    /// request. `None` when there is no such Java class (Kotlin source classes are not Java
    /// classes; they are only visible through [`Env`] queries).
    pub fn find_class(&self, id: ClassId) -> Result<Option<Arc<JavaClass>>> {
        if let Some(c) = self.classes.read().get(&id) {
            return Ok(Some(c.clone()));
        }
        let built = if let Some(r) = self.source_class(id)? {
            Arc::new(source::build_class(self, &r)?)
        } else if let Some(e) = self.binary_entry(id)? {
            if self.is_binary_only() {
                self.binary_model(id, &e)?
            } else {
                Arc::new(self.build_binary(self, &e)?)
            }
        } else {
            return Ok(None);
        };
        Ok(Some(
            self.classes.write().entry(id).or_insert(built).clone(),
        ))
    }

    /// Whether every [`Env`] answer of this session is a function of where its classpath locates
    /// classes (no Java sources, no Kotlin classes): then binary models can be shared.
    fn is_binary_only(&self) -> bool {
        self.sources.is_empty() && self.external.is_none()
    }

    fn build_binary(&self, env: &dyn Env, e: &BinaryEntry) -> Result<JavaClass> {
        let bytes = self.read_root(e.root, &e.shared.path)?;
        let class = ClassFile::parse(&bytes)?;
        let origin = JavaClassOrigin::Binary {
            root: self.classpath.root_key(e.root),
            path: e.shared.path.as_str().into(),
        };
        binary::build_class(env, &class, &e.shared.header, origin, e.shared.has_outer)
    }

    /// The model of binary class `id` of a binary-only session, shared with every other such
    /// session that resolves the classes the model refers to the same way. A binary build asks
    /// its environment only `class_exists`, `class_shape` and `binary_class_maps_internal_name`
    /// (see [`Recorder`]); their answers are functions of the class files at the roots the
    /// classpath locates the asked classes in, so equal resolutions give an equal model.
    fn binary_model(&self, id: ClassId, e: &BinaryEntry) -> Result<Arc<JavaClass>> {
        let key = (self.classpath.root_key(e.root), id);
        let known = MODELS.get(&key);
        for m in known.iter().flat_map(|v| v.iter()) {
            if self.resolves_as(&m.resolutions)? {
                return Ok(m.class.clone());
            }
        }
        let recorder = Recorder { session: self, resolutions: Mutex::new(Vec::new()) };
        let class = Arc::new(self.build_binary(&recorder, e)?);
        let mut resolutions = recorder.resolutions.into_inner();
        resolutions.sort_unstable();
        resolutions.dedup();
        let model = Arc::new(SharedModel { resolutions: resolutions.into(), class: class.clone() });
        let mut shard = MODELS.shard(&key).write();
        let entry = shard.entry(key).or_insert_with(|| Arc::from([]));
        if !entry.iter().any(|m| m.resolutions == model.resolutions) {
            *entry = entry.iter().cloned().chain(std::iter::once(model)).collect();
        }
        Ok(class)
    }

    /// Whether this session resolves every recorded class as recorded.
    fn resolves_as(&self, resolutions: &[Resolution]) -> Result<bool> {
        for &(id, root) in resolutions {
            if self.located_root(id)? != root {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `JavaClassFinder.findPackage != null`: the package has Java sources (or is an ancestor of
    /// one) or classpath entries.
    pub fn has_package(&self, fq: FqName) -> Result<bool> {
        Ok(self.index()?.packages.contains(&fq)
            || self
                .classpath
                .has_package(&fq.as_string().replace('.', "/")))
    }

    /// Top-level Java source class names of a package (`knownClassNamesInPackage`, source part).
    pub fn source_class_names_in_package(&self, fq: FqName) -> Result<Vec<Name>> {
        Ok(self
            .index()?
            .classes
            .get(&fq)
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default())
    }

    /// All top-level Java source classes (first declaration of each class id wins).
    pub fn source_top_level_classes(&self) -> Result<Vec<ClassId>> {
        let mut out: Vec<ClassId> = self
            .index()?
            .classes
            .iter()
            .flat_map(|(&p, names)| names.keys().map(move |&n| ClassId::top_level(p, n)))
            .collect();
        out.sort();
        Ok(out)
    }

    /// Annotations of a package declared in sources (`package-info.java`, `JavaPackage.annotations`
    /// of java-direct), resolved in that file. Empty when the package has no `package-info.java`
    /// source; class-file `package-info` classes are found by [`Self::find_class`].
    pub fn source_package_annotations(&self, fq: FqName) -> Result<Vec<JavaAnnotation>> {
        for i in 0..self.sources.len() {
            let path = &self.sources[i].file.path;
            if path.file_name().is_none_or(|n| n != "package-info.java") {
                continue;
            }
            let parsed = self.parse(i as u32)?;
            if parsed.package != fq {
                continue;
            }
            let Some(package) = &parsed.unit.package else { continue };
            return source::package_annotations(self, parsed.clone(), &package.annotations);
        }
        Ok(Vec::new())
    }

    /// Parse errors of a source file (for diagnostics / robustness reporting).
    pub fn parsed_file(&self, file: SourceFileId) -> Result<Arc<ParsedFile>> {
        self.parse(file.0)
    }

    pub fn source_file_count(&self) -> usize {
        self.sources.len()
    }

    // ------------------------------------------------------------------ sources

    fn index(&self) -> Result<&SourceIndex> {
        self.index
            .get_or_init(|| {
                // Sequential on purpose: nested rayon work inside a OnceLock initializer can
                // deadlock the pool (a blocked worker steals a task waiting on this OnceLock).
                // The scan is lexer-only and cheap.
                let infos: Vec<std::result::Result<(FqName, Vec<Name>), String>> =
                    (0..self.sources.len())
                        .map(|i| {
                            let text = self.source_text(i as u32).map_err(|e| e.to_string())?;
                            Ok(lightweight_file_info(&text))
                        })
                        .collect();
                let mut index = SourceIndex::default();
                for (i, info) in infos.into_iter().enumerate() {
                    let (package, names) = info?;
                    let mut p = Some(package);
                    while let Some(q) = p {
                        if !index.packages.insert(q) {
                            break;
                        }
                        p = q.parent();
                    }
                    let file_stem = self.sources[i].file.path.file_stem().and_then(|s| s.to_str());
                    let by_name = index.classes.entry(package).or_default();
                    for n in names {
                        if !self.source_classes_by_file_name || file_stem == Some(n.as_str()) {
                            by_name.entry(n).or_default().push(i as u32);
                        }
                    }
                }
                Ok(index)
            })
            .as_ref()
            .map_err(|e| Error::Io {
                path: "<java sources>".into(),
                source: std::io::Error::other(e.clone()),
            })
    }

    fn source_text(&self, file: u32) -> Result<Arc<str>> {
        let slot = &self.sources[file as usize];
        if let Some(t) = &slot.file.text {
            return Ok(t.clone());
        }
        std::fs::read_to_string(&slot.file.path)
            .map(Arc::from)
            .map_err(|source| Error::Io {
                path: slot.file.path.display().to_string(),
                source,
            })
    }

    fn parse(&self, file: u32) -> Result<Arc<ParsedFile>> {
        let slot = &self.sources[file as usize];
        slot.parsed
            .get_or_init(|| {
                let text = self.source_text(file).map_err(|e| e.to_string())?;
                Ok(Arc::new(ParsedFile::parse(SourceFileId(file), text)))
            })
            .clone()
            .map_err(|e| Error::Io {
                path: slot.file.path.display().to_string(),
                source: std::io::Error::other(e),
            })
    }

    pub(crate) fn source_class(&self, id: ClassId) -> Result<Option<SourceClassRef>> {
        let relative = id.relative().segments();
        let Some(files) = self
            .index()?
            .classes
            .get(&id.package())
            .and_then(|m| m.get(&relative[0]))
        else {
            return Ok(None);
        };
        for &f in files {
            let parsed = self.parse(f)?;
            if let Some(r) = SourceClassRef::find(parsed, &relative) {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    fn source_class_in_index(&self, id: ClassId) -> Result<bool> {
        let top = id.relative().segments()[0];
        Ok(self
            .index()?
            .classes
            .get(&id.package())
            .is_some_and(|m| m.contains_key(&top)))
    }

    // ------------------------------------------------------------------ binaries

    fn read_root(&self, root: RootId, path: &str) -> Result<Vec<u8>> {
        let r = self
            .classpath
            .root(root)
            .map_err(|e| Error::InconsistentClassFile {
                class: path.to_string(),
                reason: e.to_string(),
            })?;
        r.read(path)?
            .map(|b| b.into_owned())
            .ok_or_else(|| Error::InconsistentClassFile {
                class: path.to_string(),
                reason: "class file disappeared".into(),
            })
    }

    /// `readBinaryJavaClass` up to the header: nested classes are found next to their outer
    /// class file, through the outer class's own `InnerClasses` entries.
    fn binary_entry(&self, id: ClassId) -> Result<Option<BinaryEntry>> {
        if let Some(e) = self.binary_entries.read().get(&id) {
            return Ok(e.clone());
        }
        let entry = self.read_binary_entry(id)?;
        self.binary_entries.write().insert(id, entry.clone());
        Ok(entry)
    }

    /// `readBinaryJavaClass` up to the header: nested classes are found next to their outer
    /// class file, through the outer class's own `InnerClasses` entries.
    fn read_binary_entry(&self, id: ClassId) -> Result<Option<BinaryEntry>> {
        if id.is_local() {
            return Ok(None);
        }
        if let Some(outer) = id.outer() {
            let Some(outer_entry) = self.binary_entry(outer)? else {
                return Ok(None);
            };
            let root = outer_entry.root;
            let shared = self.shared_entry(root, id, || {
                let outer = &outer_entry.shared.header;
                let Some(access) = outer.own_inner_class_access(id.short_name()) else {
                    return Ok(None);
                };
                let path = format!("{}${}.class", outer.internal_name, id.short_name());
                let Some(bytes) = self.classpath.root(root).ok().map(|r| r.read(&path)).transpose()?.flatten() else {
                    return Ok(None);
                };
                let class = ClassFile::parse(&bytes)?;
                let header = binary::read_header(&class, id, Some((outer, access)))?;
                Ok(Some(SharedEntry { header, path, has_outer: true }))
            })?;
            return Ok(shared.map(|shared| BinaryEntry { shared, root }));
        }
        let path = top_level_class_path(id);
        let Some(root) = self.classpath.locate(&path) else {
            return Ok(None);
        };
        let shared = self.shared_entry(root, id, || {
            let bytes = self.read_root(root, &path)?;
            let class = ClassFile::parse(&bytes)?;
            // A '$' in the file name may come from a nested class rather than a top-level one.
            if id.short_name().as_str().contains('$') && binary::is_not_top_level_class(&class) {
                return Ok(None);
            }
            let header = binary::read_header(&class, id, None)?;
            Ok(Some(SharedEntry { header, path: path.clone(), has_outer: false }))
        })?;
        Ok(shared.map(|shared| BinaryEntry { shared, root }))
    }

    /// The [`HEADERS`] entry of `id` in `root`, read with `read` on first request.
    fn shared_entry(&self, root: RootId, id: ClassId, read: impl FnOnce() -> Result<Option<SharedEntry>>) -> Result<Option<Arc<SharedEntry>>> {
        let key = (self.classpath.root_key(root), id);
        if let Some(e) = HEADERS.get(&key) {
            return Ok(e);
        }
        let entry = read()?.map(Arc::new);
        Ok(HEADERS.shard(&key).write().entry(key).or_insert(entry).clone())
    }

    /// The root this session's classpath finds class `id` in (`None`: not a binary class here),
    /// as `class_exists` probes it. Every binary answer about `id` is a function of this root.
    fn located_root(&self, id: ClassId) -> Result<Option<RootKey>> {
        let root = if id.outer().is_none() && !id.short_name().as_str().contains('$') {
            self.classpath.locate(&top_level_class_path(id))
        } else {
            self.binary_entry(id)?.map(|e| e.root)
        };
        Ok(root.map(|r| self.classpath.root_key(r)))
    }

    fn binary_exists(&self, id: ClassId) -> Result<bool> {
        Ok(self.located_root(id)?.is_some())
    }

    // ------------------------------------------------------------------ cycle guards

    pub(crate) fn with_supertypes_guard<R>(
        &self,
        id: ClassId,
        f: impl FnOnce() -> Result<R>,
    ) -> Result<Option<R>> {
        let key = (self.key(), id);
        let entered = SUPERTYPES_IN_PROGRESS.with(|s| {
            let mut s = s.borrow_mut();
            if s.contains(&key) {
                return false;
            }
            s.push(key);
            true
        });
        if !entered {
            return Ok(None);
        }
        let r = f();
        SUPERTYPES_IN_PROGRESS.with(|s| s.borrow_mut().retain(|k| *k != key));
        r.map(Some)
    }

    pub(crate) fn with_constant_guard<R>(
        &self,
        id: ClassId,
        name: Name,
        f: impl FnOnce() -> Result<Option<R>>,
    ) -> Result<Option<R>> {
        let key = (self.key(), id, name);
        let entered = CONSTANTS_IN_PROGRESS.with(|s| {
            let mut s = s.borrow_mut();
            if s.contains(&key) {
                return false;
            }
            s.push(key);
            true
        });
        if !entered {
            return Ok(None);
        }
        let r = f();
        CONSTANTS_IN_PROGRESS.with(|s| s.borrow_mut().retain(|k| *k != key));
        r
    }

    /// `directSupertypeClassIds`, memoized (only complete answers are cached).
    pub(crate) fn direct_supertype_ids(&self, id: ClassId) -> Result<Arc<[ClassId]>> {
        if let Some(ids) = self.direct_supertype_ids.read().get(&id) {
            return Ok(ids.clone());
        }
        let ids: Option<Vec<ClassId>> =
            if self.source_class_in_index(id)? && self.source_class(id)?.is_some() {
                self.supertypes(id)?.and_then(|sts| {
                    sts.iter()
                        .map(|t| match t.classifier {
                            JavaClassifier::Class(c) => Some(c),
                            _ => None,
                        })
                        .collect()
                })
            } else if let Some(ext) = self.external.as_ref().filter(|e| e.class_exists(id)) {
                ext.supertypes(id).and_then(|sts| {
                    sts.iter()
                        .map(|t| match t.classifier {
                            JavaClassifier::Class(c) => Some(c),
                            _ => None,
                        })
                        .collect()
                })
            } else {
                self.binary_entry(id)?
                    .map(|e| e.shared.header.direct_supertype_ids.clone())
            };
        let Some(ids) = ids else {
            return Ok(Arc::from([]));
        };
        let ids: Arc<[ClassId]> = ids.into();
        self.direct_supertype_ids.write().insert(id, ids.clone());
        Ok(ids)
    }
}

/// java-direct's `extractFileInfoLightweight`: package and top-level type names from tokens only.
fn lightweight_file_info(text: &str) -> (FqName, Vec<Name>) {
    let translated = crate::syntax::lexer::translate_unicode_escapes(text);
    let text = translated.as_deref().unwrap_or(text);
    let tokens = lex(text).tokens;
    let tok_text = |i: usize| &text[tokens[i].start as usize..tokens[i].end as usize];
    let mut package = FqName::ROOT;
    let mut names = Vec::new();
    let (mut braces, mut parens) = (0i32, 0i32);
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        match t.kind {
            TokenKind::LBrace => braces += 1,
            TokenKind::RBrace => braces = (braces - 1).max(0),
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = (parens - 1).max(0),
            _ => {}
        }
        if braces == 0 && parens == 0 {
            if t.keyword == Some(Keyword::Package) && names.is_empty() {
                let mut segments = Vec::new();
                i += 1;
                while i < tokens.len()
                    && matches!(tokens[i].kind, TokenKind::Identifier | TokenKind::Dot)
                {
                    if tokens[i].kind == TokenKind::Identifier {
                        segments.push(Name::new(tok_text(i)));
                    }
                    i += 1;
                }
                package = FqName::from_segments(segments);
                continue;
            }
            let is_type_keyword = matches!(
                t.keyword,
                Some(Keyword::Class | Keyword::Interface | Keyword::Enum)
            ) || (t.kind == TokenKind::Identifier && tok_text(i) == "record");
            // `X.class` in a top-level annotation argument is inside parentheses already.
            if is_type_keyword
                && i + 1 < tokens.len()
                && tokens[i + 1].kind == TokenKind::Identifier
            {
                names.push(Name::new(tok_text(i + 1)));
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    (package, names)
}

impl Env for JavaModelSession {
    fn class_exists(&self, id: ClassId) -> Result<bool> {
        if self.source_class_in_index(id)? && self.source_class(id)?.is_some() {
            return Ok(true);
        }
        if self.external.as_ref().is_some_and(|e| e.class_exists(id)) {
            return Ok(true);
        }
        self.binary_exists(id)
    }

    fn class_shape(&self, id: ClassId) -> Result<Option<Arc<ClassShape>>> {
        if self.source_class_in_index(id)? {
            if let Some(r) = self.source_class(id)? {
                return Ok(Some(Arc::new(source::class_shape(&r))));
            }
        }
        if let Some(e) = &self.external {
            if let Some(s) = e.class_shape(id) {
                return Ok(Some(Arc::new(s)));
            }
        }
        Ok(self.binary_entry(id)?.map(|e| e.shared.header.shape.clone()))
    }

    fn binary_class_maps_internal_name(&self, id: ClassId, internal_name: &str) -> Result<bool> {
        Ok(self.binary_entry(id)?.is_some_and(|e| {
            e.shared
                .header
                .context
                .map_internal_name_to_class_id(internal_name)
                == id
        }))
    }

    fn supertypes(&self, id: ClassId) -> Result<Option<Arc<[JavaClassifierType]>>> {
        if self.source_class_in_index(id)? {
            if let Some(r) = self.source_class(id)? {
                if let Some(s) = self.source_supertypes.read().get(&id) {
                    return Ok(Some(s.clone()));
                }
                let Some(computed) =
                    self.with_supertypes_guard(id, || source::compute_supertypes(self, &r))?
                else {
                    return Ok(None);
                };
                let computed: Arc<[JavaClassifierType]> = computed.into();
                return Ok(Some(
                    self.source_supertypes
                        .write()
                        .entry(id)
                        .or_insert(computed)
                        .clone(),
                ));
            }
        }
        if let Some(e) = self.external.as_ref().filter(|e| e.class_exists(id)) {
            return Ok(e.supertypes(id).map(Arc::from));
        }
        Ok(self
            .find_class(id)?
            .map(|c| Arc::from(c.supertypes.as_slice())))
    }

    fn is_type_use_annotation(&self, id: ClassId) -> Result<bool> {
        if let Some(&b) = self.type_use.read().get(&id) {
            return Ok(b);
        }
        // Only the class's own annotations are needed: building the whole model could recurse
        // (an annotation interface whose elements are annotated with itself).
        let result = if let Some(r) = self.source_class(id)? {
            has_type_use_target(&source::class_annotations(self, &r)?)
        } else if let Some(e) = self.external.as_ref().filter(|e| e.class_exists(id)) {
            e.is_type_use_annotation(id)
        } else {
            self.find_class(id)?
                .is_some_and(|c| has_type_use_target(&c.annotations))
        };
        self.type_use.write().insert(id, result);
        Ok(result)
    }

    fn constant_value(&self, id: ClassId, name: Name) -> Result<Option<JavaConstant>> {
        if self.source_class_in_index(id)? {
            if let Some(r) = self.source_class(id)? {
                return self.with_constant_guard(id, name, || {
                    source::field_constant_value(self, &r, name)
                });
            }
        }
        if let Some(e) = self.external.as_ref().filter(|e| e.class_exists(id)) {
            return Ok(e.constant_value(id, name));
        }
        Ok(self.find_class(id)?.and_then(|c| {
            c.fields
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.initializer_value.clone())
        }))
    }

    fn declares_field(&self, id: ClassId, name: Name) -> Result<bool> {
        if self.source_class_in_index(id)? {
            if let Some(r) = self.source_class(id)? {
                return Ok(source::declares_field(&r, name));
            }
        }
        if let Some(e) = self.external.as_ref().filter(|e| e.class_exists(id)) {
            return Ok(e.constant_value(id, name).is_some());
        }
        Ok(self
            .find_class(id)?
            .is_some_and(|c| c.fields.iter().any(|f| f.name == name)))
    }

    fn module_packages(&self, module: &str) -> Vec<FqName> {
        self.external
            .as_ref()
            .map(|e| e.module_packages(module))
            .unwrap_or_default()
    }
}

/// `@Target` containing `ElementType.TYPE_USE` (java-direct `computeIsTypeUseAnnotationClass`).
fn has_type_use_target(annotations: &[JavaAnnotation]) -> bool {
    let target = ClassId::from_string("java/lang/annotation/Target");
    let Some(a) = annotations.iter().find(|a| a.class_id == Some(target)) else {
        return false;
    };
    fn is_type_use(v: &JavaAnnotationArgumentValue) -> bool {
        match v {
            // java-direct accepts an entry named `TYPE` of any enum (meant for Kotlin's
            // `AnnotationTarget.TYPE`), which also matches Java's `ElementType.TYPE` (class
            // declarations, e.g. `@Deprecated`); only the Kotlin enum's `TYPE` counts here.
            JavaAnnotationArgumentValue::EnumValue {
                enum_class_id,
                entry_name: Some(n),
            } => match n.as_str() {
                "TYPE_USE" => true,
                "TYPE" => enum_class_id
                    .is_some_and(|id| id.as_string() == "kotlin/annotation/AnnotationTarget"),
                _ => false,
            },
            JavaAnnotationArgumentValue::Array(items) => {
                items.iter().any(|i| is_type_use(&i.value))
            }
            _ => false,
        }
    }
    a.arguments
        .first()
        .is_some_and(|arg| is_type_use(&arg.value))
}

/// `pkg/Name.class` of a top-level class.
fn top_level_class_path(id: ClassId) -> String {
    let package = id.package().as_string().replace('.', "/");
    if package.is_empty() {
        format!("{}.class", id.short_name())
    } else {
        format!("{package}/{}.class", id.short_name())
    }
}

/// The environment of a shared binary build: a binary-only session's answers, recording how the
/// classpath resolves every class asked about (the validity condition of the shared model).
struct Recorder<'a> {
    session: &'a JavaModelSession,
    resolutions: Mutex<Vec<Resolution>>,
}

impl Recorder<'_> {
    fn record(&self, id: ClassId) -> Result<()> {
        let root = self.session.located_root(id)?;
        self.resolutions.lock().push((id, root));
        Ok(())
    }
}

impl Env for Recorder<'_> {
    fn class_exists(&self, id: ClassId) -> Result<bool> {
        self.record(id)?;
        self.session.class_exists(id)
    }

    fn class_shape(&self, id: ClassId) -> Result<Option<Arc<ClassShape>>> {
        self.record(id)?;
        self.session.class_shape(id)
    }

    fn binary_class_maps_internal_name(&self, id: ClassId, internal_name: &str) -> Result<bool> {
        self.record(id)?;
        self.session.binary_class_maps_internal_name(id, internal_name)
    }

    // A binary build asks nothing else; answers depending on other models could not be validated
    // by resolutions alone.
    fn supertypes(&self, id: ClassId) -> Result<Option<Arc<[JavaClassifierType]>>> {
        unreachable!("binary class builds do not ask for supertypes ({})", id.as_string())
    }

    fn is_type_use_annotation(&self, id: ClassId) -> Result<bool> {
        unreachable!("binary class builds do not ask for type-use annotations ({})", id.as_string())
    }

    fn constant_value(&self, id: ClassId, name: Name) -> Result<Option<JavaConstant>> {
        unreachable!("binary class builds do not ask for constants ({}.{name})", id.as_string())
    }

    fn declares_field(&self, id: ClassId, name: Name) -> Result<bool> {
        unreachable!("binary class builds do not ask for fields ({}.{name})", id.as_string())
    }

    fn module_packages(&self, module: &str) -> Vec<FqName> {
        unreachable!("binary class builds do not ask for module packages ({module})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ktrs_jvm::classfile::writer::{ClassWriter, MethodWriter};
    use ktrs_jvm::{ClasspathOptions, RootCache};

    fn write_class(dir: &std::path::Path, class: &ClassWriter) {
        let path = dir.join(format!("{}.class", class.name));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, class.write().unwrap()).unwrap();
    }

    fn return_classifier(session: &JavaModelSession, id: ClassId) -> (Arc<JavaClass>, JavaClassifierType) {
        let class = session.find_class(id).unwrap().unwrap();
        let JavaType::Classifier(t) = &class.methods[0].return_type else { panic!("classifier return type") };
        let t = t.clone();
        (class, t)
    }

    /// A model is shared by sessions that resolve its references alike, and rebuilt where they
    /// resolve differently (here: a referenced generic class missing from the classpath).
    #[test]
    fn binary_models_are_shared_per_resolution() {
        let base = std::env::temp_dir().join(format!("ktrs-java-share-{}", std::process::id()));
        let (user, lib) = (base.join("user"), base.join("lib"));
        let mut a = ClassWriter::new("p/A");
        a.methods.push(MethodWriter::new("m", "()Lp/B;", 0x0001));
        write_class(&user, &a);
        let mut b = ClassWriter::new("p/B");
        b.signature = Some("<T:Ljava/lang/Object;>Ljava/lang/Object;".into());
        write_class(&lib, &b);

        let cache = RootCache::new(ClasspathOptions::default());
        let with_lib = || JavaModelSession::new(cache.classpath([user.clone(), lib.clone()]), Vec::new(), None);
        let without_lib = JavaModelSession::new(cache.classpath([user.clone()]), Vec::new(), None);
        let id = ClassId::from_string("p/A");
        let b_id = ClassId::from_string("p/B");

        let (first, t) = return_classifier(&with_lib(), id);
        assert_eq!(t.classifier, JavaClassifier::Class(b_id));
        assert!(t.is_raw);
        let (second, _) = return_classifier(&with_lib(), id);
        assert!(Arc::ptr_eq(&first, &second), "same resolution: shared model");
        let (missing, t) = return_classifier(&without_lib, id);
        assert!(!Arc::ptr_eq(&first, &missing));
        assert_eq!(t.classifier, JavaClassifier::Unresolved(b_id.as_fq_name()));
        assert!(!t.is_raw);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
