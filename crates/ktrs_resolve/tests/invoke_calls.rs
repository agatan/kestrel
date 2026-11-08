//! Calls of function-typed values: `f()(x)`, `x.f()(y)`, member extension `invoke`.

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule, ResolvedProject};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(source: &str) -> ResolvedProject {
    let classpath: Vec<_> = stdlib_jar().into_iter().collect();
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
