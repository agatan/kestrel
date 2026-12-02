// The label of the outer loop was renamed.
package grid

fun firstNegative(rows: List<List<Int>>): Int? {
    var found: Int? = null
    rows@ for (row in rows) {
        for (cell in row) {
            if (cell < 0) {
                found = cell
                break@outer
            }
        }
    }
    return found
}
