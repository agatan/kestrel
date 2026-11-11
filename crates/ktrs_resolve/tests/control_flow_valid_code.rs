//! Valid code that looks like what the control-flow analyses report (`crate::body::cfa`): kotlinc
//! 2.4.21 accepts every source without any diagnostic, and so must ktrs. Covered: definite
//! assignment through branches, exhaustive `when`s, `try`, loops, lambdas with `callsInPlace`
//! contracts; functions that end in a jump, a `Nothing` call or an endless loop; members
//! initialized in `init` blocks and in constructors delegating to each other; properties without
//! explicit type next to ones that are initialized later; properties named like a function that
//! their own initializer calls (`val logger = logger()`); delegated properties, object
//! literals, enums with bodies, accessors with backing fields.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// All diagnostics of `source` as (line, column, factory, message).
fn reported(source: &str) -> Vec<(usize, usize, &'static str, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory, messages::render_or_raw(d.factory, &d.args))
        })
        .collect()
}

#[test]
fn definite_assignment_and_returns() {
    let source = r#"package probe

import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.InvocationKind
import kotlin.contracts.contract

fun use(x: Any?) {}

@OptIn(ExperimentalContracts::class)
inline fun once(block: () -> Unit) {
    contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }
    block()
}

@OptIn(ExperimentalContracts::class)
inline fun atMostOnce(block: () -> Unit) {
    contract { callsInPlace(block, InvocationKind.AT_MOST_ONCE) }
    block()
}

@OptIn(ExperimentalContracts::class)
inline fun atLeastOnce(block: () -> Unit) {
    contract { callsInPlace(block, InvocationKind.AT_LEAST_ONCE) }
    block()
}

enum class Color { RED, GREEN, BLUE }
sealed interface Shape
class Circle : Shape
class Square : Shape

fun valid(flag: Boolean, color: Color, shape: Shape, s: String?, s2: String?, list: List<Int>): Int {
    val a: Int
    a = 1
    val b: Int
    if (flag) { b = 1 } else { b = 2 }
    val c: Int = when (color) {
        Color.RED -> 1
        Color.GREEN -> 2
        Color.BLUE -> 3
    }
    val d: Int
    when (color) {
        Color.RED -> d = 1
        Color.GREEN -> d = 2
        Color.BLUE -> d = 3
    }
    val e: String
    when (shape) {
        is Circle -> e = "c"
        is Square -> e = "s"
    }
    val f: Int
    try {
        f = list.first()
    } catch (ex: NoSuchElementException) {
        return -1
    }
    val g: Int
    once { g = 1 }
    val h: Int
    synchronized(list) { h = 2 }
    val i: Int
    run { i = 3 }
    val j: String
    if (s == null) return 0 else j = s
    val k: Int
    val l: Int
    if (flag) {
        k = 1
        l = 2
    } else {
        k = 3
        l = 4
    }
    var m: Int
    m = 0
    for (x in list) m += x
    val n: Int
    do {
        val o = list.size
        if (o > 3) { n = o; break }
    } while (true)
    val p: Int = s2?.length ?: return 1
    val q: Int
    list.let { q = it.size }
    val r: Int
    with(list) { r = size }
    val t: Int
    while (true) {
        val u: Int
        u = 1
        if (u > 0) { t = u; break }
    }
    var v: Int
    atLeastOnce { v = 1 }
    lateinit var w: String
    val z = { w = "x" }
    z()
    use(e); use(j); use(w)
    return a + b + c + d + f + g + h + i + k + l + m + n + p + q + r + t + v
}

fun returns(flag: Boolean, color: Color, s: String?): Int {
    if (flag) {
        return 1
    } else {
        when (color) {
            Color.RED -> return 2
            Color.GREEN -> throw IllegalStateException()
            Color.BLUE -> error("x")
        }
    }
}

fun returns2(s: String?): Int {
    s ?: return 0
    try {
        return s.length
    } finally {
        use(s)
    }
}

fun returns3(list: List<Int>): Int {
    for (x in list) {
        if (x > 0) return x
    }
    while (true) {
        if (list.isEmpty()) return 0
    }
}

