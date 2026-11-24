//! In-memory projects for tests and conformance runs: modules of source texts plus a binary
//! classpath, resolved with the same sessions as a real project.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use rustc_hash::FxHashMap;

use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_sema::hir::FileId;
use ktrs_sema::symbols::SessionId;
use ktrs_syntax::SyntaxTree;

use crate::diagnostics::Diagnostic;
use crate::library::LibraryOptions;
use crate::session::{LanguageVersionSettings, LibraryProviders, ResolveSession, Resolver};
use crate::providers::SymbolProvider;
use crate::source_provider::SourceProvider;

pub struct MemoryModule {
    pub name: String,
    /// (file name, text); `.java` files are Java sources of the module (they get no `FileId`).
    pub files: Vec<(String, String)>,
    /// Indices of modules this one depends on (in classpath order).
    pub dependencies: Vec<usize>,
    pub friends: Vec<usize>,
    pub language: LanguageVersionSettings,
}

pub struct MemoryProject {
    /// Syntax trees by `FileId`.
    pub trees: Vec<SyntaxTree>,
    pub file_names: Vec<String>,
    pub resolver: Resolver,
}

/// The `requires` of a `module-info.java` (`None` when it declares no module).
pub fn module_info_requires(text: &str) -> Option<Vec<String>> {
    module_info(text).map(|m| m.requires.into_iter().map(|r| r.module).collect())
}

/// The module declaration of a `module-info.java`.
pub fn module_info(text: &str) -> Option<ktrs_java::syntax::ast::ModuleDecl> {
    ktrs_java::syntax::parse_compilation_unit(text).module
}

/// How a test module is compiled as a Java module (`JvmEnvironmentConfigurator`): a module with
/// a `module-info.java`, or with `force_module_path` (`FORCE_COMPILE_AS_JAVA_MODULE`), gets its
/// dependencies on the module path; unless forced, also on the classpath.
#[derive(Clone, Debug, Default)]
pub struct JavaModuleOptions {
    pub force_module_path: bool,
    /// `-Xadd-modules` (`ADDITIONAL_JAVA_MODULES`), `ALL-MODULE-PATH` included.
    pub additional_modules: Vec<String>,
}

/// `JavaModuleGraph.getAllDependencies(roots)` over the explicit modules `modules`.
fn module_graph(roots: &[String], modules: &FxHashMap<String, ktrs_java::syntax::ast::ModuleDecl>) -> Vec<String> {
    let mut visited: Vec<String> = roots.to_vec();
    if !visited.iter().any(|m| m == "java.base") {
        visited.push("java.base".to_string());
    }
    let mut stack: Vec<String> = Vec::new();
    for root in roots {
        let Some(m) = modules.get(root) else { continue };
        for r in &m.requires {
            if !visited.contains(&r.module) {
                visited.push(r.module.clone());
                stack.push(r.module.clone());
            }
        }
    }
    while let Some(name) = stack.pop() {
        let Some(m) = modules.get(&name) else { continue };
        for r in m.requires.iter().filter(|r| r.is_transitive) {
            if !visited.contains(&r.module) {
                visited.push(r.module.clone());
                stack.push(r.module.clone());
            }
        }
    }
    visited
}

/// `classpath` as the compilation sees it: from a named Java module requiring
/// `named_module_requires`, only the JDK modules of its module graph.
pub fn compilation_classpath(cache: &RootCache, classpath: &[PathBuf], named_module_requires: Option<&[String]>) -> ktrs_jvm::Classpath {
    let cp = cache.classpath(classpath.iter().cloned());
    match named_module_requires {
        Some(requires) => cp.for_named_module(requires.to_vec()),
        None => cp,
    }
}

