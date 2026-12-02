// A deferred `val` is assigned inside a loop.
package scan.last

fun lastError(lines: List<String>): String {
    val last: String
    for (line in lines) {
        if (line.startsWith("ERROR")) last = line
    }
    return "done"
}
