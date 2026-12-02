// Valid: labeled break and continue, return to a lambda label, non-local return from an inline lambda.
package grid

fun firstNegative(rows: List<List<Int>>): Int? {
    var found: Int? = null
    outer@ for (row in rows) {
        for (cell in row) {
            if (cell == 0) continue@outer
            if (cell < 0) {
                found = cell
                break@outer
            }
        }
    }
    return found
}

fun export(rows: List<String>): Boolean {
    rows.forEach { row ->
        if (row.isEmpty()) return@forEach
        if (row == "stop") return false
        println(row)
    }
    rows.map lit@{ if (it.isEmpty()) return@lit 0 else it.length }
    return true
}
