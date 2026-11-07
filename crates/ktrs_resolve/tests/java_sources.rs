//! Java sources of the Kotlin diagnostic test data (`// FILE: X.java` sections of
//! compiler/testData/diagnostics/{tests,testsWithStdLib}) through the Java facade: every source
//! class is loaded, its members enhanced and its use-site and static scopes built, without
//! panicking. Skips when the Kotlin checkout, the JDK or kotlin-stdlib is missing.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ktrs_java::JavaSourceFile;
use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_resolve::java::facade::{ensure_members, java_class_info};
use ktrs_resolve::java::provider::{JavaSourceSymbolProvider, LibrarySession};
use ktrs_resolve::java::scopes::{java_static_callable_member_scope, java_use_site_member_scope, JavaOverridabilityRules};
use ktrs_resolve::java::session::{JavaLanguageSettings, JavaSession, LibraryJavaSession};
use ktrs_resolve::library::{render, LibraryOptions};
use ktrs_resolve::member_scopes::override_checker::PlatformSpecificOverridabilityRules;
use ktrs_resolve::member_scopes::{ScopeEnv, ScopeSession};
use ktrs_resolve::providers::SymbolProvider;
use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{ClassSymbol, SessionId};
use ktrs_sema::types::{TypeId, TypeParamId};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};

fn kotlin_repo() -> Option<PathBuf> {
    let p = std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&std::env::var_os("HOME")?).join("repos/src/github.com/JetBrains/kotlin")))?;
    p.join("compiler/testData/diagnostics").is_dir().then_some(p)
}

fn jar(group: &str, artifact: &str, version: &str) -> Option<PathBuf> {
    let dir = Path::new(&std::env::var_os("HOME")?)
        .join(".gradle/caches/modules-2/files-2.1")
        .join(group)
        .join(artifact)
        .join(version);
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|h| h.path().join(format!("{artifact}-{version}.jar")))
        .find(|p| p.exists())
}

fn jdk_image() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(PathBuf::from).or_else(|| {
        let out = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
        Some(PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()))
    })?;
    let p = home.join("lib/modules");
    p.exists().then_some(p)
}

struct Env {
    session: &'static LibraryJavaSession,
    rules: std::sync::OnceLock<JavaOverridabilityRules>,
}

impl TypeEnv for Env {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.session.class_info(class)
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.session.class_type_parameters(class)
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        self.session.class_supertypes(class)
    }
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        self.session.expand_type_alias(ty)
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        self.session.type_parameter_bounds(param)
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.session.supports_feature(feature)
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        self.session.corresponding_supertypes_cache()
    }
}

impl ScopeEnv for Env {
    fn session_id(&self) -> SessionId {
        SessionId(1)
    }
    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.session.class_symbol(id)
    }
    fn hir_file(&self, _session: SessionId, _file: FileId) -> Option<&HirFile> {
        None
    }
    fn language_version(&self) -> LanguageVersion {
        LanguageVersion::KOTLIN_2_5
    }
    fn platform_overridability_rules(&self) -> Option<&dyn PlatformSpecificOverridabilityRules> {
        Some(self.rules.get().expect("rules"))
    }
}

