//! Self-written regressions for explicit backing fields (`val items: List<T> field = ...`,
//! stable since 2.4): inside the field's visibility the property is smart-cast to the field type
//! (`processBackingFieldAccess`), also in functions with implicit return types (the field's
//! implicit type is resolved on demand), not in public-API inline functions; the field
//! initializer sees the primary constructor parameters. kotlinc 2.4.21 positions and messages.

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
fn explicit_backing_field_smart_casts() {
    let source = r#"package repo

class Repo(initial: List<String>) {
    val items: List<String>
        field = initial.toMutableList()

    val count: Number
        field = 0

    fun add(s: String) {
        items.add(s)
    }
    fun addAll(s: List<String>) = items.addAll(s)
    fun next(): Int = count.inc()
    private inline fun privateInline() = items.add("p")
    inline fun publicInline() = items.add("q")
}

val log: List<String>
    field = mutableListOf()

fun record(s: String) = log.add(s)

fun outside(r: Repo) {
    r.items.add("x")
}
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![
        (16, 39, "Unresolved reference 'add' on receiver of type 'List<String>'.".into()),
        (25, 13, "Unresolved reference 'add' on receiver of type 'List<String>'.".into()),
    ]);
}
