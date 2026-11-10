// Explicit type arguments on a function that has no type parameters.
package parsing

fun parse(text: String): Int = text.trim().toInt()

val answer = parse<Int>("42")
