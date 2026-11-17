//! Self-written regressions: a property with an implicit type whose custom setter refers to a
//! declaration whose implicit type needs the property (the setter body is not resolved while the
//! type is computed: `mayResolveSetter`), and the smart cast of `names[0] == other` on a captured
//! `out String` element type. kotlinc 2.4.21 accepts both.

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
fn implicit_type_accessors() {
    let source = r#"package grid

class DrawableGrid(var isEnabled: Boolean)

class Panel {
    private val drawableGrid = createDrawableGrid()

    private var useAll = false
        set(value) {
            field = value
            drawableGrid.isEnabled = !value
        }

    private fun createDrawableGrid() = DrawableGrid(false).apply {
        isEnabled = !useAll
    }
}

fun firstEquals(vararg names: String, other: Any?): Int {
    if (names[0] == other) return other.length
    return 0
}
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![]);
}
