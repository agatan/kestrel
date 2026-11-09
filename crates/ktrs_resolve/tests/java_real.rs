//! Java classes of the local JDK image and Gradle-cache jars through the Java facade.
//! Every test skips (with a note) when its inputs are not present.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_resolve::java::enhancement::signature::{enhanced_member_info, EnhancedSymbolsStorage};
use ktrs_resolve::java::facade::{ensure_members, java_member_info};
use ktrs_resolve::java::provider::LibrarySession;
use ktrs_resolve::java::session::{JavaLanguageSettings, JavaSession};
use ktrs_resolve::library::{render, LibraryOptions};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, Origin};

fn gradle_cache() -> Option<PathBuf> {
    let p = Path::new(&std::env::var_os("HOME")?).join(".gradle/caches/modules-2/files-2.1");
    p.is_dir().then_some(p)
}

pub fn jar(group: &str, artifact: &str, version: &str) -> Option<PathBuf> {
    let dir = gradle_cache()?.join(group).join(artifact).join(version);
    for hash in std::fs::read_dir(dir).ok()?.flatten() {
        let p = hash.path().join(format!("{artifact}-{version}.jar"));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

pub fn jdk_image() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(PathBuf::from).or_else(|| {
        let out = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
        Some(PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()))
    })?;
    let p = home.join("lib/modules");
    p.exists().then_some(p)
}

fn session(extra: &[Option<PathBuf>]) -> Option<LibrarySession> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for e in extra {
        match e {
            Some(p) => paths.push(p.clone()),
            None => {
                eprintln!("skip: jar missing from the gradle cache");
                return None;
            }
        }
    }
    match jdk_image() {
        Some(j) => paths.push(j),
        None => {
            eprintln!("skip: no JDK image");
            return None;
        }
    }
    let Some(stdlib) = jar("org.jetbrains.kotlin", "kotlin-stdlib", "2.3.21") else {
        eprintln!("skip: no kotlin-stdlib");
        return None;
    };
    paths.insert(0, stdlib);
    let cache = RootCache::new(ClasspathOptions::default());
    let cp = Arc::new(cache.classpath(paths));
    Some(LibrarySession::new(
        cp,
        None,
        LibraryOptions::default(),
        JavaLanguageSettings::default(),
        Vec::new(),
    ))
}

fn class(s: &LibrarySession, id: &str) -> ClassSymbol {
    s.session
        .class_symbol(ClassId::from_string(id))
        .unwrap_or_else(|| panic!("{id} not found: {:?}", s.facade.errors()))
}

fn members(c: ClassSymbol, name: &str) -> Vec<CallableSymbol> {
    ensure_members(c);
    let m = c.data().members.get().unwrap();
    let n = Name::new(name);
    m.callables
        .get(&n)
        .into_iter()
        .chain(m.static_callables.get(&n))
        .flatten()
        .copied()
        .collect()
}

fn supertypes(c: ClassSymbol) -> Vec<String> {
    c.data().supertypes.get().unwrap().iter().map(|t| render::render_type(*t)).collect()
}

#[test]
fn array_list_header_and_members() {
    let Some(s) = session(&[]) else { return };
    let al = class(&s, "java/util/ArrayList");
    assert!(matches!(al.data().origin, Origin::Java { .. }));
    let st = supertypes(al);
    eprintln!("ArrayList supertypes: {st:?}");
    assert!(st.iter().any(|t| t == "kotlin/collections/MutableList<E>"), "{st:?}");
    let get = members(al, "get");
    assert_eq!(get.len(), 1);
    eprintln!("get: {}", render::render_callable(get[0]));
    let storage = EnhancedSymbolsStorage::new(s.session);
    let e = storage.enhanced(get[0], &[]);
    eprintln!("enhanced get: {}", render::render_callable(e));
    assert!(enhanced_member_info(e).is_some());
    assert!(java_member_info(get[0]).is_some());
}

