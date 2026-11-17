//! Self-written regressions for smart casts from `==` (`processEqContractsBasedOnPrimitiveEquals`
//! with `computeEqualsOverrideContract`): `a == b` smart-casts `b` to the type of `a` when the
//! `equals` of the final class of `a` and of its superclasses is not overridden (String, enums,
//! plain final classes; not data classes or open classes). kotlinc 2.4.21 positions and messages.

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
fn equality_smart_casts() {
    let source = r#"package eq

class Token(val text: String)
data class Point(val x: Int)
enum class Color { RED; fun hex() = "red" }
open class Base { fun base() = 0 }

fun string(input: Any): Int {
    if ("" == input) return input.length
    return 0
}

fun token(expected: Token, actual: Any): String {
    if (expected == actual) return actual.text
    return ""
}

fun color(actual: Any?): String {
    if (Color.RED == actual) return actual.hex()
    return ""
}

fun point(expected: Point, actual: Any) = if (expected == actual) actual.x else 0
fun base(expected: Base, actual: Any) = if (expected == actual) actual.base() else 0
fun reversed(expected: Token, actual: Any) = if (actual == expected) actual.text else ""
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![
        (23, 74, "Unresolved reference 'x' on receiver of type 'Any'.".into()),
        (24, 72, "Unresolved reference 'base' on receiver of type 'Any'.".into()),
        (25, 77, "Unresolved reference 'text' on receiver of type 'Any'.".into()),
    ]);
}
