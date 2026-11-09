//! Java interop checked against the JDK: accessor implementations of inherited Kotlin
//! properties, Java deprecations.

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
    checked_with(source, extra, only, DiagnosticSettings::default())
}

fn checked_with(source: &str, extra: &[(&str, &str)], only: &[&str], settings: DiagnosticSettings) -> Vec<String> {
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
    check_files(project.phase, &|file| &project.trees[file.idx()], &[FileId::new(0)], &|_| &settings,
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

#[test]
fn deprecated_java_enum_entries_depend_on_compiler_version() {
    let java = [("E.java", "public enum E { A, @Deprecated B }")];
    let source = "fun g() = E.B\nfun f(e: E) = when (e) { E.A -> 1; E.B -> 2 }\n";
    let d = checked(source, &java, &["DEPRECATION"]);
    assert_eq!(d.len(), 2, "{d:?}");
    // Java enum entries get deprecations since 2.4 (`FirJavaFacade`).
    let settings = DiagnosticSettings { compiler_version: Some((2, 3, 21)), ..DiagnosticSettings::default() };
    let d = checked_with(source, &java, &["DEPRECATION"], settings);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn deprecated_java_accessors_through_synthetic_properties() {
    let java = [("B.java", "public class B { @Deprecated public int getX() { return 1; } public void setX(int v) {} public int getY() { return 1; } @Deprecated public void setY(int v) {} }")];
    let d = checked("fun f(b: B) { b.x; b.x = 1; b.y; b.y = 2 }\n", &java, &["DEPRECATION"]);
    assert_eq!(d.len(), 2, "{d:?}");
}

#[test]
fn abstract_java_getter_of_another_supertype_does_not_implement_the_property() {
    let result = diagnostics("interface HasCount { val count: Int }\nclass Concrete : Adapter()", &[
        ("Parent.java", "public abstract class Parent { public abstract int getCount(); }"),
        ("Adapter.java", "public abstract class Adapter extends Parent implements HasCount {}"),
    ]);
    // The intersection of `HasCount.count` and the abstract `Parent.getCount` stays abstract
    // (kotlinc 2.3.21: "does not implement abstract base class member: val count: Int").
    assert_eq!(result, vec![r#"ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED ["Class 'Concrete'", "member:\nval count: Int"]"#]);
}