/// Loads everything of one test's Java sources; returns the number of classes.
fn check_case(lib: &LibrarySession, cp: &ktrs_jvm::Classpath, files: Vec<JavaSourceFile>, verbose: bool) -> usize {
    let provider = Arc::new(JavaSourceSymbolProvider::new(SessionId(1), cp, files, None));
    let session: &'static LibraryJavaSession = Box::leak(Box::new(LibraryJavaSession::new(JavaLanguageSettings::default())));
    session.bind(vec![
        provider.clone() as Arc<dyn SymbolProvider>,
        lib.library.clone(),
        lib.builtins.clone(),
    ]);
    provider.facade.bind(session);
    let env: &'static Env = Box::leak(Box::new(Env {
        session,
        rules: Default::default(),
    }));
    let _ = env.rules.set(JavaOverridabilityRules::new(env));
    let ss = ScopeSession::new(env);
    let ids = provider.facade.model().source_top_level_classes().expect("source index");
    let mut stack: Vec<ClassId> = ids;
    let mut n = 0;
    while let Some(id) = stack.pop() {
        if verbose {
            eprintln!("class {}", id.as_string());
        }
        let Some(c) = provider.class_like(id) else { continue };
        if java_class_info(c).is_none() {
            continue;
        }
        n += 1;
        if verbose {
            eprintln!("  members");
        }
        ensure_members(c);
        if verbose {
            eprintln!("  scope");
        }
        let members = c.data().members.get().expect("members");
        stack.extend(members.classifiers.values().copied());
        let scope = java_use_site_member_scope(ss, c);
        let mut names: Vec<Name> = scope.callable_names().iter().copied().collect();
        names.sort_by_key(|n| n.as_str());
        for name in names {
            if verbose {
                eprintln!("  name {}", name.as_str());
            }
            scope.process_functions_by_name(name, &mut |f| {
                if verbose {
                    eprint!("{}", render::render_callable(f));
                }
            });
            scope.process_properties_by_name(name, &mut |_| {});
        }
        scope.process_declared_constructors(&mut |_| {});
        if let Some(st) = java_static_callable_member_scope(ss, c) {
            for name in st.callable_names().clone() {
                st.process_functions_by_name(name, &mut |_| {});
                st.process_properties_by_name(name, &mut |_| {});
            }
        }
        if verbose {
            eprintln!("  sam");
        }
        ktrs_resolve::java::sam::SamResolver::new(ss).resolve_function_type_if_sam_interface(c);
    }
    n
}

fn java_test_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            java_test_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "kt")
            && !p.to_string_lossy().ends_with(".fir.kt")
            && std::fs::read_to_string(&p).is_ok_and(|t| t.lines().any(|l| l.starts_with("// FILE:") && l.trim_end().ends_with(".java")))
        {
            out.push(p);
        }
    }
}

#[test]
fn diagnostic_test_data_java_sources() {
    let (Some(repo), Some(jdk), Some(stdlib)) = (kotlin_repo(), jdk_image(), jar("org.jetbrains.kotlin", "kotlin-stdlib", "2.3.21")) else {
        eprintln!("skip: Kotlin checkout, JDK image or kotlin-stdlib missing");
        return;
    };
    let cache = RootCache::new(ClasspathOptions::default());
    let cp = Arc::new(cache.classpath([stdlib, jdk]));
    let lib = LibrarySession::new(cp.clone(), None, LibraryOptions::default(), JavaLanguageSettings::default(), Vec::new());
    let mut tests = Vec::new();
    for d in ["tests", "testsWithStdLib"] {
        java_test_files(&repo.join("compiler/testData/diagnostics").join(d), &mut tests);
    }
    tests.sort();
    let filter = std::env::var("KTRS_JAVA_TEST").ok();
    let start = std::time::Instant::now();
    let (mut ok, mut classes, mut failures) = (0usize, 0usize, Vec::new());
    for t in &tests {
        if filter.as_deref().is_some_and(|f| !t.to_string_lossy().contains(f)) {
            continue;
        }
        if std::env::var_os("KTRS_TRACE").is_some() {
            eprintln!("{}", t.display());
        }
        let text = std::fs::read_to_string(t).unwrap();
        let Ok(case) = ktrs_conformance::parse_test(&text, "test.kt") else {
            continue;
        };
        let files: Vec<JavaSourceFile> = case
            .files
            .iter()
            .filter(|f| f.name.ends_with(".java"))
            .map(|f| JavaSourceFile {
                path: PathBuf::from(&f.name),
                text: Some(f.text.as_str().into()),
            })
            .collect();
        let verbose = filter.is_some();
        match std::panic::catch_unwind(AssertUnwindSafe(|| check_case(&lib, &cp, files, verbose))) {
            Ok(n) => {
                ok += 1;
                classes += n;
            }
            Err(e) => {
                let msg = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                failures.push(format!("{}: {msg}", t.display()));
            }
        }
    }
    eprintln!(
        "Java sources of {} diagnostic tests: {ok} ok ({classes} classes), {} panicked, {:.2?}",
        ok + failures.len(),
        failures.len(),
        start.elapsed()
    );
    for f in failures.iter().take(30) {
        eprintln!("  {f}");
    }
    assert!(failures.is_empty(), "{} tests panicked", failures.len());
}
