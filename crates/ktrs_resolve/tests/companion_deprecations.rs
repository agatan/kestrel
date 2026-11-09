//! Self-written regressions for deprecated companion objects used through their class
//! (`FirDeprecatedQualifierChecker` with `resolvedToCompanionObject`): the class name is a value
//! of the companion only where the companion is a receiver of the call; qualifiers that are not
//! used as expressions (`markNotUsedAsExpression`: nested classes, `::class`, the companion named
//! explicitly) are not reported.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (factory, line, token) of every deprecation diagnostic.
fn deprecations(source: &str) -> Vec<(&'static str, usize, String)> {
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    check_files(
        project.phase,
        &|f| &project.trees[f.idx()],
        &[FileId::new(0)],
        &|_| &settings,
        project.diagnostics.into_iter().map(|(d, _)| d).collect(),
    )
    .into_iter()
    .filter(|d| d.factory.starts_with("DEPRECATION"))
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        let line = source[..start as usize].lines().count();
        (d.factory, line, source[start as usize..end as usize].to_string())
    })
    .collect()
}

#[test]
fn deprecated_companion_is_reported_where_the_class_name_stands_for_it() {
    let source = r#"class Owner {
    @Deprecated("old companion")
    companion object {
        fun create() {}
        const val LIMIT = 1
    }
    class Nested
}
fun use() {
    Owner.create()
    Owner.LIMIT
    Owner.Companion.create()
    val value = Owner
    Owner.Nested()
    Owner::class
    Owner.Companion::class
    Owner::toString
}
"#;
    assert_eq!(
        deprecations(source),
        vec![
            ("DEPRECATION", 10, "Owner".to_string()),
            ("DEPRECATION", 11, "Owner".to_string()),
            ("DEPRECATION", 12, "Companion".to_string()),
            ("DEPRECATION", 13, "Owner".to_string()),
            ("DEPRECATION", 16, "Companion".to_string()),
        ]
    );
}

#[test]
fn deprecated_class_is_reported_once_with_its_companion() {
    let source = r#"@Deprecated("old class")
class Legacy {
    companion object {
        fun create() {}
    }
}
fun use() {
    Legacy.create()
    Legacy.Companion.create()
}
"#;
    assert_eq!(deprecations(source), vec![("DEPRECATION", 8, "Legacy".to_string()), ("DEPRECATION", 9, "Legacy".to_string())]);
}
