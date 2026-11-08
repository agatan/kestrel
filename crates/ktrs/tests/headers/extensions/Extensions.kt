package headers.extensions

fun String.shout(times: Int = 1): String = uppercase().repeat(times)
fun <T> List<T>.second(): T = this[1]
fun <T : Comparable<T>> Iterable<T>.sortedDesc(): List<T> = sortedDescending()
val String.firstChar: Char get() = this[0]
var StringBuilder.lastChar: Char
    get() = this[length - 1]
    set(value) { setCharAt(length - 1, value) }
val <T> List<T>.penultimate: T? get() = if (size > 1) this[size - 2] else null
fun Int?.orZero(): Int = this ?: 0
class Scope {
    fun String.inScope(): Int = length
    val Int.doubled: Int get() = this * 2
}
object Ext {
    fun Long.half(): Long = this / 2
}
