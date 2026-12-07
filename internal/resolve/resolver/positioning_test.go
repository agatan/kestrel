package resolver

import (
	"testing"

	"github.com/agatan/kestrel/internal/syntax"
)

// Every positioning strategy marks every node of a file with all kinds of declarations and
// expressions inside the file's text (the strategies are compared with the Rust port through the
// body oracle; this covers the strategies no ported diagnostic uses yet).
func TestEveryStrategyMarksEveryNode(t *testing.T) {
	src := []byte(`@file:Suppress("x")
package a.b
import a.b.C as D
import a.b.*

@Target(AnnotationTarget.CLASS) annotation class A(val x: Int = 1)
sealed interface I<in T, out R> { fun <reified X> f(vararg xs: T): R? }
abstract class C<T : Any>(private val p: Int, var q: String = "") : I<T, T>, Any() {
    constructor(x: Long) : this(x.toInt())
    init { require(p > 0) }
    lateinit var l: String
    val d by lazy { 1 }
    open val g: Int get() = field
    companion object { const val K = 1L }
    inner class In
    enum class E(val v: Int) { X(1), Y(2) { override fun toString() = "y" } }
    data class Dt(val a: Int?)
    fun interface F { fun run() }
    tailrec suspend inline fun <T> h(crossinline f: () -> T): T? = when (val v = f()) { null -> null; else -> v }
}
typealias TA = Map<String, List<Int>>??
context(ctx: String) fun String.ext(n: Int = 0): Int {
    val (a, b) = 1 to 2
    var x = a + b; x += 1; x++
    val arr = intArrayOf(1, 2); arr[0] = 1
    val s = this?.length ?: return@ext 0
    if (s is Int) { for (i in 0..s) continue } else while (false) break
    loop@ do { x-- } while (x > 0)
    val o = object : Runnable { override fun run() {} }
    val r = ::ext
    val f = fun(y: Int): Int { return y }
    try { throw Exception() } catch (e: Exception) { } finally { }
    return listOf(*arrayOf(1)).sumOf { it } + (x as Int) + "a$x${x}".length
}
`)
	tree, err := syntax.ParseFile(src)
	if err != nil {
		t.Fatal(err)
	}
	for s := Strategy(0); int(s) < len(strategyNames); s++ {
		for n := syntax.NodeID(0); int(n) < tree.Len(); n++ {
			for _, view := range []TreeView{ViewPsi, ViewLightTree} {
				a, b, ok := markStrategy(tree, n, s, view)
				if ok && (a > b || int(b) > len(src)) {
					t.Fatalf("%v on %v: range %d-%d outside the text", s, tree.Kind(n), a, b)
				}
			}
		}
	}
}
