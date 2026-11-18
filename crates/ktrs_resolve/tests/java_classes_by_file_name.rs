//! Self-written regression: a top-level Java class is found through the file named after it.
//! kotlinc looks a class of a Java source root up as `<Name>.java` in its package directory
//! (KotlinCliJavaFileManager), so a class declared in a file of another name does not exist for
//! Kotlin code nor for the Java signatures Kotlin reads (KT-4455). Checked with kotlinc 2.4.21 and
//! `-Xjava-source-roots=<dir>`, the way Gradle passes Java sources: the expectations below are its
//! output. (With the Java file given as a source file argument kotlinc finds the class; the
//! everyday corpus is generated that way and cannot hold this case.)

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `a.kt` (the first file) as (line, column, message).
fn errors(files: &[(&str, &str)]) -> Vec<(usize, usize, String)> {
    let source = files[0].1;
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect(),
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    errors
}

#[test]
fn java_class_declared_in_a_file_of_another_name_is_not_found() {
    let files = [("a.kt", r#"fun main(x: A) {
    x.b().bar()
    B().bar()
    A().b()
}
"#), ("A.java", r#"public class A {
    public B b() { return new B(); }
}
class B { public void bar() {} }
"#)];
    assert_eq!(
        errors(&files),
        vec![
            (2, 7, "Cannot access class 'B'. Check your module classpath for missing or conflicting dependencies.".to_string()),
            (2, 11, "Unresolved reference 'bar' on receiver of type 'B'.".to_string()),
            (3, 5, "Unresolved reference 'B'.".to_string()),
            (4, 9, "Cannot access class 'B'. Check your module classpath for missing or conflicting dependencies.".to_string()),
        ]
    );
}

/// The valid look-alikes: the class has a file of its own, or is nested in the class of the file.
#[test]
fn java_classes_of_their_own_files_and_nested_classes_are_found() {
    let files = [("a.kt", r#"fun main(x: A) {
    x.b().bar()
    B().bar()
    x.nested().baz()
    A.Nested().baz()
}
"#), ("A.java", r#"public class A {
    public B b() { return new B(); }
    public Nested nested() { return new Nested(); }
    public static class Nested { public void baz() {} }
}
"#), ("B.java", r#"class B { public void bar() {} }
"#)];
    assert_eq!(errors(&files), vec![]);
}
