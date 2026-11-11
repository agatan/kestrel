//! Self-written regressions for FirThrowExpressionTypeChecker and FirCatchParameterChecker.
//! kotlinc 2.4.21 positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `source` as kotlinc 2.4.21 reports them: (line, column, message).
fn errors(source: &str) -> Vec<(usize, usize, String)> {
    let mut language = LanguageVersionSettings::default();
    language.language_version = ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 4 };
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..Default::default() };
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = settings.range(&d, &project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args).lines().next().unwrap_or("").to_string())
        })
        .collect();
    errors.sort();
    errors.dedup();
    errors
}

fn expected(rows: &[(usize, usize, &str)]) -> Vec<(usize, usize, String)> {
    rows.iter().map(|(line, column, message)| (*line, *column, message.to_string())).collect()
}

#[test]
fn thrown_values_and_catch_parameters() {
    let source = r#"package throw1

class ParseError(val line: Int)
class MyEx : Exception()
typealias Err = IllegalStateException
fun <T : Throwable> rethrow(t: T): Nothing = throw t
inline fun <reified E : Throwable> tryCatch(block: () -> Unit) { try { block() } catch (e: E) { } }
fun <E : Throwable> tryCatch2(block: () -> Unit) { try { block() } catch (e: E) { } }

fun f(e: RuntimeException, s: String?, any: Any, n: Nothing?) {
    try { } catch (e: ParseError) { }
    try { } catch (e: String) { }
    try { } catch (e: MyEx) { } catch (e: Err) { } catch (e: Throwable) { } finally { }
    try { } catch (val e: Exception) { }
    try { } catch (e: Exception = Exception()) { }
    try { } catch (e: Throwable?) { }
    try { } catch (e: Nothing) { }
    try { } catch (e: List<String>) { }
    if (s == null) throw "string"
    if (s == "a") throw ParseError(1)
    if (s == "b") throw e.cause
    if (s == "c") throw e.cause!!
    if (s == "d") throw e.cause ?: e
    if (s == "e") throw any
    if (s == "f") throw any as Throwable
    if (any is Throwable) throw any
    if (s == "g") throw null
    if (s == "h") throw n
    if (s == "i") throw Err("x")
    if (s == "k") throw MyEx()
    throw TODO()
}
"#;
    assert_eq!(errors(source), expected(&[
        (8, 75, "Non-reified type parameters cannot be used by catch parameters."),
        (11, 20, "Throwable type mismatch: actual type is 'ParseError'."),
        (12, 20, "Throwable type mismatch: actual type is 'String'."),
        (14, 20, "'val' on catch parameter is prohibited."),
        (15, 20, "Catch clause parameter cannot have a default value."),
        (16, 20, "Throwable type mismatch: actual type is 'Throwable?'."),
        (17, 20, "Throwable type mismatch: actual type is 'Nothing'."),
        (18, 20, "Throwable type mismatch: actual type is 'List<String>'."),
        (19, 26, "Type mismatch: inferred type is 'String', but 'Throwable' was expected."),
        (20, 25, "Type mismatch: inferred type is 'ParseError', but 'Throwable' was expected."),
        (21, 25, "Type mismatch: inferred type is 'Throwable?', but 'Throwable' was expected."),
        (24, 25, "Type mismatch: inferred type is 'Any', but 'Throwable' was expected."),
        (27, 25, "Type mismatch: inferred type is 'Nothing?', but 'Throwable' was expected."),
        (28, 25, "Type mismatch: inferred type is 'Nothing?', but 'Throwable' was expected."),
    ]));
}
