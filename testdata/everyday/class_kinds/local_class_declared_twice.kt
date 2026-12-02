// Two local classes with the same name in one function body.
fun parse(line: String): Int {
    class Token(val text: String)
    class Token(val text: String, val position: Int)
    return Token(line).text.length
}
