// Array<Int> is not IntArray.
package stats

fun sum(values: IntArray): Int = values.sum()

fun total(): Int {
    val values = arrayOf(1, 2, 3)
    return sum(values)
}
