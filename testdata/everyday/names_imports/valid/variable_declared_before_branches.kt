// Valid: the variable is declared before the `if` and assigned in every branch.
package parsing

fun header(lines: List<String>): String {
    val first: String
    if (lines.isNotEmpty()) {
        first = lines.first().trim()
    } else {
        first = ""
    }
    return first
}
