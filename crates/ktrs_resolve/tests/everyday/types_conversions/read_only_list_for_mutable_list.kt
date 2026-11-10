// A read-only List is passed where a MutableList is required.
package tasks

fun appendDefaults(target: MutableList<String>) {
    target.add("review")
    target.add("deploy")
}

fun plan(): List<String> {
    val steps = listOf("build", "test")
    appendDefaults(steps)
    return steps
}
