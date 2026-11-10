// The subject can never be an instance of the checked class.
package parsing

class Token(val text: String)
class Position(val line: Int)

fun describe(token: Token): String = when (token) {
    is Position -> "position"
    else -> token.text
}
