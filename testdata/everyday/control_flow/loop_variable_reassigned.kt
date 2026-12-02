// The loop variable cannot be assigned.
package cleanup

fun trimmed(lines: List<String>): List<String> {
    val result = mutableListOf<String>()
    for (line in lines) {
        line = line.trim()
        result.add(line)
    }
    return result
}
