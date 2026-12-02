// Valid: ranges, collections, type checks, guards, expressions and several conditions per branch.
package sizes

fun size(count: Int, small: Set<Int>): String = when (count) {
    0 -> "empty"
    in small -> "small"
    in 10..99, 100 -> "medium"
    Int.MAX_VALUE, count.coerceAtMost(-1) -> "odd"
    else -> "large"
}

fun describe(value: Any, limit: Int): String = when (value) {
    is String if value.length > limit -> "long text"
    is String -> "text"
    is Int, is Long -> "number"
    !is Collection<*> -> "other"
    else -> "collection of ${value.size}"
}

fun sign(value: Int): Int = when {
    value > 0 -> 1
    value < 0 -> -1
    else -> 0
}