fun returns4(): Int = TODO()
fun returns5(): Nothing = throw Exception()
fun returns6(): Nothing { throw Exception() }
fun returns7(): Int { TODO() }
fun returns8(): Int { return synchronized(Any()) { 1 } }
fun returns9(): Int { synchronized(Any()) { return 1 } }
fun returns10(): Int { run { return 1 } }
fun returns11(x: Int?): Int { return x ?: run { return 0 } }
fun returns12(): Int { kotlin.system.exitProcess(0) }
fun returns13(flag: Boolean): Int { if (flag) return 1 else return 2 }
fun returns14(): Int { do { return 1 } while (true) }
fun returns15(a: Any): Int { require(a is Int); return a }

class Members(val p: Int, flag: Boolean) {
    val a: Int
    val b: Int
    val c = p + 1
    val d: Int = c
    var e: Int
    val f: String
    private val g: Int
    val h by lazy { a + b }
    val i: Int
    val j: () -> Int = { k }
    val k: Int = 1
    val l: Int get() = m
    val m: Int = 2
    lateinit var n: String
    init {
        a = p
        if (flag) { b = 1 } else { b = 2 }
        e = a + b
        f = when {
            flag -> "x"
            else -> "y"
        }
        once { g = 1 }
        try {
            i = 1
        } finally {
            use(a)
        }
    }
    fun m1() = n
}

class Ctors {
    val a: Int
    val b: String
    constructor(x: Int) {
        a = x
        b = ""
    }
    constructor(s: String) : this(s.length)
    constructor(x: Int, y: Int) : this("$x$y")
    constructor(d: Double) {
        a = d.toInt()
        b = d.toString()
    }
}

open class Parent(val x: Int)
class Child : Parent {
    val y: Int
    constructor(a: Int) : super(a) { y = a }
    constructor() : super(0) { y = 0 }
}

object Obj {
    val a: Int
    val b = 1
    init { a = b }
}

enum class En(val v: Int) {
    A(1), B(2);
    val w: Int
    init { w = v * 2 }
    companion object {
        val all: List<En>
        init { all = values().toList() }
    }
}

abstract class Abs {
    abstract val a: Int
    open val b: Int = 1
    val c: Int get() = a
    val d: Int
        get() = field + 1
    init { d = 1 }
}

interface Itf {
    val a: Int
    val b: Int get() = 1
    var c: Int
}

val top1: Int = 1
val top2 = top1 + 1
val top3: Int get() = top4
val top4 = 4
lateinit var top5: String
var top6: Int = 0
    private set
val top7: Int by lazy { top4 }
fun topFn() { top6 = 1 }
"#;
    assert_eq!(reported(source), []);
}

