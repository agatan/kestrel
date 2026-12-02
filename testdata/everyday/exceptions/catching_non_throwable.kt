// The caught type is not a Throwable.
package parsing

class ParseError(val line: Int, val reason: String)

fun parse(text: String): Int {
    try {
        return text.toInt()
    } catch (e: ParseError) {
        return -1
    }
}
