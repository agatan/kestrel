// Valid: an `if` without `else` as a statement, and as the last statement of a Unit lambda.
package labels

fun log(count: Int, sink: MutableList<String>) {
    if (count > 0) sink.add("positive")
    val callback: () -> Unit = { if (count == 0) sink.add("zero") }
    callback()
    sink.forEach { if (it.isEmpty()) println("empty") }
}
