//! Regression coverage for generic success and failure lambda argument types.

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(source: &str) -> ktrs_resolve::harness::ResolvedProject {
    let mut classpath: Vec<_> = stdlib_jar().into_iter().collect();
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let modules = std::path::PathBuf::from(home).join("lib/modules");
        if modules.exists() {
            classpath.push(modules);
        }
    }
    let module = MemoryModule {
        name: "sample".into(),
        files: vec![("sample.kt".into(), source.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    build(&[module], &classpath).resolve_all()
}

#[test]
fn generic_result_fold_keeps_success_and_failure_parameter_types() {
    let project = resolve(
        r#"
        fun prepare() {
            run { 0 }
            run { 0 }
            run { 0 }
            run { 0 }
        }
        inline fun <T> evaluate(action: () -> T, describe: (Throwable) -> String): T {
            runCatching { action() }.fold(
                { return it },
                { throw IllegalStateException(describe(it)) },
            )
        }
        "#,
    );
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
}
