//! Resolve sessions: the FIR session runtime of one compilation (`FirSession` with its
//! composite symbol provider, language settings and session components) and the
//! [`typesystem::TypeEnv`](ktrs_sema::typesystem::TypeEnv) implementation backed by symbols.
//!
//! # Provider order
//!
//! `FirCompositeSymbolProvider` of a JVM source session (`FirJvmSessionFactory`): the module's
//! Kotlin sources, its Java sources, then the source sessions it depends on (other
//! compilations of the build, in classpath order; kotlinc sees them as class directories), then
//! the library session (`JvmClassFileBasedSymbolProvider` over the binary classpath, then
//! `FirJvmBuiltinsSymbolProvider`), then the synthetic `FunctionN`/`SuspendFunctionN`/
//! `KFunctionN` provider (`FirBuiltinSyntheticFunctionInterfaceProvider`). The first provider
//! knowing a class wins; top-level callables are concatenated.
//!
//! The library and built-in providers plug in through [`LibraryProviders`]; the Java source
//! provider is a hook for the Java model (not implemented yet).
//!
//! # Lazy phases and concurrency
//!
//! Header phases run per file in parallel; the SUPERTYPES phase of a class may be forced from
//! any thread (nested classifier scopes, the type system). Lazily computed results are
//! *published* into `OnceLock`s with `set` (never `get_or_init`): two threads that race on the
//! same declaration both compute and the first publication wins, so mutually dependent
//! computations on different threads can never block each other. Computations are pure
//! functions of the declarations, so racing results are identical except in cyclic (erroneous)
//! hierarchies, where upstream results depend on the visiting order as well. Diagnostics are
//! reported only by the publishing computation.

use std::sync::{Arc, LazyLock, OnceLock};

use parking_lot::{Mutex, RwLock};
use rustc_hash::{FxBuildHasher, FxHashMap};
use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, FileId, HirFile, Modality, Modifiers, Visibility};
use ktrs_sema::name::{known, CallableId, ClassId, FqName, Name};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{
    status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassData, ClassLikeKind, ClassMembers, ClassSymbol, Origin, SessionId,
    Signature, Status, TypeParamData, TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{Args, Projection, TypeId, TypeKind, TypeParamId, Variance};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeContext, TypeEnv};

use crate::diagnostics::DiagnosticSink;
use crate::phases::imports::FileImports;
use crate::phases::supertypes::RawSupertypes;
use crate::providers::{Callables, SymbolProvider};
use crate::scopes::FileScopes;
use crate::source_provider::{DeclSymbol, SourceProvider};

// ----------------------------------------------------------------------------- settings

/// `LanguageVersionSettings`: language version plus explicit `-XXLanguage:±Feature` flags.
#[derive(Clone, Debug)]
pub struct LanguageVersionSettings {
    pub language_version: LanguageVersion,
    /// Explicitly enabled/disabled features by upstream name.
    pub explicit_features: FxHashMap<String, bool>,
    /// `AnalysisFlags.explicitApiMode` (`-Xexplicit-api`).
    pub explicit_api_mode: ExplicitApiMode,
    /// `AnalysisFlags.explicitReturnTypes` (`-XXexplicit-return-types`).
    pub explicit_return_types: ExplicitApiMode,
    /// `AnalysisFlags.returnValueCheckerMode` (`-Xreturn-value-checker`) is not `DISABLED`.
    pub return_value_checker: bool,
    /// `JvmAnalysisFlags.jvmDefaultMode` (`-jvm-default`).
    pub jvm_default_mode: JvmDefaultMode,
}

/// `JvmDefaultMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum JvmDefaultMode {
    Disable,
    #[default]
    Enable,
    NoCompatibility,
}

impl JvmDefaultMode {
    /// The value of `-jvm-default=` (`JvmDefaultMode.fromStringOrNull`), or of the older
    /// `-Xjvm-default=`.
    pub fn from_compiler_value(v: &str) -> Result<JvmDefaultMode, String> {
        match v {
            "disable" => Ok(JvmDefaultMode::Disable),
            "enable" | "all-compatibility" => Ok(JvmDefaultMode::Enable),
            "no-compatibility" | "all" => Ok(JvmDefaultMode::NoCompatibility),
            _ => Err(format!("unsupported JVM default mode {v:?}")),
        }
    }
}

/// `ExplicitApiMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExplicitApiMode {
    #[default]
    Disabled,
    Strict,
    Warning,
}

impl ExplicitApiMode {
    /// The value of `-Xexplicit-api=` (`ExplicitApiMode.fromString`).
    pub fn from_compiler_value(v: &str) -> Result<ExplicitApiMode, String> {
        match v {
            "strict" => Ok(ExplicitApiMode::Strict),
            "warning" => Ok(ExplicitApiMode::Warning),
            "disable" => Ok(ExplicitApiMode::Disabled),
            _ => Err(format!("unsupported explicit API mode {v:?}")),
        }
    }
}

impl Default for LanguageVersionSettings {
    /// `LanguageVersion.LATEST_STABLE` of the ported compiler (as the library deserializer).
    fn default() -> Self {
        LanguageVersionSettings { language_version: LanguageVersion::LATEST_STABLE, explicit_features: FxHashMap::default(), explicit_api_mode: ExplicitApiMode::Disabled, explicit_return_types: ExplicitApiMode::Disabled, return_value_checker: false, jvm_default_mode: JvmDefaultMode::Enable }
    }
}

impl LanguageVersionSettings {
    pub fn from_project(s: &ktrs_project::LanguageSettings) -> Result<LanguageVersionSettings, String> {
        let mut r = LanguageVersionSettings::default();
        if let Some(v) = &s.explicit_api {
            r.explicit_api_mode = ExplicitApiMode::from_compiler_value(v)?;
        }
        if let Some(v) = &s.jvm_default {
            r.jvm_default_mode = JvmDefaultMode::from_compiler_value(v)?;
        }
        if let Some(v) = &s.return_value_checker {
            r.return_value_checker = match v.as_str() {
                "check" | "full" => true,
                "disable" => false,
                _ => return Err(format!("unsupported return value checker mode {v:?}")),
            };
        }
        if let Some(v) = &s.language_version {
            r.language_version = parse_language_version(v)?;
        }
        for (name, on) in s.flag_features.iter().chain(&s.language_features) {
            r.explicit_features.insert(name.clone(), *on);
        }
        Ok(r)
    }

