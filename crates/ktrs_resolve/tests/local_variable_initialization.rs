//! Self-written regressions for FirPropertyInitializationAnalyzer on local variables
//! (UNINITIALIZED_VARIABLE, VAL_REASSIGNMENT of variables without initializer,
//! CAPTURED_VAL_INITIALIZATION; positions and messages of kotlinc 2.4.21): branches, loops, `try`,
//! lambdas called in place or not, local functions and classes, bodies of declarations without
//! explicit type (resolved before the graph of their class), default values. The sources contain
//! the legal counterparts, which must not be reported.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &["UNINITIALIZED_VARIABLE", "VAL_REASSIGNMENT", "CAPTURED_VAL_INITIALIZATION"];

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
fn local_variables() {
    let source = r#"package probe

fun use(x: Any?) {}
inline fun inl(f: () -> Unit) { f() }
fun noinl(f: () -> Unit) { f() }

fun simple() {
    val a: Int
    use(a)
    a = 1
    use(a)
    a = 2
    var b: Int
    b = 1
    b = 2
    use(b)
    var c: String
    c.length
}

fun branches(flag: Boolean, n: Int) {
    val a: Int
    if (flag) a = 1
    use(a)
    val b: Int
    if (flag) b = 1 else b = 2
    use(b)
    b = 3
    val c: Int
    when (n) {
        1 -> c = 1
        2 -> c = 2
        else -> c = 3
    }
    use(c)
    val d: Int
    when (flag) {
        true -> d = 1
        false -> d = 2
    }
    use(d)
    val e: Int
    if (flag) {
        e = 1
    } else {
        throw IllegalStateException()
    }
    use(e)
    val f: Int
    if (flag) return
    use(f)
}

fun loops(list: List<Int>) {
    val a: Int
    for (i in list) {
        a = i
    }
    use(a)
    val b: Int
    while (true) {
        b = 1
        break
    }
    use(b)
    var c: Int
    for (i in list) {
        c = i
    }
    use(c)
    for (i in list) {
        val d: Int
        d = i
        use(d)
    }
    var e: Int
    do {
        e = 1
    } while (e < 0)
    use(e)
}

fun tries() {
    val a: Int
    try {
        a = 1
    } catch (e: Exception) {
        a = 2
    }
    use(a)
    val b: Int
    try {
        b = 1
    } finally {
        use(1)
    }
    use(b)
    val c: Int
    try {
        use(1)
    } finally {
        c = 1
    }
    use(c)
    val d: Int
    try {
        d = 1
    } catch (e: Exception) {
        throw e
    }
    use(d)
}

fun lambdas() {
    val a: Int
    run { a = 1 }
    use(a)
    val b: Int
    noinl { b = 1 }
    use(b)
    val c: Int
    listOf(1).forEach { c = it }
    val d: Int
    val f = { d = 1 }
    val e: Int
    inl { e = 1 }
    use(e)
    val g: Int
    val h = { use(g) }
    g = 1
    val i: Int
    i = 1
    val j = { use(i) }
    var k: Int
    run { k = 1 }
    use(k)
    val l: Int
    repeat(2) { l = 1 }
}

fun nested() {
    val a: Int
    fun local() {
        a = 1
        use(a)
    }
    val b: Int
    b = 1
    fun local2() {
        use(b)
        b = 2
    }
    val c: Int
    val o = object {
        init { c = 1 }
        fun f() { use(c) }
    }
    val d: Int
    class L {
        init { d = 1 }
    }
}

fun expr(flag: Boolean): Int {
    val x: Int
    val y = if (flag) { x = 1; 2 } else { x = 3; 4 }
    return x + y
}

fun elvis(s: String?) {
    val a: Int
    s ?: run { a = 1 }
    use(a)
    val b: Int
    s?.let { b = 1 }
    use(b)
    val c: Int
    val t = s ?: return
    c = 1
    use(c)
}

val topLambda = run {
    val x: Int
    use(x)
    x = 1
    x = 2
    3
}

fun exprBody() = run {
    val x: Int
    use(x)
    1
}

class C {
    val p = run {
        val x: Int
        use(x)
        1
    }
    val q: Int = run {
        val x: Int
        use(x)
        1
    }
    val r: Int
        get() {
            val x: Int
            return x
        }
    val s get() = run {
        val x: Int
        x
    }
    fun m() {
        val x: Int
        x.toString()
    }
    init {
        val x: Int
        use(x)
    }
    constructor(z: Int) {
        val x: Int
        use(x)
    }
}

fun defaults(a: Int = run { val x: Int; x }) = a

fun inWhen(n: Int): String {
    val s: String
    when {
        n > 0 -> s = "a"
        n < 0 -> s = "b"
    }
    return s
}

fun implicitInvoke() {
    val f: () -> Unit
    f()
}

fun labeled() {
    val a: Int
    outer@ for (i in 0..1) {
        for (j in 0..1) {
            if (j == 1) continue@outer
            if (i == 1) break@outer
        }
    }
    use(a)
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (9, 9, "Variable 'a' must be initialized."),
        (12, 5, "'val' cannot be reassigned."),
        (18, 5, "Variable 'c' must be initialized."),
        (24, 9, "Variable 'a' must be initialized."),
        (28, 5, "'val' cannot be reassigned."),
        (51, 9, "Variable 'f' must be initialized."),
        (57, 9, "'val' cannot be reassigned."),
        (59, 9, "Variable 'a' must be initialized."),
        (70, 9, "Variable 'c' must be initialized."),
        (88, 9, "'val' cannot be reassigned."),
        (119, 13, "Captured values cannot be initialized because of possible reassignments."),
        (120, 9, "Variable 'b' must be initialized."),
        (122, 25, "'val' cannot be reassigned."),
        (124, 15, "Captured values cannot be initialized because of possible reassignments."),
        (126, 11, "'val' cannot be reassigned."),
        (127, 9, "Variable 'e' must be initialized."),
        (129, 19, "Variable 'g' must be initialized."),
        (138, 17, "'val' cannot be reassigned."),
        (144, 9, "Captured values cannot be initialized because of possible reassignments."),
        (151, 9, "Captured values cannot be initialized because of possible reassignments."),
        (160, 16, "Captured values cannot be initialized because of possible reassignments."),
        (173, 9, "Variable 'a' must be initialized."),
        (176, 9, "Variable 'b' must be initialized."),
        (185, 9, "Variable 'x' must be initialized."),
        (187, 5, "'val' cannot be reassigned."),
        (193, 9, "Variable 'x' must be initialized."),
        (200, 13, "Variable 'x' must be initialized."),
        (205, 13, "Variable 'x' must be initialized."),
        (211, 20, "Variable 'x' must be initialized."),
        (215, 9, "Variable 'x' must be initialized."),
        (219, 9, "Variable 'x' must be initialized."),
        (223, 13, "Variable 'x' must be initialized."),
        (227, 13, "Variable 'x' must be initialized."),
        (239, 12, "Variable 's' must be initialized."),
        (244, 5, "Variable 'f' must be initialized."),
        (255, 9, "Variable 'a' must be initialized."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}

#[test]
fn default_values() {
    let source = r#"package probe
fun use(x: Any?) {}
fun defaults(a: Int = run { val x: Int; x }) = a
fun defaults2(a: Int = run { val x: Int; x }): Int { return a }
class K(a: Int = run { val x: Int; x }) {
    constructor(s: String, b: Int = run { val y: Int; y }) : this(b)
    fun m(a: Int = run { val x: Int; x }) {}
}
fun outer() {
    fun local(a: Int = run { val x: Int; x }) {}
    val l = fun(a: Int) { val z: Int; use(z) }
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (4, 42, "Variable 'x' must be initialized."),
        (5, 36, "Variable 'x' must be initialized."),
        (6, 55, "Variable 'y' must be initialized."),
        (7, 38, "Variable 'x' must be initialized."),
        (10, 42, "Variable 'x' must be initialized."),
        (11, 43, "Variable 'z' must be initialized."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}

#[test]
fn contracts_try_loops_when_and_nested_lambdas() {
    let source = r#"package probe

import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.InvocationKind
import kotlin.contracts.contract

fun use(x: Any?) {}
fun cond(): Boolean = true

@OptIn(ExperimentalContracts::class)
inline fun once(block: () -> Unit) { contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }; block() }
@OptIn(ExperimentalContracts::class)
inline fun atMostOnce(block: () -> Unit) { contract { callsInPlace(block, InvocationKind.AT_MOST_ONCE) }; block() }
@OptIn(ExperimentalContracts::class)
inline fun atLeastOnce(block: () -> Unit) { contract { callsInPlace(block, InvocationKind.AT_LEAST_ONCE) }; block() }
@OptIn(ExperimentalContracts::class)
inline fun unknown(block: () -> Unit) { contract { callsInPlace(block, InvocationKind.UNKNOWN) }; block() }
@OptIn(ExperimentalContracts::class)
inline fun both(a: () -> Unit, b: () -> Unit) { contract { callsInPlace(a, InvocationKind.EXACTLY_ONCE); callsInPlace(b, InvocationKind.EXACTLY_ONCE) }; a(); b() }

fun contracts() {
    val a: Int
    atMostOnce { a = 1 }
    use(a)
    val b: Int
    atLeastOnce { b = 1 }
    use(b)
    val c: Int
    unknown { c = 1 }
    use(c)
    val d: Int
    both({ d = 1 }, { d = 2 })
    use(d)
    val e: Int
    both({ e = 1 }, { use(e) })
    val f: Int
    once { once { f = 1 } }
    use(f)
    val g: Int
    once { if (cond()) g = 1 }
    use(g)
    var h: Int
    atMostOnce { h = 1 }
    use(h)
    val i: Int
    once { i = 1 }
    once { i = 2 }
}

fun tries() {
    val a: Int
    try {
        a = 1
    } finally {
        use(a)
    }
    val b: Int
    try {
        if (cond()) throw Exception()
        b = 1
    } catch (e: Exception) {
        use(b)
        b = 2
    }
    val c: Int
    try {
        c = 1
    } catch (e: Exception) {
        return
    } finally {
        use(1)
    }
    use(c)
    val d: Int
    for (i in 0..3) {
        try {
            if (i == 1) continue
            if (i == 2) break
        } finally {
            d = i
        }
    }
    use(d)
    val e: Int
    try {
        try {
            e = 1
        } finally {
            use(2)
        }
    } catch (x: Exception) {
        e = 3
    }
    use(e)
}

fun loops() {
    val a: Int
    while (cond()) {
        a = 1
    }
    val b: Int
    do {
        b = 1
    } while (cond())
    use(b)
    val c: Int
    outer@ while (true) {
        while (true) {
            c = 1
            break@outer
        }
    }
    use(c)
    var d: Int
    while (cond()) {
        if (cond()) { d = 1; break }
    }
    use(d)
    val e: Int
    do {
        if (cond()) continue
        e = 1
        break
    } while (true)
    use(e)
    for (i in 0..1) {
        val f: Int
        if (i == 0) f = 1
        use(f)
    }
}

fun whens(x: Any?, n: Int) {
    val a: Int
    when (x) {
        is String -> a = 1
        is Int -> a = 2
    }
    use(a)
    val b: Int = when (n) {
        0 -> { val t: Int; t = 1; t }
        else -> { val t: Int; use(t); 2 }
    }
    val c: Int
    when {
        n > 0 -> c = 1
        n < 0 -> return
        else -> throw Exception()
    }
    use(c + b)
    val d: Int
    if (n > 0 && run { d = 1; true }) use(d)
    use(d)
    val e: Int
    val t = x ?: run { e = 1; 2 }
    use(e)
    use(t)
}

fun nestedLambdas() {
    val a: Int
    val f = {
        val g = { a = 1 }
        g()
    }
    f()
    val b: Int
    b = 1
    val h = { val k = { use(b) }; k() }
    h()
    var c: Int
    val l = { c = 1 }
    l()
    use(c)
    val d: Int
    fun init() { d = 1 }
    init()
    use(d)
    val e: Int
    val o = object {
        val z: Int
        init {
            e = 1
            z = e
        }
        fun m() = e + z
    }
    use(e + o.m())
}

class K {
    val a: Int
    val b: Int
    val c: Int
    val d: Int
    val e: Int
    init {
        once { a = 1 }
        atMostOnce { b = 1 }
        atLeastOnce { c = 1 }
        try { d = 1 } finally { use(1) }
        if (cond()) { e = 1 } else { e = 2 }
        use(a + b + c + d + e)
    }
    val f: Int = a + b
    val g: Int
    val h: Int
    constructor(x: Int) { g = x; h = x }
    constructor(x: String) : this(x.length) { use(g) }
    constructor(x: Double) { g = 1 }
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (24, 9, "Variable 'a' must be initialized."),
        (26, 19, "'val' cannot be reassigned."),
        (29, 15, "'val' cannot be reassigned."),
        (30, 9, "Variable 'c' must be initialized."),
        (32, 12, "Captured values cannot be initialized because of possible reassignments."),
        (32, 23, "Captured values cannot be initialized because of possible reassignments."),
        (35, 27, "Variable 'e' must be initialized."),
        (41, 9, "Variable 'g' must be initialized."),
        (44, 9, "Variable 'h' must be initialized."),
        (47, 12, "'val' cannot be reassigned."),
        (55, 13, "Variable 'a' must be initialized."),
        (62, 13, "Variable 'b' must be initialized."),
        (63, 9, "'val' cannot be reassigned."),
        (80, 13, "'val' cannot be reassigned."),
        (83, 9, "Variable 'd' must be initialized."),
        (92, 9, "'val' cannot be reassigned."),
        (100, 9, "'val' cannot be reassigned."),
        (104, 9, "'val' cannot be reassigned."),
        (119, 9, "Variable 'd' must be initialized."),
        (130, 13, "Variable 'f' must be initialized."),
        (140, 9, "Variable 'a' must be initialized."),
        (143, 35, "Variable 't' must be initialized."),
        (153, 43, "Variable 'd' must be initialized."),
        (154, 9, "Variable 'd' must be initialized."),
        (157, 9, "Variable 'e' must be initialized."),
        (164, 19, "Captured values cannot be initialized because of possible reassignments."),
        (175, 9, "Variable 'c' must be initialized."),
        (177, 18, "Captured values cannot be initialized because of possible reassignments."),
        (179, 9, "Variable 'd' must be initialized."),
        (201, 23, "'val' cannot be reassigned."),
        (204, 17, "Variable 'b' must be initialized."),
        (206, 22, "Variable 'b' must be initialized."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}

#[test]
fn qualified_accesses_and_operators() {
    let source = r#"package probe

fun use(x: Any?) {}

class Q {
    val a: Int = this.b
    val b: Int = 1
    init {
        use(this.c)
        use(this@Q.c)
        this.c = 1
        this.c = 2
        this@Q.d = 3
    }
    val c: Int
    val d: Int
    val e: Int
    val f: Int
    init {
        e = 1
        f = e + 1
        use(g?.length)
        use(h!!)
    }
    val g: String? = null
    val h: String? = ""
}

object S {
    val a = S.b
    val b = 1
    val c: Int
    init {
        S.c = 1
        use(S.d)
    }
    val d: Int = 2
}

fun locals() {
    val x: Int
    val y: Int
    use(x + 1)
    use(-y)
    val s: String
    use(s.length)
    use("$s")
    val f: (Int) -> Int
    use(f(1))
    use(f.invoke(1))
    val l: List<Int>
    use(l[0])
    for (i in l) {}
    var n: Int
    n++
    n += 1
    var m: Int
    use(m++)
    val z: Int
    z += 1
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (6, 18, "Variable 'b' must be initialized."),
        (9, 13, "Variable 'c' must be initialized."),
        (10, 13, "Variable 'c' must be initialized."),
        (12, 14, "'val' cannot be reassigned."),
        (22, 13, "Variable 'g' must be initialized."),
        (23, 13, "Variable 'h' must be initialized."),
        (30, 13, "Variable 'b' must be initialized."),
        (34, 11, "'val' cannot be reassigned."),
        (35, 13, "Variable 'd' must be initialized."),
        (43, 9, "Variable 'x' must be initialized."),
        (44, 10, "Variable 'y' must be initialized."),
        (46, 9, "Variable 's' must be initialized."),
        (47, 11, "Variable 's' must be initialized."),
        (49, 9, "Variable 'f' must be initialized."),
        (50, 9, "Variable 'f' must be initialized."),
        (52, 9, "Variable 'l' must be initialized."),
        (53, 15, "Variable 'l' must be initialized."),
        (55, 5, "Variable 'n' must be initialized."),
        (58, 9, "Variable 'm' must be initialized."),
        (60, 5, "Variable 'z' must be initialized."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}
