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
    Some(LibrarySession::new(cp, None, LibraryOptions::default(), JavaLanguageSettings::default(), Vec::new()))
}

fn class(s: &LibrarySession, id: &str) -> ClassSymbol {
    s.session.class_symbol(ClassId::from_string(id)).unwrap_or_else(|| panic!("{id} not found: {:?}", s.facade.errors()))
}

fn members(c: ClassSymbol, name: &str) -> Vec<CallableSymbol> {
    ensure_members(c);
    let m = c.data().members.get().unwrap();
    let n = Name::new(name);
    m.callables.get(&n).into_iter().chain(m.static_callables.get(&n)).flatten().copied().collect()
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
    eprintln!("Comparator<T> bound: {:?}", tp.data().bounds.get().map(|b| b.iter().map(|t| render::render_type(*t)).collect::<Vec<_>>()));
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