#[test]
fn string_and_comparator() {
    let Some(s) = session(&[]) else { return };
    let string = class(&s, "java/lang/String");
    eprintln!("String supertypes: {:?}", supertypes(string));
    let chars = members(string, "chars");
    assert_eq!(chars.len(), 1);
    let cmp = class(&s, "java/util/Comparator");
    let tp = cmp.data().type_parameters[0];
    eprintln!(
        "Comparator<T> bound: {:?}",
        tp.data()
            .bounds
            .get()
            .map(|b| b.iter().map(|t| render::render_type(*t)).collect::<Vec<_>>())
    );
    let storage = EnhancedSymbolsStorage::new(s.session);
    for m in members(cmp, "comparing") {
        eprintln!("{}", render::render_callable(storage.enhanced(m, &[])));
    }
    let map = class(&s, "java/util/Map");
    for m in members(map, "merge") {
        let e = storage.enhanced(m, &[]);
        let r = render::render_callable(e);
        eprintln!("{r}");
    }
}

// ----------------------------------------------------------------------------- scopes

mod scopes {
    use super::*;
    use ktrs_resolve::java::scopes::{java_static_callable_member_scope, java_use_site_member_scope, JavaOverridabilityRules};
    use ktrs_resolve::java::session::LibraryJavaSession;
    use ktrs_resolve::java::synthetic::SyntheticPropertiesScope;
    use ktrs_resolve::member_scopes::override_checker::PlatformSpecificOverridabilityRules;
    use ktrs_resolve::member_scopes::{FirScope, ScopeEnv, ScopeSession};
    use ktrs_sema::hir::{FileId, HirFile};
    use ktrs_sema::symbols::SessionId;
    use ktrs_sema::types::{TypeId, TypeParamId};
    use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
    use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};

    /// The library session as a use-site session.
    pub struct LibraryScopeEnv {
        pub session: &'static LibraryJavaSession,
        pub rules: std::sync::OnceLock<JavaOverridabilityRules>,
    }

    impl TypeEnv for LibraryScopeEnv {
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

    impl ScopeEnv for LibraryScopeEnv {
        fn session_id(&self) -> SessionId {
            SessionId(0)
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

    pub fn scope_session(s: &LibrarySession) -> &'static ScopeSession {
        let env: &'static LibraryScopeEnv = Box::leak(Box::new(LibraryScopeEnv {
            session: s.session,
            rules: Default::default(),
        }));
        let _ = env.rules.set(JavaOverridabilityRules::new(env));
        ScopeSession::new(env)
    }

    fn functions(scope: ktrs_resolve::member_scopes::ScopeRef, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        scope.process_functions_by_name(Name::new(name), &mut |f| out.push(render::render_callable(f)));
        out
    }

    #[test]
    fn array_list_use_site_scope() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let al = class(&s, "java/util/ArrayList");
        let scope = java_use_site_member_scope(ss, al);
        let get = functions(scope, "get");
        eprintln!("ArrayList.get: {get:#?}");
        assert_eq!(get.len(), 1, "{get:?}");
        // Enhanced from the overridden `MutableList.get` (FIR: `get(index: Int): E`), an operator.
        assert!(get[0].ends_with("R|E|\n"), "{get:?}");
        assert!(get[0].contains("operator"), "{get:?}");
        let stream = functions(scope, "stream");
        eprintln!("ArrayList.stream: {stream:#?}");
        // `stream` comes from the JVM-mapped scope of `kotlin.collections.Collection`.
        assert_eq!(stream.len(), 1, "{stream:?}");
        let size = functions(scope, "size");
        eprintln!("ArrayList.size: {size:#?}");
    }

    #[test]
    fn thread_name_synthetic_property() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let thread = class(&s, "java/lang/Thread");
        let scope = java_use_site_member_scope(ss, thread);
        let current = functions(scope, "currentThread");
        assert!(current.is_empty(), "static functions are not in the member scope");
        let statics = java_static_callable_member_scope(ss, thread).unwrap();
        let mut found = Vec::new();
        statics.process_functions_by_name(Name::new("currentThread"), &mut |f| found.push(render::render_callable(f)));
        eprintln!("Thread.currentThread: {found:?}");
        assert_eq!(found.len(), 1);
        let synthetic = SyntheticPropertiesScope::new(ss.env, scope, ktrs_resolve::java::facade::default_type(thread), false);
        let mut props = Vec::new();
        synthetic.process_properties_by_name(Name::new("name"), &mut |p| props.push(p));
        assert_eq!(props.len(), 1, "Thread.name");
        let accessors = ktrs_resolve::java::synthetic::synthetic_property_accessors(props[0]).unwrap();
        assert!(accessors.setter.is_some(), "setName");
        eprintln!(
            "Thread.name: {} getter {}",
            render::render_type(*props[0].data().return_type.get().unwrap()),
            render::render_callable(accessors.getter.unwrap())
        );
        let mut daemon = Vec::new();
        synthetic.process_properties_by_name(Name::new("isDaemon"), &mut |p| daemon.push(p));
        assert_eq!(daemon.len(), 1, "Thread.isDaemon");
    }

    #[test]
    fn local_date_now() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let ld = class(&s, "java/time/LocalDate");
        let statics = java_static_callable_member_scope(ss, ld).unwrap();
        let mut found = Vec::new();
        statics.process_functions_by_name(Name::new("now"), &mut |f| found.push(render::render_callable(f)));
        eprintln!("{found:#?}");
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn sam_interfaces() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let sam = ktrs_resolve::java::sam::SamResolver::new(ss);
        let cmp = class(&s, "java/util/Comparator");
        let info = sam.resolve_function_type_if_sam_interface(cmp).expect("Comparator is a SAM interface");
        eprintln!("Comparator: {} {}", info.symbol.name().as_str(), render::render_type(info.function_type));
        assert_eq!(info.symbol.name().as_str(), "compare");
        let runnable = class(&s, "java/lang/Runnable");
        let r = sam.resolve_function_type_if_sam_interface(runnable).unwrap();
        assert_eq!(render::render_type(r.function_type), "kotlin/Function0<kotlin/Unit>");
        // Not SAM: two abstract methods / a class.
        assert!(sam.resolve_function_type_if_sam_interface(class(&s, "java/util/Iterator")).is_none());
        assert!(sam.resolve_function_type_if_sam_interface(class(&s, "java/lang/Thread")).is_none());
        let f = sam
            .resolve_function_type_if_sam_interface(class(&s, "java/util/function/Function"))
            .unwrap();
        eprintln!("Function: {}", render::render_type(f.function_type));
    }

    #[test]
    fn annotation_methods_are_properties() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let target = class(&s, "java/lang/annotation/Target");
        let scope = java_use_site_member_scope(ss, target);
        let mut props = Vec::new();
        scope.process_properties_by_name(Name::new("value"), &mut |p| props.push(p));
        assert_eq!(props.len(), 1);
        assert_eq!(
            render::render_type(*props[0].data().return_type.get().unwrap()),
            "kotlin/Array<java/lang/annotation/ElementType>"
        );
        assert!(functions(scope, "value").is_empty());
        let mut ctors = Vec::new();
        scope.process_declared_constructors(&mut |c| ctors.push(render::render_callable(c)));
        eprintln!("{ctors:?}");
        assert!(ctors[0].contains("vararg"), "{ctors:?}");
    }

    #[test]
    fn special_functions_erased_and_renamed() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let al = class(&s, "java/util/ArrayList");
        let scope = java_use_site_member_scope(ss, al);
        let remove_at = functions(scope, "removeAt");
        eprintln!("ArrayList.removeAt: {remove_at:?}");
        assert_eq!(remove_at.len(), 1, "{remove_at:?}");
        assert!(remove_at[0].contains("kotlin/Int"), "{remove_at:?}");
        let remove = functions(scope, "remove");
        eprintln!("ArrayList.remove: {remove:?}");
        assert!(
            remove.iter().all(|f| !f.contains("kotlin/Int)")),
            "remove(int) is shown as removeAt: {remove:?}"
        );
        assert!(remove.iter().any(|f| f.contains(": R|E|): R|kotlin/Boolean|")), "{remove:?}");
        let contains = functions(scope, "contains");
        eprintln!("ArrayList.contains: {contains:?}");
        assert_eq!(contains.len(), 1);
        assert!(contains[0].contains(": R|E|"), "{contains:?}");
        let index_of = functions(scope, "indexOf");
        assert!(index_of[0].contains(": R|E|"), "{index_of:?}");

        let string = class(&s, "java/lang/String");
        let sscope = java_use_site_member_scope(ss, string);
        let get = functions(sscope, "get");
        eprintln!("String.get: {get:?}");
        assert_eq!(get.len(), 1, "{get:?}");
        assert!(functions(sscope, "charAt").is_empty(), "charAt is shown as get");
        let integer = class(&s, "java/lang/Integer");
        let iscope = java_use_site_member_scope(ss, integer);
        let to_int = functions(iscope, "toInt");
        eprintln!("Integer.toInt: {to_int:?}");
        assert_eq!(to_int.len(), 1);
        assert!(functions(iscope, "intValue").is_empty());
        let hm = class(&s, "java/util/HashMap");
        let hscope = java_use_site_member_scope(ss, hm);
        let get = functions(hscope, "get");
        eprintln!("HashMap.get: {get:?}");
        assert_eq!(get.len(), 1);
        assert!(get[0].contains(": R|K|"), "{get:?}");
        // `size()` implements the `size` property: not a function of the Kotlin view.
        assert!(functions(scope, "size").is_empty(), "{:?}", functions(scope, "size"));
    }

    fn mapped_functions(
        ss: &'static ScopeSession,
        s: &LibrarySession,
        class_id: &str,
        name: &str,
    ) -> Vec<(String, Option<ktrs_resolve::java::mapped::JdkMemberStatus>)> {
        let c = class(s, class_id);
        let declared = ss.declared_member_scope(c);
        let scope = ktrs_resolve::java::mapped::wrap_scope_with_jvm_mapped(ss, c, declared, true);
        let mut out = Vec::new();
        scope.process_functions_by_name(Name::new(name), &mut |f| {
            out.push((
                render::render_callable(f),
                ktrs_resolve::java::mapped::hidden_everywhere_beside_super_calls_status(f),
            ))
        });
        out
    }

    #[test]
    fn jvm_mapped_string_and_list() {
        let Some(s) = session(&[]) else { return };
        let ss = scope_session(&s);
        let chars = mapped_functions(ss, &s, "kotlin/String", "chars");
        eprintln!("String.chars: {chars:?}");
        assert_eq!(chars.len(), 1);
        assert!(chars[0].1.is_none(), "chars() is visible");
        // `String` is final: hidden JDK members are not added at all.
        assert!(mapped_functions(ss, &s, "kotlin/String", "toUpperCase").is_empty());
        let stream = mapped_functions(ss, &s, "kotlin/collections/Collection", "stream");
        eprintln!("Collection.stream: {stream:?}");
        assert_eq!(stream.len(), 1);
        assert!(stream[0].0.contains("java/util/stream/Stream<E>"), "{stream:?}");
        // Mutating JDK members belong to the mutable collection.
        assert!(mapped_functions(ss, &s, "kotlin/collections/Collection", "removeIf").is_empty());
        assert_eq!(mapped_functions(ss, &s, "kotlin/collections/MutableCollection", "removeIf").len(), 1);
        let sort = mapped_functions(ss, &s, "kotlin/collections/MutableList", "sort");
        eprintln!("MutableList.sort: {sort:?}");
        assert_eq!(sort.len(), 1);
        assert_eq!(sort[0].1, Some(ktrs_resolve::java::mapped::JdkMemberStatus::Hidden));
    }
}

