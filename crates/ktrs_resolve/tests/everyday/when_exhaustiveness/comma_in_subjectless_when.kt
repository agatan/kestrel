// Without a subject, conditions are combined with `||`, not with commas.
package ranges

fun isEdge(value: Int, max: Int): Boolean = when {
    value == 0, value == max -> true
    else -> false
}
