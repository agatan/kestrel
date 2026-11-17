//! Behaviour of projects on Kotlin 2.3 (language version 2.3, the default of kotlinc 2.3.x) that
//! the 2.4.21 baseline of the everyday corpus cannot show. Expectations are kotlinc 2.3.20's.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;
use ktrs_sema::typesystem::LanguageVersion;

/// `factory line:col` of the diagnostics of `sample.kt` under `language`.
fn diagnostics(source: &str, language: LanguageVersionSettings) -> Vec<String> {
    let classpath = vec![stdlib_jar().expect("kotlin-stdlib is required")];
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language }],
        &classpath,
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 3, 20)), ..DiagnosticSettings::default() };
    let tree = &project.trees[0];
    check_files(project.phase, &|file| &project.trees[file.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .map(|d| {
            let (start, _) = d.range(tree).expect("a positioned diagnostic");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            format!("{} {}:{}", d.factory, source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1)
        })
        .collect()
}

fn version(minor: u8) -> LanguageVersionSettings {
    LanguageVersionSettings { language_version: LanguageVersion { major: 2, minor }, ..LanguageVersionSettings::default() }
}

#[test]
fn smart_cast_on_property_of_star_projected_local() {
    // Without CacheLocalVariableScopes (2.4) every access of `c.table` captures `Column<*>` anew;
    // the data flow variable is still the one of the declaration of `table`.
    let source = "open class Table\nclass Sub : Table() { val x: Int = 1 }\nclass Column<T>(val table: Table)\n\
                  fun f(c: Column<*>): Int = if (c.table is Sub) c.table.x else 0\n\
                  fun g(e: Any?): Int { val c = e as? Column<*>; return if (c != null && c.table is Sub) run { c.table.x } else 0 }\n";
    assert_eq!(diagnostics(source, version(3)), Vec::<String>::new());
}

#[test]
fn annotation_on_constructor_property_warns_about_the_new_default_target() {
    let source = "annotation class Plain\n\
                  @Target(AnnotationTarget.FIELD, AnnotationTarget.VALUE_PARAMETER) annotation class OnField\n\
                  @Target(AnnotationTarget.PROPERTY) annotation class OnProperty\n\
                  class C(@Plain val a: Int, @OnField val b: Int, @OnProperty val c: Int, @param:Plain val d: Int, @Plain e: Int, @Suppress(\"x\") val f: Int)\n";
    // kotlinc 2.3.20: "will also be applied to property" (`@Plain`) and "to field" (`@OnField`);
    // `@OnProperty` is not applicable to the parameter and moves to the property.
    assert_eq!(
        diagnostics(source, version(3)),
        vec!["ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD 4:9", "ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD 4:28"]
    );
    // PropertyParamAnnotationDefaultTargetMode (2.4) applies them to both.
    assert_eq!(diagnostics(source, version(4)), Vec::<String>::new());
    let mut first_only = version(3);
    first_only.explicit_features.insert("AnnotationDefaultTargetMigrationWarning".into(), false);
    assert_eq!(diagnostics(source, first_only), Vec::<String>::new());
}
