// The lambdas returned by the branches have a parameter whose type nothing determines.
fun formatter(compact: Boolean) = if (compact) {
    { value -> value.toString() }
} else {
    { value -> "[" + value + "]" }
}

fun parser(strict: Boolean) = try {
    { text -> text.length }
} catch (e: IllegalStateException) {
    null
}
