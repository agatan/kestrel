// A nullable Pair is destructured.
package ranges

fun parse(text: String): Pair<Int, Int>? {
    val parts = text.split("-")
    return if (parts.size == 2) parts[0].toInt() to parts[1].toInt() else null
}

fun width(text: String): Int {
    val (from, to) = parse(text)
    return to - from
}
