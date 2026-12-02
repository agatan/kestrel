// A C-style counting loop.
package matrix

fun trace(rows: List<List<Int>>): Int {
    var sum = 0
    for (i = 0; i < rows.size; i++) {
        sum += rows[i][i]
    }
    return sum
}
