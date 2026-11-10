//! Self-written regressions for syntax errors (`SYNTAX` on the parser's error elements;
//! positions and messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn syntax_errors(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.factory == "SYNTAX")
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("a syntax error always has a position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    errors
}

#[test]
fn syntax_errors_are_reported_after_the_preceding_token() {
    let source = r#"package mini

fun ok(): Int = 1

fun broken( {
    val x = 
}

fun tryIt() {
    try { }
    val y = (1 +
}
class C {
    fun f() { val x = 1 }
"#;
    let e = |l: usize, c: usize, m: &str| (l, c, format!("Syntax error: {m}."));
    assert_eq!(
        syntax_errors(source),
        [
            e(5, 12, "Expecting ')'"),
            e(6, 12, "Expecting an expression"),
            e(10, 12, "Expecting 'catch' or 'finally'"),
            e(11, 17, "Expecting an element"),
            e(14, 26, "Missing '}"),
        ]
    );
}

#[test]
fn valid_code_has_no_syntax_errors() {
    let source = r#"package mini

@Target(AnnotationTarget.TYPE) annotation class A

class Box<out T>(val value: T) {
    operator fun <R> invoke(f: (T) -> R): R = f(value)
}

fun <T : Comparable<T>> max(a: T, b: T): T = if (a > b) a else b

fun labels(xs: List<Int?>): Int {
    var sum = 0
    outer@ for (x in xs) {
        val v = x ?: continue@outer
        when {
            v < 0 -> break@outer
            v in 1..9 || v == 42 -> sum += v
            else -> sum -= v
        }
    }
    val f: (Int) -> @A Int = { it * 2 }
    return xs.filterNotNull().fold(sum) { acc, x -> acc + f(x) }
}

val text = """
    ${labels(listOf(1, null))} and ${'$'}
""".trimIndent()
"#;
    assert_eq!(syntax_errors(source), []);
}
