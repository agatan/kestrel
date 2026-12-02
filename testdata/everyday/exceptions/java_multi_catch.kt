// Kotlin has no multi-catch.
package loading

fun load(text: String): Int {
    try {
        return text.toInt()
    } catch (e: NumberFormatException | IllegalStateException) {
        return 0
    }
}
