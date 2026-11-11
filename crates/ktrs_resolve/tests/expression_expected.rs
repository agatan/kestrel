//! Self-written regressions for statements where an expression is required (positions and
//! messages of kotlinc 2.4.21, the same for 2.3.21): ASSIGNMENT_IN_EXPRESSION_CONTEXT,
//! ANONYMOUS_FUNCTION_WITH_NAME and EXPRESSION_EXPECTED of error expressions
//! (ErrorNodeDiagnosticCollectorComponent) and of `for` loops used as values
//! (FirForLoopStatementAssignmentChecker). The second source uses assignments, loops and named
//! functions in every position where they are legal (kotlinc reports nothing for it).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// All diagnostics of `source` as (line, column, factory, message), sorted.
fn reported(source: &str) -> Vec<(usize, usize, &'static str, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut found: Vec<(usize, usize, &'static str, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

#[test]
fn statements_as_values() {
    let source = r#"package probe

import java.io.BufferedReader

class Machine {
    var state = "idle"
    var count = 0
    val items = mutableListOf<Int>()
    val arr = IntArray(3)

    fun isRunning(): Boolean {
        if (state = "running") {
            return true
        }
        return false
    }

    fun loop(reader: BufferedReader): Int {
        var line: String?
        while ((line = reader.readLine()) != null) {
            count++
        }
        return count
    }

    fun more(x: Int): Int {
        val a = (count = 1)
        val b = (count += 2)
        val c = if (x > 0) count = 3 else 4
        val d = when (x) { 1 -> count = 5; else -> 6 }
        val e = (arr[0] = 8)
        val f = (items += 9)
        val g = fun named() {}
        val h = while (x > 0) {}
        val i = do {} while (x > 0)
        val j = for (k in 0..1) {}
        return x + (count -= 1)
    }

    fun use(x: Any?) {}
    fun elvis(s: String?): Int = s?.length ?: (count = 0)
    fun ret(): Int { return count = 1 }
    fun lam(): () -> Unit = { count = 1 }
    fun stmt() { count = 1; arr[1] = 2; items += 3; if (count > 0) count = 2 else count = 3 }
    fun whenStmt(x: Int) { when (x) { 1 -> count = 1; else -> count = 2 } }
    val prop: Int get() = count
    fun exprBody() = run { count = 1 }
    fun exprBody2(): Unit = if (count > 0) count = 1 else count = 2
}

fun use(x: Any?) {}
fun f1() = for (x in 1..2) {}
fun f2() { for (x in 1..2) {} }
val l1 = { for (x in 1..2) {} }
fun f3(c: Boolean) {
    val a = if (c) for (x in 1..2) {} else {}
    val b = when (c) { true -> for (x in 1..2) {}; else -> {} }
    val d = null ?: for (x in 1..2) {}
    use(for (x in 1..2) {})
    val e = for (x in 1..2) {}
    if (c) for (x in 1..2) {} else for (y in 1..2) {}
    when (c) { true -> for (x in 1..2) {}; else -> for (y in 1..2) {} }
    run { for (x in 1..2) {} }
    listOf(1).forEach { for (x in 1..it) {} }
    l@ for (x in 1..2) { for (y in 1..2) { break@l } }
    try { for (x in 1..2) {} } finally { for (x in 1..2) {} }
    val g = (for (x in 1..2) {})
    val h = l2@ for (x in 1..2) {}
    return for (x in 1..2) {}
}
val p = for (x in 1..2) {}
val q get() = for (x in 1..2) {}
class C { val r = for (x in 1..2) {}; init { for (x in 1..2) {} } }
fun f4(x: Unit = for (y in 1..2) {}) {}
"#;
    let expected: Vec<(usize, usize, &str, &str)> = vec![
        (12, 13, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (20, 17, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (27, 18, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (28, 18, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (31, 18, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (32, 18, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (33, 21, "ANONYMOUS_FUNCTION_WITH_NAME", "Anonymous functions with names are prohibited."),
        (34, 17, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (35, 17, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (36, 17, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (37, 21, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (41, 48, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (42, 29, "ASSIGNMENT_IN_EXPRESSION_CONTEXT", "Only expressions are allowed in this context."),
        (52, 12, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (58, 21, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (59, 9, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (60, 13, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (67, 14, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (68, 17, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (69, 12, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (71, 9, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (72, 15, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (73, 19, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
        (74, 18, "EXPRESSION_EXPECTED", "Only expressions are allowed here."),
    ];
    // kotlinc reports nothing else for this source.
    let found = reported(source);
    let found: Vec<(usize, usize, &str, &str)> = found.iter().filter(|d| d.2 != "USELESS_ELVIS_LEFT_IS_NULL").map(|(l, c, f, m)| (*l, *c, *f, m.as_str())).collect();
    assert_eq!(found, expected);
}

#[test]
fn statements_in_statement_positions() {
    let source = r#"package probe

class Counter {
    var count = 0
    val items = mutableListOf<Int>()
    val arr = IntArray(4)
    val map = mutableMapOf<String, Int>()
    var name: String? = null

    fun stmts(x: Int, list: List<Int>) {
        count = 1
        count += 2
        arr[0] = 3
        arr[1] += 4
        items += 5
        map["a"] = 6
        if (x > 0) count = 7 else count = 8
        if (x > 0) arr[2] = 9
        if (x > 0) items += 10 else map["b"] = 11
        when (x) {
            1 -> count = 12
            2 -> arr[3] = 13
            3 -> items += 14
            else -> map["c"] = 15
        }
        when {
            x > 5 -> count++
            else -> count--
        }
        for (i in list) count += i
        for (i in list) arr[0] = i
        for (i in list) for (j in list) count = i + j
        while (count < 10) count++
        do count-- while (count > 0)
        list.forEach { count = it }
        list.forEach { arr[0] = it }
        list.forEach { items += it }
        list.forEach { for (i in 0..it) count += i }
        list.forEach { if (it > 0) for (i in 0..it) count += i }
        run { count = 16 }
        val f: () -> Unit = { count = 17 }
        val g = { count = 18 }
        val h = fun() { count = 19 }
        val k: (Int) -> Unit = { v -> for (i in 0..v) count += i }
        fun local() { count = 20 }
        fun localExpr() = run { count = 21 }
        try { count = 22 } catch (e: Exception) { count = 23 } finally { count = 24 }
        try { for (i in list) count += i } finally { }
        label@ for (i in list) { if (i > 3) break@label }
        synchronized(this) { count = 25 }
        name?.let { count = it.length }
        name ?: run { count = 26 }
        if (x > 0) { for (i in list) count += i } else for (i in list) count -= i
        when (x) { 1 -> for (i in list) count += i; else -> { } }
        f(); g(); h(); k(1); local(); localExpr()
    }

    fun set(v: Int) { count = v }
    fun reset() = run { count = 0 }
    var prop: Int
        get() = count
        set(value) { count = value }
    init { count = 27; for (i in 0..2) count += i }
    constructor() { count = 28 }
    val lazyInit by lazy { count = 29; count }
    val block: () -> Unit = { for (i in 0..2) count += i }
    fun ifExpr(x: Int): Int = if (x > 0) { count = 1; 1 } else { count = 2; 2 }
    fun whenExpr(x: Int): Int = when (x) { 1 -> { count = 1; 1 } else -> { for (i in 0..x) count += i; 2 } }
    fun unitIf(x: Int): Unit = if (x > 0) { count = 1 } else { count = 2 }
    fun lastFor(list: List<Int>) { list.map { v -> for (i in 0..v) count += i } }
}

fun top(c: Counter, flags: BooleanArray) {
    c.count = 1
    c.arr[0] = 2
    flags[0] = true
    val named = fun(x: Int): Int { return x }
    fun inner(x: Int): Int = x
    named(inner(1))
}
"#;
    assert_eq!(reported(source), Vec::new());
}
