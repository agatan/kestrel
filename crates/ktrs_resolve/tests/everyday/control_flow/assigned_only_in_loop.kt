// The loop body may never run.
package scan

fun lastPositive(values: List<Int>): Int {
    var last: Int
    for (value in values) {
        if (value > 0) last = value
    }
    return last
}
