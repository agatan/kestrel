// Valid: infix functions, varargs of allowed types and parameter defaults that only read earlier parameters.
package ranges

class Interval(val start: Int, val end: Int) {
    infix fun overlaps(other: Interval): Boolean = start < other.end && other.start < end

    constructor(single: Int) : this(single, single)

    companion object {
        infix fun Int.upTo(end: Int): Interval = Interval(this, end)
    }
}

infix fun Int.until2(end: Int): Interval = Interval(this, end - 1)

object Units {
    infix fun Int.times(unit: String): String = "$this $unit"
}

fun sizes(vararg values: Long): Int = values.size
fun <T> firstOf(vararg items: T): T? = items.firstOrNull()
fun names(vararg names: String?): Int = names.size
fun counts(vararg counts: Int): Int = counts.sum()

fun page(size: Int = 10, offset: Int = size * 2, render: () -> String = { "$size/$offset" }): String = render()

fun window(width: Int, height: Int = width, area: () -> Int = { width * height }): Int = area()

class Box {
    var label: String = ""
        set(value) {
            field = value.trim()
        }
}

fun use(): Int {
    val a = Interval(1, 5) overlaps Interval(3, 8)
    val b = with(Interval) { 1 upTo 3 }
    val c = 1 until2 4
    val d = with(Units) { 3 times "m" }
    val total = counts(counts = intArrayOf(1, 2)) + names(names = arrayOf("x", null)) + sizes(1L, 2L)
    return total + (firstOf(1, 2) ?: 0) + page().length + window(2) + if (a) b.end + c.end + d.length else 0
}
