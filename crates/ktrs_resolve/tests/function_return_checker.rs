//! Self-written regressions for FirFunctionReturnChecker (NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY;
//! positions of kotlinc 2.4.21). Functions that never reach the end of their body (jumps on all
//! paths, `Nothing` calls, endless loops), `Unit` functions, lambdas and constructors are part of
//! the source and must not be reported.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &["NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY"];

/// (line, column, message) of the diagnostics of [`FACTORIES`] in `source`, without repetitions
/// (kotlinc prints a repeated message once).
fn reported(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut found: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| FACTORIES.contains(&d.factory))
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

#[test]
fn missing_returns() {
    let source = r#"package probe

fun a(): Int {
}

fun b(flag: Boolean): Int {
    if (flag) return 1
}

fun c(flag: Boolean): Int {
    if (flag) return 1 else return 2
}

fun d(flag: Boolean): Int {
    when (flag) {
        true -> return 1
        false -> return 2
    }
}

fun e(): Int {
    throw IllegalStateException()
}

fun f(): Int {
    while (true) {
    }
}

fun g(): Int {
    TODO()
}

fun h(): Unit {
}

fun i() {
}

fun j(): Nothing {
}

fun k(x: Int?): Int {
    x ?: return 1
}

fun l(): Int {
    try {
        return 1
    } finally {
    }
}

fun m(): Int {
    try {
        return 1
    } catch (e: Exception) {
    }
}

fun n(): Int {
    for (i in 0..1) {
        return i
    }
}

fun o(): Int {
    do {
        return 1
    } while (true)
}

val p: Int
    get() {
    }

val q: Int
    get() {
        return 1
    }

var r: Int
    get() = 1
    set(value) {
    }

class C {
    fun m(): String {
    }
    val v: Int
        get() {
            if (true) return 1
        }
    constructor() {
    }
    val lam = fun(): Int {
    }
    val lam2 = fun(): Int {
        return 1
    }
    val lam3: () -> Int = {
    }
    fun local(): Int {
        fun inner(): Int {
        }
        return inner()
    }
}

typealias U = Unit
fun aliased(): U {
}

fun exit(): Int {
    kotlin.system.exitProcess(1)
}

fun labeled(): Int {
    run {
        return 1
    }
}

fun labeled2(): Int {
    listOf(1).forEach {
        return 1
    }
}

fun <T> generic(): T {
}

abstract class Abs {
    abstract fun f(): Int
}

interface Itf {
    fun f(): Int
    fun g(): Int {
    }
}

fun expression(): Int = 1

suspend fun susp(): Int {
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (4, 1, "Missing return statement."),
        (8, 1, "Missing return statement."),
        (41, 1, "Missing return statement."),
        (45, 1, "Missing return statement."),
        (59, 1, "Missing return statement."),
        (65, 1, "Missing return statement."),
        (75, 5, "Missing return statement."),
        (89, 5, "Missing return statement."),
        (93, 9, "Missing return statement."),
        (97, 5, "Missing return statement."),
        (105, 9, "Missing return statement."),
        (128, 1, "Missing return statement."),
        (131, 1, "Missing return statement."),
        (140, 5, "Missing return statement."),
        (146, 1, "Missing return statement."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}
