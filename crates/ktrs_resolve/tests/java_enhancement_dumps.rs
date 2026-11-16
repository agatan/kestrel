//! Spot-checks enhanced Java signatures against the FIR dumps of
//! compiler/fir/analysis-tests/legacy-fir-tests/testData/enhancement (`*.java` + `*.fir.txt`): parameter, return
//! and field types of the dumped members, rendered the way FIR renders cone types
//! (`T!`, `@EnhancedNullability T`, `Enhanced for warning(W) T`). Skips when the Kotlin
//! checkout, the JDK, kotlin-stdlib or jsr305 is missing.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ktrs_java::JavaSourceFile;
use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_resolve::java::enhancement::signature::{enhanced_member_info, EnhancementWarnings};
use ktrs_resolve::java::provider::{JavaSourceSymbolProvider, LibrarySession};
use ktrs_resolve::java::scopes::{java_use_site_member_scope, JavaOverridabilityRules};
use ktrs_resolve::java::session::{JavaLanguageSettings, JavaSession, LibraryJavaSession};
use ktrs_resolve::library::LibraryOptions;
use ktrs_resolve::member_scopes::override_checker::PlatformSpecificOverridabilityRules;
use ktrs_resolve::member_scopes::{ScopeEnv, ScopeSession};
use ktrs_resolve::providers::SymbolProvider;
use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, SessionId};
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::is_trivial_flexible;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};

fn kotlin_repo() -> Option<PathBuf> {
    let p = std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/kotlin"));
    p.join("compiler/fir/analysis-tests/legacy-fir-tests/testData/enhancement").is_dir().then_some(p)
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

fn class_name(id: ktrs_sema::name::ClassId) -> String {
    id.as_string()
}

/// FIR's debug rendering of a cone type (the subset these dumps use).
fn render(t: TypeId) -> String {
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            if is_trivial_flexible(t) {
                return format!("{}!", render(*lower));
            }
            let (l, u) = (*lower, *upper);
            if let (Some(lc), Some(uc)) = (l.class_id(), u.class_id()) {
                let ls = class_name(lc);
                let us = class_name(uc);
                if ls.starts_with("kotlin/collections/Mutable")
                    && ls.replacen("Mutable", "", 1) == us
                    && !l.is_marked_nullable()
                    && u.is_marked_nullable()
                {
                    return format!(
                        "{}!",
                        render_class(t, &us.replacen("collections/", "collections/(Mutable)", 1), l.type_arguments(), false)
                    );
                }
            }
            format!("ft<{}, {}>", render(l), render(u))
        }
        TypeKind::Class { class, args, nullable } => render_class(t, &class_name(*class), args, *nullable),
        TypeKind::TypeParameter { param, nullable } => {
            format!("{}{}{}", enhanced(t), param.name().as_str(), if *nullable { "?" } else { "" })
        }
        TypeKind::DefinitelyNotNull { original } => format!("{} & Any", render(*original)),
        _ => format!("{t:?}"),
    }
}

fn enhanced(t: TypeId) -> &'static str {
    if t.attrs().flags & attr_flags::ENHANCED_NULLABILITY != 0 {
        "@EnhancedNullability "
    } else {
        ""
    }
}

fn render_class(t: TypeId, name: &str, args: &[Projection], nullable: bool) -> String {
    let mut s = format!("{}{name}", enhanced(t.lower_bound_if_flexible()));
    if !args.is_empty() {
        let a: Vec<String> = args
            .iter()
            .map(|p| match p {
                Projection::Star => "*".to_string(),
                Projection::Out(x) => format!("out {}", render(*x)),
                Projection::In(x) => format!("in {}", render(*x)),
                Projection::Invariant(x) | Projection::Conflicting(x) => render(*x),
            })
            .collect();
        s.push_str(&format!("<{}>", a.join(", ")));
    }
    if nullable {
        s.push('?');
    }
    s
}

fn render_with_warning(t: TypeId, w: Option<TypeId>) -> String {
    match w {
        Some(w) => format!("Enhanced for warning({}) {}", render(w), render(t)),
        None => render(t),
    }
}

/// `name: TYPE` of parameters and the return type of a function, or the field type.
fn signature_of(f: CallableSymbol) -> String {
    let d = f.data();
    let warnings: Option<&EnhancementWarnings> = enhanced_member_info(f).and_then(|i| i.warnings.as_ref());
    let rt = render_with_warning(*d.return_type.get().unwrap(), warnings.and_then(|w| w.return_type));
    match d.kind {
        CallableKind::Field => rt,
        _ => {
            let params: Vec<String> = d
                .signature
                .get()
                .unwrap()
                .value_parameters
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    format!(
                        "{}: {}",
                        p.name.as_str(),
                        render_with_warning(p.ty, warnings.and_then(|w| w.value_parameters.get(i).copied().flatten()))
                    )
                })
                .collect();
            format!("({}): {rt}", params.join(", "))
        }
    }
}

