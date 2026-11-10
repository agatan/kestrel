// The catch branch only logs, so the `try` expression has no Int value there.
package timeouts

fun timeout(text: String): Int {
    val seconds: Int = try {
        text.toInt()
    } catch (e: NumberFormatException) {
        println("invalid timeout: $text")
    }
    return seconds
}
