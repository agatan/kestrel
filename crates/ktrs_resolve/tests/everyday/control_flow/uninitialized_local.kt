// The variable is declared without a value and read before any assignment.
package report

fun header(columns: List<String>): String {
    var line: String
    for (column in columns) {
        line += column.padEnd(12)
    }
    return line
}