#[test]
fn members_and_functions_of_everyday_shapes() {
    let source = r#"package probe

fun use(x: Any?) {}
fun <T> fail(): T = throw IllegalStateException()
fun never(): Nothing = throw IllegalStateException()

interface Base { fun f(): Int }
class Delegating(b: Base) : Base by b {
    val extra: Int
    init { extra = b.f() }
}

class Generic<T : Any>(private val factory: () -> T) {
    val value: T
    private val cache: MutableMap<String, T>
    var count: Int
        private set
    init {
        value = factory()
        cache = mutableMapOf()
        count = 0
    }
    fun get(key: String): T {
        return cache.getOrPut(key) { count++; factory() }
    }
    fun find(key: String): T? {
        for ((k, v) in cache) {
            if (k == key) return v
        }
        return null
    }
    val size: Int
        get() {
            return cache.size
        }
    val first: T
        get() {
            for (v in cache.values) return v
            throw NoSuchElementException()
        }
}

fun a(): Int { fail<Nothing>() }
fun b(): Int { never() }
fun c(): Int { run { never() } }
fun d(x: Int?): Int { return x ?: never() }
fun e(x: Any): String {
    when (x) {
        is String -> return x
        is Int -> return x.toString()
        else -> throw IllegalArgumentException()
    }
}
fun f(x: Int): String {
    return when {
        x > 0 -> "p"
        x < 0 -> "n"
        else -> "z"
    }
}
fun g(list: List<Int>): Int {
    list.forEach { if (it > 0) return it }
    return -1
}
fun h(list: List<Int>): Int {
    try {
        return list.first()
    } catch (e: NoSuchElementException) {
        throw IllegalStateException(e)
    }
}
fun i(list: List<Int>): Int {
    try {
        return list.first()
    } catch (e: NoSuchElementException) {
        return 0
    } finally {
        use(list)
    }
}
fun j(x: Int): Int {
    loop@ while (true) {
        when (x) {
            1 -> return 1
            2 -> continue@loop
            else -> return 3
        }
    }
}
fun k(s: String?): Int {
    val n = s ?: return 0
    val l: Int
    if (n.isEmpty()) {
        l = 0
    } else {
        l = n.length
    }
    return l
}
fun l(items: List<String>): String {
    val result: String
    val builder = StringBuilder()
    for (item in items) {
        val piece: String
        piece = if (item.isEmpty()) "_" else item
        builder.append(piece)
    }
    result = builder.toString()
    return result
}
fun m(n: Int): Int {
    var total: Int
    total = 0
    var i = 0
    while (i < n) {
        val step: Int
        if (i % 2 == 0) step = 1 else step = 2
        total += step
        i++
    }
    do {
        total--
    } while (total > 100)
    return total
}
fun n(block: () -> Int): Int {
    val x: Int
    val y: Int
    try {
        x = block()
    } finally {
        y = 0
    }
    return x + y
}
fun o(flag: Boolean): () -> Int {
    val x: Int
    x = if (flag) 1 else 2
    val f = { x + 1 }
    fun local(): Int = x * 2
    val obj = object { val z = x; fun g() = x }
    return { f() + local() + obj.z + obj.g() }
}
fun p(map: Map<String, Int>): Int {
    val (a, b) = map.entries.first()
    var sum = 0
    for ((k, v) in map) { sum += v + k.length }
    return sum + a.length + b
}
val lambda: (Int) -> Int = { x ->
    val y: Int
    y = x + 1
    y
}
val anon = fun(x: Int): Int {
    if (x > 0) return x
    return -x
}
class WithCompanion {
    companion object {
        val table: Map<String, Int>
        private val keys: List<String>
        init {
            keys = listOf("a", "b")
            table = keys.associateWith { it.length }
        }
        fun lookup(k: String): Int {
            return table[k] ?: error("no $k")
        }
    }
}
sealed class Result {
    class Ok(val v: Int) : Result()
    object Err : Result()
    fun value(): Int {
        when (this) {
            is Ok -> return v
            Err -> throw IllegalStateException()
        }
    }
}
abstract class Template {
    protected val name: String
    protected abstract val id: Int
    constructor(name: String) { this.name = name }
    constructor() : this("default")
    open fun describe(): String { return "$name#$id" }
}
class Outer {
    val a: Int
    inner class Inner { val b: Int; init { b = a } }
    class Nested { val c: Int; init { c = 1 } }
    init { a = 1 }
}
"#;
    assert_eq!(reported(source), []);
}

#[test]
fn properties_named_like_the_function_their_initializer_calls() {
    let source = r#"package probe

fun logger(): String = "l"

open class Table {
    fun date(name: String): Int = name.length
    fun text(name: String): String = name
    fun index(): Int = 0
}

object Records : Table() {
    val date = date("date")
    val text = text("text")
    val index: Int = index()
}

class Service {
    val kind: String
    private val label: String
    fun kind(): String = "k"
    private fun label(): String = "l"

    init {
        this.kind = this.kind()
        label = label()
    }

    companion object {
        private val logger = logger()
        val copy = logger
    }
}

val top = top()
fun top(): Int = 1

fun locals() {
    val size: Int
    size = size()
    val f: () -> Int = { size }
    f()
}
fun size(): Int = 0
"#;
    assert_eq!(reported(source), []);
}

