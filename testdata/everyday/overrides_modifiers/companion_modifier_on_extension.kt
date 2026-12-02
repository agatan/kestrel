// The `companion` modifier on a top-level extension function and property: an experimental feature.
package everyday.modifiers

class Token(val raw: String)

class TokenParser {
    fun parse(text: String): Token = Token(text)
}

companion fun Token.empty(): Token = Token("")

companion val Token.parser = TokenParser()
