// The catch branch of the `try` expression yields a String.
package ports

fun port(text: String): Int {
    val port: Int = try {
        text.toInt()
    } catch (e: NumberFormatException) {
        "8080"
    }
    return port
}