/// Library providers over `classpath` (jars or class directories), sharing `cache`.
pub fn library_providers(cache: &RootCache, classpath: &[PathBuf], language: &LanguageVersionSettings, named_module_requires: Option<&[String]>) -> LibraryProviders {
    let options = LibraryOptions { language_version: (language.language_version.major, language.language_version.minor) };
    let cp = Arc::new(compilation_classpath(cache, classpath, named_module_requires));
    // `FirJvmSessionFactory.createLibrarySession`: Kotlin and Java class files.
    let java = crate::java::session::JavaLanguageSettings::new(language.language_version);
    let lib = crate::java::provider::LibrarySession::new(cp, None, options, java, Vec::new());
    // The built-ins, then the optional annotation classes (`createPlatformSpecificSharedProviders`;
    // the synthetic function interfaces between them share no class id with either).
    let shared = crate::providers::ChainProvider(vec![lib.builtins, lib.optional_annotations]);
    LibraryProviders { library: Some(lib.library), builtins: Some(Arc::new(shared)), java_sources: None, friend_roots: Vec::new(), java_module_path: Vec::new() }
}

/// The classpath of a JVM compilation for tests: kotlin-stdlib and the JDK image (always on a
/// JVM compilation's classpath; without it the JVM supertypes of built-ins, `java.io.Serializable`
/// of `kotlin.String`, are missing dependencies). Panics without either.
pub fn jvm_classpath() -> Vec<PathBuf> {
    vec![stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("a JDK (JAVA_HOME) required")]
}

/// The JDK runtime image (`$JAVA_HOME/lib/modules`, or the default JDK of `/usr/libexec/java_home`):
/// the platform classes kotlinc puts on every JVM classpath (`-jdk-home`).
pub fn jdk_image() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(PathBuf::from).or_else(|| {
        let out = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
        out.status.success().then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
    })?;
    let modules = home.join("lib/modules");
    modules.exists().then_some(modules)
}