    /// `AnalysisFlags.explicitApiMode` is strict or warning.
    pub fn explicit_api_mode_active(&self) -> bool {
        self.explicit_api_mode != ExplicitApiMode::Disabled
    }

    /// `supportsFeature`.
    pub fn supports(&self, feature: LanguageFeature) -> bool {
        if !self.explicit_features.is_empty() {
            if let Some(on) = self.explicit_features.get(&format!("{feature:?}")) {
                return *on;
            }
        }
        feature.is_enabled_by_default(self.language_version)
    }
}

fn parse_language_version(v: &str) -> Result<LanguageVersion, String> {
    let mut it = v.split('.');
    let major = it.next().and_then(|m| m.parse::<u8>().ok());
    let minor = it.next().and_then(|m| m.parse::<u8>().ok());
    match (major, minor) {
        (Some(major), Some(minor)) => Ok(LanguageVersion { major, minor }),
        _ => Err(format!("unsupported -language-version {v:?}")),
    }
}

// ----------------------------------------------------------------------------- providers

/// Binary dependency providers of a session (`FirJvmSessionFactory.createLibrarySession`).
#[derive(Clone, Default)]
pub struct LibraryProviders {
    /// `JvmClassFileBasedSymbolProvider` over the binary classpath.
    pub library: Option<Arc<dyn SymbolProvider>>,
    /// `FirJvmBuiltinsSymbolProvider`.
    pub builtins: Option<Arc<dyn SymbolProvider>>,
    /// `JavaSymbolProvider` over the module's Java sources (hook for the Java model).
    pub java_sources: Option<Arc<dyn SymbolProvider>>,
    /// Root keys of binary classpath entries that are friend paths (`-Xfriend-paths` not
    /// produced by a source session, e.g. another compilation's class or header directory):
    /// their `internal` declarations are visible.
    pub friend_roots: Vec<u32>,
    /// The explicit Java modules of the dependencies on the module path (`-Xmodule-path`;
    /// `CliJavaModuleResolver.userModules`): access to their packages is checked against their
    /// `exports`. Empty for `ktrs check` (the Kotlin Gradle plugin passes the classpath only).
    pub java_module_path: Vec<ModulePathModule>,
}

/// A dependency session on the module path with its `module-info.java`.
#[derive(Clone, Debug)]
pub struct ModulePathModule {
    pub session: SessionId,
    pub name: String,
    /// Packages exported to every module (dotted names); qualified exports never apply, as the
    /// CLI does not know the module of the using file.
    pub exported_packages: Vec<String>,
}

/// Location of a source class-like declaration and its SUPERTYPES side table.
pub struct SourceClassInfo {
    pub file_idx: u32,
    pub decl: DeclId,
    /// Supertype refs resolved but not yet checked for loops (`SupertypeComputationStatus.Computed`).
    pub raw_supertypes: OnceLock<Arc<RawSupertypes>>,
}

/// One FIR source session (a Kotlin compilation).
pub struct ResolveSession {
    pub id: SessionId,
    pub name: String,
    pub sources: Arc<SourceProvider>,
    /// Source sessions on the classpath, in classpath order.
    pub dependencies: Vec<SessionId>,
    /// Sessions whose `internal` declarations are visible.
    pub friends: Vec<SessionId>,
    pub language: LanguageVersionSettings,
    pub providers: LibraryProviders,
    /// Compiler plugin extensions registered for this compilation (`FirExtensionService`).
    pub plugins: crate::plugins::SessionPlugins,
    supertypes_cache: CorrespondingSupertypesCache,
    class_memo: ShardedMemo<ClassId, Option<ClassSymbol>>,
    package_memo: ShardedMemo<FqName, bool>,
    /// `top_level_callables` by (package, name): the session's sources, Java sources, source
    /// dependencies, libraries and built-ins (cleared with `class_memo`).
    callable_memo: ShardedMemo<(FqName, Name), std::sync::Arc<[CallableSymbol]>>,
    pub(crate) classes: FxHashMap<ClassSymbol, SourceClassInfo>,
    /// Per file (session file index): containing class declaration of each non-local declaration.
    pub(crate) parents: Vec<Vec<Option<DeclId>>>,
    pub(crate) imports: Vec<OnceLock<Arc<FileImports>>>,
    pub(crate) file_scopes: Vec<OnceLock<Arc<FileScopes>>>,
    pub(crate) default_scopes: OnceLock<Arc<crate::scopes::DefaultImportingScopes>>,
    /// Per file: classes of the annotation calls of non-local declarations (TYPES phase).
    pub(crate) annotation_classes: Vec<OnceLock<FxHashMap<ktrs_sema::hir::ExprId, ClassId>>>,
    /// Per file: the resolved types (with the alias as abbreviation) of those annotation calls
    /// whose type ref names a type alias (TYPES phase; read by the semantic model).
    pub(crate) aliased_annotation_types: Vec<OnceLock<FxHashMap<ktrs_sema::hir::ExprId, ktrs_sema::types::TypeId>>>,
    /// By file: the declared bounds of the type parameters whose bounds are cyclic (their
    /// symbols have an error bound instead; `ConeCyclicTypeBound.bounds`).
    pub(crate) cyclic_type_parameter_bounds: Vec<OnceLock<FxHashMap<ktrs_sema::types::TypeParamId, Box<[ktrs_sema::types::TypeId]>>>>,
}

impl ResolveSession {
    pub fn new(
        id: SessionId,
        name: String,
        sources: Arc<SourceProvider>,
        dependencies: Vec<SessionId>,
        friends: Vec<SessionId>,
        language: LanguageVersionSettings,
        providers: LibraryProviders,
    ) -> ResolveSession {
        let mut classes = FxHashMap::default();
        let mut parents = Vec::with_capacity(sources.files.len());
        for (fi, (file, syms)) in sources.files.iter().zip(&sources.file_symbols).enumerate() {
            let mut p = vec![None; file.decls.len()];
            fn walk(file: &HirFile, d: DeclId, parent: Option<DeclId>, p: &mut Vec<Option<DeclId>>) {
                p[d.idx()] = parent;
                let decl = file.decl(d);
                let children: &[DeclId] = match &decl.kind {
                    DeclKind::Class(c) => &c.declarations,
                    _ => &[],
                };
                for &c in children {
                    walk(file, c, Some(d), p);
                }
            }
            for &d in &file.declarations {
                walk(file, d, None, &mut p);
            }
            parents.push(p);
            for (di, s) in syms.decl_symbols.iter().enumerate() {
                if let Some(DeclSymbol::Class(c)) = s {
                    classes.insert(*c, SourceClassInfo { file_idx: fi as u32, decl: DeclId::new(di as u32), raw_supertypes: OnceLock::new() });
                }
            }
        }
        let n = sources.files.len();
        ResolveSession {
            id,
            name,
            sources,
            dependencies,
            friends,
            language,
            providers,
            plugins: crate::plugins::SessionPlugins::default(),
            supertypes_cache: CorrespondingSupertypesCache::new(),
            class_memo: ShardedMemo::new(),
            package_memo: ShardedMemo::new(),
            callable_memo: ShardedMemo::new(),
            classes,
            parents,
            imports: (0..n).map(|_| OnceLock::new()).collect(),
            file_scopes: (0..n).map(|_| OnceLock::new()).collect(),
            default_scopes: OnceLock::new(),
            annotation_classes: (0..n).map(|_| OnceLock::new()).collect(),
            aliased_annotation_types: (0..n).map(|_| OnceLock::new()).collect(),
            cyclic_type_parameter_bounds: (0..n).map(|_| OnceLock::new()).collect(),
        }
    }

