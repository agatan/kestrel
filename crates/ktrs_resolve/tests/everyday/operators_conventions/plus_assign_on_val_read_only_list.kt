// `+=` on a read-only list creates a new list and needs a `var`.
package collecting

fun evens(values: List<Int>): List<Int> {
    val result = listOf<Int>()
    for (value in values) {
        if (value % 2 == 0) result += value
    }
    return result
}
