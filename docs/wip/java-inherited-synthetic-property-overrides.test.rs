//! Java accessor implementations of inherited Kotlin properties.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn diagnostics(source: &str, extra: &[(&str, &str)]) -> Vec<String> {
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
        .into_iter().filter(|diagnostic| matches!(diagnostic.factory,
            "ABSTRACT_MEMBER_NOT_IMPLEMENTED" | "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED"))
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
fn inherited_abstract_java_getter_remains_abstract() {
    let result = diagnostics("interface HasCount { val count: Int }\nclass Concrete : Adapter()", &[
        ("Parent.java", "public abstract class Parent { public abstract int getCount(); }"),
        ("Adapter.java", "public abstract class Adapter extends Parent implements HasCount {}"),
    ]);
    assert!(result.iter().any(|diagnostic| diagnostic.starts_with("ABSTRACT_MEMBER_NOT_IMPLEMENTED")), "{result:?}");
}
