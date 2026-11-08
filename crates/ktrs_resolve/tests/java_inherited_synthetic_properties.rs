//! Java accessor implementations of inherited Kotlin properties.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn diagnostics(source: &str, extra: &[(&str, &str)]) -> Vec<String> {
    checked(source, extra, &["ABSTRACT_MEMBER_NOT_IMPLEMENTED", "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED"])
}

fn diagnostics_all(source: &str, extra: &[(&str, &str)]) -> Vec<String> {
    checked(source, extra, &[])
}

/// Checker diagnostics of `sample.kt` (only `only` factories when non-empty).
fn checked(source: &str, extra: &[(&str, &str)], only: &[&str]) -> Vec<String> {
    let mut classpath = vec![stdlib_jar().expect("kotlin-stdlib is required")];
    let home = std::env::var_os("JAVA_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| {
        let output = std::process::Command::new("/usr/libexec/java_home").output().expect("find JDK");
        assert!(output.status.success(), "java_home failed");
        std::path::PathBuf::from(String::from_utf8(output.stdout).expect("JDK path UTF-8").trim())
    });
    classpath.push(home.join("lib/modules"));
    let mut files = vec![("sample.kt".into(), source.into())];
    files.extend(extra.iter().map(|(name, text)| ((*name).into(), (*text).into())));
    let project = build(&[MemoryModule {
        name: "sample".into(), files, dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default(),
    }], &classpath).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    check_files(project.phase, &|file| &project.trees[file.idx()], &[FileId(0)], &|_| &settings,
        project.diagnostics.into_iter().map(|(diagnostic, _)| diagnostic).collect())
        .into_iter().filter(|diagnostic| only.is_empty() || only.contains(&diagnostic.factory))
        .map(|diagnostic| format!("{} {:?}", diagnostic.factory, diagnostic.args)).collect()
}

#[test]
fn concrete_map_subclass_inherits_special_java_getters() {
    assert!(diagnostics("class Bag<T> : HashMap<String, T>()", &[]).is_empty());
}

#[test]
fn java_property_implementation_can_come_from_another_supertype() {
    let result = diagnostics("interface HasCount { val count: Int }\nclass Concrete : Adapter()", &[
        ("Parent.java", "public class Parent { public int getCount() { return 1; } }"),
        ("Adapter.java", "public class Adapter extends Parent implements HasCount {}"),
    ]);
    assert!(result.is_empty(), "{result:?}");
}

#[test]
fn throwable_message_with_java_interface_getter() {
    let source = "class MyAbort : Abort(\"x\")\nfun f(e: MyAbort): String? = e.message\nfun g(e: Abort): String? = e.message\n";
    let classpath_result = diagnostics_all(source, &[
        ("Err.java", "public interface Err { String getMessage(); }"),
        ("Abort.java", "public class Abort extends RuntimeException implements Err { public Abort(String m) { super(m); } }"),
    ]);
    assert!(classpath_result.is_empty(), "{classpath_result:?}");
}

#[test]
fn throws_annotation_from_default_imports_is_not_ambiguous() {
    let d = diagnostics_all("@Throws(IllegalStateException::class)\nfun f() {}\n", &[]);
    assert!(d.is_empty(), "{d:?}");
}
