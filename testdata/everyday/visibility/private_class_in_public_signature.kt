// A public function takes a parameter of a private class.
package parsing

private class Token(val text: String, val position: Int)

fun describe(token: Token): String = "${token.text}@${token.position}"
