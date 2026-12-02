// The referenced function takes two parameters; `map` passes one.
package parsing

fun parse(text: String, radix: Int): Int = text.toInt(radix)

fun parseAll(texts: List<String>): List<Int> = texts.map(::parse)
