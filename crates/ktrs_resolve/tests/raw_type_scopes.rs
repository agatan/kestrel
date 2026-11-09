//! Self-written regressions for member scopes of raw Java types (`ConeRawScopeSubstitutor`): every
//! member type of a raw receiver is erased, including generic types that do not mention the
//! class's type parameters, and members returning the class again stay raw. Also checks that a
//! dependency module's Java sources are visible (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;

const BOX: &str = r#"package sample;
import java.util.*;
public class Box<T> {
    public List<T> items;
    public void put(T item, List<Map<Integer, T>> extra) {}
    public Box<List<T>> nested() { return null; }
    public static Box rawBox() { return null; }
}
"#;

const USE: &str = r#"import sample.Box
val names: List<String> = listOf()
fun use() {
    val box = Box.rawBox()
    box.items = names
    box.put("", names)
    val inner = box.nested()
    inner.put("", null)
    inner.items = names
}
"#;

fn errors(modules: &[MemoryModule]) -> Vec<String> {
    let classpath = [stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")];
    let project = build(modules, &classpath).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    project.diagnostics.into_iter().map(|(d, _)| format!("{} {:?}", d.factory, d.args)).collect()
}

fn module(name: &str, files: Vec<(&str, &str)>, dependencies: Vec<usize>) -> MemoryModule {
    MemoryModule {
        name: name.into(),
        files: files.into_iter().map(|(n, t)| (n.to_string(), t.to_string())).collect(),
        dependencies,
        friends: vec![],
        language: LanguageVersionSettings::default(),
    }
}

#[test]
fn raw_receivers_erase_member_types() {
    assert_eq!(errors(&[module("app", vec![("sample/Box.java", BOX), ("use.kt", USE)], vec![])]), Vec::<String>::new());
}

#[test]
fn java_sources_of_dependency_modules_are_visible() {
    let modules = [module("lib", vec![("sample/Box.java", BOX)], vec![]), module("app", vec![("use.kt", USE)], vec![0])];
    assert_eq!(errors(&modules), Vec::<String>::new());
}
