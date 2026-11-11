// `val` is written in front of the catch parameter.
package parsing.numbers

fun parse(text: String): Int? =
    try {
        text.toInt()
    } catch (val e: NumberFormatException) {
        null
    }
