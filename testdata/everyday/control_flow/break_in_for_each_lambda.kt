// `forEach` is a function call, not a loop: there is nothing to break out of.
package searching

fun firstBlank(lines: List<String>): Int {
    var index = -1
    lines.forEachIndexed { i, line ->
        if (line.isBlank()) {
            index = i
            break
        }
    }
    return index
}