/// Expected signatures from a FIR dump: (class relative name, member name, signature).
fn expected(dump: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    // (indent, name) of the enclosing classes.
    let mut classes: Vec<(usize, String)> = Vec::new();
    for line in dump.lines() {
        let indent = line.len() - line.trim_start().len();
        if line.trim().is_empty() || line.trim() == "}" {
            continue;
        }
        while classes.last().is_some_and(|(i, _)| *i >= indent) {
            classes.pop();
        }
        if let Some(i) = line.find(" class ").or_else(|| line.find(" interface ")) {
            if line.trim_end().ends_with('{') {
                let rest = &line[i..].trim_start()[line[i..].trim_start().find(' ').unwrap() + 1..];
                let name = rest.split([' ', '<', ':']).next().unwrap_or("").to_string();
                classes.push((indent, name));
                continue;
            }
        }
        let class = classes.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(".");
        let strip = |s: &str| -> String {
            // `@R|...|(args) ` annotations and `R|...|` type wrappers.
            let mut r = String::new();
            let mut rest = s;
            while let Some(i) = rest.find("R|") {
                let before = &rest[..i];
                r.push_str(before.strip_suffix('@').unwrap_or(before));
                let after = &rest[i + 2..];
                let end = after.find('|').unwrap();
                if before.ends_with('@') {
                    // annotation: skip `(...)` and the following space
                    let mut depth = 0;
                    let mut j = end + 1;
                    let bytes = after.as_bytes();
                    while j < bytes.len() {
                        match bytes[j] {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    j += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    rest = after[j..].trim_start();
                } else {
                    r.push_str(&after[..end]);
                    rest = &after[end + 1..];
                }
            }
            r.push_str(rest);
            r
        };
        let l = strip(line.trim());
        if let Some(i) = l.find(" fun ") {
            let rest = &l[i + 5..];
            let rest = rest.strip_prefix('<').map_or(rest, |r| &r[r.find("> ").map_or(0, |e| e + 2)..]);
            let name = rest[..rest.find('(').unwrap()].to_string();
            out.push((class.clone(), name.clone(), rest[name.len()..].to_string()));
        } else if let Some(i) = l.find(" field ") {
            let rest = &l[i + 7..];
            let (name, ty) = rest.split_once(": ").unwrap();
            out.push((class.clone(), name.to_string(), ty.to_string()));
        }
    }
    out
}

#[test]
fn enhancement_dumps() {
    let (Some(repo), Some(jdk), Some(stdlib), Some(jsr305)) = (
        kotlin_repo(),
        jdk_image(),
        jar("org.jetbrains.kotlin", "kotlin-stdlib", "2.3.21"),
        jar("com.google.code.findbugs", "jsr305", "3.0.2"),
    ) else {
        eprintln!("skip: inputs missing");
        return;
    };
    let cache = RootCache::new(ClasspathOptions::default());
    let cp = Arc::new(cache.classpath([stdlib, jsr305, jdk]));
    let lib = LibrarySession::new(cp.clone(), None, LibraryOptions::default(), JavaLanguageSettings::default(), Vec::new());
    let dir = repo.join("compiler/fir/analysis-tests/legacy-fir-tests/testData/enhancement");
    let mut tests: Vec<PathBuf> = Vec::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "java") {
                tests.push(p);
            }
        }
    }
    tests.sort();
    let (mut checked, mut mismatches) = (0, Vec::new());
    for t in &tests {
        let dump = t.with_extension("fir.txt");
        let Ok(dump) = std::fs::read_to_string(&dump) else { continue };
        let text = std::fs::read_to_string(t).unwrap();
        let name = t.file_name().unwrap().to_string_lossy().to_string();
        let case = ktrs_conformance::parse_test(&text, &name).unwrap();
        let files: Vec<JavaSourceFile> = case
            .files
            .iter()
            .filter(|f| f.name.ends_with(".java"))
            .map(|f| JavaSourceFile {
                path: PathBuf::from(&f.name),
                text: Some(f.text.as_str().into()),
            })
            .collect();
        let provider = Arc::new(JavaSourceSymbolProvider::new(SessionId(1), &cp, files, None));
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
        for (class, member, expected) in expected(&dump) {
            // Nested warning attributes are not represented (see `signature::EnhancementWarnings`).
            if expected.matches("Enhanced for warning(").count()
                > expected.matches(": Enhanced for warning(").count()
                    + usize::from(expected.starts_with("Enhanced"))
                    + expected.matches("): Enhanced for warning(").count()
            {
                continue;
            }
            let top = class.split('.').next().unwrap();
            let id = provider
                .facade
                .model()
                .source_top_level_classes()
                .unwrap()
                .into_iter()
                .find(|c| c.short_name().as_str() == top)
                .map(|c| class.split('.').skip(1).fold(c, |id, n| id.nested(Name::new(n))));
            let Some(c) = id.and_then(|id| provider.class_like(id).or_else(|| session.class_symbol(id))) else {
                mismatches.push(format!("{name}: class {class} not found"));
                continue;
            };
            let scope = java_use_site_member_scope(ss, c);
            let mut found: Vec<String> = Vec::new();
            scope.process_functions_by_name(Name::new(&member), &mut |f| found.push(signature_of(f)));
            scope.process_properties_by_name(Name::new(&member), &mut |f| {
                if f.kind() == CallableKind::Field {
                    found.push(signature_of(f));
                }
            });
            checked += 1;
            if !found.contains(&expected) {
                mismatches.push(format!("{name}: {class}.{member}\n    expected {expected}\n    found    {found:?}"));
            }
        }
    }
    eprintln!("enhancement dumps: {checked} member signatures checked, {} mismatches", mismatches.len());
    for m in &mismatches {
        eprintln!("  {m}");
    }
    assert!(mismatches.is_empty());
}