/// Loads, completes and enhances every class of the JDK image (run with
/// `cargo test --release -p ktrs_resolve --test java_real jdk_scale -- --ignored --nocapture`).
#[test]
#[ignore]
fn jdk_scale() {
    use rayon::prelude::*;
    let Some(s) = session(&[]) else { return };
    let jdk = jdk_image().unwrap();
    let cp = s.library.classpath().clone();
    let root_id = (0..cp.len() as u32).find(|i| cp.root_path(*i) == jdk.as_path()).unwrap();
    let root = cp.root(root_id).unwrap();
    let mut ids: Vec<ClassId> = root
        .files()
        .filter_map(|f| f.strip_suffix(".class"))
        .filter(|f| !f.contains('$') && !f.ends_with("module-info") && !f.ends_with("package-info"))
        .map(|f| {
            let (package, name) = f.rsplit_once('/').unwrap_or(("", f));
            ClassId::top_level(ktrs_sema::name::FqName::parse(&package.replace('/', ".")), Name::new(name))
        })
        .collect();
    ids.sort();
    let start = std::time::Instant::now();
    let storage = EnhancedSymbolsStorage::new(s.session);
    let counts: Vec<(usize, usize)> = ids
        .par_iter()
        .map(|id| {
            let mut classes = 0;
            let mut members_count = 0;
            let mut stack = vec![*id];
            while let Some(id) = stack.pop() {
                let Some(c) = s.session.class_symbol(id) else { continue };
                if !c.data().origin.is_java() {
                    continue;
                }
                classes += 1;
                ensure_members(c);
                let m = c.data().members.get().unwrap();
                for sym in m
                    .callables
                    .values()
                    .chain(m.static_callables.values())
                    .flatten()
                    .chain(m.constructors.iter())
                {
                    storage.enhanced(*sym, &[]);
                    members_count += 1;
                }
                stack.extend(m.classifiers.values().copied());
            }
            (classes, members_count)
        })
        .collect();
    let elapsed = start.elapsed();
    let (classes, members): (usize, usize) = counts.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    eprintln!(
        "JDK: {classes} Java classes, {members} members loaded + enhanced in {:.2?} ({:.0} classes/s, {:.0} members/s); {} model errors",
        elapsed,
        classes as f64 / elapsed.as_secs_f64(),
        members as f64 / elapsed.as_secs_f64(),
        s.facade.errors().len()
    );
    for e in s.facade.errors().iter().take(10) {
        eprintln!("  {e}");
    }
    assert!(classes > 10_000);
}

