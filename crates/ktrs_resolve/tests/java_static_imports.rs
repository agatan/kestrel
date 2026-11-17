//! Self-written regression: an explicit import of a Java static member through a subclass
//! that inherits it (`import pkg.Foo.PUB` with `PUB` declared in `Foo`'s superclass) resolves
//! through the class's static scope, inherited statics included. kotlinc 2.4.21 accepts it.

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
fn import_of_inherited_java_statics() {
    let files = [("a.kt", r#"import pkg.Foo.PUB
import pkg.Foo.pubFun

fun test(): Int {
    pubFun()
    return PUB + pkg.Foo.PUB
}
"#), ("PubBase.java", r#"package pkg;

public class PubBase {
    public static final int PUB = 1;
    public static void pubFun() {}
}
"#), ("Foo.java", r#"package pkg;

public class Foo extends PubBase {}
"#)];
    assert_eq!(errors(&files), vec![]);
}