    pub fn file(&self, idx: u32) -> &Arc<HirFile> {
        &self.sources.files[idx as usize]
    }
}

/// All sessions of the analysis plus shared state (`FirProjectSessionProvider` + reporting).
pub struct Resolver {
    pub sessions: Vec<ResolveSession>,
    /// FileId -> (session, index in the session's files).
    file_locs: Vec<(SessionId, u32)>,
    pub sink: DiagnosticSink,
    /// Process-unique id of the current contents of the class memos (a fresh value per resolver
    /// and per [`Resolver::clear_class_memos`]); tags the per-thread front caches.
    memo_epoch: std::sync::atomic::AtomicU64,
}

/// Source of [`Resolver::memo_epoch`] values.
static MEMO_EPOCHS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_memo_epoch() -> u64 {
    MEMO_EPOCHS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Slots of the per-thread class lookup front (direct-mapped, 16 bytes each: small enough to
/// stay in the L1/L2 cache for the hot classes).
const CLASS_FRONT_SLOTS: usize = 4096;

/// A [`CLASS_FRONT`] slot: (session, class id, symbol or `u32::MAX` for none, whether the
/// symbol is a type alias); session `u32::MAX` marks an empty slot. The alias flag answers
/// the type-alias checks of every type operation (`fullyExpandedType`) without reading the
/// class data.
type FrontSlot = (u32, u32, u32, bool);

const EMPTY_SLOT: FrontSlot = (u32::MAX, 0, 0, false);

thread_local! {
    /// Per-thread front of the sessions' class memos: hot lookups (`kotlin.Any`, `String`, ...)
    /// would otherwise bounce the shared shard locks between all worker threads. Entries are
    /// copies of published shared-memo values, valid while the epoch matches.
    static CLASS_FRONT: std::cell::RefCell<(u64, Box<[FrontSlot]>)> =
        std::cell::RefCell::new((0, vec![EMPTY_SLOT; CLASS_FRONT_SLOTS].into_boxed_slice()));
}

fn front_slot(session: SessionId, id: ClassId) -> usize {
    let h = (u64::from(id.raw()) | (u64::from(session.0) << 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (h >> 52) as usize % CLASS_FRONT_SLOTS
}

impl Resolver {
    pub fn new(sessions: Vec<ResolveSession>) -> Resolver {
        let max = sessions.iter().flat_map(|s| s.sources.files.iter().map(|f| f.id.raw() + 1)).max().unwrap_or(0);
        let mut file_locs = vec![(SessionId(u32::MAX), u32::MAX); max as usize];
        for s in &sessions {
            for (i, f) in s.sources.files.iter().enumerate() {
                file_locs[f.id.idx()] = (s.id, i as u32);
            }
        }
        for (i, s) in sessions.iter().enumerate() {
            assert_eq!(s.id.0 as usize, i, "sessions must be indexed by id");
        }
        Resolver { sessions, file_locs, sink: DiagnosticSink::new(), memo_epoch: std::sync::atomic::AtomicU64::new(next_memo_epoch()) }
    }

    #[inline]
    pub fn session(&self, id: SessionId) -> &ResolveSession {
        &self.sessions[id.0 as usize]
    }

    /// Session and session-local index of a source file.
    pub fn file_loc(&self, file: FileId) -> (SessionId, u32) {
        let loc = self.file_locs[file.idx()];
        assert!(loc.0 .0 != u32::MAX, "unknown file {file:?}");
        loc
    }

    pub fn hir_file(&self, file: FileId) -> &Arc<HirFile> {
        let (s, i) = self.file_loc(file);
        self.session(s).file(i)
    }

    pub fn env(&self, session: SessionId) -> SessionEnv<'_> {
        SessionEnv { r: self, s: session }
    }

    // ---------------------------------------------------------------- composite provider

    /// `session.symbolProvider.getClassLikeSymbolByClassId(id)`.
    pub fn class_like(&self, session: SessionId, id: ClassId) -> Option<ClassSymbol> {
        self.class_like_with_alias_flag(session, id).0
    }

    /// The type alias `id` names in `session`, if it names one.
    #[inline]
    pub fn type_alias(&self, session: SessionId, id: ClassId) -> Option<ClassSymbol> {
        match self.class_like_with_alias_flag(session, id) {
            (Some(c), true) => Some(c),
            _ => None,
        }
    }

    /// [`Self::class_like`] and whether the symbol is a type alias.
    fn class_like_with_alias_flag(&self, session: SessionId, id: ClassId) -> (Option<ClassSymbol>, bool) {
        let epoch = self.memo_epoch.load(std::sync::atomic::Ordering::Acquire);
        let slot = front_slot(session, id);
        let front = CLASS_FRONT.with_borrow_mut(|(e, slots)| {
            if *e != epoch {
                *e = epoch;
                slots.fill(EMPTY_SLOT);
            }
            let (s, c, v, alias) = slots[slot];
            (s == session.0 && c == id.raw()).then(|| ((v != u32::MAX).then(|| ClassSymbol::new(v)), alias))
        });
        if let Some(found) = front {
            return found;
        }
        let s = self.session(session);
        let c = s.class_memo.get_or_compute(id, || self.class_like_uncached(s, id));
        let alias = c.is_some_and(|c| c.data().like == ClassLikeKind::TypeAlias);
        CLASS_FRONT.with_borrow_mut(|(e, slots)| {
            if *e == epoch {
                slots[slot] = (session.0, id.raw(), c.map_or(u32::MAX, |c| c.raw()), alias);
            }
        });
        (c, alias)
    }

    fn class_like_uncached(&self, s: &ResolveSession, id: ClassId) -> Option<ClassSymbol> {
        if id.is_local() {
            // Local classes are registered by body resolution (fixed-symbol lookup tags).
            return crate::body::locals::local_class(id);
        }
        if let Some(c) = s.sources.class_like(id) {
            return Some(c);
        }
        if let Some(c) = self.generated_nested_class(s.id, id) {
            return Some(c);
        }
        if let Some(c) = s.providers.java_sources.as_ref().and_then(|p| p.class_like(id)) {
            return Some(c);
        }
        for d in &s.dependencies {
            if let Some(c) = self.session(*d).sources.class_like(id) {
                return Some(c);
            }
        }
        if let Some(c) = s.providers.library.as_ref().and_then(|p| p.class_like(id)) {
            return Some(c);
        }
        // Java sources of dependency modules: kotlinc sees them as classes on the classpath,
        // after the JDK and the binaries (a dependency's `java.util.Date` does not shadow the
        // JDK's).
        for d in &s.dependencies {
            if let Some(c) = self.session(*d).providers.java_sources.as_ref().and_then(|p| p.class_like(id)) {
                return Some(c);
            }
        }
        if let Some(c) = s.providers.builtins.as_ref().and_then(|p| p.class_like(id)) {
            return Some(c);
        }
        synthetic_function_interface(id)
    }

    /// `FirExtensionDeclarationsSymbolProvider.generateClassLikeDeclaration` for nested class ids
    /// (right after the sources): the class a compiler plugin generated into the outer class.
    fn generated_nested_class(&self, session: SessionId, id: ClassId) -> Option<ClassSymbol> {
        let outer = self.class_like(session, id.outer()?)?;
        outer.data().generated.get()?.class(id.short_name())
    }

    /// Forgets the memoized class lookups of every session: classes generated by compiler
    /// plugins become visible after the plugin generation phase.
    pub(crate) fn clear_class_memos(&self) {
        self.memo_epoch.store(next_memo_epoch(), std::sync::atomic::Ordering::Release);
        for s in &self.sessions {
            s.class_memo.clear();
            s.callable_memo.clear();
        }
    }

    /// `getTopLevelCallableSymbolsTo`.
    pub fn top_level_callables(&self, session: SessionId, package: FqName, name: Name, out: &mut Callables) {
        let s = self.session(session);
        let found = s.callable_memo.get_or_compute((package, name), || {
            let mut all = Callables::new();
            self.top_level_callables_uncached(session, package, name, &mut all);
            all.into_iter().collect()
        });
        out.extend(found.iter().copied());
    }

    fn top_level_callables_uncached(&self, session: SessionId, package: FqName, name: Name, out: &mut Callables) {
        let s = self.session(session);
        s.sources.top_level_callables(package, name, out);
        if let Some(p) = &s.providers.java_sources {
            p.top_level_callables(package, name, out);
        }
        for d in &s.dependencies {
            self.session(*d).sources.top_level_callables(package, name, out);
        }
        if let Some(p) = &s.providers.library {
            p.top_level_callables(package, name, out);
        }
        if let Some(p) = &s.providers.builtins {
            p.top_level_callables(package, name, out);
        }
    }

    /// `hasPackage`.
    pub fn has_package(&self, session: SessionId, package: FqName) -> bool {
        let s = self.session(session);
        s.package_memo.get_or_compute(package, || {
            s.sources.has_package(package)
                || s.providers.java_sources.as_ref().is_some_and(|p| p.has_package(package))
                || s.dependencies.iter().any(|d| {
                    let dep = self.session(*d);
                    dep.sources.has_package(package) || dep.providers.java_sources.as_ref().is_some_and(|p| p.has_package(package))
                })
                || s.providers.library.as_ref().is_some_and(|p| p.has_package(package))
                || s.providers.builtins.as_ref().is_some_and(|p| p.has_package(package))
                || synthetic_function_package(package)
        })
    }

    // ---------------------------------------------------------------- source declarations

    /// Source location of a class-like symbol declared in Kotlin sources.
    pub fn source_class(&self, sym: ClassSymbol) -> Option<(&ResolveSession, &SourceClassInfo)> {
        match sym.data().origin {
            Origin::Source { session, .. } => {
                let s = self.session(session);
                s.classes.get(&sym).map(|i| (s, i))
            }
            _ => None,
        }
    }

    /// HIR declaration of a source class-like symbol.
    pub fn source_class_decl(&self, sym: ClassSymbol) -> Option<(&Arc<HirFile>, DeclId)> {
        let (s, i) = self.source_class(sym)?;
        Some((s.file(i.file_idx), i.decl))
    }

    /// Declared modifiers of a source class-like declaration.
    fn source_modifiers(&self, sym: ClassSymbol) -> Option<Modifiers> {
        let (f, d) = self.source_class_decl(sym)?;
        Some(f.decl(d).modifiers)
    }

    /// `FirRegularClass.isInner` (declared modifier before the STATUS phase).
    pub fn is_inner(&self, sym: ClassSymbol) -> bool {
        if let Some(st) = sym.data().status.get() {
            return st.has(sf::INNER);
        }
        self.source_modifiers(sym).is_some_and(|m| m.has(Modifiers::INNER))
    }

    pub fn is_companion(&self, sym: ClassSymbol) -> bool {
        if let Some(st) = sym.data().status.get() {
            return st.has(sf::COMPANION);
        }
        self.source_modifiers(sym).is_some_and(|m| m.has(Modifiers::COMPANION))
    }

    pub fn class_kind(&self, sym: ClassSymbol) -> Option<ClassKind> {
        match sym.data().like {
            ClassLikeKind::Class(k) => Some(k),
            _ => None,
        }
    }

    /// Modality (resolved status, or the provisional status of a source class).
    pub fn modality(&self, sym: ClassSymbol) -> Modality {
        self.class_status(sym).modality
    }

    /// Resolved status, or for source classes before the STATUS phase the status computed from
    /// declared modifiers with FIR's defaults (`FirStatusResolver` for classes).
    pub fn class_status(&self, sym: ClassSymbol) -> Status {
        if let Some(st) = sym.data().status.get() {
            return *st;
        }
        match self.source_class_decl(sym) {
            Some((f, d)) => provisional_class_status(f, d),
            None => panic!("class {:?} of origin {:?} has no status", sym.class_id(), sym.data().origin),
        }
    }

    /// Number of own type parameters (excluding `FirOuterClassTypeParameterRef`s of inner classes).
    pub fn own_type_parameter_count(&self, sym: ClassSymbol) -> usize {
        sym.data().type_parameters.iter().filter(|p| is_own_type_parameter(**p, sym)).count()
    }

    /// `FirClassLikeSymbol.getContainingDeclaration`: the outer class of a nested class-like.
    pub fn containing_class(&self, session: SessionId, sym: ClassSymbol) -> Option<ClassSymbol> {
        let outer = sym.class_id().outer()?;
        if let Some((s, info)) = self.source_class(sym) {
            let parent = s.parents[info.file_idx as usize][info.decl.idx()]?;
            return match s.sources.file_symbols[info.file_idx as usize].get(parent) {
                Some(DeclSymbol::Class(c)) => Some(c),
                other => panic!("parent of {:?} is {other:?}", sym.class_id()),
            };
        }
        self.class_like(session, outer)
    }

    /// `isDeprecationLevelHidden` for classifiers whose annotations are known (binaries).
    pub fn is_deprecation_level_hidden(&self, sym: ClassSymbol) -> bool {
        let early;
        let annotations = match sym.data().annotations.get() {
            Some(a) => a,
            None => {
                early = crate::phases::annotations::early_deprecations(self, sym);
                &early
            }
        };
        let ids = standard_class_ids();
        annotations.iter().any(|a| {
            a.class_id == ids.annotations.deprecated
                && a.arguments.iter().any(|(n, v)| {
                    n.as_str() == "level"
                        && matches!(v, ktrs_sema::symbols::ConstValue::Enum(c, e) if *c == ids.deprecation_level && e.as_str() == "HIDDEN")
                })
        })
    }

    /// Supertypes of a class available without forcing anything (`superConeTypes` after
    /// SUPERTYPES, or `None`).
    pub fn published_supertypes(&self, sym: ClassSymbol) -> Option<&'static [TypeId]> {
        sym.data().supertypes.get().map(|s| &s[..])
    }

    /// Supertypes of a class, forcing the SUPERTYPES phase for source classes.
    pub fn supertypes(&self, sym: ClassSymbol) -> &'static [TypeId] {
        if let Some(s) = self.published_supertypes(sym) {
            return s;
        }
        if self.source_class(sym).is_some() {
            crate::phases::supertypes::ensure_supertypes(self, sym);
            if let Some(s) = self.published_supertypes(sym) {
                return s;
            }
            // Re-entered while this thread publishes `sym` (a loop through type aliases):
            // the supertypes resolved so far.
            return crate::phases::supertypes::unpublished_supertypes(self, sym);
        }
        // Re-entered while resolving the supertypes of a local class (a supertype loop): none yet.
        if crate::body::locals::is_resolving_local_supertypes(sym) {
            return &[];
        }
        panic!("class {:?} of origin {:?} has no supertypes", sym.class_id(), sym.data().origin)
    }

    /// Expanded type of a type alias (`expandedConeType`), forcing SUPERTYPES for sources.
    /// `None` when the expansion is not a class-like type.
    pub fn alias_expansion(&self, sym: ClassSymbol) -> Option<TypeId> {
        if let Some(t) = sym.data().alias_expansion.get() {
            return Some(*t);
        }
        if self.source_class(sym).is_some() {
            crate::phases::supertypes::ensure_supertypes(self, sym);
            return sym.data().alias_expansion.get().copied();
        }
        panic!("type alias {:?} of origin {:?} has no expansion", sym.class_id(), sym.data().origin)
    }

    /// `ConeClassLikeType.fullyExpandedType(session, expandedConeType)`: the recursive
    /// expansion with the abbreviation attribute, or `t` itself when its classifier is not a
    /// type alias. `expansion` provides `expandedConeType` of an alias.
    pub fn fully_expanded_type(&self, session: SessionId, t: TypeId, expansion: &dyn Fn(ClassSymbol) -> Option<TypeId>) -> TypeId {
        let env = SessionEnv { r: self, s: session };
        let ctx = TypeContext::new(&env);
        let mut seen: SmallVec<[ClassSymbol; 4]> = SmallVec::new();
        self.fully_expanded_rec(ctx, session, t, expansion, &mut seen)
    }

    fn fully_expanded_rec(
        &self,
        ctx: TypeContext<'_>,
        session: SessionId,
        t: TypeId,
        expansion: &dyn Fn(ClassSymbol) -> Option<TypeId>,
        seen: &mut SmallVec<[ClassSymbol; 4]>,
    ) -> TypeId {
        match t.kind() {
            TypeKind::Flexible { .. } => ctx.map_types_or_self(t, true, |b| Some(self.fully_expanded_rec(ctx, session, b, expansion, seen))),
            TypeKind::Class { class, .. } => {
                let Some(sym) = self.type_alias(session, *class) else { return t };
                if seen.contains(&sym) {
                    return t;
                }
                let Some(direct) = self.direct_expansion_type(ctx, sym, t, expansion) else { return t };
                seen.push(sym);
                let expanded = self.fully_expanded_rec(ctx, session, direct, expansion, seen);
                seen.pop();
                let mut attrs = expanded.attrs().clone();
                attrs.abbreviation = Some(t);
                expanded.with_attrs(attrs)
            }
            _ => t,
        }
    }

    /// `directExpansionType`.
    fn direct_expansion_type(&self, ctx: TypeContext<'_>, alias: ClassSymbol, t: TypeId, expansion: &dyn Fn(ClassSymbol) -> Option<TypeId>) -> Option<TypeId> {
        let expanded = expansion(alias)?;
        if !matches!(expanded.kind(), TypeKind::Class { .. } | TypeKind::Error { .. }) {
            return None;
        }
        // applyNullabilityFrom
        let mut result = if t.is_marked_nullable() { ctx.with_nullability(expanded, true) } else { expanded };
        // applyAttributesFrom
        let combined = ktrs_sema::typesystem::attrs::add(result.attrs(), t.attrs());
        result = ktrs_sema::typesystem::type_utils::with_attributes(result, combined);
        if result.type_arguments().is_empty() {
            return Some(result);
        }
        // mapTypeAliasArguments
        let params = &alias.data().type_parameters;
        let args = t.type_arguments();
        if !params.is_empty() && args.is_empty() {
            let TypeKind::Class { class, nullable, .. } = result.kind() else { return Some(result) };
            return Some(TypeId::class(*class, Args::new(), *nullable));
        }
        let map: SmallVec<[(TypeParamId, Projection); 4]> = params.iter().copied().zip(args.iter().copied()).collect();
        Some(substitute_alias_arguments(ctx, &map, result).unwrap_or(result))
    }

    /// Language version settings of a session.
    pub fn language(&self, session: SessionId) -> &LanguageVersionSettings {
        &self.session(session).language
    }
}

/// `createParametersSubstitutor(...).substituteOrSelf(type)` restricted to the types that can
/// appear in a type alias expansion.
pub fn substitute_alias_arguments(ctx: TypeContext<'_>, map: &[(TypeParamId, Projection)], t: TypeId) -> Option<TypeId> {
    match t.kind() {
        TypeKind::Class { .. } | TypeKind::Error { .. } => {
            let args = t.type_arguments();
            let mut new_args: Option<SmallVec<[Projection; 4]>> = None;
            for (i, a) in args.iter().enumerate() {
                if let Some(n) = substitute_alias_argument(ctx, map, *a) {
                    new_args.get_or_insert_with(|| args.iter().copied().collect())[i] = n;
                }
            }
            Some(ktrs_sema::typesystem::type_utils::with_arguments(t, &new_args?))
        }
        TypeKind::Flexible { .. } => ctx.map_types_or_null(t, false, |b| substitute_alias_arguments(ctx, map, b)),
        TypeKind::DefinitelyNotNull { original } => {
            let o = substitute_alias_arguments(ctx, map, *original)?;
            Some(ctx.create_definitely_not_null(o, true).unwrap_or(o))
        }
        _ => None,
    }
}

pub fn substitute_alias_argument(ctx: TypeContext<'_>, map: &[(TypeParamId, Projection)], projection: Projection) -> Option<Projection> {
    let ty = projection.type_or_none()?;
    let simple = ktrs_sema::typesystem::type_utils::unwrap_to_simple_type_using_lower_bound(ty);
    let mapped = match simple.kind() {
        TypeKind::TypeParameter { param, .. } => map.iter().find(|(p, _)| p == param).map(|(_, a)| *a),
        _ => None,
    };
    let Some(mapped_projection) = mapped else {
        let n = substitute_alias_arguments(ctx, map, ty)?;
        return Some(ktrs_sema::typesystem::type_utils::replace_projection_type(projection, n));
    };
    let Some(mapped_ty) = mapped_projection.type_or_none() else { return Some(Projection::Star) };
    let mapped_type = ktrs_sema::typesystem::substitution::update_nullability_if_needed(ctx, mapped_ty, ty);
    let mapped_type = ktrs_sema::typesystem::type_utils::with_attributes(mapped_type, ktrs_sema::typesystem::attrs::add(ty.attrs(), mapped_type.attrs()));
    let convert = |kind: Option<Variance>| match kind {
        None => Projection::Star,
        Some(Variance::In) => Projection::In(mapped_type),
        Some(Variance::Out) => Projection::Out(mapped_type),
        Some(Variance::Invariant) => Projection::Invariant(mapped_type),
    };
    let (mk, pk) = (mapped_projection.kind(), projection.kind());
    if mk == pk {
        return Some(convert(mk));
    }
    if mk.is_none() || pk.is_none() {
        return Some(Projection::Star);
    }
    if mk == Some(Variance::Invariant) {
        return Some(convert(pk));
    }
    if pk == Some(Variance::Invariant) {
        return Some(convert(mk));
    }
    Some(Projection::Conflicting(mapped_type))
}

/// Whether `p` is declared by `owner` itself (not a `FirOuterClassTypeParameterRef`).
pub fn is_own_type_parameter(p: TypeParamId, owner: ClassSymbol) -> bool {
    match p.data().owner.get() {
        Some(TypeParamOwner::Class(c)) | Some(TypeParamOwner::TypeAlias(c)) => *c == owner,
        _ => false,
    }
}

/// Status of a source class from its declared modifiers (`FirStatusResolver.resolveStatus` for
/// a class without inherited information).
pub fn provisional_class_status(file: &HirFile, decl: DeclId) -> Status {
    let d = file.decl(decl);
    let m = d.modifiers;
    let kind = match &d.kind {
        DeclKind::Class(c) | DeclKind::AnonymousObject(c) => Some(c.class_kind),
        _ => None,
    };
    let visibility = if m.has(Modifiers::PRIVATE) {
        Visibility::Private
    } else if m.has(Modifiers::PROTECTED) {
        Visibility::Protected
    } else if m.has(Modifiers::INTERNAL) {
        Visibility::Internal
    } else if m.has(Modifiers::LOCAL) {
        Visibility::Local
    } else {
        Visibility::Public
    };
    let modality = if m.has(Modifiers::SEALED) {
        Modality::Sealed
    } else if m.has(Modifiers::ABSTRACT) {
        Modality::Abstract
    } else if m.has(Modifiers::OPEN) {
        Modality::Open
    } else if m.has(Modifiers::FINAL) {
        Modality::Final
    } else if kind == Some(ClassKind::Interface) {
        Modality::Abstract
    } else {
        Modality::Final
    };
    let mut flags = 0;
    for (bit, flag) in [
        (Modifiers::EXPECT, sf::EXPECT),
        (Modifiers::ACTUAL, sf::ACTUAL),
        (Modifiers::INNER, sf::INNER),
        (Modifiers::COMPANION, sf::COMPANION),
        (Modifiers::DATA, sf::DATA),
        (Modifiers::EXTERNAL, sf::EXTERNAL),
        (Modifiers::FUN, sf::FUN_INTERFACE),
        (Modifiers::VALUE, sf::VALUE_CLASS),
        (Modifiers::INLINE, sf::VALUE_CLASS),
    ] {
        if m.has(bit) {
            flags |= flag;
        }
    }
    Status { visibility, modality, flags }
}

/// The status of a source callable before the STATUS phase (header-phase diagnostics render
/// symbols): declared modifiers with FIR's defaults for visibility and modality.
pub fn provisional_callable_status(file: &HirFile, decl: DeclId) -> Status {
    let d = file.decl(decl);
    let m = d.modifiers;
    let visibility = crate::member_scopes::visibility_of_modifiers(m).unwrap_or(Visibility::Public);
    let modality = crate::member_scopes::modality_of_modifiers(m).unwrap_or(Modality::Final);
    let mut flags = 0;
    for (bit, flag) in [
        (Modifiers::EXPECT, sf::EXPECT),
        (Modifiers::ACTUAL, sf::ACTUAL),
        (Modifiers::OVERRIDE, sf::OVERRIDE),
        (Modifiers::OPERATOR, sf::OPERATOR),
        (Modifiers::INFIX, sf::INFIX),
        (Modifiers::INLINE, sf::INLINE),
        (Modifiers::TAILREC, sf::TAILREC),
        (Modifiers::EXTERNAL, sf::EXTERNAL),
        (Modifiers::CONST, sf::CONST),
        (Modifiers::LATEINIT, sf::LATEINIT),
        (Modifiers::SUSPEND, sf::SUSPEND),
    ] {
        if m.has(bit) {
            flags |= flag;
        }
    }
    if matches!(&d.kind, DeclKind::Property(p) if p.is_var) {
        flags |= sf::IS_VAR;
    }
    Status { visibility, modality, flags }
}

/// Builds the resolve sessions of an analysis (`FirJvmSessionFactory.createSourceSession` for
/// each compilation); `providers` creates the binary dependency providers of a session.
pub fn resolver_from_analysis(
    analysis: &crate::driver::Analysis,
    providers: impl Fn(&crate::driver::SessionState) -> Result<LibraryProviders, String>,
) -> Result<Resolver, String> {
    let mut sessions = Vec::with_capacity(analysis.sessions.len());
    for st in &analysis.sessions {
        let language = LanguageVersionSettings::from_project(&st.session.settings).map_err(|e| format!("{}: {e}", st.session.name))?;
        let mut session = ResolveSession::new(
            st.id,
            st.session.name.clone(),
            st.sources.clone(),
            st.session.source_dependencies.iter().map(|d| SessionId(d.0)).collect(),
            st.session.friends.iter().map(|d| SessionId(d.0)).collect(),
            language,
            providers(st)?,
        );
        let config = crate::plugins::PluginConfig::from_project(&st.session.plugins, &st.session.compilation.plugin_options)
            .map_err(|e| format!("{}: {e}", st.session.name))?;
        session.plugins = crate::plugins::SessionPlugins::new(&config);
        sessions.push(session);
    }
    Ok(Resolver::new(sessions))
}

/// [`resolver_from_analysis`] with library providers over each session's binary classpath
/// (roots shared through one `RootCache`). Sessions with the same classpath and language version
/// (the only inputs of the library providers) share them, so their library symbols are
/// deserialized once.
pub fn resolver_with_binary_classpaths(analysis: &crate::driver::Analysis) -> Result<Resolver, String> {
    let cache = ktrs_jvm::RootCache::new(ktrs_jvm::ClasspathOptions::default());
    // The JDK classes follow the module's classpath (kotlinc's `-jdk-home`).
    let jdk = crate::harness::jdk_image();
    type Key = (Vec<std::path::PathBuf>, LanguageVersion, Option<Vec<String>>);
    let shared: Mutex<FxHashMap<Key, LibraryProviders>> = Mutex::default();
    resolver_from_analysis(analysis, |st| {
        let language = LanguageVersionSettings::from_project(&st.session.settings).unwrap_or_default();
        let binary_classpath: Vec<std::path::PathBuf> = st.session.binary_classpath.iter().cloned().chain(jdk.clone()).collect();
        // A `module-info.java` among the Java sources makes the compilation a named Java module.
        let named_module_requires = match st.session.java_sources.iter().find(|p| p.file_name().is_some_and(|n| n == "module-info.java")) {
            Some(path) => {
                let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {}: {e}", st.session.name, path.display()))?;
                crate::harness::module_info_requires(&text)
            }
            None => None,
        };
        let mut providers = shared
            .lock()
            .entry((binary_classpath.clone(), language.language_version, named_module_requires.clone()))
            .or_insert_with(|| crate::harness::library_providers(&cache, &binary_classpath, &language, named_module_requires.as_deref()))
            .clone();
        providers.friend_roots = st
            .session
            .compilation
            .friend_paths
            .iter()
            .filter(|p| st.session.binary_classpath.contains(p))
            .map(|p| cache.get(p.clone()).key().0)
            .collect();
        if !st.session.java_sources.is_empty() {
            // `JavaSymbolProvider` over the module's Java sources; they see the module's and its
            // dependencies' Kotlin sources.
            let mut kotlin: Vec<Arc<dyn SymbolProvider>> = vec![st.sources.clone()];
            for d in &st.session.source_dependencies {
                kotlin.push(analysis.sessions[d.0 as usize].sources.clone());
            }
            let library: Vec<Arc<dyn SymbolProvider>> = providers.library.iter().chain(providers.builtins.iter()).cloned().collect();
            let classpath = crate::harness::compilation_classpath(&cache, &binary_classpath, named_module_requires.as_deref());
            let settings = crate::java::session::JavaLanguageSettings::new(language.language_version);
            let java = crate::java::provider::java_source_provider(
                st.id,
                &classpath,
                st.session.java_sources.iter().map(|path| ktrs_java::JavaSourceFile { path: path.clone(), text: None }).collect(),
                kotlin,
                library,
                settings,
            );
            providers.java_sources = Some(java);
        }
        Ok(providers)
    })
}

// ----------------------------------------------------------------------------- TypeEnv

/// `session.typeContext`'s view of the symbol layer for one session.
#[derive(Clone, Copy)]
pub struct SessionEnv<'a> {
    pub r: &'a Resolver,
    pub s: SessionId,
}

