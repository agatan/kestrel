// A lambda that returns another lambda where a value is expected: the inner lambda is not a
// String (a missing call `()` or extra braces).
fun label(): String = run {
    { "ready" }
}

fun count(items: List<Int>): Int = items.let {
    { it.size }
}
