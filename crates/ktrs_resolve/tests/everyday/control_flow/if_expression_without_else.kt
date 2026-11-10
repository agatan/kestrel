// An `if` used as a value needs an `else`.
package labels

fun label(count: Int): String {
    val suffix = if (count != 1) "s"
    return "$count item$suffix"
}