impl TypeEnv for SessionEnv<'_> {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        let sym = self.r.class_like(self.s, class)?;
        Some(ClassInfo { like: sym.data().like, status: self.r.class_status(sym) })
    }

    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        match self.r.class_like(self.s, class) {
            Some(sym) => &sym.data().type_parameters,
            None => &[],
        }
    }

    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        let sym = self.r.class_like(self.s, class)?;
        if sym.data().like == ClassLikeKind::TypeAlias {
            if let Some(s) = sym.data().supertypes.get() {
                return Some(s);
            }
            let e = self.r.alias_expansion(sym)?;
            return Some(Box::leak(Box::new([e])));
        }
        Some(self.r.supertypes(sym))
    }

    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        let TypeKind::Class { class, .. } = ty.kind() else { return None };
        self.r.type_alias(self.s, *class)?;
        Some(self.r.fully_expanded_type(self.s, ty, &|a| self.r.alias_expansion(a)))
    }

    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        match param.data().bounds.get() {
            Some(b) => b,
            None => panic!("bounds of type parameter {} ({:?}) requested before the TYPES phase", param.name(), param.data().owner.get()),
        }
    }

    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.r.session(self.s).language.supports(feature)
    }

    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.r.session(self.s).supertypes_cache
    }
}

// ----------------------------------------------------------------------------- memo

