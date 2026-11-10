// The catch branch logs and falls through.
package parsing

fun parseAmount(text: String): Long {
    try {
        return text.replace(".", "").toLong()
    } catch (e: NumberFormatException) {
        println("bad amount: $text")
    }
}
