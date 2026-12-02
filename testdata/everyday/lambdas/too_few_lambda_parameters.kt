// `forEachIndexed` passes two arguments; the lambda declares one.
package printing.indexed

fun printAll(lines: List<String>) {
    lines.forEachIndexed { line ->
        println(line)
    }
}
