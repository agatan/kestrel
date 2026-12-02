// Valid: overloads differing by parameter types, and a function named like a class.
package text

class Slug(val value: String)

fun Slug(parts: List<String>): Slug = Slug(parts.joinToString("-"))

fun normalize(input: String): String = input.trim().lowercase()

fun normalize(input: String, maxLength: Int): String = normalize(input).take(maxLength)

fun normalize(input: CharArray): String = normalize(String(input))