/// Builds the use-site member scope of every public top-level JDK class and processes every
/// callable name through it.
#[test]
#[ignore]
fn jdk_scopes_scale() {
    use rayon::prelude::*;
    let Some(s) = session(&[]) else { return };
    let ss = scopes::scope_session(&s);
    let jdk = jdk_image().unwrap();
    let cp = s.library.classpath().clone();
    let root_id = (0..cp.len() as u32).find(|i| cp.root_path(*i) == jdk.as_path()).unwrap();
    let root = cp.root(root_id).unwrap();
    let ids: Vec<ClassId> = root
        .files()
        .filter_map(|f| f.strip_suffix(".class"))
        .filter(|f| (f.starts_with("java/") || f.starts_with("javax/")) && !f.contains('$') && !f.ends_with("-info"))
        .map(|f| {
            let (package, name) = f.rsplit_once('/').unwrap();
            ClassId::top_level(ktrs_sema::name::FqName::parse(&package.replace('/', ".")), Name::new(name))
        })
        .collect();
    let start = std::time::Instant::now();
    let total: usize = ids
        .par_iter()
        .map(|id| {
            let Some(c) = s.session.class_symbol(*id) else { return 0 };
            if !c.data().origin.is_java() {
                return 0;
            }
            if std::env::var_os("KTRS_TRACE").is_some() {
                eprintln!("scope of {}", id.as_string());
            }
            let scope = ktrs_resolve::java::scopes::java_use_site_member_scope(ss, c);
            let mut n = 0;
            for name in scope.callable_names().clone() {
                if std::env::var_os("KTRS_TRACE").is_some() {
                    eprintln!("  {}", name.as_str());
                }
                scope.process_functions_by_name(name, &mut |_| n += 1);
                scope.process_properties_by_name(name, &mut |_| n += 1);
            }
            n
        })
        .sum();
    eprintln!(
        "JDK java.*/javax.* use-site scopes: {} classes, {total} members in {:.2?}",
        ids.len(),
        start.elapsed()
    );
}