#[test]
fn delegates_objects_enums_and_accessors() {
    let source = r#"package probe

import kotlin.properties.Delegates
import kotlin.reflect.KProperty

fun use(x: Any?) {}

interface Listener { fun on(e: String) }
interface Named { val name: String; val label: String get() = name.uppercase() }

object Consts {
    const val A = 1
    const val B = A + 1
    const val C = Other.D * 2
    val list = listOf(A, B, C)
}
object Other { const val D = 3 }

sealed class Node {
    abstract val children: List<Node>
    data class Leaf(val v: Int) : Node() { override val children: List<Node> get() = emptyList() }
    data class Branch(override val children: List<Node>) : Node()
    object Empty : Node() { override val children = emptyList<Node>() }
}

fun depth(n: Node): Int {
    when (n) {
        is Node.Leaf -> return 1
        is Node.Branch -> {
            var best = 0
            for (c in n.children) {
                val d = depth(c)
                if (d > best) best = d
            }
            return best + 1
        }
        Node.Empty -> return 0
    }
}

class Delegated(map: Map<String, Any?>) : Named {
    override val name: String by map
    var counter: Int by Delegates.observable(0) { _, _, _ -> }
    var required: String by Delegates.notNull()
    val lazyValue by lazy { name.length + offset }
    private val offset = 2
    private val listener = object : Listener {
        private val prefix: String
        private var count = 0
        init { prefix = name + offset }
        override fun on(e: String) { count++; use(prefix + e + lazyValue) }
    }
    val handler: (String) -> Unit = { listener.on(it + later) }
    private val later: String = "x"
    lateinit var late: String
    val isReady: Boolean get() = ::late.isInitialized
    init {
        require(offset > 0) { "bad" }
        check(name.isNotEmpty())
        listener.on("init")
    }
    operator fun getValue(thisRef: Any?, p: KProperty<*>): Int = counter
}

abstract class Shape(val sides: Int) {
    abstract fun area(): Double
    open val description: String = "shape with $sides sides"
    val doubled: Int
    protected var cache: Double? = null
    init { doubled = sides * 2 }
    fun cachedArea(): Double {
        val c = cache
        if (c != null) return c
        val computed = area()
        cache = computed
        return computed
    }
}

class Rect(val w: Double, val h: Double) : Shape(4) {
    override fun area(): Double = w * h
    override val description: String
    init { description = "rect ${w}x$h" }
    constructor(side: Double) : this(side, side)
}

enum class Op(val symbol: String) {
    PLUS("+") { override fun apply(a: Int, b: Int): Int { return a + b } },
    MINUS("-") { override fun apply(a: Int, b: Int): Int = a - b };
    abstract fun apply(a: Int, b: Int): Int
    val length: Int
    init { length = symbol.length }
    companion object {
        private val bySymbol: Map<String, Op>
        init { bySymbol = values().associateBy { it.symbol } }
        fun of(s: String): Op { return bySymbol[s] ?: throw IllegalArgumentException(s) }
    }
}

@JvmInline value class Meters(val v: Double) { val km: Double get() = v / 1000 }

val String.firstWord: String get() { val i = indexOf(' '); return if (i < 0) this else substring(0, i) }
var Listener.tag: String
    get() = "t"
    set(value) { use(value) }

tailrec fun gcd(a: Int, b: Int): Int { if (b == 0) return a; return gcd(b, a % b) }

inline fun <reified T> cast(x: Any?): T { if (x is T) return x; throw ClassCastException() }

fun parse(s: String): Int {
    try {
        return s.toInt()
    } catch (e: NumberFormatException) {
        try {
            return s.trim().toInt()
        } catch (e2: NumberFormatException) {
            return -1
        } finally {
            use(s)
        }
    }
}

fun find(xs: List<String>, p: (String) -> Boolean): String? {
    xs.forEach { if (p(it)) return it }
    return xs.firstOrNull { p(it.trim()) }?.let { return@find it } ?: run { return null }
}

fun <T : Comparable<T>> maxOf3(a: T, b: T, c: T): T {
    val m: T
    if (a >= b) { m = if (a >= c) a else c } else { m = if (b >= c) b else c }
    return m
}

fun state(n: Int): String {
    val result: String
    val detail: String?
    when {
        n < 0 -> { result = "neg"; detail = null }
        n == 0 -> { result = "zero"; detail = "exact" }
        else -> { result = "pos"; detail = if (n > 100) "big" else null }
    }
    return result + (detail ?: "")
}

class Builder {
    private val parts = mutableListOf<String>()
    private var sealed = false
    val size: Int
        get() {
            if (sealed) return parts.size
            return -1
        }
    var title: String = ""
        set(value) {
            check(!sealed)
            field = value.trim()
        }
    var subtitle: String = ""
        get() = field.ifEmpty { title }
        set(value) { field = value }
    fun add(p: String): Builder { parts += p; return this }
    fun build(): String {
        sealed = true
        val sb = StringBuilder()
        for ((i, p) in parts.withIndex()) {
            val sep: String
            sep = if (i == 0) "" else ", "
            sb.append(sep).append(p)
        }
        return sb.toString()
    }
}
"#;
    assert_eq!(reported(source), []);
}
