// With a subject, the branch conditions are compared with it; a Boolean expression is wrong here.
package sizes

fun size(count: Int): String = when (count) {
    0 -> "empty"
    count < 10 -> "small"
    else -> "large"
}
