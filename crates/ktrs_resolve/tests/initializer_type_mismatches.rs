//! Self-written regressions for INITIALIZER_TYPE_MISMATCH / ASSIGNMENT_TYPE_MISMATCH: the
//! position kotlinc 2.4.21 reports them at (`VARIABLE_INITIALIZER` marks the `=`, or the type
//! of a loop parameter, before 2.5) and default values of parameters
//! (FirValueParameterDefaultValueTypeMismatchChecker). kotlinc 2.4.21 positions and messages.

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
fn initializers_and_default_values_of_other_types() {
    let source = r#"package init1

class Repo { fun save(n: String) {} ; val name: String = "" ; fun count(): Number = 1 }
val top: Int = "s"
val topCall: List<String> = listOf("a", null)
val topRef: Int = Repo().name
class C(val a: Int = "x", var b: String = 1, c: List<Int> = listOf("a")) {
    val p: Int = Repo().name
    var q: String = Repo().count()
    val r: Int = this.toString()
    constructor(z: Long = "") : this(1, "", listOf())
}
fun page(items: List<String>, offset: Int = 0, limit: Int = "20", f: () -> Int = { "s" }, g: Int = Repo().name, h: Long = 1, i: Double = 1): List<String> = items
fun locals(repo: Repo) {
    val a: Int = repo.name
    val b: Int = repo.count()
    val c: String = repo.save("x")
    val d: Int = "literal"
    val e: Int = if (true) "a" else "b"
    val f: Int = repo
    val g: Int = ::locals
    val h: Int = repo::name
    val i: Int = arrayOf(1)[0].toString()
    val j: Int = this@locals
    var k: Int = 1
    k = "x"
    k = repo.name
    k += "s"
    for (x: String in listOf(1)) {}
    fun inner(p: Int = "d") {}
}
fun <T> generic(x: T? = null, y: List<T> = emptyList(), z: Comparator<T>? = null, w: (T) -> Unit = {}, v: Array<out String> = arrayOf(), vararg rest: Int = intArrayOf()) {}
"#;
    assert_eq!(errors(source), expected(&[
        (4, 14, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (5, 27, "Initializer type mismatch: expected 'List<String>', actual 'List<String?>'."),
        (6, 17, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (7, 20, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (7, 41, "Initializer type mismatch: expected 'String', actual 'Int'."),
        (7, 59, "Initializer type mismatch: expected 'List<Int>', actual 'List<String>'."),
        (8, 16, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (9, 19, "Initializer type mismatch: expected 'String', actual 'Number'."),
        (10, 16, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (11, 25, "Initializer type mismatch: expected 'Long', actual 'String'."),
        (13, 59, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (13, 84, "Return type mismatch: expected 'Int', actual 'String'."),
        (13, 98, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (13, 136, "Initializer type mismatch: expected 'Double', actual 'Int'."),
        (15, 16, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (16, 16, "Initializer type mismatch: expected 'Int', actual 'Number'."),
        (17, 19, "Initializer type mismatch: expected 'String', actual 'Unit'."),
        (18, 16, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (19, 16, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (20, 16, "Initializer type mismatch: expected 'Int', actual 'Repo'."),
        (21, 16, "Initializer type mismatch: expected 'Int', actual 'KFunction1<Repo, Unit>'."),
        (22, 16, "Initializer type mismatch: expected 'Int', actual 'KProperty0<String>'."),
        (23, 16, "Initializer type mismatch: expected 'Int', actual 'String'."),
        (24, 22, "Unresolved label."),
        (26, 7, "Assignment type mismatch: actual type is 'String', but 'Int' was expected."),
        (27, 7, "Assignment type mismatch: actual type is 'String', but 'Int' was expected."),
        (28, 7, "Assignment type mismatch: actual type is 'String', but 'Int' was expected."),
        (29, 13, "Initializer type mismatch: expected 'String', actual 'Int'."),
        (30, 22, "Initializer type mismatch: expected 'Int', actual 'String'."),
    ]));
}

/// An `inner` type alias captures the type parameters of its outer classes
/// (`appendOuterTypeParameters`): `C<String>.P2` and `P2` in a subclass of `C<Int>` expand with
/// the outer arguments substituted.
#[test]
fn inner_type_alias_expands_with_outer_arguments() {
    let source = r#"package inner1

class Pair<T1, T2>(val x1: T1, val x2: T2)
open class C<T> {
    inner typealias P2 = Pair<T, Int>
}
val good: C<String>.P2 = Pair("", 1)
val bad: C<String>.P2 = Pair(1, 1)
class D : C<Int>() {
    val inherited: P2 = Pair(1, 1)
    val wrong: P2 = Pair("", 1)
}
"#;
    assert_eq!(errors(source), expected(&[
        (5, 5, "Modifier 'inner' is not applicable to 'typealias'."),
        (8, 23, "Initializer type mismatch: expected 'Pair<String, Int>', actual 'Pair<Int, Int>'."),
        (11, 19, "Initializer type mismatch: expected 'Pair<Int, Int>', actual 'Pair<String, Int>'."),
    ]));
}
