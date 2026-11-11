//! Self-written regressions for convention calls (indexed access, `for` loops, destructuring,
//! operators on nullable receivers): FirConventionFunctionCallChecker, FirForLoopChecker,
//! FirDestructuringDeclarationChecker, FirAssignmentOperatorCallChecker and
//! `inapplicableNullableReceiver`. kotlinc 2.4.21 positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `source` as (line, column, message).
fn errors(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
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
fn indexed_access_and_operators_on_nullable_receivers() {
    let source = r#"package conv

class Grid(val cells: IntArray)
class Bag { operator fun get(i: Int): Int = i }
class NonOp { fun get(i: Int): Int = i; fun set(i: Int, v: Int) {} }

fun arrays(grid: Grid, bag: Bag, non: NonOp, s: String, l: List<Int>, m: Map<String, Int>, nl: List<Int>?) {
    grid[0]
    grid[0] = 1
    grid[0] += 1
    grid[0]++
    bag[0] = 1
    bag[0] += 1
    bag[0]++
    non[0]
    non[0] = 1
    s[0] = 'a'
    l[0] = 1
    m["a"] = 1
    nl[0]
    nl[0] = 1
    grid["a", 1]
    bag["a"]
    bag[0, 1]
}

class V { operator fun unaryMinus(): V = this; operator fun not(): V = this; operator fun inc(): V = this
    operator fun plus(o: V): V = this; operator fun compareTo(o: V): Int = 0
    operator fun contains(o: Int): Boolean = true; operator fun rangeTo(o: V): V = this; operator fun invoke(): Int = 1
    infix fun mix(o: V): V = this; operator fun get(i: Int): V = this; operator fun set(i: Int, v: V) {}
    fun plain(o: V): V = this }

fun unsafe(a: V?, b: V, ml: MutableList<Int>?, f: (() -> Int)?) {
    var x = a
    -a
    !a
    x++
    a + b
    a < b
    1 in a
    a..b
    a mix b
    a.plain(b)
    a[0]
    a[0] = b
    ml[0] = 1
    a()
    f()
    a.plus(b)
    a.mix(b)
    b + a
}

class Cmp { operator fun compareTo(o: Cmp): String = ""; operator fun plusAssign(o: Int): Int = 1 }
fun operators(c: Cmp) {
    c < c
    c += 1
}
"#;
    assert_eq!(errors(source), expected(&[
        (8, 9, "No 'get' operator method providing array access."),
        (9, 9, "No 'set' operator method providing array access."),
        (10, 9, "No 'get' operator method providing array access."),
        (11, 5, "Unresolved reference 'get' on receiver of type 'Grid'."),
        (11, 5, "Unresolved reference 'set' on receiver of type 'Grid'."),
        (12, 8, "No 'set' operator method providing array access."),
        (13, 12, "Unresolved reference '+='."),
        (14, 5, "Unresolved reference 'set' on receiver of type 'Bag'."),
        (15, 5, "'operator' modifier is required on 'fun get(i: Int): Int' defined in 'conv.NonOp'."),
        (16, 5, "'operator' modifier is required on 'fun set(i: Int, v: Int): Unit' defined in 'conv.NonOp'."),
        (17, 6, "No 'set' operator method providing array access."),
        (18, 6, "No 'set' operator method providing array access."),
        (19, 6, "No 'set' operator method providing array access."),
        (20, 5, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'List<Int>?'."),
        (21, 7, "No 'set' operator method providing array access."),
        (22, 9, "No 'get' operator method providing array access."),
        (23, 9, "Argument type mismatch: actual type is 'String', but 'Int' was expected."),
        (24, 12, "Too many arguments for 'fun get(i: Int): Int'."),
        (35, 5, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (36, 5, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (37, 6, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (38, 7, "Operator call is prohibited on a nullable receiver of type 'V?'. Use '?.'-qualified call instead."),
        (39, 7, "Operator call is prohibited on a nullable receiver of type 'V?'. Use '?.'-qualified call instead."),
        (40, 7, "Operator call is prohibited on a nullable receiver of type 'V?'. Use '?.'-qualified call instead."),
        (41, 6, "Operator call is prohibited on a nullable receiver of type 'V?'. Use '?.'-qualified call instead."),
        (42, 7, "Infix call is prohibited on a nullable receiver of type 'V?'. Use '?.'-qualified call instead."),
        (43, 6, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (44, 5, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (45, 5, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (46, 5, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'MutableList<Int>?'."),
        (47, 5, "Reference has a nullable type 'V?'. Use explicit '?.invoke' to make a function-like call instead."),
        (48, 5, "Reference has a nullable type '(() -> Int)?'. Use explicit '?.invoke' to make a function-like call instead."),
        (49, 6, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (50, 6, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'V?'."),
        (51, 9, "Argument type mismatch: actual type is 'V?', but 'V' was expected."),
        (54, 13, "'operator' modifier is not applicable to function: must return 'Int'."),
        (54, 58, "'operator' modifier is not applicable to function: must return 'Unit'."),
        (56, 7, "'compareTo()' must return 'Int', but returns 'String'."),
        (57, 7, "Function 'fun plusAssign(o: Int): Int' must return 'Unit' to be used by corresponding operator '+='."),
    ]));
}

#[test]
fn for_loop_conventions() {
    let source = r#"package conv

class Playlist
class WithIt { fun iterator(): Iterator<Int> = listOf(1).iterator() }
class BadIt { operator fun iterator(): Int = 1 }
class NoNext { operator fun iterator(): NoNextIt = NoNextIt() }
class NoNextIt { operator fun hasNext(): Boolean = false }
class NoHasNext { operator fun iterator(): NoHasNextIt = NoHasNextIt() }
class NoHasNextIt { operator fun next(): Int = 1 }
class NonOpNext { operator fun iterator(): NonOpNextIt = NonOpNextIt() }
class NonOpNextIt { fun hasNext(): Boolean = false; fun next(): Int = 1 }

fun loops(p: Playlist, w: WithIt, b: BadIt, nn: NoNext, nh: NoHasNext, no: NonOpNext, nl: List<Int>?, i: Int) {
    for (x in p) {}
    for (x in w) {}
    for (x in b) {}
    for (x in nn) {}
    for (x in nh) {}
    for (x in no) {}
    for (x in nl) {}
    for (x in i) {}
    for (x in 1.0..2.0) {}
    for (x in "abc") {}
    for (x in 5) {}
    for (x in if (i > 0) p else p) {}
    for (val y in listOf(1)) {}
    for (x in unknownThing) {}
}
"#;
    assert_eq!(errors(source), expected(&[
        (14, 15, "For-loop range must have an 'iterator()' method."),
        (15, 15, "'operator' modifier is required on 'fun iterator(): Iterator<Int>' defined in 'conv.WithIt'."),
        (16, 15, "'hasNext()' cannot be called on 'iterator()'."),
        (16, 15, "Method 'next()' cannot be called on 'iterator()'."),
        (17, 15, "Method 'next()' cannot be called on 'iterator()'."),
        (18, 15, "'hasNext()' cannot be called on 'iterator()'."),
        (19, 15, "'operator' modifier is required on 'fun hasNext(): Boolean' defined in 'conv.NonOpNextIt'."),
        (19, 15, "'operator' modifier is required on 'fun next(): Int' defined in 'conv.NonOpNextIt'."),
        (20, 15, "Non-nullable value required to call an 'iterator()' method in a for-loop."),
        (21, 15, "For-loop range must have an 'iterator()' method."),
        (22, 15, "For-loop range must have an 'iterator()' method."),
        (24, 15, "Method 'iterator()' is ambiguous for this expression. Applicable candidates:"),
        (25, 15, "For-loop range must have an 'iterator()' method."),
        (26, 10, "'val' on loop parameter is prohibited."),
        (27, 15, "Method 'iterator()' is ambiguous for this expression. Applicable candidates:"),
        (27, 15, "Unresolved reference 'unknownThing'."),
    ]));
}

#[test]
fn destructuring_conventions() {
    let source = r#"package conv

class Size(val width: Int, val height: Int)
class C1 { operator fun component1(): Int = 1 }
class NonOpC { fun component1(): Int = 1; fun component2(): Int = 2 }
data class P(val a: Int, val b: String)

fun destructuring(size: Size, c1: C1, non: NonOpC, np: Pair<Int, Int>?, l: List<String>, ls: List<Size>, m: Map<String, Int>) {
    val (a, b) = size
    val (c, d) = c1
    val (e, f) = non
    val (g, h) = np
    val (i, j, k) = 1 to 2
    val (i2: String, j2) = 1 to 2
    for ((x, y) in l) {}
    for ((x, y) in ls) {}
    for ((x, y) in "abc") {}
    for ((x, y) in m) {}
    ls.forEach { (w, hh) -> println(w) }
    ls.map { (w: String, hh) -> 1 }
    val (q, r) = 5
    val (one: Int, two: Int) = P(1, "")
    val (s1, s2) = P(1, "")
    val fn: (P) -> Unit = { (x: String, y) -> }
    for ((n: String, t) in listOf(P(1, ""))) {}
    val (u, v)
}
"#;
    assert_eq!(errors(source), expected(&[
        (9, 18, "Destructuring of type 'Size' requires operator function 'component1()'."),
        (9, 18, "Destructuring of type 'Size' requires operator function 'component2()'."),
        (10, 18, "Destructuring of type 'C1' requires operator function 'component2()'."),
        (11, 10, "'operator' modifier is required on 'fun component1(): Int' defined in 'conv.NonOpC'."),
        (11, 13, "'operator' modifier is required on 'fun component2(): Int' defined in 'conv.NonOpC'."),
        (12, 18, "Operator call 'component1()' cannot be applied to destructuring of nullable type 'Pair<Int, Int>?'."),
        (12, 18, "Operator call 'component2()' cannot be applied to destructuring of nullable type 'Pair<Int, Int>?'."),
        (13, 21, "Destructuring of type 'Pair<Int, Int>' requires operator function 'component3()'."),
        (14, 28, "Operator call 'component1()' returns 'Int', but 'String' is expected."),
        (15, 20, "Destructuring of type 'String' requires operator function 'component1()'."),
        (15, 20, "Destructuring of type 'String' requires operator function 'component2()'."),
        (16, 20, "Destructuring of type 'Size' requires operator function 'component1()'."),
        (16, 20, "Destructuring of type 'Size' requires operator function 'component2()'."),
        (17, 20, "Destructuring of type 'Char' requires operator function 'component1()'."),
        (17, 20, "Destructuring of type 'Char' requires operator function 'component2()'."),
        (19, 18, "Destructuring of type 'Size' requires operator function 'component1()'."),
        (19, 18, "Destructuring of type 'Size' requires operator function 'component2()'."),
        (20, 14, "Destructuring of type 'Size' requires operator function 'component1()'."),
        (20, 14, "Destructuring of type 'Size' requires operator function 'component2()'."),
        (21, 18, "Destructuring of type 'Int' requires operator function 'component1()'."),
        (21, 18, "Destructuring of type 'Int' requires operator function 'component2()'."),
        (22, 32, "Operator call 'component2()' returns 'String', but 'Int' is expected."),
        (24, 30, "Operator call 'component1()' returns 'Int', but 'String' is expected."),
        (25, 28, "Operator call 'component1()' returns 'Int', but 'String' is expected."),
        (26, 5, "Initializer required for destructuring declaration."),
    ]));
}

#[test]
fn valid_convention_calls() {
    let source = r#"package valid1

data class P(val a: Int, val b: String)
class Custom { operator fun component1() = 1; operator fun component2() = "s" }
class Rng(val n: Int) { operator fun iterator() = (0 until n).iterator() }
class Ext
operator fun Ext.iterator(): Iterator<Int> = listOf(1).iterator()
operator fun Ext.component1(): Int = 1
operator fun Ext.component2(): Int = 2
operator fun Ext.get(i: Int): Int = i
operator fun Ext.set(i: Int, v: Int) {}
class Counter { var n = 0; operator fun plusAssign(d: Int) { n += d }; operator fun compareTo(o: Counter): Int = n - o.n }
class Matrix { operator fun get(i: Int, j: Int): Double = 0.0; operator fun set(i: Int, j: Int, v: Double) {} }

fun destructure(p: P, c: Custom, e: Ext, pair: Pair<Int, String>, t: Triple<Int, Int, Int>, m: Map<String, Int>, l: List<Int>, a: Array<String>, np: Pair<Int, Int>?) {
    val (a1, b1) = p
    val (c1, c2) = c
    val (e1, e2) = e
    val (p1, p2) = pair
    val (t1, t2, t3) = t
    val (l1, l2, l3, l4, l5) = l
    val (s1, s2) = a
    val (x: Int, y: String) = p
    val (_, onlyB) = p
    var (va, vb) = p
    va += 1; vb += "x"
    if (np != null) { val (n1, n2) = np; println(n1 + n2) }
    for ((k, v) in m) println(k + v)
    for ((i, s) in a.withIndex()) println(i.toString() + s)
    for ((f, sec) in listOf(p, p)) println(f.toString() + sec)
    m.forEach { (k, v) -> println(k + v) }
    m.map { (k, v) -> k to v }.forEach { (k, v) -> println(k + v) }
    listOf(p).map { (n, s) -> s + n }
    listOf(pair).forEach { (n: Int, s: String) -> println(s + n) }
    println("$a1$b1$c1$c2$e1$e2$p1$p2$t1$t2$t3$l1$l2$l3$l4$l5$s1$s2$x$y$onlyB$va$vb")
}

fun loops(r: Rng, e: Ext, l: List<Int>?, a: IntArray, s: String, cs: CharSequence, it: Iterator<Int>, seq: Sequence<Int>, m: Map<String, Int>, ur: UIntRange) {
    for (x in r) println(x)
    for (x in e) println(x)
    for (x in a) println(x)
    for (x in s) println(x)
    for (x in cs) println(x)
    for (x in it) println(x)
    for (x in seq) println(x)
    for (x in m.keys) println(x)
    for (x in ur) println(x)
    for (x in 1..10 step 2) println(x)
    for (x in 10 downTo 1) println(x)
    for (x in 'a'..'z') println(x)
    for (x in 0 until 10) println(x)
    for (x in 0..<10) println(x)
    for (x in 1L..2L) println(x)
    if (l != null) for (x in l) println(x)
    for (x in l ?: emptyList()) println(x)
    for (x in l.orEmpty()) println(x)
    for (x: Number in listOf(1, 2)) println(x)
    for (i in a.indices) a[i] = a[i] + 1
    label@ for (x in a) { if (x > 1) break@label }
}

fun indexing(e: Ext, mx: Matrix, l: MutableList<Int>, m: MutableMap<String, Int>, a: Array<IntArray>, s: String, sb: StringBuilder, c: Counter, c2: Counter) {
    println(e[0]); e[0] = 1; e[0] += 1; e[0]++
    println(mx[0, 1]); mx[0, 1] = 2.0; mx[0, 1] += 1.0
    l[0] = l[1]; l[0] += 1; l[0]++; --l[0]
    m["a"] = 1; m["a"] = (m["a"] ?: 0) + 1
    a[0][1] = a[1][0]; a[0][1] += 1
    println(s[0]); sb[0] = 'c'
    c += 1
    println(c < c2); println(c >= c2)
}
"#;
    assert_eq!(errors(source), vec![]);
}
