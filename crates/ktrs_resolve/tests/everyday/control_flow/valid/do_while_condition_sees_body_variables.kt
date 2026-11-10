// Valid: the condition of do-while may use variables declared in its body.
package io

fun readUntilBlank(lines: Iterator<String>): List<String> {
    val result = mutableListOf<String>()
    do {
        val line = if (lines.hasNext()) lines.next() else ""
        if (line.isNotBlank()) result.add(line)
    } while (line.isNotBlank())
    return result
}
