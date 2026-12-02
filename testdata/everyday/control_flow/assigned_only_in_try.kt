// When the `try` fails the catch branch leaves the variable unassigned.
package config

fun port(text: String): Int {
    val port: Int
    try {
        port = text.toInt()
    } catch (e: NumberFormatException) {
        println("invalid port: $text")
    }
    return port
}
