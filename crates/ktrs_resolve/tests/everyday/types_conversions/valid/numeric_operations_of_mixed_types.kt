// Valid: arithmetic and comparisons between different numeric types; results widen as declared.
package numbers

fun demo(count: Int, total: Long, ratio: Double, small: Short, flag: Byte, scale: Float): Double {
    val a: Long = count + total
    val b: Double = count * ratio
    val c: Float = scale * count
    val d: Int = small + flag
    val e: Double = total / ratio + scale
    val f: Long = count.toLong() * Int.MAX_VALUE
    val g: Int = (ratio * 100).toInt() % 7
    val h: Boolean = count < total && total <= ratio && small > flag && scale >= count
    val i: Long = if (h) total else count.toLong()
    val j: Number = if (h) count else ratio
    val k: Comparable<*> = if (h) count else "none"
    var l = 0L
    l += count
    l -= small
    var m = 1.5
    m *= count
    m /= total
    return a + b + c + d + e + f + g + i + j.toDouble() + l + m + k.hashCode()
}
