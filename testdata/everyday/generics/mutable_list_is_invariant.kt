// A MutableList<String> is not a MutableList<Any>.
package logging

fun appendAll(target: MutableList<Any>, values: List<Any>) {
    target.addAll(values)
}

fun collect(): List<String> {
    val names = mutableListOf("a", "b")
    appendAll(names, listOf(1, 2))
    return names
}
