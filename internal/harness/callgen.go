package harness

// Generated call resolution scripts (see callscript.go): fixed declarations over kotlin-stdlib
// and random expressions over a vocabulary of calls, members, lambdas and references.

import (
	"strconv"
	"strings"
)

// CallScriptDeclarations are the declarations of generated call scripts (those of the Rust
// calls tests, and more overloads).
const CallScriptDeclarations = `package test

import test.Registry.lookup

fun foo(x: Int): String = ""
fun foo(x: Any): Int = 0
open class Base { fun member(): Int = 1; open fun over(x: Int): Int = x }
class Derived : Base() { override fun over(x: Int): Int = 2 }
fun Base.member(): String = ""
fun Base.ext(): Long = 1L
fun <T> id(x: T): T = x
fun <T : Comparable<T>> best(a: T, b: T): T = a
fun <T> pick(a: T, b: T): T = a
class Box<T>(val value: T) { fun <R> map(f: (T) -> R): Box<R> = Box(f(value)); fun get(): T = value }
fun withReceiver(block: String.() -> Int): Int = 0
val fn: (Int) -> String = { "" }
val extFn: Int.(String) -> Boolean = { true }
@DslMarker annotation class Html
@Html class Table { fun tr(block: Tr.() -> Unit) {} }
@Html class Tr { fun td() {} }
fun table(block: Table.() -> Unit) {}
typealias IntBox = Box<Int>
typealias Pair2<X> = Pair<X, String>
object Registry { fun lookup(key: String): Int = 0 }
fun takesRunnable(r: java.lang.Runnable): Int = 0
fun named(a: Int, b: String = "", vararg rest: Long): Int = a
fun bar(x: Int) = 1
fun over(x: Int): String = ""
fun over(x: Long): Int = 0
fun over(x: Double): Boolean = true
fun over(x: String?): Char = 'c'
fun nums(vararg xs: Int): Int = 0
fun nums(x: Int, y: Int): String = ""
fun <T> gen(f: () -> T): T = f()
fun <T, R> conv(x: T, f: (T) -> R): R = f(x)
fun lam(f: (Int) -> String): Int = 0
fun lam(f: (String) -> Int): Long = 0L
fun nullable(x: String?): Int = 0
fun Int.twice(): Int = this * 2
fun String.twice(): String = this + this
fun <T> List<T>.second(): T = this[1]
@Deprecated("gone", level = DeprecationLevel.HIDDEN) fun hidden(x: Int): String = ""
fun hidden(x: Any): Int = 0
const val BASE = 40
object Consts { const val TWO = 2; const val NAME = "n" + BASE }
class Outer { private open class PBase { fun inherited(): Int = 0 }; class Pub : PBase() }
val pub: Outer.Pub = Outer.Pub()
open class ProtBase { protected fun prot(): Int = 1 }
class ProtSub : ProtBase()
class WithCompanion { companion object { fun make(): WithCompanion = WithCompanion(); val K = 1 } }
enum class Color { RED, GREEN; fun next(): Color = GREEN }
interface Shape { fun area(): Double }
class Sq : Shape { override fun area(): Double = 1.0 }
val shapes: List<Shape> = listOf(Sq())
val maybe: String? = null
val ints: List<Int> = listOf(1)
val strs: List<String> = listOf("")
val map: Map<String, Int> = mapOf()
val mutable: MutableList<Int> = mutableListOf()
`

type callGen struct {
	state uint64
}

func (g *callGen) next() uint64 {
	g.state ^= g.state << 13
	g.state ^= g.state >> 7
	g.state ^= g.state << 17
	return g.state
}

func (g *callGen) n(k int) int { return int(g.next() % uint64(k)) }

func (g *callGen) pick(xs []string) string { return xs[g.n(len(xs))] }

