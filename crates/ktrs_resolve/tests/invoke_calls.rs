//! Calls of function-typed values: `f()(x)`, `x.f()(y)`, member extension `invoke`.

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule, ResolvedProject};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(source: &str) -> ResolvedProject {
    let mut classpath: Vec<_> = stdlib_jar().into_iter().collect();
    let home = std::env::var_os("JAVA_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| {
        let output = std::process::Command::new("/usr/libexec/java_home").output().expect("find JDK");
        assert!(output.status.success(), "java_home failed");
        std::path::PathBuf::from(String::from_utf8(output.stdout).expect("JDK path UTF-8").trim())
    });
    classpath.push(home.join("lib/modules"));
    let module = MemoryModule {
        name: "sample".into(),
        files: vec![("sample.kt".into(), source.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    let project = build(&[module], &classpath).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    project
}

fn assert_no_diagnostics(source: &str) {
    let project = resolve(source);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}

#[test]
fn invoke_of_extension_call_result() {
    assert_no_diagnostics(r#"
class Input(val name: String)
fun Input.make(): (List<String>) -> String = { it.joinToString() + name }
fun sample(input: Input): String = input.make()(emptyList())
"#);
}

#[test]
fn receiver_moved_into_non_extension_invoke_is_not_allowed() {
    let project = resolve(r#"
fun sample(f: (Int) -> Int, g: Int.() -> Int): Int = 1.(g)() + 1.(f)()
"#);
    let factories: Vec<_> = project.diagnostics.iter().map(|(d, _)| d.factory).collect();
    assert_eq!(factories, vec!["NO_RECEIVER_ALLOWED"], "{:?}", project.diagnostics);
}

#[test]
fn sam_constructor_of_comparator_with_type_argument() {
    assert_no_diagnostics(r#"
class Item(val rank: Int)
private fun byRank() = Comparator<Item> { a, b -> a.rank.compareTo(b.rank) }
fun sorted(items: List<Item>): List<Item> = items.sortedWith(byRank())
"#);
}

#[test]
fn sam_constructor_of_type_alias_with_expected_type() { assert_no_diagnostics("val c: Comparator<String> = Comparator { a, b -> a.length - b.length }\n"); }
#[test]
fn sam_constructor_of_java_interface_with_type_argument() { assert_no_diagnostics("val c = java.util.Comparator<String> { a, b -> a.length - b.length }\n"); }
#[test]
fn sam_constructor_of_type_alias_with_type_argument() { assert_no_diagnostics("val c = Comparator<String> { a, b -> a.length - b.length }\n"); }
#[test]
fn sam_constructor_of_java_interface() { assert_no_diagnostics("val r = Runnable { }\n"); }
#[test]
fn sam_constructor_of_kotlin_fun_interface_alias() { assert_no_diagnostics("fun interface Cmp<T> { fun cmp(a: T, b: T): Int }\ntypealias C<T> = Cmp<T>\nval c = C<String> { a, b -> a.length - b.length }\n"); }