const SHARDS: usize = 64;

/// Concurrent memo of a cheap, deterministic lookup (racing computations yield equal values).
struct ShardedMemo<K, V> {
    shards: Box<[RwLock<FxHashMap<K, V>>]>,
}

impl<K: std::hash::Hash + Eq + Copy, V: Clone> ShardedMemo<K, V> {
    fn new() -> Self {
        ShardedMemo { shards: (0..SHARDS).map(|_| RwLock::new(FxHashMap::default())).collect() }
    }

    fn clear(&self) {
        for s in self.shards.iter() {
            s.write().clear();
        }
    }

    fn get_or_compute(&self, k: K, f: impl FnOnce() -> V) -> V {
        use std::hash::BuildHasher;
        let shard = &self.shards[(FxBuildHasher.hash_one(k) >> 32) as usize % SHARDS];
        if let Some(v) = shard.read().get(&k) {
            return v.clone();
        }
        let v = f();
        shard.write().entry(k).or_insert(v).clone()
    }
}

// ----------------------------------------------------------------------------- FunctionN

static SYNTHETIC_FUNCTIONS: LazyLock<Mutex<FxHashMap<ClassId, ClassSymbol>>> = LazyLock::new(|| Mutex::new(FxHashMap::default()));

fn synthetic_function_package(package: FqName) -> bool {
    let ids = standard_class_ids();
    package == ids.base_kotlin_package || package == ids.base_coroutines_package || package == ids.base_reflect_package
}