var (
	genTopCalls = []string{"foo", "id", "best", "pick", "Box", "listOf", "setOf", "mutableListOf", "mapOf", "maxOf", "minOf", "println", "buildList", "buildMap",
		"sequence", "lazy", "Pair", "named", "bar", "hidden", "takesRunnable", "Thread", "Runnable", "withReceiver", "lookup", "IntBox", "Pair2", "emptyList", "arrayOf",
		"repeat", "run", "with", "over", "nums", "gen", "conv", "lam", "nullable", "fn", "extFn", "Derived", "Base", "ProtSub", "Sq", "require", "check", "error",
		"intArrayOf", "listOfNotNull", "lazyOf", "requireNotNull", "TODO", "maxOf", "arrayListOf", "hashMapOf", "sortedSetOf", "generateSequence", "doesNotExist"}
	genMembers = []string{"map", "filter", "flatMap", "let", "run", "also", "apply", "takeIf", "plus", "minus", "first", "firstOrNull", "sorted", "maxOrNull",
		"joinToString", "toString", "isEmpty", "contains", "get", "to", "toList", "toSet", "forEach", "mapNotNull", "sumOf", "count", "reversed", "take", "drop",
		"zip", "member", "ext", "inherited", "toByte", "toLong", "times", "compareTo", "equals", "hashCode", "twice", "second", "over", "area", "next", "prot",
		"getOrElse", "orEmpty", "ifEmpty", "substring", "uppercase", "toInt", "toIntOrNull", "fold", "reduce", "any", "all", "none", "single", "last", "indexOf",
		"withIndex", "asSequence", "groupBy", "associateWith", "sortedBy", "distinct", "chunked", "windowed", "rangeTo", "until", "coerceAtLeast", "repeat", "split",
		"startsWith", "padStart", "make", "invoke", "value", "doesNotExist"}
	genProps = []string{"size", "length", "value", "first", "second", "indices", "lastIndex", "keys", "values", "entries", "K", "ordinal", "name", "RED", "Companion"}
	genNames = []string{"ints", "strs", "map", "mutable", "maybe", "shapes", "pub", "BASE", "Consts", "Registry", "Color", "WithCompanion", "fn", "extFn", "String",
		"Int", "List", "Outer", "doesNotExist"}
	genLambdaNames = []string{"it", "x", "y", "length", "size", "this"}
	genRefNames    = []string{"foo", "bar", "length", "over", "toString", "id", "twice", "member", "Box", "size", "isEmpty", "plus"}
	genRefRecvs    = []string{"_", "String", "Int", "Base", "List", "Box"}
	genTypes       = []string{"Int", "String", "Any"}
)

func (g *callGen) literal() string {
	switch g.n(5) {
	case 0:
		return strconv.Itoa(g.n(300))
	case 1:
		return strconv.Itoa(g.n(10)) + "L"
	case 2:
		return "null"
	}
	return `"s"`
}

func (g *callGen) lambda(depth int) string {
	var params string
	switch g.n(4) {
	case 1:
		params = "x"
	case 2:
		params = "x y"
	}
	body := g.expr(depth-1, true)
	if g.n(5) == 0 {
		body = g.expr(depth-1, true) + " " + body
	}
	return "(fn (" + params + ") " + body + ")"
}

func (g *callGen) args(depth int, inLambda bool) []string {
	n := g.n(4)
	if n == 3 {
		n = 1
	}
	out := make([]string, n)
	for i := range out {
		out[i] = g.expr(depth-1, inLambda)
	}
	return out
}

func (g *callGen) expr(depth int, inLambda bool) string {
	if depth <= 0 {
		switch g.n(4) {
		case 0:
			if inLambda {
				return g.pick(genLambdaNames)
			}
			return g.pick(genNames)
		case 1:
			return g.pick(genNames)
		}
		return g.literal()
	}
	switch g.n(10) {
	case 0:
		return g.literal()
	case 1:
		return "(. " + g.expr(depth-1, inLambda) + " " + g.pick(genProps) + ")"
	case 2:
		return g.lambda(depth)
	case 3:
		return "(ref " + g.pick(genRefRecvs) + " " + g.pick(genRefNames) + ")"
	case 4, 5:
		head, name := "c", g.pick(genTopCalls)
		args := g.args(depth, inLambda)
		if g.n(3) == 0 {
			head = "c!"
			args = append(args, g.lambda(depth))
		} else if g.n(12) == 0 {
			head = "ct " + g.pick(genTypes)
		}
		return "(" + head + " " + name + strings.Join(prefixed(args), "") + ")"
	}
	head := "m"
	recv := g.expr(depth-1, inLambda)
	name := g.pick(genMembers)
	args := g.args(depth, inLambda)
	if g.n(3) == 0 {
		head = "m!"
		args = append(args, g.lambda(depth))
	}
	return "(" + head + " " + recv + " " + name + strings.Join(prefixed(args), "") + ")"
}

func prefixed(xs []string) []string {
	out := make([]string, len(xs))
	for i, x := range xs {
		out[i] = " " + x
	}
	return out
}

// GenerateCallScript is a call script of n random expressions of at most the given depth.
func GenerateCallScript(seed uint64, n, depth int, language string) string {
	g := &callGen{state: seed*2654435761 + 0x9E3779B97F4A7C15}
	var b strings.Builder
	b.WriteString("language " + language + "\n" + CallScriptDeclarations + "%%\n")
	for range n {
		b.WriteString(g.expr(1+g.n(depth), false))
		b.WriteByte('\n')
	}
	return b.String()
}