/// A jar of the local Gradle cache (`group/artifact/version/<hash>/artifact-version.jar`).
pub fn gradle_cache_jar(group: &str, artifact: &str, version: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = Path::new(&home).join(".gradle/caches/modules-2/files-2.1").join(group).join(artifact).join(version);
    for hash in std::fs::read_dir(dir).ok()?.flatten() {
        let p = hash.path().join(format!("{artifact}-{version}.jar"));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// The newest kotlin-stdlib of the local Gradle cache among the versions ktrs is tested with.
pub fn stdlib_jar() -> Option<PathBuf> {
    ["2.4.21", "2.4.20", "2.3.21", "2.3.0"].iter().find_map(|v| gradle_cache_jar("org.jetbrains.kotlin", "kotlin-stdlib", v))
}

/// The libraries upstream's diagnostic tests have on the classpath besides kotlin-stdlib and the
/// JDK (`JvmEnvironmentConfigurator.getLibraryFilesExceptRealRuntime`: kotlin-test with the
/// runtime, the JetBrains annotations jar always). `Err` names the jar missing from the Gradle
/// cache (`scripts/ci/fetch_test_jars.sh` fetches it).
pub fn upstream_test_libraries() -> Result<Vec<PathBuf>, String> {
    [("org.jetbrains.kotlin", "kotlin-test", "2.4.21"), ("org.jetbrains", "annotations", "13.0")]
        .iter()
        .map(|&(group, artifact, version)| gradle_cache_jar(group, artifact, version).ok_or_else(|| format!("{group}:{artifact}:{version}")))
        .collect()
}

static ROOT_CACHE: LazyLock<RootCache> = LazyLock::new(|| RootCache::new(ClasspathOptions::default()));

/// Library providers shared by all in-memory projects of the process, by classpath and language
/// version (the only inputs of [`library_providers`]): library symbols are deserialized once
/// (they live for the whole process) instead of once per project.
fn shared_library_providers(classpath: &[PathBuf], language: &LanguageVersionSettings, named_module_requires: Option<&[String]>) -> LibraryProviders {
    type Key = (Vec<PathBuf>, ktrs_sema::typesystem::LanguageVersion, Option<Vec<String>>);
    static PROVIDERS: LazyLock<Mutex<FxHashMap<Key, LibraryProviders>>> = LazyLock::new(Default::default);
    let key = (classpath.to_vec(), language.language_version, named_module_requires.map(<[String]>::to_vec));
    let mut providers = PROVIDERS.lock().expect("library providers lock");
    providers.entry(key).or_insert_with(|| library_providers(&ROOT_CACHE, classpath, language, named_module_requires)).clone()
}

pub fn build(modules: &[MemoryModule], classpath: &[PathBuf]) -> MemoryProject {
    build_with_java_modules(modules, classpath, &[])
}

/// [`build`] with the Java module options of each module (missing entries: the defaults).
pub fn build_with_java_modules(modules: &[MemoryModule], classpath: &[PathBuf], java_modules: &[JavaModuleOptions]) -> MemoryProject {
    let module_infos: Vec<Option<ktrs_java::syntax::ast::ModuleDecl>> = modules
        .iter()
        .map(|m| m.files.iter().find(|(name, _)| name.rsplit('/').next() == Some("module-info.java")).and_then(|(_, text)| module_info(text)))
        .collect();
    let mut trees = Vec::new();
    let mut file_names = Vec::new();
    let mut sessions = Vec::new();
    let mut module_sources: Vec<Arc<SourceProvider>> = Vec::new();
    for (mi, m) in modules.iter().enumerate() {
        let mut hirs = Vec::new();
        let mut java = Vec::new();
        for (name, text) in &m.files {
            if name.ends_with(".java") {
                java.push(ktrs_java::JavaSourceFile { path: PathBuf::from(name), text: Some(text.as_str().into()) });
                continue;
            }
            let id = FileId::new(trees.len() as u32);
            let tree = if name.ends_with(".kts") { ktrs_syntax::parse_script(text) } else { ktrs_syntax::parse_file(text) };
            hirs.push(Arc::new(ktrs_hir_builder::build_file(&tree, id)));
            trees.push(tree);
            file_names.push(name.clone());
        }
        let id = SessionId(mi as u32);
        let sources = Arc::new(SourceProvider::new(id, hirs));
        let options = java_modules.get(mi).cloned().unwrap_or_default();
        let own = module_infos[mi].as_ref();
        let on_module_path = own.is_some() || options.force_module_path;
        let on_classpath = !options.force_module_path;
        // `ClasspathRootsResolver`: the dependencies on the module path that are explicit
        // modules (a class directory without `module-info` is no module), and the module graph.
        let module_path: Vec<(usize, &ktrs_java::syntax::ast::ModuleDecl)> = if on_module_path {
            m.dependencies.iter().filter_map(|d| module_infos[*d].as_ref().map(|i| (*d, i))).collect()
        } else {
            Vec::new()
        };
        let mut explicit: FxHashMap<String, ktrs_java::syntax::ast::ModuleDecl> = module_path.iter().map(|(_, i)| (i.name.clone(), (*i).clone())).collect();
        if let Some(own) = own {
            explicit.insert(own.name.clone(), own.clone());
        }
        let roots: Vec<String> = match own {
            Some(own) => std::iter::once(own.name.clone()).chain(options.additional_modules.iter().cloned()).collect(),
            None if options.additional_modules.iter().any(|m| m == "ALL-MODULE-PATH") => module_path.iter().map(|(_, i)| i.name.clone()).collect(),
            None => options.additional_modules.clone(),
        };
        let graph = if module_path.is_empty() && own.is_none() { Vec::new() } else { module_graph(&roots, &explicit) };
        let dependencies: Vec<usize> = m
            .dependencies
            .iter()
            .copied()
            .filter(|d| on_classpath || module_path.iter().any(|(p, i)| p == d && graph.contains(&i.name)))
            .collect();
        // The JDK modules a named module reads: its module graph (`requires transitive` of the
        // JDK modules is followed by the classpath view).
        let named_module_requires: Option<Vec<String>> = own.map(|_| graph.clone());
        let mut providers = shared_library_providers(classpath, &m.language, named_module_requires.as_deref());
        providers.java_module_path = module_path
            .iter()
            .map(|(d, i)| crate::session::ModulePathModule {
                session: SessionId(*d as u32),
                name: i.name.clone(),
                exported_packages: i.exports.iter().filter(|e| e.to.is_empty()).map(|e| e.package.clone()).collect(),
            })
            .collect();
        if !java.is_empty() {
            // `JavaSymbolProvider` over the module's Java sources; they see the module's and its
            // dependencies' Kotlin sources (as `resolver_with_binary_classpaths`).
            let mut kotlin: Vec<Arc<dyn SymbolProvider>> = vec![sources.clone()];
            kotlin.extend(dependencies.iter().map(|d| module_sources[*d].clone() as Arc<dyn SymbolProvider>));
            let library: Vec<Arc<dyn SymbolProvider>> = providers.library.iter().chain(providers.builtins.iter()).cloned().collect();
            let cp = compilation_classpath(&ROOT_CACHE, classpath, named_module_requires.as_deref());
            let settings = crate::java::session::JavaLanguageSettings::new(m.language.language_version);
            providers.java_sources = Some(crate::java::provider::java_source_provider(id, &cp, java, kotlin, library, settings));
        }
        module_sources.push(sources.clone());
        sessions.push(ResolveSession::new(
            id,
            m.name.clone(),
            sources,
            dependencies.iter().map(|d| SessionId(*d as u32)).collect(),
            m.friends.iter().map(|d| SessionId(*d as u32)).collect(),
            m.language.clone(),
            providers,
        ));
    }
    MemoryProject { trees, file_names, resolver: Resolver::new(sessions) }
}

impl MemoryProject {
    /// Registers the compiler plugins of `config` in the session of module `module`
    /// (`ResolveSession::plugins`; real projects get them from the Gradle model).
    pub fn with_plugins(mut self, module: usize, config: &crate::plugins::PluginConfig) -> MemoryProject {
        self.resolver.sessions[module].plugins = crate::plugins::SessionPlugins::new(config);
        self
    }

    /// Runs the header phases sequentially; diagnostics with their text ranges.
    pub fn run_header_phases(&self) -> Vec<(Diagnostic, Option<(u32, u32)>)> {
        crate::phases::run_header_phases_sequential(&self.resolver);
        self.resolver
            .sink
            .take_sorted()
            .into_iter()
            .map(|d| {
                let range = d.range(&self.trees[d.file.idx()]);
                (d, range)
            })
            .collect()
    }
}

/// A project resolved through BODY_RESOLVE.
pub struct ResolvedProject {
    pub trees: Vec<SyntaxTree>,
    pub file_names: Vec<String>,
    pub phase: &'static crate::body::BodyPhase,
    /// Header and body diagnostics with their text ranges.
    pub diagnostics: Vec<(Diagnostic, Option<(u32, u32)>)>,
    /// Files whose resolution panicked.
    pub internal_errors: Vec<(FileId, String)>,
}

impl MemoryProject {
    /// Runs all phases sequentially (header, STATUS, IMPLICIT_TYPES, BODY_RESOLVE); the resolver
    /// is leaked (process lifetime, like a real analysis).
    pub fn resolve_all(self) -> ResolvedProject {
        let MemoryProject { trees, file_names, resolver } = self;
        let r: &'static Resolver = Box::leak(Box::new(resolver));
        crate::phases::run_header_phases_sequential(r);
        let phase = crate::body::pipeline::create_phase(r);
        let timings = crate::body::pipeline::with_big_stacks(|| crate::body::pipeline::run(phase, false));
        let mut all = r.sink.take_sorted();
        let files: Vec<FileId> = (0..trees.len() as u32).map(FileId::new).collect();
        all.extend(crate::body::pipeline::collect_diagnostics(phase, &files));
        let diagnostics = all
            .into_iter()
            .map(|d| {
                let range = d.range(&trees[d.file.idx()]);
                (d, range)
            })
            .collect();
        ResolvedProject { trees, file_names, phase, diagnostics, internal_errors: timings.failures }
    }
}
