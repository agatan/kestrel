// `forEach` on a List passes one argument; the lambda declares index and item.
package printing

fun printAll(lines: List<String>) {
    lines.forEach { index, line ->
        println("$index: $line")
    }
}
