// The id column is Long; the parser still produces Int.
package imports

data class Row(val id: Long, val label: String)

fun parse(line: String): Row {
    val parts = line.split(',')
    return Row(parts[0].toInt(), parts[1])
}
