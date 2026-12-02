// An early `return` without a value in a function that returns Int.
package stats

fun median(values: List<Int>): Int {
    if (values.isEmpty()) return
    return values.sorted()[values.size / 2]
}