/// Guava (JSpecify `@NullMarked`, JSR-305 `@CheckForNull`, `@ParametricNullness`).
#[test]
fn guava_nullability() {
    let Some(s) = session(&[
        jar("com.google.guava", "guava", "33.4.0-jre"),
        jar("com.google.code.findbugs", "jsr305", "3.0.2"),
        jar("org.jspecify", "jspecify", "1.0.0"),
    ]) else {
        return;
    };
    let ss = scopes::scope_session(&s);
    let statics = |class_id: &str, name: &str| -> Vec<String> {
        let c = class(&s, class_id);
        let scope = ktrs_resolve::java::scopes::java_static_callable_member_scope(ss, c).unwrap();
        let mut out = Vec::new();
        scope.process_functions_by_name(Name::new(name), &mut |f| out.push(render::render_callable(f)));
        out
    };
    let empty_to_null = statics("com/google/common/base/Strings", "emptyToNull");
    eprintln!("{empty_to_null:?}");
    assert_eq!(empty_to_null.len(), 1);
    assert!(empty_to_null[0].contains(": R|kotlin/String?|): R|kotlin/String?|"), "{empty_to_null:?}");
    let null_to_empty = statics("com/google/common/base/Strings", "nullToEmpty");
    eprintln!("{null_to_empty:?}");
    // `@ElementTypesAreNonnullByDefault` (a JSR-305 `@TypeQualifierDefault`) is warning-level by
    // default (`-Xjsr305=warn`): the return type stays flexible, enhanced for warnings only.
    assert!(
        null_to_empty[0].contains(": R|kotlin/String?|): R|ft<kotlin/String, kotlin/String?>|"),
        "{null_to_empty:?}"
    );
    let strings = class(&s, "com/google/common/base/Strings");
    let static_scope = ktrs_resolve::java::scopes::java_static_callable_member_scope(ss, strings).unwrap();
    let mut syms = Vec::new();
    static_scope.process_functions_by_name(Name::new("nullToEmpty"), &mut |f| syms.push(f));
    let warnings = enhanced_member_info(syms[0]).unwrap().warnings.as_ref().expect("enhanced for warnings");
    assert_eq!(render::render_type(warnings.return_type.unwrap()), "kotlin/String");
    let of = statics("com/google/common/collect/ImmutableList", "of");
    eprintln!("ImmutableList.of: {:?}", &of[..2]);
    let first_non_null = statics("com/google/common/base/MoreObjects", "firstNonNull");
    eprintln!("{first_non_null:?}");
    let opt = class(&s, "com/google/common/base/Optional");
    let scope = ktrs_resolve::java::scopes::java_use_site_member_scope(ss, opt);
    let mut or_null = Vec::new();
    scope.process_functions_by_name(Name::new("orNull"), &mut |f| or_null.push(render::render_callable(f)));
    eprintln!("Optional.orNull: {or_null:?}");
}
