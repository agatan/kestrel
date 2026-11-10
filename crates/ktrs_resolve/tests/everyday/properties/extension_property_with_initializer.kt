// An extension property has no backing field.
package strings

val String.wordCount: Int = 0

fun words(text: String): Int = text.wordCount