/// `FirBuiltinSyntheticFunctionInterfaceProvider.getClassLikeSymbolByClassId`: `kotlin.FunctionN`,
/// `kotlin.coroutines.SuspendFunctionN`, `kotlin.reflect.KFunctionN`, `KSuspendFunctionN`.
/// Symbols are process-wide (one provider per compiled set of modules upstream).
pub fn synthetic_function_interface(class_id: ClassId) -> Option<ClassSymbol> {
    let kind = FunctionTypeKind::of_class_id(class_id)?;
    let arity: usize = class_id.short_name().as_str()[kind.class_name_prefix().len()..].parse().ok()?;
    // `getArityIfAllowedOrNull(kind) ?: 0`: a too large arity still has a class, with the type
    // parameters of arity 0 (FUNCTION_TYPE_OF_TOO_LARGE_ARITY is reported on its uses).
    let arity = if arity > kind.max_arity() { 0 } else { arity };
    let mut map = SYNTHETIC_FUNCTIONS.lock();
    if let Some(s) = map.get(&class_id) {
        return Some(*s);
    }
    let sym = create_synthetic_function_interface(class_id, kind, arity);
    map.insert(class_id, sym);
    Some(sym)
}

fn create_synthetic_function_interface(class_id: ClassId, kind: FunctionTypeKind, arity: usize) -> ClassSymbol {
    let nullable_any = standard_types().nullable_any;
    let tp = |name: String, variance: Variance| {
        let p = TypeParamId::alloc(TypeParamData {
            name: Name::identifier(&name),
            variance,
            is_reified: false,
            owner: OnceLock::new(),
            bounds: OnceLock::new(),
            annotations: OnceLock::new(),
        });
        p.data().bounds.set(Box::new([nullable_any])).expect("fresh type parameter");
        p
    };
    let mut params: Vec<TypeParamId> = (1..=arity).map(|i| tp(format!("P{i}"), Variance::In)).collect();
    params.push(tp("R".into(), Variance::Out));
    let type_args: Vec<TypeId> = params.iter().map(|p| TypeId::type_parameter(*p, false)).collect();
    let r = *type_args.last().expect("R");
    let ids = standard_class_ids();
    let mut supertypes = Vec::new();
    if kind.is_reflect_type() {
        supertypes.push(TypeId::class(ids.kfunction, smallvec::smallvec![Projection::Invariant(r)], false));
        let args: Args = type_args.iter().map(|t| Projection::Invariant(*t)).collect();
        supertypes.push(TypeId::class(kind.non_reflect_kind().numbered_class_id(arity), args, false));
    } else {
        supertypes.push(TypeId::class(ids.function, smallvec::smallvec![Projection::Invariant(r)], false));
    }
    let mut data = ClassData::new(class_id, Origin::BuiltIns, ClassLikeKind::Class(ClassKind::Interface));
    data.type_parameters = params.clone().into_boxed_slice();
    data.status.set(Status { visibility: Visibility::Public, modality: Modality::Abstract, flags: 0 }).expect("fresh class");
    data.supertypes.set(supertypes.into_boxed_slice()).expect("fresh class");
    data.annotations.set(Box::new([])).expect("fresh class");
    let mut members = ClassMembers::default();
    if !kind.is_reflect_type() {
        let f = CallableData::new(CallableKind::Function, CallableId::member(class_id, known::INVOKE), Origin::BuiltIns);
        let mut flags = sf::OPERATOR | sf::RETURN_VALUE_MUST_USE;
        if matches!(kind, FunctionTypeKind::SuspendFunction | FunctionTypeKind::KSuspendFunction) {
            flags |= sf::SUSPEND;
        }
        f.status.set(Status { visibility: Visibility::Public, modality: Modality::Abstract, flags }).expect("fresh callable");
        let value_parameters = type_args[..arity]
            .iter()
            .enumerate()
            .map(|(i, t)| ValueParam {
                name: Name::identifier(&format!("p{}", i + 1)),
                ty: *t,
                vararg_element: None,
                has_default: false,
                is_crossinline: false,
                is_noinline: false,
                symbol: None,
            })
            .collect();
        f.signature.set(Signature { receiver: None, context_parameters: SmallVec::new(), value_parameters }).expect("fresh callable");
        f.return_type.set(r).expect("fresh callable");
        f.annotations.set(Box::new([])).expect("fresh callable");
        members.callables.insert(known::INVOKE, smallvec::smallvec![CallableSymbol::alloc(f)]);
    }
    data.members.set(members).ok().expect("fresh class");
    let sym = ClassSymbol::alloc(data);
    for p in &params {
        p.data().owner.set(TypeParamOwner::Class(sym)).expect("fresh type parameter");
    }
    sym
}
