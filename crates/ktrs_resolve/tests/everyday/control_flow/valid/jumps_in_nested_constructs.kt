// Valid: break and continue inside `when`, `try`/`finally` and nested loops with and without labels.
package scanning

fun scan(rows: List<List<String>>): Int {
    var count = 0
    rows@ for (row in rows) {
        var index = 0
        while (index < row.size) {
            val cell = row[index++]
            when {
                cell.isEmpty() -> continue
                cell == "skip-row" -> continue@rows
                cell == "end" -> break@rows
                cell == "end-row" -> break
            }
            try {
                if (cell.toInt() < 0) continue
                count += cell.toInt()
            } catch (e: NumberFormatException) {
                break
            } finally {
                count++
            }
        }
        do {
            if (count > 100) break
            count *= 2
        } while (count < 50)
    }
    return count
}
