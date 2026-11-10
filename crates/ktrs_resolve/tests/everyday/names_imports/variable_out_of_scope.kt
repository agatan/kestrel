// A variable declared inside the `if` block is used after it.
package parsing

fun header(lines: List<String>): String {
    if (lines.isNotEmpty()) {
        val first = lines.first().trim()
    }
    return first
}
